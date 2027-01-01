//! Plane::entries validates row-major order and Tiles::iter supplies the
//! same sequence. Reserve the complete stamp before touching the pixels.
//! The key remains [y,x] here and the file still stores [x,y].
use super::{Block, Coord, Result, Tile, Weak, write};

type PageRef = (Weak<Tile>, Block);
type Entry = (Coord, PageRef);
const PER_CHUNK: usize = 4096 / size_of::<Entry>();

pub(super) enum PageIndex {
    Flat(Vec<Entry>),
    Paged { blocks: Vec<Vec<Entry>>, len: usize },
}

#[cfg(test)]
thread_local! {
    // Reject one exact reservation, isolated to one synthetic reader.
    pub(super) static DENY: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

fn reserve<T>(count: usize, failure: &'static str) -> Result<Vec<T>> {
    #[cfg(test)]
    if count != 0 && DENY.with(|v| {
        let Some(n) = v.get() else { return false };
        v.set(n.checked_sub(1));
        n == 0
    }) { return Err(failure.into()); }
    let mut v = Vec::new();
    v.try_reserve_exact(count).map_err(|_| failure)?;
    Ok(v)
}

impl PageIndex {
    pub(super) fn new(count: usize, failure: &'static str) -> Result<Self> {
        if count <= 32 { return Ok(Self::Flat(reserve(count, failure)?)); }
        // Each allocation for the entries is <=4 KiB, independent of the
        // maximum canvas size. Failure drops any already reserved blocks.
        let mut blocks = reserve(count.div_ceil(PER_CHUNK), failure)?;
        for first in (0..count).step_by(PER_CHUNK) {
            blocks.push(reserve(PER_CHUNK.min(count - first), failure)?);
        }
        Ok(Self::Paged { blocks, len: 0 })
    }

    pub(super) fn len(&self) -> usize {
        match self {
            Self::Flat(v) => v.len(),
            Self::Paged { len, .. } => *len,
        }
    }

    pub(super) fn append(&mut self, [x, y]: Coord, value: PageRef) {
        let key = [y, x];
        let v = match self {
            Self::Flat(v) => v,
            Self::Paged { blocks, len } => {
                let i = *len / PER_CHUNK;
                debug_assert!(i == 0 || blocks[i-1].last().is_some_and(|p| p.0 < key));
                *len += 1;
                &mut blocks[i]
            }
        };
        debug_assert!(v.len() < v.capacity() && v.last().is_none_or(|p| p.0 < key));
        v.push((key, value));
    }

    pub(super) fn get(&self, &[x, y]: &Coord) -> Option<&PageRef> {
        let key = [y, x];
        let v = match self {
            Self::Flat(v) => v,
            Self::Paged { blocks, len } => {
                // Repair can skip damaged records. Never inspect empty
                // reservations following the last actual page.
                let used = &blocks[..len.div_ceil(PER_CHUNK)];
                let end = used.partition_point(|b| b[0].0 <= key);
                &used[end.checked_sub(1)?]
            }
        };
        Some(&v[v.binary_search_by_key(&key, |p| p.0).ok()?].1)
    }

    /// Only after proof of the original root. Check the complete sequence
    /// before touching even one weak page. Keep every block at its old offset.
    pub(super) fn refresh(&mut self, tiles: &mousedraw_canvas::Tiles) -> bool {
        if self.len() != tiles.len() { return false; }
        let parts = match self {
            Self::Flat(v) => std::slice::from_mut(v),
            Self::Paged { blocks, .. } => blocks.as_mut_slice(),
        };
        if !parts.iter().flatten().map(|entry| entry.0)
            .eq(tiles.iter().map(|([x, y], _)| [y, x]))
        {
            return false;
        }
        for ((_, (weak, _)), (_, page)) in parts.iter_mut().flatten().zip(tiles.iter()) {
            *weak = std::sync::Arc::downgrade(page);
        }
        true
    }

    /// Checkpoint iterates the new plane in the same order. A match on
    /// the next coordinate needs no binary search. For large deletions
    /// use bounded lookups instead of walking an entire discarded plane.
    pub(super) fn ordered<'a>(&'a self, count: usize) -> impl FnMut(&Coord) -> Option<&'a PageRef> + 'a {
        let pieces = match self {
            Self::Flat(v) => std::slice::from_ref(v),
            Self::Paged { blocks, len } => &blocks[..len.div_ceil(PER_CHUNK)],
        };
        let sparse = count.saturating_mul(4) < self.len();
        let mut entries = pieces.iter().flatten().peekable();
        move |coord| {
            if sparse { return self.get(coord); }
            let key = [coord[1], coord[0]];
            while let Some((at, _)) = entries.peek() {
                match at.cmp(&key) {
                    std::cmp::Ordering::Equal => return entries.next().map(|v| &v.1),
                    std::cmp::Ordering::Greater => return None,
                    std::cmp::Ordering::Less => { entries.next(); }
                }
            }
            None
        }
    }

    pub(super) fn rebind(&self, translate: impl Fn(&Block) -> Result<Block>) -> Result<Self> {
        let mut next = Self::new(self.len(), write::LOW_MEMORY)?;
        let mut copy = |entries: &[Entry]| -> Result<()> {
            for ([y, x], (weak, block)) in entries {
                next.append([*x, *y], (weak.clone(), translate(block)?));
            }
            Ok(())
        };
        match self {
            Self::Flat(v) => copy(v)?,
            Self::Paged { blocks, .. } => {
                for v in blocks { copy(v)?; }
            }
        }
        Ok(next)
    }
}
