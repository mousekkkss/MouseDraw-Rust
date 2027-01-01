//! Keep singletons in the plane root. Wider rows share sorted slots.
//! On load, small sparse planes can use one contiguous sequence of
//! row-major singletons, even for several columns on the same row.
use super::{Arc, Tile, Tiles};
use std::ops::{Bound, RangeBounds};

#[cfg(test)]
mod tests;

type Slot = (u32, Arc<Tile>);

#[derive(Clone)]
pub(super) enum Band {
    One(Slot),
    Shared(Arc<Vec<Slot>>),
}

// Index of a column or the insertion position in a sorted, unique row.
// In a filled run (including runs starting at a nonzero origin) the
// distance from the first entry is the exact slot. Holes remain sparse.
#[inline]
fn lower<T>(pages: &[(u32,T)], x: u32) -> usize {
    let Some((first, _)) = pages.first() else { return 0; };
    if x <= *first { return 0; }
    let last = pages.last().unwrap().0;
    if x > last { return pages.len(); }
    if (last - *first) as usize == pages.len() - 1 { return (x - *first) as usize; }
    pages.partition_point(|p| p.0 < x)
}

#[inline]
fn position<T>(pages: &[(u32,T)], x: u32) -> Result<usize, usize> {
    let i = lower(pages, x);
    if pages.get(i).is_some_and(|p| p.0 == x) { Ok(i) } else { Err(i) }
}

#[inline]
fn bounded<T>(slots: &[(u32, T)], r: impl RangeBounds<u32>) -> &[(u32, T)] {
    bounded_by(slots, r, |x| lower(slots, x))
}

#[inline]
fn bounded_by<T>(slots: &[(u32, T)], r: impl RangeBounds<u32>, at: impl Fn(u32) -> usize)
    -> &[(u32, T)]
{
    let after = |x: u32| x.checked_add(1).map_or(slots.len(), &at);
    let start = match r.start_bound() {
        Bound::Unbounded => 0,
        Bound::Included(x) => at(*x),
        Bound::Excluded(x) => after(*x),
    };
    let end = match r.end_bound() {
        Bound::Unbounded => slots.len(),
        Bound::Included(x) => after(*x),
        Bound::Excluded(x) => at(*x),
    };
    &slots[start..end.max(start)]
}

impl Band {
    #[inline]
    fn slots(&self) -> &[Slot] {
        match self {
            Self::One(p) => std::slice::from_ref(p),
            Self::Shared(v) => v,
        }
    }

    #[inline]
    pub(super) fn len(&self) -> usize { self.slots().len() }

    #[inline]
    pub(super) fn get(&self, x: &u32) -> Option<&Arc<Tile>> {
        let slots = self.slots();
        Some(&slots[position(slots, *x).ok()?].1)
    }

    pub(super) fn get_mut(&mut self, x: &u32) -> Option<&mut Arc<Tile>> {
        match self {
            Self::One((k, p)) => (*k == *x).then_some(p),
            Self::Shared(v) => {
                let i = position(v, *x).ok()?;
                Some(&mut Arc::make_mut(v)[i].1)
            }
        }
    }

    // For in-place updates the plane, row and page must all be unique.
    #[inline]
    fn unique(&mut self) -> Option<&mut [Slot]> {
        match self {
            Self::One(p) => Some(std::slice::from_mut(p)),
            Self::Shared(v) => Some(Arc::get_mut(v)?.as_mut_slice()),
        }
    }

    pub(super) fn unique_page(&mut self, x: u32) -> Option<&mut Arc<Tile>> {
        let slots = self.unique()?;
        Some(&mut slots[position(slots, x).ok()?].1)
    }

    pub(super) fn shared(&self) -> bool {
        matches!(self, Self::Shared(v) if Arc::strong_count(v) != 1)
    }

    pub(super) fn within(&self, columns: u32) -> bool {
        self.slots().last().is_none_or(|p| p.0 < columns)
    }

    #[inline]
    pub(super) fn range(&self, r: impl RangeBounds<u32>) -> impl Iterator<Item = (&u32, &Arc<Tile>)> {
        let slots = match self {
            Self::One(slot) if r.contains(&slot.0) => std::slice::from_ref(slot),
            Self::One(_) => &[],
            Self::Shared(slots) => bounded(slots, r),
        };
        slots.iter().map(|(x, p)| (x, p))
    }

    #[inline]
    pub(super) fn iter(&self) -> impl Iterator<Item = (&u32, &Arc<Tile>)> {
        self.slots().iter().map(|(x, p)| (x, p))
    }

    fn writable(&mut self) -> &mut [Slot] {
        match self {
            Self::One(p) => std::slice::from_mut(p),
            Self::Shared(v) => Arc::make_mut(v).as_mut_slice(),
        }
    }

    fn pair(old: &Slot, x: u32, page: Arc<Tile>) -> Self {
        let pair = if old.0 < x { vec![old.clone(), (x, page)] }
            else { vec![(x, page), old.clone()] };
        Self::Shared(Arc::new(pair))
    }

    #[inline]
    fn add(&mut self, x: u32, make: impl FnOnce() -> Option<Arc<Tile>>) -> Option<&mut Arc<Tile>> {
        if let Self::One(p) = self && p.0 != x {
            *self = Self::pair(p, x, make()?);
            return self.get_mut(&x);
        }
        match self {
            Self::One(p) => Some(&mut p.1),
            Self::Shared(v) => {
                let slots = Arc::make_mut(v);
                let i = match position(slots, x) {
                    Ok(i) => i,
                    Err(i) => {
                        let fresh = make()?;
                        slots.try_reserve(1).ok()?;
                        slots.insert(i, (x, fresh));
                        i
                    }
                };
                Some(&mut slots[i].1)
            }
        }
    }

    pub(super) fn insert(&mut self, x: u32, page: Arc<Tile>) {
        match self {
            Self::One(p) if p.0 == x => p.1 = page,
            Self::One(p) => *self = Self::pair(p, x, page),
            Self::Shared(v) => {
                let slots = Arc::make_mut(v);
                match position(slots, x) {
                    Ok(i) => slots[i].1 = page,
                    Err(i) => slots.insert(i, (x, page)),
                }
            }
        }
    }

    // Return true only when the parent should remove the entire row.
    pub(super) fn remove(&mut self, x: u32) -> bool {
        match self {
            Self::One(p) => p.0 == x,
            Self::Shared(v) => {
                if let Ok(i) = position(v, x) {
                    if v.len() == 2 { *self = Self::One(v[1 - i].clone()); }
                    else { Arc::make_mut(v).remove(i); }
                }
                false
            }
        }
    }
}

const SMALL: usize = 32;
type Entry = (u32, Band);

#[inline]
fn single(entry: &Entry) -> &Slot {
    let Band::One(slot) = &entry.1 else { unreachable!() };
    slot
}

// A single unsigned comparison has exactly the row-major order of
// [y, x], including out-of-document queries at the u32 limits.
#[inline]
fn key(x: u32, y: u32) -> u64 {
    (u64::from(y) << 32) | u64::from(x)
}

#[inline]
fn flat_key(entry: &Entry) -> u64 {
    key(single(entry).0, entry.0)
}

#[inline]
fn flat_start(entries: &[Entry], y: u32) -> usize {
    let Some(first) = entries.first() else { return 0; };
    if y <= first.0 { return 0; }
    if y > entries.last().unwrap().0 { return entries.len(); }
    entries.partition_point(|e| e.0 < y)
}

// A flat row borrows consecutive singleton entries *in the root*. There
// is no second owner to keep a replaced page alive. A unique root suffices
// for these slots, while the page still has its own independent COW check.
pub(super) enum Edit<'a> {
    Row(&'a mut Band),
    Flat(&'a mut [Entry]),
}

impl<'a> Edit<'a> {
    fn containing(self, x: u32) -> Option<&'a mut Band> {
        match self {
            Self::Row(row) => Some(row),
            Self::Flat(v) => {
                let i = v.binary_search_by_key(&x, |entry| single(entry).0).ok()?;
                Some(&mut v[i].1)
            }
        }
    }

    pub(super) fn get_mut(self, x: &u32) -> Option<&'a mut Arc<Tile>> {
        self.containing(*x)?.get_mut(x)
    }

    pub(super) fn unique_page(self, x: u32) -> Option<&'a mut Arc<Tile>> {
        self.containing(x)?.unique_page(x)
    }

    fn slots(row: &'a mut [Slot], flat: &'a mut [Entry])
        -> impl Iterator<Item = (&'a u32, &'a mut Arc<Tile>)>
    {
        row.iter_mut().map(|(x, p)| (&*x, p)).chain(flat.iter_mut().map(|(_, band)| {
            let Band::One((x, p)) = band else { unreachable!() };
            (&*x, p)
        }))
    }

    pub(super) fn iter_mut(self) -> impl Iterator<Item = (&'a u32, &'a mut Arc<Tile>)> {
        match self {
            Self::Row(row) => Self::slots(row.writable(), &mut []),
            Self::Flat(v) => Self::slots(&mut [], v),
        }
    }

    pub(super) fn unique_before(self, end: u32)
        -> Option<impl Iterator<Item = (&'a u32, &'a mut Arc<Tile>)>>
    {
        Some(match self {
            Self::Row(row) => {
                let slots = row.unique()?;
                let n = lower(slots, end);
                Self::slots(&mut slots[..n], &mut [])
            }
            Self::Flat(v) => {
                let n = v.partition_point(|e| single(e).0 < end);
                Self::slots(&mut [], &mut v[..n])
            }
        })
    }
}

#[derive(Clone, Default)]
pub(super) struct Directory {
    rows: Vec<Entry>,
    // For a flat plane this is the rightmost occupied column. No
    // lookup or scan of the first row is necessary for a miss beyond it.
    right: u32,
    flat: bool,
}

impl Directory {
    #[inline]
    fn get(&self, y: &u32) -> Option<&Band> {
        debug_assert!(!self.flat);
        Some(&self.rows[position(&self.rows, *y).ok()?].1)
    }

    #[inline]
    pub(super) fn page(&self, x: u32, y: u32) -> Option<&Arc<Tile>> {
        if !self.flat { return self.get(&y)?.get(&x); }
        if x > self.right || y < self.rows.first()?.0 || y > self.rows.last()?.0 { return None; }
        let i = self.rows.binary_search_by_key(&key(x, y), flat_key).ok()?;
        Some(&single(&self.rows[i]).1)
    }

    #[inline]
    pub(super) fn get_mut(&mut self, y: &u32) -> Option<Edit<'_>> {
        if !self.flat {
            let i = position(&self.rows, *y).ok()?;
            return Some(Edit::Row(&mut self.rows[i].1));
        }
        let start = flat_start(&self.rows, *y);
        let entries = &mut self.rows[start..];
        let n = entries.partition_point(|e| e.0 == *y);
        if n == 0 { None } else { Some(Edit::Flat(&mut entries[..n])) }
    }

    pub(super) fn is_empty(&self) -> bool { self.rows.is_empty() }

    pub(super) fn within(&self, columns: u32, rows: u32) -> bool {
        self.rows.last().is_none_or(|p| p.0 < rows && if self.flat {
            self.right < columns
        } else { self.rows.iter().all(|p| p.1.within(columns)) })
    }

    pub(super) fn len(&self) -> usize {
        if self.flat { self.rows.len() } else { self.rows.iter().map(|p| p.1.len()).sum() }
    }

    #[inline]
    pub(super) fn range(&self, r: impl RangeBounds<u32>) -> impl Iterator<Item = (&u32, &Band)> {
        // Repeated rows invalidate lower()'s dense-run shortcut.
        let entries = if self.flat {
            bounded_by(&self.rows, r, |y| flat_start(&self.rows, y))
        } else {
            bounded(&self.rows, r)
        };
        entries.iter().map(|(y, row)| (y, row))
    }

    // Only reached when a new edit outgrows a small loaded plane. Stage
    // all row buffers before replacing the old root. No tile data moves.
    fn group_rows(&mut self) -> Option<()> {
        debug_assert!(self.flat);
        let mut next = Vec::new();
        next.try_reserve_exact(self.rows.len() + 1).ok()?;
        for group in self.rows.chunk_by(|a, b| a.0 == b.0) {
            let band = if group.len() == 1 {
                group[0].1.clone()
            } else {
                let mut slots = Vec::new();
                slots.try_reserve_exact(group.len()).ok()?;
                slots.extend(group.iter().map(|(_, b)| b.slots()[0].clone()));
                Band::Shared(Arc::new(slots))
            };
            next.push((group[0].0, band));
        }
        self.rows = next;
        self.flat = false;
        Some(())
    }

    pub(super) fn set(&mut self, x: u32, y: u32, page: Option<Arc<Tile>>) {
        if self.flat {
            let key = key(x, y);
            let pos = if self.rows.last().is_none_or(|entry| flat_key(entry) < key) {
                Err(self.rows.len())
            } else {
                self.rows.binary_search_by_key(&key, flat_key)
            };
            match pos {
                Ok(i) => {
                    if let Some(tile) = page { self.rows[i].1 = Band::One((x, tile)); }
                    else {
                        self.rows.remove(i);
                        if x == self.right {
                            self.right = self.rows.iter().map(|e| single(e).0).max().unwrap_or(0);
                        }
                    }
                    return;
                }
                Err(_) if page.is_none() => return,
                Err(i) if self.rows.len() < SMALL || self.group_rows().is_none() => {
                    self.rows.insert(i, (y, Band::One((x, page.unwrap()))));
                    self.right = self.right.max(x);
                    return;
                }
                Err(_) => {}
            }
        }
        match position(&self.rows, y) {
            Ok(i) => {
                let row = &mut self.rows[i].1;
                if let Some(value) = page { row.insert(x, value); }
                else if row.remove(x) {
                    self.rows.remove(i);
                    if self.rows.is_empty() { self.rows = Vec::new(); }
                }
            }
            Err(i) => {
                if let Some(value) = page { self.rows.insert(i, (y, Band::One((x, value)))); }
            }
        }
    }
}

impl Tiles {
    /// Preallocate only a small ordered directory. Larger layers keep
    /// independent COW bands and grow them as verified pages arrive.
    pub fn for_load(count: usize) -> Option<Self> {
        if count == 0 || count > SMALL { return Some(Self::default()); }
        let mut rows = Vec::new();
        rows.try_reserve_exact(count).ok()?;
        Some(Self(Arc::new(Directory { rows, right: 0, flat: true })))
    }

    #[inline]
    pub(super) fn page_or_new(&mut self, x: u32, y: u32, make: impl FnOnce() -> Option<Arc<Tile>>)
        -> Option<&mut Arc<Tile>>
    {
        let directory = Arc::make_mut(&mut self.0);
        if directory.flat {
            match directory.rows.binary_search_by_key(&key(x, y), flat_key) {
                Ok(i) => return directory.rows[i].1.get_mut(&x),
                Err(i) if directory.rows.len() < SMALL => {
                    let fresh = make()?;
                    directory.rows.try_reserve(1).ok()?;
                    directory.rows.insert(i, (y, Band::One((x, fresh))));
                    directory.right = directory.right.max(x);
                    return directory.rows[i].1.get_mut(&x);
                }
                Err(_) => directory.group_rows()?,
            }
        }
        let rows = &mut directory.rows;
        match position(rows, y) {
            Ok(i) => rows[i].1.add(x, make),
            Err(i) => {
                let fresh = make()?;
                rows.try_reserve(1).ok()?;
                rows.insert(i, (y, Band::One((x, fresh))));
                let Band::One((_, p)) = &mut rows[i].1 else { unreachable!() };
                Some(p)
            }
        }
    }
}
