//! Last-resort two-byte multiply weights over the exact pre-stroke page.
//! Only an immutable raw RGBA16 base may be referenced, never a chain.
//! No replayed brush state, saved settings or extra on-disk representation.
use super::*;
use mousedraw_ink::blend::{Blend, blend};

pub(super) struct Multiply {
    base: Arc<Tile>,
    rgb: [u16; 3],
    weights: RawPage<u16>,
}

impl Multiply {
    pub(super) fn bytes(&self) -> usize {
        // Conservative while the undo entry also holds the same base.
        // A cold reload is charged the full raw page, not just the weights.
        BYTES + std::mem::size_of_val(&*self.weights) + self.weights.metadata_bytes() + size_of::<Self>()
    }

    #[inline]
    fn base(&self) -> &[Color] {
        let Storage::Raw(raw) = &self.base.storage else { unreachable!() };
        raw
    }

    #[inline]
    fn apply([r, g, b]: [u16; 3], before: Color, weight: u16) -> Color {
        if weight == 0 { before }
        else { blend(before, [r, g, b, weight], u16::MAX, Blend::Multiply) }
    }

    pub(super) fn pixel(&self, i: usize) -> Color {
        Self::apply(self.rgb, self.base()[i], self.weights[i])
    }

    pub(super) fn fill(&self, at: usize, out: &mut [Color]) {
        let data = &self.base()[at..at + out.len()];
        for ((to, &from), &a) in out.iter_mut().zip(data).zip(&self.weights[at..]) {
            *to = Self::apply(self.rgb, from, a);
        }
    }

    pub(super) fn alpha(&self, at: usize, out: &mut [u16]) {
        for (i, a) in out.iter_mut().enumerate() { *a = self.pixel(at + i)[3]; }
    }
}

impl Tiles {
    /// A complete coverage packet can replace weights at touched pixels
    /// of its own immutable baseline. Gaps must retain the previous result,
    /// including gaps at a zero-alpha texel. Never treat a new stroke as a
    /// continuation of a prior weighted image.
    pub(crate) fn update_multiply(&mut self, baseline: &Tiles, x: u32, y: u32,
                                 rgb: [u16; 3], weights: &[u16], touched: &[bool]) -> bool {
        let key @ [cx, cy] = coord(x, y);
        let Some(base) = baseline.tile(key) else { return false; };
        if !matches!(base.storage, Storage::Raw(_)) { return false; }
        let at = offset(x, y);
        if weights.len() != touched.len() || weights.len() > SIDE - at % SIDE { return false; }
        let Some(current) = self.tile(key) else { return false; };
        if Arc::ptr_eq(base, current) {
            if weights.iter().zip(touched).any(|(&a, &mark)| !mark && a != 0) { return false; }
            return self.write_multiply(baseline, x, y, rgb, weights);
        }
        let patch = |data: &mut [u16]| {
            for ((weight, &a), &mark) in data[at..].iter_mut().zip(weights).zip(touched) {
                if mark { *weight = a; }
            }
        };
        let matches = |values: &Multiply| values.rgb == rgb && Arc::ptr_eq(&values.base, base);
        // First try the uniquely owned page. A retained frame, another
        // plane owner or a weak directory token must force a COW detach.
        if let Some(tile) = Arc::get_mut(&mut self.0)
            .and_then(|bands| bands.get_mut(&cy))
            .and_then(Arc::get_mut)
            .and_then(|band| band.get_mut(&cx))
            .and_then(Arc::get_mut)
        {
            let Storage::Dense(page) = &mut tile.storage else { return false; };
            let Some(Samples::Multiply(values)) =
                page.encoded.get_mut().unwrap_or_else(|e| e.into_inner())
            else { return false; };
            if !matches(values) { return false; }
            patch(&mut values.weights);
            tile.opaque.take();
            return true;
        }
        let mut data = {
            let Some(current) = self.tile(key) else { return false; };
            let Storage::Dense(page) = &current.storage else { return false; };
            let source = page.encoded.read().unwrap_or_else(|e| e.into_inner());
            let Some(Samples::Multiply(values)) = source.as_ref() else { return false; };
            if !matches(values) { return false; }
            let Some(mut data) = RawPage::<u16>::zeroed(true) else { return false; };
            data.copy_from_slice(&values.weights);
            data
        };
        patch(&mut data);
        self.install_multiply(key, base.clone(), rgb, data);
        true
    }

    fn install_multiply(&mut self, key: [u32; 2], base: Arc<Tile>, rgb: [u16; 3], weights: RawPage<u16>) {
        let values = Multiply { base, rgb, weights };
        let page = Dense {
            encoded: RwLock::new(Some(Samples::Multiply(Box::new(values)))),
            full: OnceLock::new(), source: None, opaque: None,
        };
        self.set(key, Some(Arc::new(Tile::new(Storage::Dense(Box::new(page))))));
    }

    pub(crate) fn write_multiply(&mut self, baseline: &Tiles, x: u32, y: u32,
                                 rgb: [u16; 3], weights: &[u16]) -> bool {
        let key @ [cx, cy] = coord(x, y);
        let Some(base) = baseline.tile(key) else { return false; };
        if !matches!(base.storage, Storage::Raw(_)) { return false; }
        let Some(current) = self.tile(key) else { return false; };
        let at = offset(x, y);
        assert!(weights.len() <= SIDE - at % SIDE);
        if Arc::ptr_eq(base, current) {
            // The original and the confirmed edit often leave the worker
            // together. Drop the exact weights independently of its heap.
            let Some(mut data) = RawPage::<u16>::zeroed(true) else { return false; };
            data[at..at + weights.len()].copy_from_slice(weights);
            self.install_multiply(key, base.clone(), rgb, data);
            return true;
        }
        // Any prefix already drawn into a different image, shared snapshot,
        // promotion or ordinary edit forces the normal RGBA writer instead.
        let Some(tile) = Arc::get_mut(&mut self.0)
            .and_then(|bands| bands.get_mut(&cy))
            .and_then(Arc::get_mut)
            .and_then(|band| band.get_mut(&cx))
            .and_then(Arc::get_mut)
        else { return false; };
        let Storage::Dense(page) = &mut tile.storage else { return false; };
        let Some(Samples::Multiply(values)) =
            page.encoded.get_mut().unwrap_or_else(|e| e.into_inner())
        else { return false; };
        if values.rgb != rgb || !Arc::ptr_eq(base, &values.base) { return false; }
        // End-of-stroke spans are disjoint. Decline if a caller ever
        // supplies a previously written span with holes in its coverage.
        let dst = &mut values.weights[at..at + weights.len()];
        if dst.iter().any(|&a| a != 0) { return false; }
        dst.copy_from_slice(weights);
        tile.opaque.take();
        true
    }
}

impl Dense {
    /// When all independent readers have released the original, reuse its
    /// allocation for the committed pixels. Never block on a display reader.
    pub(in crate::tiles::rows) fn absorb_multiply(&self) -> bool {
        if self.opaque.is_some() || self.full.get().is_some() { return false; }
        let Ok(mut state) = self.encoded.try_write() else { return false; };
        if !matches!(&*state, Some(Samples::Multiply(_))) { return false; }
        let Some(Samples::Multiply(mut values)) = state.take() else { unreachable!() };
        let base = match Arc::try_unwrap(values.base) {
            Ok(tile) => tile,
            Err(base) => {
                values.base = base;
                *state = Some(Samples::Multiply(values));
                return false;
            }
        };
        let Storage::Raw(mut raw) = base.storage else { unreachable!() };
        for (v, &a) in raw.iter_mut().zip(values.weights.iter()) {
            *v = Multiply::apply(values.rgb, *v, a);
        }
        assert!(self.full.set(raw).is_ok());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_weights_patch_holes_and_zeroes_without_modifying_a_readers_pixels() {
        let mut bg = Tiles::default();
        let input = [511, 14008, 41231, 12855];
        bg.set([0, 0], Some(Arc::new(Tile::from_pixels(vec![input; PIXELS]).unwrap())));
        let mut paint = bg.clone();
        let rgb = [39021, 11, 13007];
        let result = |weight| Multiply::apply(rgb, input, weight);
        let verify = |p: &Tiles, line: &[u16]| {
            for (index, &a) in line.iter().enumerate() {
                assert_eq!(p.pixel(index as u32, 3), result(a));
            }
        };
        let first = [32, 9999, 57000, 65535, 120];
        assert!(paint.update_multiply(&bg, 0, 3, rgb, &first, &[true; 5]));
        let held = paint.clone();
        for a in [317, 5041] {
            assert!(paint.update_multiply(&bg, 1, 3, rgb, &[0, 0, a], &[true, false, true]));
            verify(&paint, &[32, 0, 57000, a, 120]);
            verify(&held, &first);
        }
        assert!(!paint.update_multiply(&bg, 1, 3, [0; 3], &[4], &[true]));
        assert!(!paint.update_multiply(&bg, 1, 3, rgb, &[4], &[]));
        assert!(!paint.update_multiply(&held, 1, 3, rgb, &[4], &[true]));
        let mut other = bg.clone();
        other.row_mut(0, 3, 128)[0] = [0; 4];
        assert!(!paint.update_multiply(&other, 1, 3, rgb, &[4], &[true]));
        verify(&paint, &[32, 0, 57000, 5041, 120]);
        verify(&held, &first);
        verify(&bg, &[0; 5]);
    }

    #[test]
    fn exact_weighted_spans_preserve_hidden_colors_and_eventually_reuse_the_base() {
        let mut bg = Tiles::default();
        let original: Vec<_> = (0..PIXELS).map(|i| {
            let n = i as u16;
            [n.wrapping_mul(1723), 36, 0, if n % 5 == 0 { 0 } else { n.wrapping_mul(397) }]
        }).collect();
        bg.set([0, 0], Some(Arc::new(Tile::from_pixels(original.clone()).unwrap())));
        let mut p = bg.clone();
        let rgb = [918, 65002, 2200];
        let weights = [1, 0, 32768, 65534, 65535, 0, 5];
        let mut expected = original.clone();
        for y in [0, 11, 127] {
            assert!(p.write_multiply(&bg, 5, y, rgb, &weights));
            assert!(!p.write_multiply(&bg, 5, y, rgb, &weights));
            for (i, weight) in weights.into_iter().enumerate() {
                let index = offset(5, y) + i;
                expected[index] = blend(original[index], [918, 65002, 2200, weight],
                                        u16::MAX, Blend::Multiply);
            }
        }
        let base = bg.tile([0, 0]).unwrap().contiguous_pixels().unwrap().as_ptr();
        let tile = p.tile([0, 0]).unwrap().clone();
        assert!(tile.buffer_bytes() > BYTES);
        assert!(tile.matches_pixels(&expected));
        assert!(!tile.is_opaque());
        assert!(!tile.is_empty());
        let mut mask = vec![1; PIXELS];
        for (y, line) in mask.chunks_exact_mut(SIDE).enumerate() {
            tile.copy_alpha_span(y * SIDE, line);
        }
        assert!(mask.iter().zip(&expected).all(|(a, pixel)| *a == pixel[3]));
        let mut row = [CLEAR; SIDE];
        let sample = tile.sample_row(11, &[127, 0, 6, 5, 9], &mut row);
        for (i, x) in [127, 0, 6, 5, 9].into_iter().enumerate() {
            assert_eq!(sample(i), expected[offset(x, 11)]);
        }
        let fallback = p.clone();
        assert!(!p.write_multiply(&bg, 19, 4, rgb, &weights));
        p.row_mut(5, 11, 128)[0] = [5; 4];
        assert_ne!(p.pixel(5, 11), fallback.pixel(5, 11));
        assert!(bg.tile([0, 0]).unwrap().matches_pixels(&original));
        let Storage::Dense(page) = &tile.storage else { unreachable!() };
        assert!(!page.absorb_multiply());
        drop(bg);
        assert!(page.absorb_multiply());
        assert_eq!(tile.contiguous_pixels().unwrap().as_ptr(), base);
        assert_eq!(tile.pixels(), expected);
        assert_eq!(fallback.pixel(5, 11), expected[offset(5, 11)]);
    }
}
