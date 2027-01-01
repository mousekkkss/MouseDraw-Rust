//! Reversing a pinch can reuse both exact resolutions when the working
//! set fits in two halves of one existing atlas page. Each coordinate has
//! one stack signature, one logical slot and two independent ready bits.
use super::{Coord, EDGE, Identity, Pool};
use crate::scene::PAGE;

struct Alternate {
    level: u32,
    ready: u128,
    parked: u128,
}

#[derive(Default)]
pub(super) struct Bands {
    level: u32,
    flip: u32,
    other: Option<Alternate>,
}

fn per_page(level: u32) -> u32 {
    let width = PAGE / (EDGE >> level);
    width * width
}

fn shared(a: u32, b: u32) -> u32 {
    (per_page(a.min(b)) / 2).min(u128::BITS)
}

impl Bands {
    pub(super) fn prepare(
        &mut self, pool: &mut Pool<Coord, Vec<Identity>>,
        level: u32, capacity: u32, visible: u32,
    ) -> u32 {
        // An unpaired level normally uses the original linear addressing.
        if self.level == level && self.other.is_none() && self.flip == 0 {
            return capacity;
        }
        let whole_pages = capacity != 0 && capacity.is_multiple_of(per_page(level));
        if !whole_pages {
            // An incomplete page cannot safely exchange its halves.
            *pool = Pool::new();
            *self = Self { level, ..Default::default() };
            return capacity;
        }
        if self.level != level {
            let limit = shared(level, self.level);
            if let Some(other) = &mut self.other && other.level == level {
                std::mem::swap(&mut other.ready, &mut other.parked);
                other.level = self.level;
            } else if self.other.is_none() && pool.allocated != 0
                && pool.allocated <= limit && visible <= limit
                && pool.capacity.is_multiple_of(per_page(self.level))
            {
                self.other = Some(Alternate {
                    level: self.level, ready: 0, parked: u128::MAX,
                });
            } else {
                *pool = Pool::new();
                *self = Self { level, ..Default::default() };
                return capacity;
            }
            self.level = level;
            // The high within-page bit selects the lower half, independent
            // of tile size. XOR is a permutation even after the atlas grows.
            self.flip = if self.flip == 0 { per_page(level) / 2 } else { 0 };
        }
        if let Some(other) = &self.other {
            let limit = shared(level, other.level);
            if visible <= limit { return limit; }
            // A larger view needs the full atlas again. Retain every valid
            // current address, including those in the second half.
            let ready = other.ready;
            pool.entries.retain(|_, entry| {
                if ready & (1u128 << entry.slot) != 0 { return true; }
                pool.free.push(entry.slot);
                false
            });
            self.other = None;
        }
        capacity
    }

    /// Return the physical address and whether it contained this stack's
    /// previous version. New owners must also invalidate the parked image.
    pub(super) fn claim(&mut self, slot: u32, changed: bool) -> (u32, bool) {
        let physical = slot ^ self.flip;
        let Some(other) = &mut self.other else { return (physical, true); };
        let bit = 1u128 << slot;
        let ready = other.ready & bit != 0;
        other.ready |= bit;
        if changed { other.parked &= !bit; }
        (physical, ready)
    }
}
