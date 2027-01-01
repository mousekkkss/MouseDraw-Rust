//! Keep a single entry inside the plane root. Wider rows share sorted
//! slots. A valid 65536 px plane is at most 512 columns, and all window
//! scans borrow contiguous slots without a branch for every visited page.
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
    let after = |x: u32| x.checked_add(1).map_or(slots.len(), |v| lower(slots, v));
    let start = match r.start_bound() {
        Bound::Unbounded => 0,
        Bound::Included(x) => lower(slots, *x),
        Bound::Excluded(x) => after(*x),
    };
    let end = match r.end_bound() {
        Bound::Unbounded => slots.len(),
        Bound::Included(x) => after(*x),
        Bound::Excluded(x) => lower(slots, *x),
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
        bounded(self.slots(), r).iter().map(|(x, p)| (x, p))
    }

    #[inline]
    pub(super) fn iter(&self) -> impl Iterator<Item = (&u32, &Arc<Tile>)> {
        self.slots().iter().map(|(x, p)| (x, p))
    }

    pub(super) fn iter_mut(&mut self) -> impl Iterator<Item = (&u32, &mut Arc<Tile>)> {
        let slots = match self {
            Self::One(p) => std::slice::from_mut(p),
            Self::Shared(v) => Arc::make_mut(v).as_mut_slice(),
        };
        slots.iter_mut().map(|(x, p)| (&*x, p))
    }

    pub(super) fn unique_before(&mut self, end: u32)
        -> Option<impl Iterator<Item = (&u32, &mut Arc<Tile>)>>
    {
        let slots = self.unique()?;
        let n = lower(slots, end);
        Some(slots[..n].iter_mut().map(|(x,p)| (&*x, p)))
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

// The row axis has the same sorted, bounded keys as each column axis.
// Keeping it in one allocation avoids cloning a B-tree on a snapshot edit.
#[derive(Clone, Default)]
pub(super) struct Directory(Vec<(u32, Band)>);

impl Directory {
    #[inline]
    pub(super) fn get(&self, y: &u32) -> Option<&Band> {
        Some(&self.0[position(&self.0, *y).ok()?].1)
    }

    #[inline]
    pub(super) fn get_mut(&mut self, y: &u32) -> Option<&mut Band> {
        let i = position(&self.0, *y).ok()?;
        Some(&mut self.0[i].1)
    }

    pub(super) fn is_empty(&self) -> bool { self.0.is_empty() }

    pub(super) fn within(&self, columns: u32, rows: u32) -> bool {
        self.0.last().is_none_or(|p| p.0 < rows) && self.0.iter().all(|p| p.1.within(columns))
    }

    pub(super) fn len(&self) -> usize { self.0.iter().map(|p| p.1.len()).sum() }

    #[inline]
    pub(super) fn range(&self, r: impl RangeBounds<u32>) -> impl Iterator<Item = (&u32, &Band)> {
        bounded(&self.0, r).iter().map(|(y, row)| (y, row))
    }

    pub(super) fn set(&mut self, x: u32, y: u32, page: Option<Arc<Tile>>) {
        match position(&self.0, y) {
            Ok(i) => {
                let row = &mut self.0[i].1;
                if let Some(value) = page { row.insert(x, value); }
                else if row.remove(x) {
                    self.0.remove(i);
                    if self.0.is_empty() { self.0 = Vec::new(); }
                }
            }
            Err(i) => {
                if let Some(value) = page { self.0.insert(i, (y, Band::One((x, value)))); }
            }
        }
    }
}

impl Tiles {
    #[inline]
    pub(super) fn page_or_new(&mut self, x: u32, y: u32, make: impl FnOnce() -> Option<Arc<Tile>>)
        -> Option<&mut Arc<Tile>>
    {
        let rows = &mut Arc::make_mut(&mut self.0).0;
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
