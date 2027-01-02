//! Bound a history writer's *typical* table growth. One map with 448
//! aliases requests a contiguous 1024-bucket replacement while the old
//! one is still live. Replacing a smaller bucket group leaves much more
//! opportunity to reuse free gaps. Never use a hash as proof of equality.
use super::{HashMap, HashSet, Key, Tiles};
use std::hash::{BuildHasher, Hash, RandomState};

const GROUPS: usize = 16;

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
    // Zero or a one-based backup group, fixed on the first refused
    // local growth. No new maps and no forwarding through another route.
    local_backup: [u8; GROUPS],
}

impl WriteIndex {
    /// Only before inserting the first key. The allocation is optional,
    /// and no table grows until an insertion actually needs that group.
    pub(super) fn for_history(planes: &[Tiles]) -> Self {
        let mut index = Self::default();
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
        self.group(self.slot_for(key))
    }

    #[inline]
    fn group(&self, slot: usize) -> &Group {
        match slot {
            0 => &self.head,
            n => &self.more[n - 1],
        }
    }

    #[inline]
    pub(super) fn edit(&mut self, key: &impl Hash) -> &mut Group {
        self.group_mut(self.slot_for(key))
    }

    #[inline]
    fn group_mut(&mut self, slot: usize) -> &mut Group {
        match slot {
            0 => &mut self.head,
            n => &mut self.more[n - 1],
        }
    }

    #[inline]
    pub(super) fn local(&self, key: &Key) -> Option<u32> {
        let home = self.slot_for(key);
        self.group(home).local.get(key).copied().or_else(|| {
            let other = self.local_backup[home].checked_sub(1)?;
            self.group(usize::from(other)).local.get(key).copied()
        })
    }

    #[inline]
    pub(super) fn remember_local(&mut self, key: Key, value: u32) -> bool {
        let home = self.slot_for(&key);
        // A rejected candidate can be replaced by another record with
        // the same key. Keep exactly one entry, even after RAM recovers.
        if let Some(other) = self.local_backup[home].checked_sub(1)
            && let Some(id) = self.group_mut(usize::from(other)).local.get_mut(&key)
        {
            *id = value;
            return true;
        }
        Self::remember(&mut self.group_mut(home).local, key, value)
    }

    // Only after remember_local refused a new key. At most one other
    // lookup per key, even if several groups lend space to one another.
    #[cold]
    pub(super) fn borrow_local(&mut self, key: Key, value: u32) -> bool {
        let home = self.slot_for(&key);
        let other = match self.local_backup[home].checked_sub(1) {
            Some(i) => usize::from(i),
            None => {
                let Some((slot, _)) = self.iter().enumerate()
                    .filter(|(i, g)| *i != home && g.local.len() < g.local.capacity())
                    .max_by_key(|(_, g)| g.local.capacity() - g.local.len())
                else { return false; };
                self.local_backup[home] = (slot + 1) as u8;
                slot
            }
        };
        let table = &mut self.group_mut(other).local;
        if table.len() == table.capacity() { return false; }
        table.insert(key, value);
        true
    }

    fn iter(&self) -> impl Iterator<Item = &Group> {
        std::iter::once(&self.head).chain(self.more.iter())
    }

    // Give a known neighbour spare capacity without depending on the
    // process's randomized distribution of synthetic page keys.
    #[cfg(test)]
    pub(super) fn test_neighbour(&mut self, key: &Key) -> &mut HashMap<Key, u32> {
        let other = (self.slot_for(key) + 1) % GROUPS;
        &mut self.group_mut(other).local
    }

    pub(super) fn is_empty(&self) -> bool {
        self.iter().all(|g| g.local.is_empty() && g.aliases.is_empty() && g.counted.is_empty())
    }

    // A large writer can own the groups before it has captured a single
    // page. Keep the inline group and the normal index semantics. Changing
    // the hash partition is legal only when all three tables are empty.
    pub(super) fn release_empty_groups(&mut self) -> bool {
        if self.more.is_empty() || !self.is_empty() { return false; }
        self.more = Vec::new();
        self.local_backup.fill(0);
        true
    }

    #[cfg(feature = "diagnostics")]
    pub(super) fn entries(&self, len: impl Fn(&Group) -> usize) -> usize {
        self.iter().map(len).sum()
    }
}
