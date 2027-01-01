//! Stable per-segment metadata. A writer fills each slot once, before its
//! Stored handle can escape. Readers (including a disk-index hit) never
//! initialize a slot, allocate, or need the file lock to get the record.
//! The directory, not the index, keeps the segment and its bytes alive.
use super::{BAD, MAX_PAGES, NO_MEMORY, Record, TOO_LARGE};
use std::sync::{OnceLock, atomic::{AtomicBool, Ordering}};

const WIDTH: usize = 32;
const FIRST: usize = 4;
const SMALL: usize = WIDTH * WIDTH;
const _: () = assert!(MAX_PAGES <= SMALL * SMALL);
const _: () = assert!(WIDTH.is_multiple_of(FIRST));

type Slots<T, const N: usize = WIDTH> = Box<[OnceLock<T>; N]>;
type Piece = Slots<Record, FIRST>;
enum Block {
    Full(Slots<Record>),
    // Optional indexes can give back many small allocations without
    // freeing enough contiguous space for a whole block. Only allocate
    // the pieces the writer actually reaches. A block never changes form.
    Split(Slots<Piece, { WIDTH / FIRST }>),
}
type Row = Slots<Block>;

#[derive(Default)]
pub(super) struct Records {
    // Avoid paying for an entire block on a one-page edit. Subsequent
    // blocks are reserved only when a new, distinct record is needed.
    first: OnceLock<Piece>,
    regular: OnceLock<Row>,
    large: OnceLock<Slots<Slots<Row>>>,
    // Only consulted after a later full allocation fails. A split that
    // retained the writer's indexes must not set this flag.
    reclaimed: AtomicBool,
}

#[derive(Clone, Copy, PartialEq)]
enum Access { Read, Write, Retry }

pub(super) enum Retry {
    KeepIndex,
    Fallback { can_split: bool },
}

#[inline]
fn cells<T, const N: usize>(
    cell: &OnceLock<Slots<T, N>>, writing: bool,
) -> Result<&[OnceLock<T>; N], &'static str> {
    if let Some(slots) = cell.get() { return Ok(slots); }
    if !writing { return Err(BAD); }
    allocate(cell)
}

#[cold]
fn allocate<T, const N: usize>(
    cell: &OnceLock<Slots<T, N>>,
) -> Result<&[OnceLock<T>; N], &'static str> {
    // At most one writer per segment, even before sync. Never replace
    // a published array or an existing identity on an internal error.
    cell.set(reserve()?).map_err(|_| BAD)?;
    cell.get().map(Box::as_ref).ok_or(BAD)
}

fn reserve<T, const N: usize>() -> Result<Slots<T, N>, &'static str> {
    #[cfg(test)]
    if tests::fail(size_of::<[OnceLock<T>; N]>()) { return Err(NO_MEMORY); }
    let mut data = Vec::new();
    data.try_reserve_exact(N).map_err(|_| NO_MEMORY)?;
    data.resize_with(N, OnceLock::new);
    data.into_boxed_slice().try_into().map_err(|_| BAD)
}

impl Records {
    #[cold]
    fn new_block<'a>(&self, cell: &'a OnceLock<Block>, access: Access) -> Result<&'a Block, &'static str> {
        let block = match access {
            Access::Read => return Err(BAD),
            Access::Retry => Block::Split(reserve()?),
            Access::Write => match reserve() {
                Ok(slots) => Block::Full(slots),
                Err(NO_MEMORY) if self.reclaimed.load(Ordering::Relaxed) => Block::Split(reserve()?),
                Err(error) => return Err(error),
            },
        };
        cell.set(block).map_err(|_| BAD)?;
        cell.get().ok_or(BAD)
    }

    #[inline]
    fn leaf(&self, n: usize, writing: bool) -> Result<&OnceLock<Block>, &'static str> {
        debug_assert!(n >= FIRST);
        if n >= MAX_PAGES { return Err(TOO_LARGE); }
        let mut i = n - FIRST;
        let row = if i < SMALL {
            cells(&self.regular, writing)?
        } else {
            i -= SMALL;
            let groups = cells(&self.large, writing)?;
            let rows = cells(&groups[i / (WIDTH * SMALL)], writing)?;
            cells(&rows[i / SMALL % WIDTH], writing)?
        };
        Ok(&row[i / WIDTH % WIDTH])
    }

    #[inline]
    fn slot(&self, n: usize, access: Access) -> Result<&OnceLock<Record>, &'static str> {
        let writing = access != Access::Read;
        if n < FIRST {
            return Ok(&cells(&self.first, writing)?[n]);
        }
        let cell = self.leaf(n, writing)?;
        let block = match cell.get() {
            Some(block) => block,
            None => self.new_block(cell, access)?,
        };
        let at = (n - FIRST) % WIDTH;
        match block {
            Block::Full(slots) => Ok(&slots[at]),
            Block::Split(pieces) => Ok(&cells(&pieces[at / FIRST], writing)?[at % FIRST]),
        }
    }

    // With no index left to give back, retry only if we can ask for a
    // strictly smaller allocation. Look up the parent without allocating:
    // absent parents, existing pieces and already attempted splits fail.
    #[cold]
    fn can_split(&self, n: usize) -> bool {
        n >= FIRST && !self.reclaimed.load(Ordering::Relaxed)
            && self.leaf(n, false).is_ok_and(|cell| cell.get().is_none())
    }

    // A refused allocation can leave some parent directories initialized.
    // Retry only the unpublished cell. If the smaller directory exists
    // but its first piece failed, the last attempt reuses that directory.
    #[cold]
    fn retry_slot(
        &self, n: usize, mut retry: impl FnMut(Retry) -> bool,
    ) -> Result<(&OnceLock<Record>, bool), &'static str> {
        let can_split = self.can_split(n);
        let keep = can_split && retry(Retry::KeepIndex);
        if keep {
            match self.slot(n, Access::Retry) {
                Ok(slot) => return Ok((slot, true)),
                Err(NO_MEMORY) => {}
                Err(error) => return Err(error),
            }
        }
        if !retry(Retry::Fallback { can_split: can_split && !keep }) { return Err(NO_MEMORY); }
        let slot = self.slot(n, Access::Retry)?;
        self.reclaimed.store(true, Ordering::Relaxed);
        Ok((slot, false))
    }

    // Return true only when a smaller allocation saved a live index.
    // Record, file offset, payload and quota reservation remain single-use.
    pub(super) fn insert_with_retry(
        &self, n: usize, record: Record, retry: impl FnMut(Retry) -> bool,
    ) -> Result<bool, &'static str> {
        let (slot, retained) = match self.slot(n, Access::Write) {
            Err(NO_MEMORY) => self.retry_slot(n, retry)?,
            other => (other?, false),
        };
        slot.set(record).map_err(|_| BAD)?;
        Ok(retained)
    }

    #[cfg(test)]
    fn insert(&self, n: usize, record: Record) -> Result<(), &'static str> {
        self.insert_with_retry(n, record, |_| false).map(drop)
    }

    #[inline]
    pub(super) fn get(&self, n: usize) -> Option<&Record> {
        self.slot(n, Access::Read).ok()?.get()
    }
}

#[cfg(test)]
mod tests;
