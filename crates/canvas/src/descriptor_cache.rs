//! Per-thread cache for immutable layer descriptors shared by undo snapshots.
//! A Weak pins the allocation (including the text), so count every key against
//! the budget, including rows that describe no effect. Reserve independent
//! space for compiled programs so a large LUT cannot evict ordinary layers.
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Weak},
};

type Key = (usize, bool);
const MAX_KEYS: usize = crate::MAX_LAYERS * 2;
const LIMIT: [usize; 2] = [8 << 20, 24 << 20];

struct Entry<T> {
    key: Weak<str>,
    value: T,
    bytes: usize,
    recent: bool,
}

#[derive(Default)]
struct Queue {
    keys: VecDeque<Key>,
    bytes: usize,
    inserts: u8,
}

pub(crate) struct Cache<T> {
    entries: HashMap<Key, Entry<T>>,
    queues: [Queue; 2],
    #[cfg(test)]
    baseline: tests::Baseline<T>,
}

impl<T> Cache<T> {
    pub(crate) fn clear(&mut self) {
        *self = Self::new();
    }

    pub(crate) fn new() -> Self {
        Self {
            entries: HashMap::new(),
            queues: Default::default(),
            #[cfg(test)]
            baseline: tests::Baseline::new(),
        }
    }
}

#[cfg(test)]
impl<T> Cache<T> {
    pub(crate) fn reference(&mut self, limit: usize) {
        *self = Self::new();
        self.baseline.limit = limit;
    }
}

impl<T: Clone> Cache<T> {
    /// The builder returns the value and an allowance for a compiled program
    /// (zero for small metadata). Lookups never scan or reorder other layers.
    pub(crate) fn resolve(
        &mut self,
        text: &Arc<str>,
        old: bool,
        build: impl FnOnce() -> (T, usize),
    ) -> T {
        #[cfg(test)]
        if self.baseline.limit != 0 {
            return self.baseline.resolve(text, old, build);
        }
        let id = (Arc::as_ptr(text) as *const u8 as usize, old);
        if let Some(entry) = self.entries.get_mut(&id) {
            // A live weak reference rules out address reuse after an edit.
            debug_assert!(std::ptr::eq(entry.key.as_ptr(), Arc::as_ptr(text)));
            entry.recent = true;
            return entry.value.clone();
        }
        let (value, extra) = build();
        let bucket = usize::from(extra != 0);
        let bytes = text.len().saturating_add(extra);
        let limit = LIMIT[bucket];
        if bytes > limit {
            return value;
        }
        let queue = &mut self.queues[bucket];
        queue.inserts += 1;
        if queue.inserts == 64 {
            queue.inserts = 0;
            queue.keys.retain(|key| {
                let row = &self.entries[key];
                if row.key.strong_count() != 0 {
                    true
                } else {
                    queue.bytes -= row.bytes;
                    self.entries.remove(key);
                    false
                }
            });
        }
        // Second chance eviction incurs no list manipulation on a hit.
        while queue.keys.len() >= MAX_KEYS || queue.bytes > limit - bytes {
            let key = queue.keys.pop_front().unwrap();
            let row = self.entries.get_mut(&key).unwrap();
            if row.recent && row.key.strong_count() != 0 {
                row.recent = false;
                queue.keys.push_back(key);
            } else {
                queue.bytes -= row.bytes;
                self.entries.remove(&key);
            }
        }
        self.entries.insert(id, Entry {
            key: Arc::downgrade(text),
            value: value.clone(),
            bytes,
            recent: false,
        });
        queue.keys.push_back(id);
        queue.bytes += bytes;
        value
    }
}

#[cfg(test)]
mod tests;
