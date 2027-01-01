//! Discover borrowed, distinct rows before deciding whether they need
//! pixel storage at all. No temporary row buffer for a verified gradient.
use super::*;
use std::hash::{BuildHasher, RandomState};

const LIMIT: usize = SIDE / 2;
const VACANT: u8 = u8::MAX;
const _: () = assert!(LIMIT < SIDE && SIDE <= VACANT as usize + 1);

pub(super) struct Plan<'a> {
    source: &'a [Color],
    offsets: [u8; LIMIT],
    count: usize,
    pub(super) index: [u8; SIDE],
}

#[inline]
fn tag(row: &[Color]) -> u8 {
    let fold = |[r, g, b, a]: Color| {
        (u32::from(r) | u32::from(g) << 16) ^
            (u32::from(b) | u32::from(a) << 16).rotate_left(9)
    };
    let value = fold(row[0]) ^ fold(row[SIDE/2]).rotate_left(13)
        ^ fold(row[SIDE-1]).rotate_left(19);
    (value.wrapping_mul(0x9e37_79b9) >> 24) as u8
}

impl<'a> Plan<'a> {
    pub(super) fn inspect(source: &'a [Color]) -> Option<Self> {
        let mut state = None;
        Self::inspect_with(source, |words| {
            state.get_or_insert_with(RandomState::new).hash_one(words) as usize
        })
    }

    fn inspect_with(source: &'a [Color], mut hash: impl FnMut(&[u16]) -> usize) -> Option<Self> {
        if source.len() != PIXELS { return None; }
        let mut tags = [0_u8; SIDE];
        let mut occupied = [0_u64; 4];
        for (slot, row) in tags.iter_mut().zip(source.chunks_exact(SIDE)) {
            *slot = tag(row);
            occupied[usize::from(*slot / 64)] |= 1_u64 << (*slot % 64);
        }
        // Distinct tags only provide a lower bound. Every reuse below
        // requires full equality, including RGB under transparent alpha.
        if occupied.into_iter().map(u64::count_ones).sum::<u32>() > LIMIT as u32 {
            return None;
        }
        let mut plan = Self { source, offsets: [0; LIMIT], count: 0, index: [0; SIDE] };
        let mut first = [VACANT; 256];
        // Thin masks can share all three tag samples. Hash the complete
        // row once on conflict and keep only first-occurrence IDs. Fewer
        // than LIMIT rows can enter this table, so probing always stops.
        let mut collisions = [VACANT; SIDE];
        'rows: for (y, row) in source.chunks_exact(SIDE).enumerate() {
            let mut slot = &mut first[usize::from(tags[y])];
            if *slot != VACANT {
                if plan.row(*slot) == row {
                    plan.index[y] = *slot;
                    continue;
                }
                if y > 0 && tags[y] == tags[y-1] && plan.index[y-1] != *slot
                    && plan.row(plan.index[y-1]) == row
                {
                    plan.index[y] = plan.index[y-1];
                    continue;
                }
                let mut bucket = hash(row.as_flattened()) % SIDE;
                while collisions[bucket] != VACANT {
                    let id = collisions[bucket];
                    if plan.row(id) == row {
                        plan.index[y] = id;
                        continue 'rows;
                    }
                    bucket = (bucket + 1) % SIDE;
                }
                slot = &mut collisions[bucket];
            }
            if plan.count == LIMIT { return None; }
            let id = plan.count as u8;
            *slot = id;
            plan.offsets[plan.count] = y as u8;
            plan.index[y] = id;
            plan.count += 1;
        }
        Some(plan)
    }

    #[inline]
    fn row(&self, id: u8) -> &'a [Color] {
        let offset = usize::from(self.offsets[usize::from(id)]) * SIDE;
        &self.source[offset..offset + SIDE]
    }

    pub(super) fn unique(&self) -> impl ExactSizeIterator<Item = &'a [Color]> + '_ {
        (0..self.count).map(|i| self.row(i as u8))
    }

    pub(super) fn materialize(&self) -> Option<Box<Rows>> {
        let mut data = Vec::new();
        data.try_reserve_exact(self.count * SIDE).ok()?;
        for row in self.unique() { data.extend_from_slice(row); }
        Some(Box::new(Rows {
            index: self.index[1..].try_into().unwrap(),
            solid: Rows::constant(&data),
            data: data.into_boxed_slice(),
            full: OnceLock::new(),
            source: None,
        }))
    }
}

#[cfg(test)]
mod bench;

#[cfg(test)]
mod tests {
    use super::*;

    // Linear search over the original words. No tags, hashes or row plan.
    fn reference(source: &[Color]) -> Option<(Vec<u8>, [u8; SIDE])> {
        let mut first = Vec::<u8>::new();
        let mut index = [0; SIDE];
        for (y, row) in source.chunks_exact(SIDE).enumerate() {
            let prior = first.iter().position(|&pos| {
                let at = usize::from(pos) * SIDE;
                source[at..at + SIDE].iter().flatten().eq(row.iter().flatten())
            });
            let id = if let Some(id) = prior { id } else {
                if first.len() == LIMIT { return None; }
                first.push(y as u8);
                first.len() - 1
            };
            index[y] = id as u8;
        }
        Some((first, index))
    }

    #[test]
    fn collision_probe_wraps_and_matches_each_word_at_the_distinct_row_limit() {
        let mut source = vec![CLEAR; PIXELS];
        for distinct in [1, 7, LIMIT - 1, LIMIT, LIMIT + 1, SIDE] {
            for tags in [1, 5] {
                for (y, row) in source.chunks_exact_mut(SIDE).enumerate() {
                    let id = if y < distinct { y } else { (y / 2 * 29) % distinct };
                    row[0] = [(id % tags) as u16, 0, 0, 0];
                    // Identical high bytes and zero alpha hide the only
                    // difference near the end of each conflicting row.
                    row[SIDE - 2] = [0x5800 | id as u16, 531, 65534, 0];
                }
                let expected = reference(&source);
                // Force every secondary key into the same final bucket.
                let wrapped = Plan::inspect_with(&source, |_| SIDE - 1);
                for actual in [Plan::inspect(&source), wrapped] {
                    assert_eq!(actual.is_some(), expected.is_some(), "{distinct} rows, {tags} tags");
                    if let (Some(plan), Some((first, index))) = (actual, &expected) {
                        assert_eq!(&plan.offsets[..plan.count], first.as_slice());
                        assert_eq!(&plan.index, index);
                        for (y, row) in source.chunks_exact(SIDE).enumerate() {
                            assert_eq!(plan.row(plan.index[y]), row);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn equal_tags_and_transparent_last_changes_still_require_complete_equality() {
        let mut source = vec![CLEAR; PIXELS];
        for y in 0..SIDE {
            source[y * SIDE + SIDE - 2] = [77, 0, ((y * 29) % LIMIT) as u16, 0];
        }
        let plan = Plan::inspect(&source).unwrap();
        assert_eq!(plan.count, LIMIT);
        let ordinary = plan.materialize().unwrap();
        for (i, row) in source.chunks_exact(SIDE).enumerate() {
            assert_eq!(ordinary.row(i), row);
            assert_eq!(plan.row(plan.index[i]), row);
        }
        source[PIXELS-2][0] ^= 1;
        assert!(Plan::inspect(&source).is_none());
        assert!(Plan::inspect(&source[1..]).is_none());
    }

    #[test]
    fn an_interleaved_equal_run_preserves_first_occurrence_order() {
        let mut source = vec![CLEAR; PIXELS];
        for y in 0..SIDE {
            source[y * SIDE + 19] = [0, 0, [0, 1, 2, 2, 1, 1, 0, 2][y % 8], 0];
        }
        let plan = Plan::inspect(&source).unwrap();
        assert_eq!(plan.unique().len(), 3);
        for (i, row) in source.chunks_exact(SIDE).enumerate() {
            assert_eq!(u16::from(plan.index[i]), row[19][2]);
        }
        assert!(!plan.materialize().unwrap().solid);
    }
}
