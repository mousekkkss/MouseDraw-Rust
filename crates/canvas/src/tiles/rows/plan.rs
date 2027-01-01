//! Discover borrowed, distinct rows before deciding whether they need
//! pixel storage at all. No temporary row buffer for a verified gradient.
use super::*;

const LIMIT: usize = SIDE / 2;
const VACANT: u8 = u8::MAX;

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
        // A conflicting tag can be common in thin masks. Keep the normal
        // keyed lookup for those rows instead of doing a quadratic search.
        let mut collisions = HashMap::<&[u16], u8>::new();
        for (y, row) in source.chunks_exact(SIDE).enumerate() {
            let slot = &mut first[usize::from(tags[y])];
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
                if let Some(&i) = collisions.get(row.as_flattened()) {
                    plan.index[y] = i;
                    continue;
                }
            }
            if plan.count == LIMIT { return None; }
            let id = plan.count as u8;
            if *slot == VACANT { *slot = id; }
            else {
                collisions.try_reserve(1).ok()?;
                collisions.insert(row.as_flattened(), id);
            }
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
mod tests {
    use super::*;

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
