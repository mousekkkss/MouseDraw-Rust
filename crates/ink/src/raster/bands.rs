//! An ordinary contact uses one map in place. A wide constrained Multiply
//! starts beside the previous RGB plane, sometimes while it is still being
//! archived. Several MiB may be free but no single new 4K/8K bucket array.
//! Partition the *directory* before first deposit, never the ink or its order.
use super::{HashMap, Key, Page};

type Map = HashMap<Key, Page>;
const BANKS: usize = 64;
const _: () = assert!(BANKS.is_power_of_two());

#[derive(Default)]
pub(super) struct Pages {
    single: Map,
    split: Vec<Map>,
}

#[inline]
pub(super) fn bank((x, y): Key, n: usize) -> usize {
    // Columns as well as rows should visit independent banks. Coordinate
    // overflow is harmless because only low bits select the bank.
    x.wrapping_add(y.wrapping_mul(17)) as usize & (n - 1)
}

impl Pages {
    // This is an optional hint. Do not declare a contact refused when
    // only the hint failed. Once populated, keys never change directory.
    pub(super) fn partition(&mut self) {
        if self.split.is_empty() && self.single.capacity() == 0
            && self.split.try_reserve_exact(BANKS).is_ok()
        {
            self.split.resize_with(BANKS, Map::default);
        }
    }

    #[inline]
    pub(super) fn bucket_mut(&mut self, key: Key) -> &mut Map {
        if self.split.is_empty() { return &mut self.single; }
        &mut self.split[bank(key, BANKS)]
    }

    #[inline]
    pub(super) fn get(&self, key: &Key) -> Option<&Page> {
        if self.split.is_empty() { return self.single.get(key); }
        self.split[bank(*key, BANKS)].get(key)
    }

    pub(super) fn get_mut(&mut self, key: &Key) -> Option<&mut Page> {
        self.bucket_mut(*key).get_mut(key)
    }

    pub(super) fn remove(&mut self, key: &Key) {
        self.bucket_mut(*key).remove(key);
    }

    pub(super) fn clear(&mut self) {
        self.single.clear();
        for part in &mut self.split { part.clear(); }
    }

    fn maps(&self) -> &[Map] {
        if self.split.is_empty() { std::slice::from_ref(&self.single) } else { &self.split }
    }

    pub(super) fn maps_mut(&mut self) -> &mut [Map] {
        if self.split.is_empty() { std::slice::from_mut(&mut self.single) } else { &mut self.split }
    }

    pub(super) fn len(&self) -> usize {
        if self.split.is_empty() { self.single.len() } else { self.split.iter().map(Map::len).sum() }
    }

    pub(super) fn is_empty(&self) -> bool { self.maps().iter().all(Map::is_empty) }

    #[cfg(any(test, feature = "heap-trace"))]
    pub(super) fn values(&self) -> impl Iterator<Item=&Page> {
        self.maps().iter().flat_map(Map::values)
    }

    #[cfg(any(test, feature = "heap-trace"))]
    pub(super) fn capacity(&self) -> usize { self.maps().iter().map(Map::capacity).sum() }

    #[cfg(test)]
    pub(super) fn reserve(&mut self, n: usize) {
        assert!(self.split.is_empty());
        self.single.reserve(n);
    }

    #[cfg(test)]
    pub(super) fn insert(&mut self, key: Key, value: Page) {
        self.bucket_mut(key).insert(key, value);
    }

    #[cfg(test)]
    pub(super) fn iter(&self) -> impl Iterator<Item=(&Key, &Page)> {
        self.maps().iter().flat_map(Map::iter)
    }
}

#[cfg(test)]
impl std::ops::Index<&Key> for Pages {
    type Output = Page;
    fn index(&self, key: &Key) -> &Page { self.get(key).unwrap() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StrokeMemory;

    #[test]
    fn wide_directory_preserves_words_and_retires_every_partial_band() {
        let mut pages = Pages::default();
        pages.partition();
        let mem = StrokeMemory::tracked();
        for y in 0..77 {
            for x in 0..101 {
                let p = Page::prepare(&mut pages, (x, y), &mem, false, true, Some([7; 4])).unwrap();
                p.mono.as_mut().unwrap().alpha[3] = (101 * y + x) as u16;
            }
        }
        assert_eq!(pages.len(), 7777);
        assert_eq!(pages.maps().len(), BANKS);
        let max = pages.maps().iter().map(Map::capacity).max().unwrap();
        assert!(max < 256);
        let rect = [33, 62, 3199, 2449];
        let rows = crate::raster::packet::TailRows::clip(pages.maps_mut(), rect).unwrap();
        for y in rect[1]..rect[3] {
            for x in 1..100 {
                let page = &pages[&(x, y / 32)];
                assert_eq!(page.mono.as_ref().unwrap().alpha[3], (101 * (y / 32) + x) as u16);
            }
            rows.finish(pages.maps_mut(), y);
        }
        assert!(pages.is_empty() && !mem.refused());
    }

    #[test]
    fn split_and_single_refuse_only_missing_entries_and_never_lose_a_prefix() {
        for split in [false, true] {
            let mut pages = Pages::default();
            if split { pages.partition(); }
            let mem = StrokeMemory::tracked();
            for x in [0, 64, 128] {
                let _ = Page::prepare(&mut pages, (x, 0), &mem, false, true, Some([7; 4])).unwrap();
            }
            pages.partition();
            assert_eq!(pages.maps().len(), if split { BANKS } else { 1 });
            let map = pages.bucket_mut((0, 0));
            while map.len() < map.capacity() {
                map.insert((map.len() as u32 * 64, 0), Page::new(false));
            }
            let n = map.len();
            super::super::DENY_PAGE_GROWTH.set(true);
            assert!(Page::prepare(&mut pages, (64, 0), &mem, false, true, None).is_some());
            assert!(Page::prepare(&mut pages, (n as u32 * 64, 0), &mem, false, true, None).is_none());
            assert!(mem.refused());
            assert_eq!(pages.len(), n);
            assert_eq!(pages[&(128, 0)].mono.as_ref().unwrap().tint, [7; 4]);
        }
    }
}
