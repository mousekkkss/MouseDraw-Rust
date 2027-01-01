//! Bound a history writer's *typical* table growth. One map with 448
//! aliases requests a contiguous 1024-bucket replacement while the old
//! one is still live. Replacing a smaller bucket group leaves much more
//! opportunity to reuse free gaps. Never use a hash as proof of equality.
use super::{HashMap, HashSet, Key, Tiles};
use std::hash::{BuildHasher, Hash, RandomState};

#[derive(Default)]
pub(super) struct Group {
    // Both vectors are append-only. Positions avoid strong references to
    // the source document and the newly allocated temporary records.
    pub(super) local: HashMap<Key, u32>,
    pub(super) aliases: HashMap<usize, [u32; 2]>,
    pub(super) counted: HashSet<usize>,
}

#[derive(Default)]
pub(super) struct WriteIndex {
    // Keep bucket selection independent of probing inside each map.
    selector: RandomState,
    head: Group,
    more: Vec<Group>,
}

impl WriteIndex {
    /// Only before inserting the first key. The allocation is optional,
    /// and no table grows until an insertion actually needs that group.
    pub(super) fn for_history(planes: &[Tiles]) -> Self {
        let mut index = Self::default();
        const GROUPS: usize = 16;
        let large = planes.iter().try_fold(448usize, |n, plane| n.checked_sub(plane.len())).is_none();
        if large && index.more.try_reserve_exact(GROUPS - 1).is_ok() {
            index.more.resize_with(GROUPS - 1, Group::default);
        }
        index
    }

    #[inline]
    fn slot_for(&self, key: &impl Hash) -> usize {
        if self.more.is_empty() { return 0; }
        self.selector.hash_one(key) as usize & self.more.len()
    }

    #[inline]
    pub(super) fn get(&self, key: &impl Hash) -> &Group {
        match self.slot_for(key) {
            0 => &self.head,
            n => &self.more[n - 1],
        }
    }

    #[inline]
    pub(super) fn edit(&mut self, key: &impl Hash) -> &mut Group {
        match self.slot_for(key) {
            0 => &mut self.head,
            n => &mut self.more[n - 1],
        }
    }

    fn iter(&self) -> impl Iterator<Item = &Group> {
        std::iter::once(&self.head).chain(self.more.iter())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.iter().all(|g| g.local.is_empty() && g.aliases.is_empty() && g.counted.is_empty())
    }

    #[cfg(feature = "diagnostics")]
    pub(super) fn entries(&self, len: impl Fn(&Group) -> usize) -> usize {
        self.iter().map(len).sum()
    }
}
