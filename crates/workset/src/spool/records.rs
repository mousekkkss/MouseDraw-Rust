//! Stable per-segment metadata. A writer fills each slot once, before its
//! Stored handle can escape. Readers (including a disk-index hit) never
//! initialize a slot, allocate, or need the file lock to get the record.
//! The directory, not the index, keeps the segment and its bytes alive.
use super::{BAD, MAX_PAGES, NO_MEMORY, Record, TOO_LARGE};
use std::sync::OnceLock;

const WIDTH: usize = 32;
const FIRST: usize = 4;
const SMALL: usize = WIDTH * WIDTH;
const _: () = assert!(MAX_PAGES <= SMALL * SMALL);

type Slots<T, const N: usize = WIDTH> = Box<[OnceLock<T>; N]>;
type Block = Slots<Record>;
type Row = Slots<Block>;

#[derive(Default)]
pub(super) struct Records {
    // Avoid paying for an entire block on a one-page edit. Subsequent
    // blocks are reserved only when a new, distinct record is needed.
    first: OnceLock<Slots<Record, FIRST>>,
    regular: OnceLock<Row>,
    large: OnceLock<Slots<Slots<Row>>>,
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
    #[cfg(test)]
    if tests::fail() { return Err(NO_MEMORY); }
    let mut data = Vec::new();
    data.try_reserve_exact(N).map_err(|_| NO_MEMORY)?;
    data.resize_with(N, OnceLock::new);
    let slots = data.into_boxed_slice().try_into().map_err(|_| BAD)?;
    // At most one writer per segment, even before sync. Never replace
    // a published array or an existing identity on an internal error.
    cell.set(slots).map_err(|_| BAD)?;
    cell.get().map(Box::as_ref).ok_or(BAD)
}

impl Records {
    #[inline]
    fn slot(&self, n: usize, writing: bool) -> Result<&OnceLock<Record>, &'static str> {
        if n < FIRST {
            return Ok(&cells(&self.first, writing)?[n]);
        }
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
        let block = cells(&row[i / WIDTH % WIDTH], writing)?;
        Ok(&block[i % WIDTH])
    }

    // A refused allocation can leave some parent directories initialized.
    // Only retry locating the exact unpublished cell. Its Record, file
    // offset, payload and quota reservation are all single-use.
    pub(super) fn insert_with_retry(
        &self, n: usize, record: Record, reclaim: impl FnOnce() -> bool,
    ) -> Result<(), &'static str> {
        let slot = match self.slot(n, true) {
            Err(NO_MEMORY) => {
                if !reclaim() { return Err(NO_MEMORY); }
                self.slot(n, true)?
            }
            other => other?,
        };
        slot.set(record).map_err(|_| BAD)
    }

    #[cfg(test)]
    fn insert(&self, n: usize, record: Record) -> Result<(), &'static str> {
        self.insert_with_retry(n, record, || false)
    }

    #[inline]
    pub(super) fn get(&self, n: usize) -> Option<&Record> {
        self.slot(n, false).ok()?.get()
    }
}

#[cfg(test)]
mod tests;
