//! A cold read or brush may still have free heap space but no single
//! 128 KiB extent. A strip contains four complete, addressable rows.
//! Never split a writable row or reduce the precision of stored pixels.
use super::*;

mod ink;

const ROWS: usize = 4;
const LEN: usize = ROWS * SIDE;
const COUNT: usize = PIXELS / LEN;
const _: () = assert!(COUNT * LEN == PIXELS);

enum Part {
    Flat(Color),
    Raw(Box<[Color; LEN]>),
}

impl Part {
    fn encode(group: &[Color], slot: &mut impl FnMut(&mut Vec<Color>) -> Option<()>) -> Option<Self> {
        if group.iter().all(|p| *p == group[0]) { return Some(Self::Flat(group[0])); }
        let mut words = Vec::new();
        slot(&mut words)?;
        words.extend_from_slice(group);
        Some(Self::Raw(words.into_boxed_slice().try_into().ok()?))
    }
}

pub(super) struct Strips(Box<[Part]>);

impl Strips {
    fn pack(src: &[Color], mut slot: impl FnMut(&mut Vec<Color>) -> Option<()>) -> Option<Self> {
        if src.len() != PIXELS { return None; }
        let mut parts = Vec::new();
        parts.try_reserve_exact(COUNT).ok()?;
        for group in src.chunks_exact(LEN) {
            parts.push(Part::encode(group, &mut slot)?);
        }
        Some(Self(parts.into_boxed_slice()))
    }

    pub(super) fn bytes(&self) -> usize {
        std::mem::size_of_val(&*self.0) + self.0.iter().filter(|s| matches!(s, Part::Raw(_))).count()
            * size_of::<[Color; LEN]>()
    }

    #[inline]
    pub(super) fn pixel(&self, i: usize) -> Color {
        match &self.0[i / LEN] {
            Part::Raw(data) => data[i % LEN],
            Part::Flat(c) => *c,
        }
    }

    pub(super) fn fill(&self, mut at: usize, mut out: &mut [Color]) {
        while !out.is_empty() {
            let n = out.len().min(LEN - at % LEN);
            match &self.0[at / LEN] {
                Part::Flat(c) => out[..n].fill(*c),
                Part::Raw(data) => out[..n].copy_from_slice(&data[at % LEN..at % LEN + n]),
            }
            at += n;
            out = &mut out[n..];
        }
    }
}

impl Tile {
    /// Emergency scratch restore from verified RGBA16 samples. Nothing is
    /// attached to the editor until the entire history read succeeds.
    pub fn fragmented_samples(src: &[Color]) -> Option<Self> {
        if let Some(mapped) = Self::last_copy(src) { return Some(mapped); }
        Self::split_samples(src)
    }

    pub(super) fn split_samples(src: &[Color]) -> Option<Self> {
        let strips = Strips::pack(src, |v| v.try_reserve_exact(LEN).ok())?;
        let page = Dense::encoded_page(src, Samples::Strips(strips))?;
        Some(Self::new(Storage::Dense(page)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels() -> Vec<Color> {
        (0..PIXELS).map(|i| {
            if i / LEN % 7 == 0 { return [9, 44, 37, 0]; }
            let x = i as u16;
            [x, x ^ 37928, x.wrapping_mul(799), x.wrapping_mul(921)]
        }).collect()
    }

    #[test]
    fn every_split_can_fail_without_changing_source_or_partial_publication() {
        let data = pixels();
        assert!(Tile::fragmented_samples(&data[1..]).is_none());
        let raw = (0..COUNT).filter(|i| i % 7 != 0).count();
        for fail in 0..raw {
            let mut calls = 0;
            let partial = Strips::pack(&data, |v| {
                calls += 1;
                if calls == fail + 1 { return None; }
                v.try_reserve_exact(LEN).ok()
            });
            assert!(partial.is_none());
            assert_eq!(calls, fail + 1);
        }
        assert_eq!(data, pixels());
    }

    #[test]
    fn fragmented_page_keeps_hidden_words_spans_masks_grid_and_detachment() {
        let data = pixels();
        let page = Tile::split_samples(&data).unwrap();
        let mut copy = vec![CLEAR; PIXELS];
        page.copy_pixels(&mut copy);
        assert_eq!(copy, data);
        let mut out = [CLEAR; 12];
        page.copy_grid(&[127, 0, 3], &[3, 4, 127], 4, &mut out);
        for (r, y) in [3, 4, 127].into_iter().enumerate() {
            for (c, x) in [127, 0, 3].into_iter().enumerate() {
                assert_eq!(out[4 * r + c], data[y * SIDE + x]);
            }
            assert_eq!(out[r * 4 + 3], CLEAR);
        }
        for start in (0..PIXELS).step_by(SIDE) {
            let mut alpha = [0; SIDE];
            page.copy_alpha_span(start, &mut alpha);
            assert!(alpha.iter().zip(&data[start..]).all(|(a, p)| *a == p[3]));
        }
        assert!(page.contiguous_pixels().is_none());
        assert!(page.restore_payload_bytes() >= BYTES);
        let snapshot = Arc::new(page);
        let mut dst = snapshot.clone();
        Tile::working_span(&mut dst, true, LEN, 1).unwrap()[0] = CLEAR;
        assert_eq!(dst.contiguous_pixels().unwrap()[LEN], CLEAR);
        snapshot.copy_pixels(&mut copy);
        assert_eq!(copy, data);
    }
}
