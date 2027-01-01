//! A history write inserts each new record into one append-only segment.
//! Refer to that log directly. A second Vec<Stored> used to pin every
//! record again and could retire all three indexes on a single resize.
use super::{Arc, BAD, Key, Segment, Stored};

pub(super) struct Run {
    pub(super) segment: Arc<Segment>,
    start: usize,
}

#[derive(Default)]
pub(super) struct Pending {
    pub(super) files: Vec<Run>,
    total: usize,
}

impl Pending {
    pub(super) fn len(&self) -> usize { self.total }

    // Caller has already reserved a slot, even on an index-free write.
    pub(super) fn open(&mut self, segment: Arc<Segment>) {
        self.files.push(Run { segment, start: self.total });
    }

    pub(super) fn next_slot(&self) -> usize {
        self.files.last().map_or(0, |file| self.total - file.start)
    }

    // The reference is already owned by the directory being constructed.
    // Do not advance the visible end on write, quota or record failure.
    pub(super) fn committed(&mut self) { self.total += 1; }

    pub(super) fn get(&self, id: usize) -> Option<Stored> {
        if id >= self.total { return None; }
        let i = self.files.partition_point(|run| run.start <= id);
        let run = &self.files[i.checked_sub(1)?];
        Some(Stored { segment: Arc::clone(&run.segment), slot: id - run.start })
    }

    pub(super) fn locations(&self) -> impl DoubleEndedIterator<Item = (&Arc<Segment>, usize)> {
        self.files.iter().enumerate().flat_map(move |(i, run)| {
            let end = self.files.get(i + 1).map_or(self.total, |next| next.start);
            (0..end - run.start).map(move |slot| (&run.segment, slot))
        })
    }

    // Bounded by WriteIndex::SCAN_PAGES in the caller. Match the newest
    // key first, just as the optional index does, then compare full bytes.
    pub(super) fn newest(&self, key: Key) -> Result<Option<Stored>, &'static str> {
        for (segment, slot) in self.locations().rev() {
            if segment.records.get(slot).ok_or(BAD)?.header.key == key {
                return Ok(Some(Stored { segment: Arc::clone(segment), slot }));
            }
        }
        Ok(None)
    }
}
