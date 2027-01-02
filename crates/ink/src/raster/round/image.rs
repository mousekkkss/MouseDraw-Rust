//! A bitmap shares the round kernel's ordinary foreground-over and
//! per-stroke coverage logic. Only image stamps can change ink per pixel.
use super::{Alpha, Block, Color, Deposit, Raster, SIDE, over_span};
use crate::{Brush, Dab, PaintMode, blend::Blend, texture::cells::Cell};
use crate::raster::bitmap_multiply::Custom;
use crate::color::unit;
use crate::head::{Head, ImageRow};

#[derive(Clone, Copy)]
struct Stamp<A> {
    amount: A,
    ink: Color,
}

impl<A: Alpha> Alpha for Stamp<A> {
    #[inline]
    fn empty(self) -> bool { self.amount.empty() }

    #[inline]
    fn color(self, _: Color) -> Color { self.ink }

    #[inline]
    fn deposit(self, d: &mut Deposit, old: Color, ink: Color) {
        self.amount.deposit(d, old, ink);
    }
}

impl Raster {
    // Eligibility is stable within one dab, including the chosen mip and
    // projected texel stride. Only the two profiled transfers skip the
    // general head modifiers. Concentrate the checks outside the row loop.
    pub(in crate::raster) fn bitmap_quads(
        &self, b: &Brush, head: &Head<'_>, dab: &Dab, peak: bool, top: u32,
    ) -> bool {
        #[cfg(test)]
        if crate::raster::bitmap_probe::SINGLE_TAPS.get() { return false; }
        if !cfg!(any(target_arch = "x86_64", target_arch = "aarch64"))
            || dab.depth != 0. || !self.can_coat(b, dab.color)
        {
            return false;
        }
        let mode = if peak { PaintMode::default() } else { PaintMode::Color(Blend::Multiply) };
        if b.paint_mode != mode || b.tip.as_ref().is_none_or(|t| t.rgb().is_some() != peak) {
            return false;
        }
        let Some(row) = head.image_row(top) else { return false; };
        row.adjacent_samples() && (!peak || row.repeats_color())
            && row.paper().is_some_and(|p| p.stationary() && p.material() == peak)
    }

    pub(in crate::raster) fn image_row<const PEAK: bool>(
        &mut self, row: &ImageRow<'_>, x: u32, y: u32, pixels: &[Color],
        dab: &Dab, cap: u16, fine: bool, cache: bool, original: Option<&[Color]>,
        custom: Option<&Custom<'_>>, quads: bool,
        #[cfg(feature = "heap-trace")] footprint: &crate::raster::bitmap_trace::Trace,
    ) -> (usize, usize) {
        // Use the same origin as the contact block even for an unaligned
        // first pixel. Above this range, retain its local float arithmetic.
        if x < (1 << 22) && pixels.len() <= 4096 && row.interior(x, x + pixels.len() as u32) {
            #[cfg(test)]
            crate::tests::measurement::INTERIOR.with(|v| v.set(v.get() + pixels.len()));
            if quads {
                return self.image_span::<PEAK, true, true>(
                    row, x, y, pixels, dab, cap, fine, false, original, custom,
                    #[cfg(feature = "heap-trace")] footprint,
                );
            }
            self.image_span::<PEAK, true, false>(row, x, y, pixels, dab, cap, fine, cache, original, custom,
                #[cfg(feature = "heap-trace")] footprint)
        } else {
            self.image_span::<PEAK, false, false>(row, x, y, pixels, dab, cap, fine, cache, original, custom,
                #[cfg(feature = "heap-trace")] footprint)
        }
    }

    fn image_span<const PEAK: bool, const INNER: bool, const GROUP: bool>(
        &mut self, row: &ImageRow<'_>, x: u32, y: u32, pixels: &[Color],
        dab: &Dab, cap: u16, fine: bool, cache: bool, original: Option<&[Color]>,
        custom: Option<&Custom<'_>>,
        #[cfg(feature = "heap-trace")] footprint: &crate::raster::bitmap_trace::Trace,
    ) -> (usize, usize) {
        self.changes.clear();
        self.changes.extend_from_slice(pixels);
        let px = |i: usize| x as f32 + i as f32 + 0.5;
        if !GROUP && !PEAK && !fine && cap == u16::MAX && custom.is_none() {
            let mut changed = (pixels.len(), 0);
            let mut blend = |i: usize, pixel: &mut Color, raw: Option<f32>| {
                let (amount, _, ink) = row.sample::<false, INNER>(px(i), dab.flow, dab.color, raw);
                if amount == 0 { return; }
                let color = over_span(*pixel, ink, amount);
                if color != *pixel {
                    *pixel = color;
                    changed.0 = changed.0.min(i);
                    changed.1 = i + 1;
                }
            };
            if cache && x < 1 << 22 && let Some(sheet) = row.paper()
                && sheet.stationary() && !sheet.material()
            {
                // The direct path can span several 32-pixel cache rows.
                // Split only the texture lookup, retaining one borrow and
                // one write range for the original surface row. Pressure
                // still modulates each raw sample at the current contact.
                let mut start = 0;
                while start < pixels.len() {
                    let at = x + start as u32;
                    let key = (at / SIDE as u32, y / SIDE as u32);
                    let ix = at as usize % SIDE;
                    let raw = &self.paper.row(sheet, key, y)[ix..];
                    let end = pixels.len().min(start + raw.len());
                    for (j, pixel) in self.changes[start..end].iter_mut().enumerate() {
                        blend(start + j, pixel, Some(raw[j]));
                    }
                    start = end;
                }
            } else {
                for (i, pixel) in self.changes.iter_mut().enumerate() {
                    blend(i, pixel, None);
                }
            }
            return changed;
        }
        // The surface tile can be wider than a deposit page. Preserve
        // the exact original local float origin for each density block,
        // including unaligned leading and trailing fragments.
        let mut start = 0;
        let mut changed = (pixels.len(), 0);
        while start < pixels.len() {
            let at = x + start as u32;
            let n = (SIDE - at as usize % SIDE).min(pixels.len() - start);
            if let Some((first, end)) = self.image_block::<PEAK, INNER, GROUP>(
                row, at, y, start, n, dab, cap, fine, cache, original, custom,
                #[cfg(feature = "heap-trace")] footprint,
            ) {
                changed.0 = changed.0.min(start + first);
                changed.1 = start + end;
            }
            start += n;
        }
        changed
    }

    #[inline]
    fn image_block<const PEAK: bool, const INNER: bool, const GROUP: bool>(
        &mut self, row: &ImageRow<'_>, x: u32, y: u32, start: usize, n: usize,
        dab: &Dab, cap: u16, fine: bool, cache: bool, original: Option<&[Color]>,
        custom: Option<&Custom<'_>>,
        #[cfg(feature = "heap-trace")] footprint: &crate::raster::bitmap_trace::Trace,
    ) -> Option<(usize, usize)> {
        #[cfg(feature = "heap-trace")]
        footprint.direct(row, n, INNER, dab.depth);
        let px = |i: usize| x as f32 + i as f32 + 0.5;
        let key = (x / SIDE as u32, y / SIDE as u32);
        let ix = x as usize % SIDE;
        let paper = row.paper();
        let samples = if !GROUP && cache && x < 1 << 22 && let Some(sheet) = paper && sheet.stationary() {
            Some(&self.paper.row(sheet, key, y)[ix..ix + n])
        } else { None };
        // A per-tip texture attenuates contact density. A material instead
        // attenuates the running local opacity ceiling. Never apply both.
        let material = paper.filter(|s| s.material());
        let density = if material.is_some() { None } else { samples };
        // Each density block owns its interpolation cell. blend_via asks
        // for samples once in ascending address order, including empty taps.
        // Never read beyond a clipped, partitioned or short surface span.
        let through = if GROUP && n >= 24 { n / 4 * 4 } else { 0 };
        #[cfg(test)]
        if GROUP && through > 0 {
            crate::raster::bitmap_probe::QUAD_TAPS.with(|v| v.set(v.get() + through));
        }
        let mut cell = Cell::EMPTY;
        let mut quad = [(0., dab.color); 4];
        let mut sample = |i: usize| {
            if !GROUP || i >= through {
                return row.sample::<PEAK, INNER>(px(i), dab.flow, dab.color, density.map(|s| s[i]));
            }
            if i % 4 == 0 {
                let left = x + i as u32;
                quad = if PEAK { row.color_group(left, dab.color, &mut cell) }
                    else { row.mask_group(left).map(|a| (a, dab.color)) };
            }
            let (mut coverage, ink) = quad[i % 4];
            if !PEAK && coverage != 0. {
                coverage *= paper.unwrap().factor(px(i), y as f32 + 0.5);
            }
            // Match ImageRow::sample before the existing Fine / word
            // deposit split. A sub-word Fine tap can still lift the peak.
            let word = unit(coverage * dab.flow);
            if word == 0 && !(PEAK && fine && coverage > 0. && dab.flow > 0.) {
                (0, 0., dab.color)
            } else { (word, coverage, ink) }
        };
        let ceiling = |i| {
            let Some(sheet) = material else { return unit(dab.ceiling); };
            let factor = samples.map_or_else(
                || sheet.factor(px(i), y as f32 + 0.5),
                |s| sheet.modulate_at(s[i], px(i), y as f32 + 0.5),
            );
            unit(dab.ceiling * factor)
        };
        let block = Block {
            pixels: &mut self.changes[start..start + n],
            original: original.map(|line| &line[start..start + n]),
            ink: dab.color, cap, key,
            offset: (y as usize % SIDE) * SIDE + ix,
            memory: &self.memory,
            pages: &mut self.pages,
            epoch: self.epochs.last_mut(),
        };
        // Color modes need exactly one final coat over the original
        // pixel. Preserve absolute coordinates (dissolve) and apply the
        // effective pigment mode *after* quantizing the stroke ceiling.
        let composite = |i, base, pigment, weight| {
            if let Some(blend) = custom {
                #[cfg(feature = "heap-trace")]
                footprint.blend(base, pigment, weight);
                blend.apply(base, pigment, weight, x + i as u32, y)
            } else {
                over_span(base, pigment, weight)
            }
        };
        if fine {
            block.blend_via::<_, PEAK>(|i| {
                let (_, coverage, ink) = sample(i);
                Stamp { amount: f64::from(coverage) * f64::from(dab.flow), ink }
            }, ceiling, composite)
        } else {
            block.blend_via::<_, PEAK>(|i| {
                let (amount, _, ink) = sample(i);
                Stamp { amount, ink }
            }, ceiling, composite)
        }
    }
}
