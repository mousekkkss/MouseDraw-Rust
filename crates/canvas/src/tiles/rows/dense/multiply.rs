//! Last-resort two-byte multiply weights over the exact pre-stroke page.
//! Only self-contained immutable bases may be referenced, never a chain.
//! A retired first display can keep an exact, bounded mask. The new writer
//! and cold history continue using ordinary weights and complete pixels.
use super::*;
use mousedraw_ink::blend::{Blend, blend};

mod mask;
pub(super) use mask::First;

#[cfg(feature = "heap-trace")]
pub(super) mod trace;

// Ordinary builds retain the original expressions, including their
// short-circuit behaviour. Never keep a page alive to collect counts.
macro_rules! observed {
    ($stage:ident, $value:expr) => {{
        #[cfg(feature = "heap-trace")]
        { trace::$stage.check($value) }
        #[cfg(not(feature = "heap-trace"))]
        { $value }
    }};
}

pub(super) struct Multiply {
    base: Arc<Tile>,
    rgb: [u16; 3],
    // Diagnostic builds use one byte of the RGB alignment padding only.
    #[cfg(feature = "heap-trace")]
    old_reads: trace::ReadTag,
    weights: RawPage<u16>,
}

#[cfg(feature = "heap-trace")]
const _: () = assert!(size_of::<Multiply>() == size_of::<(Arc<Tile>, [u16; 3], RawPage<u16>)>());

// A checked, one-pointer allocation just like Handle. Failure after
// reserving the weight page must still allow a normal RGBA fallback.
pub(super) struct WeightTable(Box<[Multiply; 1]>);

impl std::ops::Deref for WeightTable {
    type Target = Multiply;
    fn deref(&self) -> &Multiply { &self.0[0] }
}

impl std::ops::DerefMut for WeightTable {
    fn deref_mut(&mut self) -> &mut Multiply { &mut self.0[0] }
}

impl Multiply {
    fn encode(self) -> Option<Handle> {
        let mut slot = Vec::new();
        let count = 1;
        #[cfg(test)]
        let count = if restore::REFUSE.replace(false) { usize::MAX } else { count };
        slot.try_reserve_exact(count).ok()?;
        slot.push(self);
        let table = WeightTable(slot.into_boxed_slice().try_into().ok()?);
        Dense::pigment(Samples::Multiply(table), None)
    }

    pub(super) fn bytes(&self) -> usize {
        // Conservative while the undo entry also holds the same base.
        // A cold reload needs a full page. A legacy borrower can also pin
        // an expansion alongside a row directory after we took the base.
        BYTES.max(self.base.buffer_bytes()) + std::mem::size_of_val(&*self.weights)
            + self.weights.metadata_bytes() + size_of::<Self>()
    }

    // Check only on the first write. Existing weights are bound to the
    // same immutable Arc even if a reader subsequently requests pixels().
    // The compact types below own their words and never read another tile.
    #[inline]
    pub(super) fn accepts(base: &Tile) -> bool {
        if matches!(base.storage(), Some(Storage::Raw(_))) { return true; }
        // A completed display promotion owns a single raw allocation.
        // Never hold a second active weight table or live projection.
        if let Some(Storage::Dense(page)) = base.storage()
            && page.opaque.is_none() && page.full.get().is_some()
        {
            return page.encoded.try_read().is_ok_and(|v| v.is_none());
        }
        if base.contiguous_pixels().is_some() { return false; }
        match &base.body {
            Body::Solid(..) | Body::Ramp(..)
            | Body::Ordinary(_, Storage::Solid(_) | Storage::Rows(_) | Storage::Ramp(_)) => true,
            Body::Ordinary(_, Storage::Dense(page)) if page.opaque.is_some() => {
                let Ok(guard) = page.encoded.try_read() else { return false; };
                matches!(&*guard, Some(Samples::Sparse(_) | Samples::Ramps(_)))
            }
            _ => false,
        }
    }

    #[inline]
    fn apply([r, g, b]: [u16; 3], before: Color, weight: u16) -> Color {
        if weight == 0 { before }
        else { blend(before, [r, g, b, weight], u16::MAX, Blend::Multiply) }
    }

    // Adjacent history can supply an already decoded base. A scan can
    // borrow a complete row of these independent cold encodings even
    // when point reads would be too expensive for the interactive writer.
    fn accepts_restore(base: &Tile) -> bool {
        if Self::accepts(base) { return true; }
        let Some(Storage::Dense(page)) = base.storage() else { return false; };
        if page.opaque.is_none() || page.full.get().is_some() { return false; }
        let Ok(state) = page.encoded.try_read() else { return false; };
        matches!(&*state, Some(Samples::Ranges(_) | Samples::Rgba8(_) | Samples::Rgb8(..)
            | Samples::Rgb16(..) | Samples::SharedBytes(..) | Samples::Pair(..)))
    }

    // Find any equivalent representation of a *finished* pixel. Rounding
    // can make several weights interchangeable. None of these values are
    // the unprojected opacity registers of a live stroke.
    fn equivalent(rgb: [u16; 3], before: Color, after: Color) -> Option<u16> {
        if before == after { return Some(0); }
        const M: u64 = u16::MAX as u64;
        // The alpha increase is round(w * (M - a) / M). On an opaque
        // base use the largest visible channel decrease instead, which
        // is round(w * c * (M - tint) / M²). Both scales are odd.
        let (delta, slope, scale) = if before[3] == u16::MAX {
            if after[3] != u16::MAX { return None; }
            let i = (0..3).max_by_key(|&i| before[i].abs_diff(after[i]))?;
            let decrease = before[i].checked_sub(after[i])?;
            let slope = u64::from(before[i]) * (M - u64::from(rgb[i]));
            if slope == 0 { return None; }
            (decrease, slope, M * M)
        } else {
            (after[3].checked_sub(before[3])?, M - u64::from(before[3]), M)
        };
        let center = u64::from(delta) * scale;
        let mut lo = center.saturating_sub(scale / 2).div_ceil(slope).max(1);
        let mut hi = ((center + scale / 2) / slope).min(M);
        // Each channel moves monotonically away from its initial value.
        // A differing channel discards one half of the candidate interval.
        // Only the original blend, checked in all four words, can accept.
        while lo <= hi {
            let weight = (lo + hi) / 2;
            let actual = Self::apply(rgb, before, weight as u16);
            if actual == after { return Some(weight as u16); }
            let i = (0..4).find(|&i| actual[i] != after[i])?;
            if actual[i] < after[i] && before[i] < after[i]
                || actual[i] > after[i] && before[i] > after[i]
            {
                lo = weight + 1;
            } else {
                hi = weight - 1;
            }
        }
        None
    }

    #[inline]
    pub(super) fn pixel(&self, i: usize) -> Color {
        #[cfg(feature = "heap-trace")]
        trace::old_read(self, 1, false);
        Self::apply(self.rgb, self.base.pixel(i), self.weights[i])
    }

    // The full-opacity Multiply case of ink::blend::compute. Keep its f64
    // operation order through the final rounding, including partial coverage.
    // Only the constant source channels are normalized outside the loop.
    fn compose(rgb: [u16; 3], weights: &[u16], out: &mut [Color], solid: bool) {
        const WHITE: f64 = u16::MAX as f64;
        const ZERO: [u16; SIDE] = [0; SIDE];
        debug_assert_eq!(weights.len(), out.len());
        let tint = rgb.map(|v| f64::from(v) / WHITE);
        let pack = |v: f64| (v * WHITE + 0.5) as u16;
        for (row, strip) in weights.chunks(SIDE).enumerate() {
            // The destination already contains the exact base, including
            // hidden colors. A strip may start in the middle of a scanline.
            if strip == &ZERO[..strip.len()] { continue; }
            let start = row * SIDE;
            if solid && row != 0 && strip == &weights[start - SIDE..start - SIDE + strip.len()] {
                out.copy_within(start - SIDE..start - SIDE + strip.len(), start);
                continue;
            }
            for (dst, &w) in out[start..].iter_mut().zip(strip) {
                if w == 0 { continue; }
                if dst[3] == 0 {
                    *dst = [rgb[0], rgb[1], rgb[2], w];
                    continue;
                }
                let da = f64::from(dst[3]) / WHITE;
                let sa = (f64::from(w) * WHITE) / (WHITE * WHITE);
                let remain = da * (1. - sa);
                let cov = remain + sa;
                let channel = |i: usize| {
                    let a = f64::from(dst[i]) / WHITE;
                    let mixed = a * tint[i];
                    if da == 1. && cov == 1. {
                        pack(a * remain + sa * mixed)
                    } else {
                        pack((a * remain + sa * ((1. - da) * tint[i] + da * mixed)) / cov)
                    }
                };
                *dst = [channel(0), channel(1), channel(2), pack(cov)];
            }
        }
    }

    pub(super) fn fill(&self, at: usize, out: &mut [Color]) {
        if let [pixel] = out { *pixel = self.pixel(at); return; }
        #[cfg(feature = "heap-trace")]
        trace::old_read(self, out.len(), false);
        Tile::copy_region_or_clear(Some(self.base.as_ref()), at, out);
        let solid = out.len() > SIDE && self.base.packed_solid().is_some();
        Self::compose(self.rgb, &self.weights[at..at + out.len()], out, solid);
    }

    pub(super) fn alpha(&self, at: usize, out: &mut [u16]) {
        #[cfg(feature = "heap-trace")]
        trace::old_read(self, out.len(), true);
        Self::base_alpha(&self.base, at, out);
        Self::compose_alpha(&self.weights[at..at + out.len()], out);
    }

    fn base_alpha(base: &Tile, at: usize, out: &mut [u16]) {
        if let Some(Storage::Dense(page)) = base.storage() {
            page.copy_alpha(at, out);
        } else {
            // Keep indexed rows cold even when a caller crosses a boundary.
            let mut pos = at;
            let mut rest = &mut out[..];
            while !rest.is_empty() {
                let n = rest.len().min(SIDE - pos % SIDE);
                let (line, next) = rest.split_at_mut(n);
                base.copy_alpha_span(pos, line);
                rest = next;
                pos += n;
            }
        }
    }

    fn compose_alpha(weights: &[u16], out: &mut [u16]) {
        // Coverage is independent of RGB. Its denominator is odd, so
        // rounding the residual to a word cannot encounter a half tie.
        for (dst, strip) in out.chunks_mut(SIDE).zip(weights.chunks(SIDE)) {
            if strip == &[0u16; SIDE][..strip.len()] { continue; }
            for (a, &w) in dst.iter_mut().zip(strip) {
                *a = w + mousedraw_ink::blend::mul(*a, u16::MAX - w);
            }
        }
    }
}

impl Tile {
    /// An active layer can still own the exact previous multiply inputs
    /// after a background archive replaced the last independent undo reader.
    /// On a real write, reuse that input in place rather than allocating a
    /// new full view or chaining weight tables. The old tile keeps its
    /// identity and exact contents. An unrelated reader or a busy lock
    /// never has to yield its allocation.
    #[inline]
    pub(in crate::tiles) fn settle_previous_multiply(&self) -> bool {
        let Some(Storage::Dense(page)) = self.storage() else { return false; };
        if page.opaque.is_some() || page.full.get().is_some() { return false; }
        #[cfg(feature = "heap-trace")]
        let before = trace::observe_previous(page);
        let settled = page.absorb_multiply();
        #[cfg(feature = "heap-trace")]
        trace::record_previous(before, settled);
        settled
    }

    /// Optional storage hint for a cold history read. Never expand a
    /// page, wait for a promotion, or retain a reference to its base.
    pub fn multiply_tint(&self) -> Option<[u16; 3]> {
        let Storage::Dense(page) = self.storage()? else { return None; };
        if page.opaque.is_some() || page.full.get().is_some() { return None; }
        let state = page.encoded.try_read().ok()?;
        match state.as_ref()? {
            Samples::Multiply(value) => Some(value.rgb),
            Samples::First(first, _) => Some(first.rgb()),
            _ => None,
        }
    }

    /// Try storing a verified RGBA page over a neighbouring immutable
    /// tile. The hint alone never proves identity. An unchanged page,
    /// mismatch or allocation failure leaves both inputs untouched.
    pub fn from_multiply_against(base: &Arc<Self>, rgb: [u16; 3], rgba: &[Color]) -> Option<Self> {
        if rgba.len() != PIXELS || !Multiply::accepts_restore(base) { return None; }
        let mut weights = None;
        let mut scratch = [CLEAR; SIDE];
        for (y, row) in rgba.chunks_exact(SIDE).enumerate() {
            let at = y * SIDE;
            let source = base.scan(at, &mut scratch);
            if source == row { continue; }
            // Reject a mismatched first row before reserving any storage.
            let mut strip = [0; SIDE];
            for ((w, &before), &after) in strip.iter_mut().zip(source).zip(row) {
                *w = Multiply::equivalent(rgb, before, after)?;
            }
            if weights.is_none() { weights = Some(RawPage::<u16>::zeroed(true)?); }
            weights.as_mut()?[at..at + SIDE].copy_from_slice(&strip);
        }
        let values = Multiply { base: base.clone(), rgb, weights: weights?,
            #[cfg(feature = "heap-trace")] old_reads: Default::default() };
        Some(Self::new(Storage::Dense(values.encode()?)))
    }
}

impl Tiles {
    // An ongoing archive may still own the input of a previous Multiply
    // when the first packet paints over it. In that case the displayed
    // prefix is already RGBA. Just before sealing, check that input once
    // more, before detaching the still-visible RGBA prefix. Successful
    // absorption only reuses private storage and retires its A16 table.
    pub(crate) fn settle_multiply_prefix(&self, baseline: &Tiles,
                                         dirty: &std::collections::BTreeSet<crate::Coord>) -> usize {
        let mut released = 0;
        for &key in dirty {
            let Some(current) = self.tile(key) else { continue; };
            if !matches!(current.storage(), Some(Storage::Raw(_))) { continue; }
            if let Some(before) = baseline.tile(key)
                && before.settle_previous_multiply()
            {
                released += 1;
            }
        }
        released
    }

    #[cfg(test)]
    fn update_multiply(&mut self, baseline: &Tiles, x: u32, y: u32, rgb: [u16; 3],
                       weights: &[u16], touched: &[bool]) -> Option<bool> {
        self.apply_multiply(baseline, x, y, rgb, weights, touched, None, #[cfg(feature = "heap-trace")] None)
    }

    /// A complete coverage packet can replace weights at touched pixels
    /// of its own immutable baseline. Stop comparing once any actual
    /// change is proven on this tile. Rounding can make differing
    /// weights indistinguishable, so comparing only weights is unsound.
    /// None declines without side effects. Some(false) is a true no-op.
    pub(crate) fn apply_multiply(&mut self, baseline: &Tiles, x: u32, y: u32,
                                rgb: [u16; 3], weights: &[u16], touched: &[bool],
                                mask: Option<&mousedraw_ink::MultiplyMask>,
                                #[cfg(feature = "heap-trace")] probe: Option<&mousedraw_ink::MaskProbe<'_>>) -> Option<bool> {
        let key @ [cx, cy] = coord(x, y);
        let base = observed!(UPDATE, baseline.tile(key))?;
        #[cfg(test)]
        if compact::raw_only(base) { return None; }
        let at = offset(x, y);
        if weights.len() != touched.len() || weights.len() > SIDE - at % SIDE { return None; }
        let current = observed!(CURRENT, self.tile(key))?;
        let patch = |data: &mut [u16]| {
            let out = &mut data[at..at + weights.len()];
            if !touched.contains(&false) {
                out.copy_from_slice(weights);
            } else {
                for ((weight, &a), &mark) in out.iter_mut().zip(weights).zip(touched) {
                    if mark { *weight = a; }
                }
            }
        };
        if Arc::ptr_eq(base, current) {
            if !Multiply::accepts(base) && !base.settle_previous_multiply() {
                #[cfg(feature = "heap-trace")]
                trace::declined(base, false);
                return None;
            }
            let changed = weights.iter().zip(touched).enumerate().any(|(i, (&a, &mark))| {
                if !mark || a == 0 { return false; }
                let input = base.pixel(at + i);
                Multiply::apply(rgb, input, a) != input
            });
            if !changed { return Some(false); }
            let mut data = observed!(INITIAL, RawPage::<u16>::zeroed(true))?;
            patch(&mut data);
            self.install_multiply(key, base.clone(), rgb, data)?;
            #[cfg(feature = "heap-trace")]
            trace::installed(base);
            return Some(true);
        }
        let differs = |values: &Multiply| {
            if values.rgb != rgb || !Arc::ptr_eq(&values.base, base) { return None; }
            Some(weights.iter().zip(touched).enumerate().any(|(i, (&a, &mark))| {
                if !mark { return false; }
                let old = values.weights[at+i];
                if old == a { return false; }
                let input = base.pixel(at + i);
                Multiply::apply(rgb, input, old) != Multiply::apply(rgb, input, a)
            }))
        };
        // First try the uniquely owned page. A retained frame, another
        // plane owner or a weak directory token must force a COW detach.
        if let Some(tile) = Arc::get_mut(&mut self.0)
            .and_then(|bands| bands.get_mut(&cy))
            .and_then(|band| band.unique_page(cx))
            .and_then(Arc::get_mut)
        {
            let Some(Storage::Dense(page)) = tile.storage_mut() else { return None; };
            let Some(Samples::Multiply(values)) =
                page.encoded.get_mut().unwrap_or_else(|e| e.into_inner())
            else { return None; };
            if !differs(values)? { return Some(false); }
            patch(&mut values.weights);
            return Some(true);
        }
        if let Some(mask) = mask
            && mask::transfer(self, key, base, rgb, mask, &differs, &patch, (at, weights, touched)).is_some()
        {
            return Some(true);
        }
        let mut data = {
            let current = self.tile(key)?;
            let Some(Storage::Dense(page)) = current.storage() else { return None; };
            let source = page.encoded.read().unwrap_or_else(|e| e.into_inner());
            let Some(Samples::Multiply(values)) = source.as_ref() else { return None; };
            if !differs(values)? { return Some(false); }
            let allocation = observed!(DETACH, RawPage::<u16>::zeroed(true));
            #[cfg(feature = "heap-trace")]
            if allocation.is_none() && let Some(probe) = probe {
                trace::denied(key, values, probe);
            }
            let mut data = allocation?;
            data.copy_from_slice(&values.weights);
            data
        };
        // Compare the still-unpatched copy outside the old page's read lock.
        #[cfg(feature = "heap-trace")]
        if let Some(probe) = probe {
            trace::detached(self, key, base, rgb, &data, probe);
        }
        patch(&mut data);
        self.install_multiply(key, base.clone(), rgb, data)?;
        Some(true)
    }

    fn install_multiply(&mut self, key: [u32; 2], base: Arc<Tile>, rgb: [u16; 3], weights: RawPage<u16>) -> Option<()> {
        let values = Multiply { base, rgb, weights,
            #[cfg(feature = "heap-trace")] old_reads: Default::default() };
        let next = Arc::new(Tile::new(Storage::Dense(observed!(HANDLE, values.encode())?)));
        *observed!(DIRECTORY, self.page_or_new(key[0], key[1], || None))? = next;
        Some(())
    }

    pub(crate) fn write_multiply(&mut self, baseline: &Tiles, x: u32, y: u32,
                                 rgb: [u16; 3], weights: &[u16]) -> bool {
        let key @ [cx, cy] = coord(x, y);
        let Some(base) = observed!(TAIL, baseline.tile(key)) else { return false; };
        #[cfg(test)]
        if compact::raw_only(base) { return false; }
        let Some(current) = observed!(CURRENT, self.tile(key)) else { return false; };
        let at = offset(x, y);
        assert!(weights.len() <= SIDE - at % SIDE);
        if Arc::ptr_eq(base, current) {
            if !Multiply::accepts(base) && !base.settle_previous_multiply() {
                #[cfg(feature = "heap-trace")]
                trace::declined(base, true);
                return false;
            }
            // The original and the confirmed edit often leave the worker
            // together. Drop the exact weights independently of its heap.
            let Some(mut data) = observed!(TERMINAL, RawPage::<u16>::zeroed(true)) else { return false; };
            data[at..at + weights.len()].copy_from_slice(weights);
            let installed = self.install_multiply(key, base.clone(), rgb, data).is_some();
            #[cfg(feature = "heap-trace")]
            if installed { trace::installed(base); }
            return installed;
        }
        if matches!(current.storage(), Some(Storage::Raw(_))) {
            // The altered span is about to take a real RGBA copy. A
            // previous archive can finish after the prefix scan even
            // without a usable first-impression mask. Retire its exact
            // A16 weights only if the old input really became private.
            if mask::held(self, current, cy) { base.settle_previous_multiply(); }
            return false;
        }
        // Any prefix already drawn into a different image, shared snapshot,
        // promotion or ordinary edit forces the normal RGBA writer instead.
        let Some(tile) = Arc::get_mut(&mut self.0)
            .and_then(|bands| bands.get_mut(&cy))
            .and_then(|band| band.unique_page(cx))
            .and_then(Arc::get_mut)
        else { return false; };
        let Some(Storage::Dense(page)) = tile.storage_mut() else { return false; };
        let Some(Samples::Multiply(values)) =
            page.encoded.get_mut().unwrap_or_else(|e| e.into_inner())
        else { return false; };
        if values.rgb != rgb || !Arc::ptr_eq(base, &values.base) { return false; }
        // End-of-stroke spans are disjoint. Decline if a caller ever
        // supplies a previously written span with holes in its coverage.
        let dst = &mut values.weights[at..at + weights.len()];
        if dst.iter().any(|&a| a != 0) { return false; }
        dst.copy_from_slice(weights);
        true
    }
}

impl Dense {
    /// When all independent readers have released the original, reuse its
    /// allocation for the committed pixels. Never block on a display reader.
    pub(in crate::tiles::rows) fn absorb_multiply(&self) -> bool {
        if self.opaque.is_some() || self.full.get().is_some() { return false; }
        let Ok(mut state) = self.encoded.try_write() else { return false; };
        // Both raw pages and previously sealed display pages own
        // a complete, transferable buffer independent of their inputs.
        let Some(Samples::Multiply(v)) = &*state else { return false; };
        match v.base.storage() {
            Some(Storage::Raw(_)) => (),
            Some(Storage::Dense(page)) if page.opaque.is_none() && page.full.get().is_some() => (),
            _ => return false,
        }
        let Some(Samples::Multiply(mut table)) = state.take() else { unreachable!() };
        let [mut values] = *table.0;
        let base = match Arc::try_unwrap(values.base) {
            Ok(tile) => tile,
            Err(base) => {
                values.base = base;
                *table.0 = [values];
                *state = Some(Samples::Multiply(table));
                return false;
            }
        };
        let mut raw = match base.body {
            Body::Ordinary(_, Storage::Raw(raw)) => raw,
            Body::Ordinary(_, Storage::Dense(mut page)) => page.full.take().unwrap(),
            _ => unreachable!(),
        };
        Multiply::compose(values.rgb, &values.weights, &mut raw, false);
        assert!(self.full.set(raw).is_ok());
        true
    }
}

#[cfg(test)]
mod compact;

#[cfg(test)]
mod restore;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bulk_multiply_and_alpha_match_ink_for_every_weight() {
        let mut pixels = vec![CLEAR; PIXELS];
        let mut mask = vec![0; PIXELS];
        for first in (0..=usize::from(u16::MAX)).step_by(PIXELS) {
            let mut weights = RawPage::<u16>::zeroed(false).unwrap();
            let mut data = Vec::with_capacity(PIXELS);
            for (i, w) in weights.iter_mut().enumerate() {
                *w = (first + i) as u16;
                let n = w.wrapping_mul(40507);
                let a = match i % 11 {
                    0 => 0, 1 => 1, 2 => 65534, 3 => 65535, _ => n,
                };
                data.push([n.rotate_left(7), !n, n.wrapping_mul(1831), a]);
            }
            let base = Arc::new(Tile::from_pixels(data).unwrap());
            let mut page = Multiply { base, weights, rgb: [0; 3],
                #[cfg(feature = "heap-trace")] old_reads: Default::default() };
            for rgb in [[0, 65535, 1], [65201, 1037, 32059]] {
                page.rgb = rgb;
                page.fill(0, &mut pixels);
                page.alpha(0, &mut mask);
                for i in 0..PIXELS {
                    let w = page.weights[i];
                    let expected = blend(page.base.pixel(i), [rgb[0], rgb[1], rgb[2], w],
                                         u16::MAX, Blend::Multiply);
                    assert_eq!(pixels[i], expected, "weight {w}");
                    assert_eq!(mask[i], expected[3], "alpha at weight {w}");
                }
            }
        }
    }

    #[test]
    fn unaligned_multiply_strips_skip_holes_and_only_reuse_identical_coverage() {
        let rgb = [501, 63871, 14929];
        let start = SIDE - 3;
        for color in [[131, 50821, 191, 0], [17, 2039, 65534, 39217]] {
            let base = Arc::new(Tile::compact_samples(&vec![color; PIXELS], true).unwrap());
            assert_eq!(base.packed_solid(), Some(color));
            let mut weights = RawPage::<u16>::zeroed(false).unwrap();
            for row in [0, 3, 4, 5, 6] {
                let index = start + row * SIDE;
                weights[index] = 1;
                weights[index + 3] = 65535;
                weights[index + SIDE - 1] = 65123;
            }
            weights[start + 4 * SIDE - 1] = 31;
            weights[PIXELS - 1] = 941;
            let page = Multiply { base, rgb, weights,
                #[cfg(feature = "heap-trace")] old_reads: Default::default() };
            for (at, n) in [
                (start, SIDE * 6 + 7), (start + SIDE, SIDE * 2), (start + 3, 1),
                (PIXELS - SIDE - 1, SIDE + 1), (PIXELS - 1, 1), (PIXELS, 0),
            ] {
                let mut out = vec![[4711; 4]; n];
                let mut mask = vec![4711; n];
                page.fill(at, &mut out);
                page.alpha(at, &mut mask);
                for i in 0..n {
                    let expected = Multiply::apply(rgb, color, page.weights[at + i]);
                    assert_eq!(out[i], expected);
                    assert_eq!(mask[i], expected[3]);
                }
            }
            assert!(page.base.contiguous_pixels().is_none());
        }
    }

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
        assert_eq!(paint.update_multiply(&bg, 0, 3, rgb, &first, &[true; 5]), Some(true));
        let held = paint.clone();
        for a in [317, 5041] {
            assert_eq!(paint.update_multiply(&bg, 1, 3, rgb, &[0, 0, a], &[true, false, true]), Some(true));
            verify(&paint, &[32, 0, 57000, a, 120]);
            verify(&held, &first);
        }
        assert_eq!(paint.update_multiply(&bg, 1, 3, [0; 3], &[4], &[true]), None);
        assert_eq!(paint.update_multiply(&bg, 1, 3, rgb, &[4], &[]), None);
        assert_eq!(paint.update_multiply(&held, 1, 3, rgb, &[4], &[true]), None);
        let mut other = bg.clone();
        other.row_mut(0, 3, 128)[0] = [0; 4];
        assert_eq!(paint.update_multiply(&other, 1, 3, rgb, &[4], &[true]), None);
        verify(&paint, &[32, 0, 57000, 5041, 120]);
        verify(&held, &first);
        verify(&bg, &[0; 5]);
    }

    #[test]
    fn unchanged_or_untouched_multiply_does_not_detach_even_with_a_held_frame() {
        let mut bg = Tiles::default();
        let input = [65535, 46789, 0, 65535];
        bg.set([0, 0], Some(Arc::new(Tile::from_pixels(vec![input; PIXELS]).unwrap())));
        let mut paint = bg.clone();
        let white = [65535; 3];
        let rgb = [8811, 2, 11800];
        assert_eq!(paint.update_multiply(&bg, 55, 6, white, &[61799], &[true]), Some(false));
        assert_eq!(paint.update_multiply(&bg, 55, 6, rgb, &[9999], &[false]), Some(false));
        assert!(Arc::ptr_eq(paint.tile([0,0]).unwrap(), bg.tile([0,0]).unwrap()));
        assert_eq!(paint.update_multiply(&bg, 55, 6, rgb, &[0, 65535], &[true, true]), Some(true));
        let held = paint.clone();
        assert_eq!(paint.update_multiply(&bg, 55, 6, rgb, &[1234, 65535], &[false, true]), Some(false));
        assert!(Arc::ptr_eq(paint.tile([0,0]).unwrap(), held.tile([0,0]).unwrap()));
        assert_eq!(paint.pixel(55, 6), input);
        assert_eq!(paint.pixel(56, 6), Multiply::apply(rgb, input, 65535));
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
        let Some(Storage::Dense(page)) = tile.storage() else { unreachable!() };
        assert!(!page.absorb_multiply());
        drop(bg);
        assert!(page.absorb_multiply());
        assert_eq!(tile.contiguous_pixels().unwrap().as_ptr(), base);
        assert_eq!(tile.pixels(), expected);
        assert_eq!(fallback.pixel(5, 11), expected[offset(5, 11)]);
    }
}
