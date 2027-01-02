//! Fixed-colour strokes with an immutable baseline need just the A16
//! coverage per pixel. The editor already owns the original RGBA16.
//! Continuous pens take a maximum. Dry round contacts build up density
//! in order, even when individual samples and folded packets alternate.
use super::{Color, HashMap, Head, Key, Raster, SIDE, Surface, erase, mul, over_span, unit};
use crate::head::CircleRow;
use std::collections::hash_map::Entry;

// The editor returns spans up to one tile wide. Other surfaces may
// return longer slices, so chunk the baseline check independently.
const TILE_ROW: usize = 128;

#[derive(Default)]
pub(super) struct Coverage(pub(super) HashMap<Key, Box<[u16]>>, pub(super) crate::StrokeMemory);

pub(super) struct Span<'a> {
    pub x: u32,
    pub y: u32,
    pub pixels: &'a [Color],
    pub base: &'a [Color],
    pub mask: Option<&'a [u16]>,
    pub ink: Color,
    pub erase: bool,
    pub cap: u16,
}

impl Coverage {
    // The table can be exactly full in the middle of a stroke. Entry
    // may reserve storage even when the requested coverage already exists.
    #[inline]
    fn full_hit(&self, key: Key) -> bool {
        self.0.len() == self.0.capacity() && !self.0.is_empty() && self.0.contains_key(&key)
    }

    fn page(&mut self, key: Key) -> Option<&mut [u16]> {
        if self.full_hit(key) { return self.0.get_mut(&key).map(AsMut::as_mut); }
        if !self.1.room(&mut self.0) { return None; }
        match self.0.entry(key) {
            Entry::Occupied(p) => Some(p.into_mut()),
            Entry::Vacant(p) => Some(p.insert(self.1.words(0, SIDE * SIDE)?)),
        }
    }

    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Edges of a fully opaque brush are sparse. Fully painted pixels
    /// already hold the final colour and need no persistent coverage.
    pub(super) fn grow(&mut self, x: u32, y: u32, amount: u16) -> bool {
        let key = (x / SIDE as u32, y / SIDE as u32);
        let Some(page) = self.page(key) else { return false; };
        let index = y as usize % SIDE * SIDE + x as usize % SIDE;
        if page[index] >= amount {
            return false;
        }
        page[index] = amount;
        true
    }

    pub(super) fn load(&self, mut x: u32, y: u32, mut line: &mut [u16]) {
        while !line.is_empty() {
            let key = (x / SIDE as u32, y / SIDE as u32);
            let col = x as usize % SIDE;
            let n = line.len().min(SIDE - col);
            if let Some(page) = self.0.get(&key) {
                let offset = y as usize % SIDE * SIDE + col;
                line[..n].copy_from_slice(&page[offset..offset + n]);
            }
            x += n as u32;
            line = &mut line[n..];
        }
    }

    pub(super) fn union(
        &mut self,
        out: &mut Vec<Color>,
        row: Span<'_>,
        head: &Head<'_>,
        interior: Option<(u32, u32)>,
    ) -> (usize, usize) {
        let (x, y) = (row.x, row.y);
        let (lo, hi) = interior.unwrap_or_default();
        self.apply(out, row, false, |i, _| {
            let px = x + i as u32;
            if (lo..hi).contains(&px) {
                u16::MAX
            } else {
                unit(head.coverage(px as f32 + 0.5, y as f32 + 0.5))
            }
        })
    }

    pub(super) fn round(
        &mut self,
        out: &mut Vec<Color>,
        row: Span<'_>,
        arc: &CircleRow<'_>,
        fine: bool,
    ) -> (usize, usize) {
        let x = row.x as f32;
        let n = row.pixels.len();
        if fine && n <= TILE_ROW && arc.soft_span(n) {
            let mut line = [0; TILE_ROW];
            let line = &mut line[..n];
            self.load(row.x, row.y, line);
            // Once saturated, a fixed-colour contact cannot change again.
            const FULL: [u16; TILE_ROW] = [u16::MAX; TILE_ROW];
            if *line == FULL[..n] {
                return (0, 0);
            }
            super::packet::soft_row(arc, row.x, line);
            return self.accumulated(out, row, false, line);
        }
        if fine {
            self.apply(out, row, false, |i, a| {
                let density = arc.density(x + i as f32 + 0.5, 1.);
                (f64::from(a) + f64::from(u16::MAX - a) * density + 0.5) as u16
            })
        } else {
            self.apply(out, row, false, |i, a| {
                a + mul(u16::MAX - a, arc.textured(x + i as f32 + 0.5, 1.))
            })
        }
    }

    /// Retain unrounded coverage for the next packet.
    #[inline]
    fn retain_line(&mut self, left: u32, y: u32, line: &[u16]) {
        let mut start = 0;
        while start < line.len() {
            let x = left as usize + start;
            let stop = line.len().min(start + SIDE - x % SIDE);
            let values = &line[start..stop];
            if values.iter().any(|&v| v != 0) {
                let key = ((x / SIDE) as u32, y / SIDE as u32);
                let Some(page) = self.page(key) else { return; };
                let offset = y as usize % SIDE * SIDE + x % SIDE;
                page[offset..offset + values.len()].copy_from_slice(values);
            }
            start = stop;
        }
    }

    /// A fixed ink on an empty, unselected span needs no colour mix.
    /// The projected line already includes all previous impressions.
    fn accumulated(
        &mut self,
        out: &mut Vec<Color>,
        row: Span<'_>,
        terminal: bool,
        line: &[u16],
    ) -> (usize, usize) {
        if !self.1.space(out, line.len().saturating_sub(out.len())) { return (0, 0); }
        out.resize(line.len(), [0; 4]);
        self.accumulated_into(out, row, terminal, line)
    }

    fn accumulated_into(
        &mut self, out: &mut [Color], row: Span<'_>, terminal: bool, line: &[u16],
    ) -> (usize, usize) {
        debug_assert!(!row.erase && row.pixels.len() == line.len() && out.len() == line.len());
        const BLANK: [Color; TILE_ROW] = [[0; 4]; TILE_ROW];
        if row.mask.is_some()
            || !row.base[..line.len()]
                .chunks(TILE_ROW)
                .all(|chunk| *chunk == BLANK[..chunk.len()])
        {
            out.copy_from_slice(row.pixels);
            return self.apply_to(out, row, terminal, |i, _| line[i]);
        }
        if !terminal { self.retain_line(row.x, row.y, line); }
        let [r, g, b, _] = row.ink;
        for (pixel, &a) in out.iter_mut().zip(line) {
            let weight = mul(a, row.cap);
            *pixel = if weight == 0 { [0; 4] } else { [r, g, b, weight] };
        }
        // Preserve the exact dirty range, including the case where a
        // small density change rounds to the same effective opacity.
        let mut changed = out.iter().zip(row.pixels);
        let Some(first) = changed.position(|(a, b)| a != b) else {
            return (0, 0);
        };
        let end = changed
            .rposition(|(a, b)| a != b)
            .map_or(first + 1, |i| first + i + 2);
        (first, end)
    }

    fn apply(
        &mut self,
        out: &mut Vec<Color>,
        row: Span<'_>,
        terminal: bool,
        coverage: impl Fn(usize, u16) -> u16,
    ) -> (usize, usize) {
        out.clear();
        if !self.1.space(out, row.pixels.len()) { return (0, 0); }
        out.extend_from_slice(row.pixels);
        self.apply_to(out, row, terminal, coverage)
    }

    fn apply_to(
        &mut self, out: &mut [Color], row: Span<'_>, terminal: bool,
        coverage: impl Fn(usize, u16) -> u16,
    ) -> (usize, usize) {
        let mut first = row.pixels.len();
        let mut end = 0;
        let mut start = 0;
        while start < out.len() {
            let x = row.x as usize + start;
            let stop = out.len().min(start + SIDE - x % SIDE);
            let offset = (row.y as usize % SIDE) * SIDE + x % SIDE;
            let key = ((x / SIDE) as u32, row.y / SIDE as u32);
            // Defer allocating a page until a nonzero selected sample.
            // Terminal packets can read a prefix but have no future reader.
            let (mut slot, mut page) = if terminal || self.full_hit(key) {
                // No new coverage survives the lift. Even probing a vacant
                // entry via entry() can otherwise grow a full table.
                (None, self.0.get_mut(&key))
            } else {
                if !self.1.room(&mut self.0) { return (0, 0); }
                match self.0.entry(key) {
                    Entry::Vacant(slot) => (Some(slot), None),
                    Entry::Occupied(slot) => (None, Some(slot.into_mut())),
                }
            };
            for (j, pixel) in out[start..stop].iter_mut().enumerate() {
                let i = start + j;
                if row.erase && pixel[3] == 0 {
                    continue;
                }
                let limit = row.mask.map_or(row.cap, |mask| mul(row.cap, mask[i]));
                if limit == 0 {
                    continue;
                }
                let previous = page.as_ref().map_or(0, |p| p[offset + j]);
                if previous == u16::MAX {
                    continue;
                }
                let amount = coverage(i, previous);
                if previous >= amount {
                    continue;
                }
                if !terminal {
                    if let Some(slot) = slot.take() {
                        let Some(blank) = self.1.words(0, SIDE * SIDE) else { return (0, 0); };
                        page = Some(slot.insert(blank));
                    }
                    page.as_mut().unwrap()[offset + j] = amount;
                }
                let weight = mul(amount, limit);
                let target = if row.erase {
                    erase(row.base[i], weight)
                } else {
                    over_span(row.base[i], row.ink, weight)
                };
                if target != *pixel {
                    *pixel = target;
                    first = first.min(i);
                    end = i + 1;
                }
            }
            start = stop;
        }
        (first, end)
    }
}

impl Raster {
    /// Dry texture changes contact density, never ink colour. Retain the
    /// identical A16 state across short runs, grouped motion, and pen-up.
    pub(super) fn textured_coverage(
        &mut self,
        span: Span<'_>,
        arc: &CircleRow<'_>,
        paper: &crate::head::Paper<'_>,
        cache: bool,
        fine: bool,
    ) -> (usize, usize) {
        let mut factors = [1.; TILE_ROW];
        let n = span.pixels.len();
        let cached = n <= TILE_ROW && paper.stationary() && (cache || n >= 32);
        if cached {
            let factors = &mut factors[..n];
            if cache {
                self.project(paper, span.x, span.y, factors);
            } else {
                paper.factor_row(&mut self.paper.repeat, span.x, span.y, factors);
            }
            if n >= 32 {
                let mut line = [0; TILE_ROW];
                let line = &mut line[..n];
                self.coverage.load(span.x, span.y, line);
                if fine {
                    super::packet::textured_row::<true>(arc, span.x, line, factors);
                } else {
                    super::packet::textured_row::<false>(arc, span.x, line, factors);
                }
                return self.coverage.accumulated(&mut self.changes, span, false, line);
            }
        }
        let x = span.x;
        let py = span.y as f32 + 0.5;
        self.coverage.apply(&mut self.changes, span, false, |i, a| {
            let px = (x + i as u32) as f32 + 0.5;
            let f = if cached { factors[i] } else { paper.factor(px, py) };
            if fine {
                let density = arc.density(px, f);
                (f64::from(a) + f64::from(u16::MAX - a) * density + 0.5) as u16
            } else {
                a + mul(u16::MAX - a, arc.textured(px, f))
            }
        })
    }

    pub(super) fn present_coverage(
        &mut self,
        surface: &mut impl Surface,
        ink: Color,
        cap: u16,
        [mut x, y]: [u32; 2],
        mut line: &[u16],
        terminal: bool,
    ) {
        let mut current_scan = crate::EMPTY_SCAN;
        let mut prior_scan = crate::EMPTY_SCAN;
        let mut output = crate::EMPTY_SCAN;
        while !line.is_empty() {
            if !self.capture && self.epochs.is_empty() {
                let n = surface.write_blank_coverage(x, y, ink, cap, line);
                if n != 0 {
                    // Preserve even sub-word deposits. Only the display
                    // weight is rounded, never the next packet's baseline.
                    if !terminal { self.coverage.retain_line(x, y, &line[..n]); }
                    line = &line[n..];
                    x += n as u32;
                    continue;
                }
            }
            let pixels = surface.scan(x, y, &mut current_scan);
            let mask = surface.mask(x, y);
            let base = surface
                .scan_baseline(x, y, &mut prior_scan)
                .expect("immutable pickup requires a baseline");
            let mut n = pixels.len().min(base.len()).min(line.len()).min(output.len());
            if let Some(m) = mask {
                n = n.min(m.len());
            }
            assert!(n > 0, "empty brush baseline");
            let span = Span {
                x,
                y,
                pixels: &pixels[..n],
                base,
                mask,
                ink,
                erase: false,
                cap,
            };
            let (first, end) =
                self.coverage
                    .accumulated_into(&mut output[..n], span, terminal, &line[..n]);
            self.flush_row(surface, x, y, first, end, Some(&output[..n]));
            line = &line[n..];
            x += n as u32;
        }
    }
}

#[cfg(test)]
impl Raster {
    pub(crate) fn coverage_bytes(&self) -> (usize, usize) {
        let full = self.pages.values().map(super::Page::bytes).sum();
        let compact = self
            .coverage
            .0
            .values()
            .map(|p| std::mem::size_of_val(p.as_ref()))
            .sum();
        (full, compact)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_live_coverage_updates_every_existing_word_without_growing() {
        let mut c = Coverage(HashMap::with_capacity(448), crate::StrokeMemory::tracked());
        let size = c.0.capacity();
        for i in 0..size {
            assert!(c.grow(i as u32 * SIDE as u32, 0, 1));
        }
        let base = [[31, 43, 57, 11000]; SIDE + 1];
        let ink = [112, 338, 84, 65535];
        let mut dst = Vec::new();
        for start in [0, 2, size - 2] {
            let x = (start * SIDE) as u32;
            assert!(c.grow(x, 0, 913));
            let row = Span { x, y: 0, pixels: &base, base: &base, mask: None,
                ink, erase: false, cap: 65535 };
            let prior = c.0[&(start as u32, 0)].as_ptr();
            assert_eq!(c.apply(&mut dst, row, false, |_, v| v.max(31017)), (0, SIDE + 1));
            assert!(dst.iter().all(|v| *v == over_span(base[0], ink, 31017)));
            assert_eq!(c.0[&(start as u32, 0)].as_ptr(), prior);
            c.retain_line(x, 1, &[61711; SIDE + 1]);
            assert_eq!(c.0.capacity(), size);
            let mut actual = [0; SIDE + 1];
            c.load(x, 1, &mut actual);
            assert_eq!(actual, [61711; SIDE + 1]);
        }
        assert!(c.grow((size * SIDE) as u32, 0, 1));
        assert_eq!(c.0.len(), size + 1);
        assert!(!c.1.refused());
    }

    #[test]
    fn terminal_missing_page_never_grows_a_full_coverage_table() {
        let mut c = Coverage::default();
        c.0.reserve(3);
        let capacity = c.0.capacity();
        for i in 0..capacity {
            c.0.insert((i as u32 + 1, 0), vec![0; SIDE * SIDE].into_boxed_slice());
        }
        let base = [[31, 43, 57, 11000]];
        let ink = [112, 338, 84, 65535];
        let row = Span { x: 0, y: 0, pixels: &base, base: &base, mask: None, ink, erase: false, cap: 65535 };
        let mut dst = Vec::new();
        assert_eq!(c.accumulated(&mut dst, row, true, &[24576]), (0, 1));
        assert_eq!(dst[0], over_span(base[0], ink, 24576));
        assert_eq!(c.0.capacity(), capacity);
        assert_eq!(c.0.len(), capacity);
    }

    #[test]
    fn accumulated_spans_check_hidden_rgb_beyond_the_first_tile() {
        const LEN: usize = 2 * TILE_ROW + 3;
        let mut line = [u16::MAX; LEN];
        for i in [TILE_ROW - 1, TILE_ROW, 2 * TILE_ROW] {
            line[i] = 0;
        }
        let ink = [30, 40, 50, u16::MAX];
        for hidden in [None, Some(TILE_ROW - 1), Some(TILE_ROW), Some(2 * TILE_ROW)] {
            let mut base = [[0; 4]; LEN];
            if let Some(i) = hidden {
                base[i] = [420, 230, 510, 0];
            }
            let mut coverage = Coverage::default();
            let mut pixels = Vec::new();
            let row = Span {
                x: 17,
                y: 33,
                pixels: &base,
                base: &base,
                mask: None,
                ink,
                erase: false,
                cap: 19021,
            };
            assert_eq!(
                coverage.accumulated(&mut pixels, row, false, &line),
                (0, LEN)
            );
            for i in 0..LEN {
                assert_eq!(
                    pixels[i],
                    if line[i] == 0 {
                        base[i]
                    } else {
                        [30, 40, 50, 19021]
                    }
                );
            }
            let mut saved = [0; LEN];
            coverage.load(17, 33, &mut saved);
            assert_eq!(saved, line);
        }
    }
}
