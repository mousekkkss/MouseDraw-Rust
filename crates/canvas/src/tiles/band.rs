//! A sparse layer can have thousands of rows with only one entry. Keep
//! that column and page in the outer directory. Snapshots still share the
//! plane, and copying its root takes one Arc increment per occupied row.
use super::{Arc, BTreeMap, Tile, Tiles};
use std::{collections::btree_map::Entry, ops::RangeBounds};

#[cfg(test)]
mod tests;

type Pages = BTreeMap<u32, Arc<Tile>>;

#[derive(Clone)]
pub(super) enum Band {
    One(u32, Arc<Tile>),
    Tree(Arc<Pages>),
}

enum Scan<T, I> {
    One(Option<T>),
    Tree(I),
}

impl<T, I: Iterator<Item = T>> Iterator for Scan<T, I> {
    type Item = T;

    #[inline]
    fn next(&mut self) -> Option<T> {
        match self {
            Self::One(page) => page.take(),
            Self::Tree(it) => it.next(),
        }
    }

    fn fold<B, F: FnMut(B, T) -> B>(self, acc: B, mut f: F) -> B {
        match self {
            Self::One(Some(item)) => f(acc, item),
            Self::One(None) => acc,
            Self::Tree(it) => it.fold(acc, f),
        }
    }
}

impl Band {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::One(..) => 1,
            Self::Tree(v) => v.len(),
        }
    }

    #[inline]
    pub(super) fn get(&self, x: &u32) -> Option<&Arc<Tile>> {
        match self {
            Self::One(k, p) => (k == x).then_some(p),
            Self::Tree(v) => v.get(x),
        }
    }

    pub(super) fn get_mut(&mut self, x: &u32) -> Option<&mut Arc<Tile>> {
        match self {
            Self::One(k, p) => (*k == *x).then_some(p),
            Self::Tree(v) => Arc::make_mut(v).get_mut(x),
        }
    }

    // These accesses must never fork a row. Callers separately check
    // the ownership of the plane and of the page, including weak tokens.
    pub(super) fn unique_page(&mut self, x: u32) -> Option<&mut Arc<Tile>> {
        match self {
            Self::One(k, p) => (*k == x).then_some(p),
            Self::Tree(v) => Arc::get_mut(v)?.get_mut(&x),
        }
    }

    pub(super) fn shared(&self) -> bool {
        matches!(self, Self::Tree(v) if Arc::strong_count(v) != 1)
    }

    pub(super) fn within(&self, columns: u32) -> bool {
        match self {
            Self::One(x, _) => *x < columns,
            Self::Tree(v) => v.last_key_value().is_none_or(|(&x, _)| x < columns),
        }
    }

    pub(super) fn range(&self, r: impl RangeBounds<u32>) -> impl Iterator<Item = (&u32, &Arc<Tile>)> {
        match self {
            Self::One(x, p) => Scan::One(r.contains(x).then_some((x, p))),
            Self::Tree(v) => Scan::Tree(v.range(r)),
        }
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&u32, &Arc<Tile>)> {
        match self {
            Self::One(x, p) => Scan::One(Some((x, p))),
            Self::Tree(v) => Scan::Tree(v.iter()),
        }
    }

    pub(super) fn iter_mut(&mut self) -> impl Iterator<Item = (&u32, &mut Arc<Tile>)> {
        match self {
            Self::One(x, p) => Scan::One(Some((&*x, p))),
            Self::Tree(v) => Scan::Tree(Arc::make_mut(v).iter_mut()),
        }
    }

    pub(super) fn unique_before(&mut self, end: u32)
        -> Option<impl Iterator<Item = (&u32, &mut Arc<Tile>)>>
    {
        Some(match self {
            Self::One(x, p) => Scan::One((*x < end).then_some((&*x, p))),
            Self::Tree(v) => Scan::Tree(Arc::get_mut(v)?.range_mut(..end)),
        })
    }

    fn add(&mut self, x: u32, make: impl FnOnce() -> Option<Arc<Tile>>) -> Option<&mut Arc<Tile>> {
        if let Self::One(k, p) = self && *k != x {
            // Do not promote an occupied row until a second page exists.
            let fresh = make()?;
            *self = Self::Tree(Arc::new(BTreeMap::from([(*k, p.clone()), (x, fresh)])));
            return self.get_mut(&x);
        }
        match self {
            Self::One(_, p) => Some(p),
            Self::Tree(v) => Some(match Arc::make_mut(v).entry(x) {
                Entry::Occupied(e) => e.into_mut(),
                Entry::Vacant(e) => e.insert(make()?),
            }),
        }
    }

    pub(super) fn insert(&mut self, x: u32, page: Arc<Tile>) {
        match self {
            Self::One(k, p) if *k == x => *p = page,
            Self::One(k, p) => {
                *self = Self::Tree(Arc::new(BTreeMap::from([(*k, p.clone()), (x, page)])));
            }
            Self::Tree(v) => { Arc::make_mut(v).insert(x, page); }
        }
    }

    // Return true only when the parent should remove the entire row.
    pub(super) fn remove(&mut self, x: u32) -> bool {
        match self {
            Self::One(k, _) => *k == x,
            Self::Tree(v) => {
                if v.len() == 2 {
                    if let Some((k, p)) = v.get_key_value(&x).and_then(|_| v.iter().find(|(k, _)| **k != x)) {
                        *self = Self::One(*k, p.clone());
                    }
                } else {
                    Arc::make_mut(v).remove(&x);
                }
                false
            }
        }
    }
}

impl Tiles {
    #[inline]
    pub(super) fn page_or_new(&mut self, x: u32, y: u32, make: impl FnOnce() -> Option<Arc<Tile>>)
        -> Option<&mut Arc<Tile>>
    {
        match Arc::make_mut(&mut self.0).entry(y) {
            Entry::Occupied(row) => row.into_mut().add(x, make),
            Entry::Vacant(row) => {
                let Band::One(_, p) = row.insert(Band::One(x, make()?)) else { unreachable!() };
                Some(p)
            }
        }
    }
}
