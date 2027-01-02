//! Fold repeated dry deposits in an input packet. The order and precision of
//! every density update are unchanged. The expensive straight-colour blend
//! against the untouched layer only happens for the last result at a pixel.
//! A following packet or a standalone up continues on the usual Deposit pages.

use super::{Page, Projection, Raster, SIDE};
use crate::color::{mul, over_span, unit};
use crate::dynamics::Mark;
use crate::head::{Circle, CircleRow, Head, Paper};
use crate::symmetry::Arm;
use crate::{Brush, Color, Contact, Dab, Surface, Symmetry, TipShape, Tool};

const LIMIT: usize = 64;
const SPAN: u32 = 4096;
// Two adjacent scanline chunks cover a moving, full-width 4096px tip.
// Keep the same 24 KiB maximum for density and texture together.
const EXTENT: u32 = 2 * SPAN;

mod uniform;

// Grouping is optional. Reserve the entire row workspace before clipping
// the prefix. A failed group can then use the ordinary ordered dab path
// without changing the stroke or revoking a completed preview.
#[inline]
pub(super) fn scratch<T>(words: &mut Vec<T>, count: usize) -> bool {
    debug_assert!(words.is_empty());
    #[cfg(test)]
    {
        let n = retirement::DECLINE.get();
        if n != 0 {
            retirement::DECLINE.set(n - 1);
            if n == 1 { return false; }
        }
    }
    words.try_reserve_exact(count).is_ok()
}

/// Only the last *eligible* group of a consumed stroke visits each row
/// exactly once. Earlier groups and the per-dab fallback can loop back.
/// Keep the intersecting prefix until its final read in scanline order.
pub(super) struct TailRows {
    first: u32,
    end: u32,
    bottom: u32,
}

impl TailRows {
    pub(super) fn clip<T>(
        pages: &mut [super::HashMap<super::Key, T>],
        [left, top, right, bottom]: [u32; 4],
    ) -> Option<Self> {
        if pages.iter().all(super::HashMap::is_empty) { return None; }
        #[cfg(test)]
        if retirement::HOLD.get() { return None; }
        let side = SIDE as u32;
        let cols = left / side..right.div_ceil(side);
        let rows = top / side..bottom.div_ceil(side);
        let mut first = cols.end;
        let mut end = cols.start;
        // One pass over the prefix. Bound subsequent removals by the
        // occupied columns even when the last stamp is much wider.
        for map in pages {
            map.retain(|&(x, y), _| {
                if !cols.contains(&x) || !rows.contains(&y) { return false; }
                first = first.min(x);
                end = end.max(x + 1);
                true
            });
        }
        (first < end).then_some(Self { first, end, bottom })
    }

    #[inline]
    pub(super) fn finish<T>(&self, pages: &mut [super::HashMap<super::Key, T>], y: u32) {
        let side = SIDE as u32;
        if y + 1 != self.bottom && !(y + 1).is_multiple_of(side) { return; }
        // Drop the boxed words without growing, shrinking or rebuilding
        // the index. The next band can reuse the released allocations.
        for x in self.first..self.end {
            let key = (x, y / side);
            let bucket = super::bands::bank(key, pages.len());
            pages[bucket].remove(&key);
        }
    }
}

struct Disc {
    circle: Circle,
    bounds: [u32; 4],
}

struct Run<'a> {
    row: CircleRow<'a>,
    x: u32,
    stop: u32,
}

impl Brush {
    /// Cheap preflight before allocating any worker editors. Eligibility is
    /// verified again on the normalized stroke with its real replay state.
    pub fn supports_round_packets(&self, ink: Color) -> bool {
        let b = self;
        // Multi-dab clusters share the original walker's random streams.
        // Only bidirectional scatter is independent of the first tangent.
        // Wide, sparse contacts are better left to individual raster calls.
        let stationary = b.scatter == 0. || (b.scatter_both && b.scatter <= 0.75);
        #[cfg(test)]
        let stationary = stationary && (!crate::tests::measurement::serial_scatter()
            || (b.count == 1 && b.scatter == 0.));
        // A wide textured head projects one extra f32 scanline. Its
        // actual extent is bounded again before allocating either line.
        if !(128.0..=SPAN as f32).contains(&b.size) || b.spacing > 0.35
            || b.shape != TipShape::Round || b.ratio != 1. || b.angle != 0.
            || b.symmetry != Symmetry::None || b.paint_mode != Default::default()
            || b.tip.is_some() || b.dual.is_some() || b.sequence.is_some() || b.paper.is_some()
            || b.grain != 0. || b.head_depth != 0. || b.uses_liquid() || b.sample_lower
            || !stationary || b.airbrush_hz != 0.
            || b.tilt || b.projection || b.follow_direction || b.follow_initial || b.follow_azimuth
            || b.rotation != 0. || b.fixed_angle.is_some() || b.start_angle_jitter != 0.
            || b.angle_jitter != 0. || b.background_mix != 0. || b.temperature != 0.
            || b.purity != 0. || b.hue_shift != 0. || b.hue_jitter != 0.
            || b.saturation_jitter != 0. || b.value_jitter != 0. || b.start_hue_jitter != 0.
            || b.start_saturation_jitter != 0. || b.start_value_jitter != 0.
            || b.controls != Default::default() || b.dynamics != Default::default()
            || b.needs_length() || b.dynamic_ceiling() || b.continuous(Tool::Brush)
        {
            return false;
        }
        let cap = mul(unit(b.opacity), ink[3]);
        // Fine contacts always accumulate density against the original,
        // even at full opacity. Standard contacts at full opacity composite
        // directly after every impression and must keep that rounding.
        cap != 0 && (cap != u16::MAX || b.contact == Contact::Fine)
    }
}

impl Raster {
    #[cfg(test)]
    pub(crate) fn deposit_pages(&self) -> usize {
        self.pages.len()
    }

    #[cfg(test)]
    pub(crate) fn paper_rows(&self) -> usize {
        self.paper.ready_rows()
    }

    pub(crate) fn can_batch(&self, b: &Brush, ink: Color) -> bool {
        !self.scalar && !self.capture && self.epochs.is_empty() && b.supports_round_packets(ink)
    }

    pub(crate) fn packet(&mut self, surface: &mut impl Surface, b: &Brush, ink: Color,
        seed: u64, dabs: &[Dab], terminal: bool)
    {
        if !dabs.is_empty() { self.opening_live = None; }
        let [w,h] = surface.size();
        let make = |dab| Mark::fixed(dab, seed);
        let prepare = |dab| Head::new(b, make(dab), false, Arm::Original, [w,h]);
        let cap = mul(unit(b.opacity), ink[3]);
        let compact = surface.immutable_pickup();
        for (index, group) in dabs.chunks(LIMIT).enumerate() {
            // Only the last group of a consumed stroke can omit persistence.
            // Dense, long segments may need several groups for one release.
            let last = terminal && index + 1 == dabs.len().div_ceil(LIMIT);
            let mut discs = Vec::new();
            let mut bounds = [w, h, 0, 0];
            let mut visits = 0u64;
            let minimum = if last && compact && b.size >= 256. { 1 } else { 2 };
            let can_group = group.len() >= minimum && scratch(&mut discs, group.len());
            let ok = can_group && group.iter().copied().all(|dab| {
                if dab.color != ink || dab.texture != group[0].texture { return false; }
                let head = prepare(dab);
                let Some(circle) = head.circle(dab.flow, true) else { return false; };
                let rect @ [l,t,r,bottom] = head.bounds(w,h);
                if l < r && t < bottom {
                    bounds[0] = bounds[0].min(l);
                    bounds[1] = bounds[1].min(t);
                    bounds[2] = bounds[2].max(r);
                    bounds[3] = bounds[3].max(bottom);
                    visits += u64::from(r-l) * u64::from(bottom-t);
                    discs.push(Disc { circle, bounds: rect });
                }
                true
            });
            let [left,top,right,bottom] = bounds;
            let width = right.saturating_sub(left);
            let height = bottom.saturating_sub(top);
            // Bound both work and scratch on scattered or far-off-page
            // input. Only an eligible last group can consume one disc.
            let first = ok.then(|| prepare(group[0]));
            let paper = first.as_ref().and_then(Head::texture);
            let span = width.min(SPAN) as usize;
            let mut alpha = Vec::new();
            let mut factors = Vec::new();
            let mut runs = Vec::new();
            if !ok || discs.len() < minimum || width > EXTENT || height > EXTENT
                || u64::from(width) * u64::from(height) > visits * 2
                || !scratch(&mut runs, discs.len()) || !scratch(&mut alpha, span)
                || (paper.is_some() && !scratch(&mut factors, span))
            {
                drop((runs, alpha, factors, discs));
                for &dab in group {
                    // can_batch rejects tilt-dependent controls and paper.
                    self.draw_at(surface, Tool::Brush, b, Projection {
                        mark: make(dab), prior: None, arm: Arm::Original, index: 0,
                        overlaps: 0, all: &[], crop: None,
                    }, [0.; 2]);
                }
                continue;
            }
            #[cfg(test)]
            if width > SPAN || height > SPAN {
                crate::tests::measurement::WIDE_PACKETS.with(|v| v.set(v.get() + 1));
            }
            alpha.resize(span, 0_u16);
            if paper.is_some() { factors.resize(span, 1.); }
            let fine = b.contact == Contact::Fine;
            let prior = if compact { !self.coverage.is_empty() } else { !self.pages.is_empty() };
            let tail = if !last || !prior {
                None
            } else if compact {
                TailRows::clip(std::slice::from_mut(&mut self.coverage.0), bounds)
            } else {
                TailRows::clip(self.pages.maps_mut(), bounds)
            };
            let read_only = last && prior;
            #[cfg(test)]
            let read_only = read_only && !crate::tests::measurement::fill_terminal_cache();
            for y in top..bottom {
                runs.clear();
                let (mut x, mut stop) = (right, left);
                for disc in &discs {
                    let [l,t,r,bottom] = disc.bounds;
                    if y < t || y >= bottom { continue; }
                    let row = disc.circle.row(y);
                    let (lo, hi) = row.clip(l, r);
                    if lo >= hi { continue; }
                    x = x.min(lo);
                    stop = stop.max(hi);
                    runs.push(Run { row, x:lo, stop:hi });
                }
                // Single contacts and grouped packets must select exactly
                // the same owner. Bound before projecting paper so that a
                // second worker never duplicates the expensive sample.
                let mut next = x;
                while next < stop {
                    let x = next;
                    next = stop.min(x.saturating_add(SPAN));
                    if let Some((edge, odd)) = self.partition {
                        let cell = x / edge;
                        next = next.min((cell + 1).saturating_mul(edge));
                        if (((cell ^ (y / edge)) & 1) != 0) != odd {
                            continue;
                        }
                    }
                    let line = &mut alpha[..(next-x) as usize];
                    line.fill(0);
                    if prior {
                        if compact { self.coverage.load(x, y, line); }
                        else { self.load(x, y, line); }
                    }
                    if let Some(texture) = paper {
                        let projected = &mut factors[..line.len()];
                        if (last && !prior) || b.size > 960. {
                            // A wide footprint would recycle the bounded tile cache
                            // before its next reader. Project only this exact span.
                            texture.factor_row(&mut self.paper.repeat, x, y, projected);
                        } else if read_only {
                            self.project_tail(texture, x, y, projected);
                        } else {
                            self.project(texture, x, y, projected);
                        }
                    }
                    if fine {
                        accumulate::<true>(&runs, x, line, &factors, |r, p, f, a| {
                            let amount = r.density(p, f);
                            (f64::from(a) + f64::from(u16::MAX-a) * amount + 0.5) as u16
                        });
                    } else {
                        accumulate::<false>(&runs, x, line, &factors, |r, p, f, a| {
                            a + mul(u16::MAX-a, r.textured(p, f))
                        });
                    }
                    if compact && (!last || prior) {
                        self.present_coverage(surface, ink, cap, [x, y], line, last);
                    } else if last {
                        self.seal_row(surface, ink, cap, x, y, line, prior);
                    } else {
                        self.present(surface, ink, cap, x, y, line);
                    }
                }
                // Empty rows and checkerboard gaps still end a band.
                if let Some(rows) = &tail {
                    if compact { rows.finish(std::slice::from_mut(&mut self.coverage.0), y); }
                    else { rows.finish(self.pages.maps_mut(), y); }
                }
                if last { surface.finish_scanline(y); }
            }
            if last { surface.finish_terminal_band(bottom); }
        }
    }

    /// Retain coverage from earlier packets, including a worker-confirmed
    /// prefix drawn by the one-point path.
    fn load(&self, mut x: u32, y: u32, mut line: &mut [u16]) {
        while !line.is_empty() {
            let key = (x / SIDE as u32, y / SIDE as u32);
            let column = x as usize % SIDE;
            let n = line.len().min(SIDE-column);
            if let Some(page) = self.pages.get(&key) {
                let pos = y as usize % SIDE * SIDE + column;
                for (alpha, deposit) in line[..n].iter_mut().zip(&page.data[pos..pos+n]) {
                    *alpha = deposit.paint[3];
                }
            }
            x += n as u32;
            line = &mut line[n..];
        }
    }

    fn project_tail(&mut self, texture: &Paper<'_>, mut x: u32, y: u32, mut factors: &mut [f32]) {
        while !factors.is_empty() {
            let key = (x / SIDE as u32, y / SIDE as u32);
            let column = x as usize % SIDE;
            let n = factors.len().min(SIDE-column);
            if let Some(samples) = self.paper.cached_row(key, y) {
                for (dst, &src) in factors[..n].iter_mut().zip(&samples[column..column+n]) {
                    *dst = texture.modulate(src);
                }
            } else {
                texture.factor_row(&mut self.paper.repeat, x, y, &mut factors[..n]);
            }
            x += n as u32;
            factors = &mut factors[n..];
        }
    }

    pub(super) fn project(&mut self, texture: &Paper<'_>, mut x: u32, y: u32, mut factors: &mut [f32]) {
        while !factors.is_empty() {
            let key = (x / SIDE as u32, y / SIDE as u32);
            let column = x as usize % SIDE;
            let n = factors.len().min(SIDE-column);
            let samples = self.paper.row(texture, key, y);
            for (dst, &src) in factors[..n].iter_mut().zip(&samples[column..column+n]) {
                *dst = texture.modulate(src);
            }
            x += n as u32;
            factors = &mut factors[n..];
        }
    }

    /// A confirmed prefix already occupies the visible pixels. At those
    /// positions the final density must still be applied to its saved
    /// original, even across a tile or chunk boundary. With no prefix the
    /// layer itself is the original and this is one pass per surface span.
    fn seal_row(&mut self, surface: &mut impl Surface, ink: Color, cap: u16,
        mut x: u32, y: u32, mut line: &[u16], prior: bool)
    {
        let mut current_scan = crate::EMPTY_SCAN;
        let mut output = crate::EMPTY_SCAN;
        while !line.is_empty() {
            let pixels = surface.scan(x, y, &mut current_scan);
            let mask = surface.mask(x, y);
            let mut n = pixels.len().min(line.len()).min(output.len());
            if let Some(m) = mask { n = n.min(m.len()); }
            assert!(n > 0, "empty terminal row");
            output[..n].copy_from_slice(&pixels[..n]);
            let (mut first, mut end) = (n, 0);
            let mut start = 0;
            while start < n {
                let (stop, prefix) = if prior {
                    let at = x + start as u32;
                    let key = (at / SIDE as u32, y / SIDE as u32);
                    let col = at as usize % SIDE;
                    let stop = (start + SIDE - col).min(n);
                    let pos = (y as usize % SIDE) * SIDE + col;
                    let saved = self.pages.get(&key).map(|p| &p.data[pos..pos + stop - start]);
                    (stop, saved)
                } else {
                    (n, None)
                };
                for i in start..stop {
                    let alpha = line[i];
                    if alpha == 0 { continue; }
                    let mut original = pixels[i];
                    if let Some(saved) = prefix {
                        let d = &saved[i - start];
                        if alpha == d.paint[3] { continue; }
                        if d.paint[3] != 0 { original = d.original; }
                    }
                    let limit = mask.map_or(cap, |values| mul(cap, values[i]));
                    if limit == 0 { continue; }
                    let target = over_span(original, ink, mul(limit, alpha));
                    if target != pixels[i] {
                        output[i] = target;
                        first = first.min(i);
                        end = i + 1;
                    }
                }
                start = stop;
            }
            self.flush_row(surface, x, y, first, end, Some(&output[..n]));
            line = &line[n..];
            x += n as u32;
        }
    }

    fn present(&mut self, surface: &mut impl Surface, ink: Color, cap: u16, mut x: u32, y: u32, mut line: &[u16]) {
        let mut current_scan = crate::EMPTY_SCAN;
        let mut output = crate::EMPTY_SCAN;
        while !line.is_empty() {
            let pixels = surface.scan(x, y, &mut current_scan);
            let mask = surface.mask(x, y);
            let mut n = pixels.len().min(line.len()).min(output.len());
            if let Some(m) = mask { n = n.min(m.len()); }
            assert!(n > 0, "empty packet row");
            output[..n].copy_from_slice(&pixels[..n]);
            let (mut first, mut end) = (n, 0);
            let mut start = 0;
            while start < n {
                let at = x + start as u32;
                let key = (at / SIDE as u32, y / SIDE as u32);
                let col = at as usize % SIDE;
                let stop = (start + SIDE - col).min(n);
                if line[start..stop].iter().any(|&v| v != 0) {
                    let Some(page) = Page::prepare(&mut self.pages, key, &self.memory, false, false, None) else { return; };
                    let offset = (y as usize % SIDE) * SIDE + col;
                    let deposits = &mut page.data[offset..offset + stop-start];
                    for (j,d) in deposits.iter_mut().enumerate() {
                        let i = start + j;
                        let alpha = line[i];
                        if alpha == d.paint[3] { continue; }
                        let limit = mask.map_or(cap, |values| mul(cap, values[i]));
                        if limit == 0 { continue; }
                        if d.paint[3] == 0 { d.original = pixels[i]; }
                        d.paint = [ink[0], ink[1], ink[2], alpha];
                        let target = over_span(d.original, ink, mul(limit, alpha));
                        if target != pixels[i] {
                            output[i] = target;
                            first = first.min(i);
                            end = i + 1;
                        }
                    }
                }
                start = stop;
            }
            self.flush_row(surface, x, y, first, end, Some(&output[..n]));
            line = &line[n..];
            x += n as u32;
        }
    }
}

/// The same A16 update for a standalone impression and a packet. Keep
/// the flat interior on its constant-density kernel, even at high hardness.
pub(super) fn soft_row(row: &CircleRow<'_>, x: u32, line: &mut [u16]) {
    if let Some((first, stop, area, flow)) = row.uniform_core(x, line.len()) {
        row.add_fringe(x, &mut line[..first]);
        uniform::fill::<true>(&mut line[first..stop], &[], area, flow);
        row.add_fringe(x + stop as u32, &mut line[stop..]);
    } else {
        row.add_fringe(x, line);
    }
}

/// Process a stationary sheet without quantizing the grain before flow.
/// A wide interior has constant area but still has a different factor per pixel.
pub(super) fn textured_row<const FINE: bool>(
    row: &CircleRow<'_>, x: u32, line: &mut [u16], factors: &[f32],
) {
    if let Some((first, stop, area, flow)) = row.uniform_core(x, line.len()) {
        if first != 0 {
            row.texture_fringe::<FINE>(x, &mut line[..first], &factors[..first]);
        }
        uniform::fill::<FINE>(&mut line[first..stop], &factors[first..stop], area, flow);
        if stop != line.len() {
            row.texture_fringe::<FINE>(x + stop as u32, &mut line[stop..], &factors[stop..]);
        }
    } else {
        row.texture_fringe::<FINE>(x, line, factors);
    }
}

#[inline]
fn accumulate<const FINE: bool>(runs: &[Run<'_>], left: u32, line: &mut [u16], factors: &[f32],
    add: impl Fn(&CircleRow<'_>, f32, f32, u16) -> u16)
{
    #[cfg(test)]
    let use_core = !crate::tests::measurement::scalar_packet_core();
    #[cfg(not(test))]
    let use_core = true;
    for run in runs {
        let start = run.x.max(left);
        let end = run.stop.min(left + line.len() as u32);
        if start >= end { continue; }
        let range = (start - left) as usize..(end - left) as usize;
        let density = &mut line[range.clone()];
        if use_core && !factors.is_empty() && density.len() >= 32 {
            textured_row::<FINE>(&run.row, start, density, &factors[range]);
            continue;
        }
        if use_core && FINE && factors.is_empty() && run.row.soft_span(density.len()) {
            soft_row(&run.row, start, density);
            continue;
        }
        if use_core && let Some((first, stop, area, flow)) = run.row.uniform_core(start, density.len()) {
            let texture = if factors.is_empty() { &[][..] } else { &factors[range] };
            for i in (0..first).chain(stop..density.len()) {
                let f = texture.get(i).copied().unwrap_or(1.);
                density[i] = add(&run.row, start as f32 + i as f32 + 0.5, f, density[i]);
            }
            let sheet = if texture.is_empty() { texture } else { &texture[first..stop] };
            uniform::fill::<FINE>(&mut density[first..stop], sheet, area, flow);
            continue;
        }
        if factors.is_empty() {
            for (i, a) in density.iter_mut().enumerate() {
                *a = add(&run.row, start as f32 + i as f32 + 0.5, 1., *a);
            }
        } else {
            for (i, (a, &factor)) in density.iter_mut().zip(&factors[range]).enumerate() {
                *a = add(&run.row, start as f32 + i as f32 + 0.5, factor, *a);
            }
        }
    }
}

#[cfg(test)]
mod retirement {
    use super::*;
    use crate::{InkPoint, PreviewSampler, Texture};
    use std::{cell::Cell, sync::Arc, time::Instant};

    thread_local! {
        pub(super) static HOLD: Cell<bool> = const { Cell::new(false) };
        pub(super) static DECLINE: Cell<usize> = const { Cell::new(0) };
    }

    #[test]
    fn clip_complete_and_partial_bands_without_losing_the_last_read() {
        let mut pages = super::super::HashMap::new();
        for y in 0..6 {
            for x in 0..7 { pages.insert((x, y), true); }
        }
        let side = SIDE as u32;
        let bounds = [2 * side + 3, side + 1, 5 * side, 3 * side + 1];
        let tail = TailRows::clip(std::slice::from_mut(&mut pages), bounds).unwrap();
        assert_eq!(pages.len(), 9);
        for y in bounds[1]..bounds[3] {
            for x in 2..5 { assert!(pages.contains_key(&(x, y / side))); }
            tail.finish(std::slice::from_mut(&mut pages), y);
            if (y + 1).is_multiple_of(side) { assert_eq!(pages.len(), 3 * (3 - y / side) as usize); }
        }
        assert!(pages.is_empty());
    }

    // Simulate a pinned display prefix. Each changed row of the final
    // picture must detach while the previous version remains readable.
    struct Rows {
        base: Arc<[Color]>,
        lines: Vec<Arc<[Color]>>,
        max_write: usize,
        immutable: bool,
        last_scan: Option<u32>,
        bottom: Option<u32>,
    }
    impl Surface for Rows {
        fn size(&self) -> [u32; 2] { [self.base.len() as u32, self.lines.len() as u32] }
        fn row(&self, x: u32, y: u32) -> &[Color] {
            &self.lines[y as usize][x as usize..]
        }
        fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
            let dst = &mut Arc::make_mut(&mut self.lines[y as usize])[x as usize..];
            let n = dst.len().min(self.max_write);
            &mut dst[..n]
        }
        fn immutable_pickup(&self) -> bool { self.immutable }
        fn unmasked_layer(&self) -> bool { true }
        fn finish_scanline(&mut self, y: u32) {
            assert!(self.bottom.is_none());
            self.last_scan = Some(y);
        }
        fn finish_terminal_band(&mut self, bottom: u32) {
            assert_eq!(self.last_scan.map(|y| y + 1), Some(bottom));
            assert!(self.bottom.replace(bottom).is_none());
        }
        fn baseline_row(&self, x: u32, _: u32) -> Option<&[Color]> {
            self.immutable.then(|| &self.base[x as usize..])
        }
    }

    const INK: Color = [2759, 52184, 32905, 51421];

    fn paint(kind: &str, hold: bool, edge: usize, count: usize) -> Rows {
        draw(kind, hold, edge, count, 0)
    }

    fn draw(kind: &str, hold: bool, edge: usize, count: usize, decline: usize) -> Rows {
        draw_writes(kind, hold, edge, count, decline, usize::MAX)
    }

    fn draw_writes(kind: &str, hold: bool, edge: usize, count: usize,
                   decline: usize, max_write: usize) -> Rows {
        let base: Arc<[Color]> = vec![[341, 1179, 9326, 21863]; edge].into();
        let mut dst = Rows {
            lines: vec![base.clone(); edge], base, max_write, immutable: kind != "full",
            last_scan: None, bottom: None,
        };
        let mut brush = Brush {
            size: edge as f32, opacity: 0.76, flow: 0.52, hardness: 0.64,
            spacing: 0.085, stabilization: 0., ..Brush::studio_default(Tool::Brush)
        };
        if kind == "texture" {
            brush.texture = Texture::new(5, 7, (0..35u16).map(|i| i * 1757).collect());
            brush.texture_strength = 0.8;
            brush.texture_angle = 0.43;
        }
        let color = kind == "color";
        if color {
            let texels = (0..15u16).map(|i| [i * 2953, 32118 - i * 2129, i, 47192]).collect();
            brush.tip = Some(Texture::colored(3, 5, texels).unwrap());
            brush.ratio = 0.82;
            brush.angle = 0.43;
        }
        let brush = brush.normalized().for_precision(true);
        let mut raster = Raster::default();
        assert!(if color { raster.can_coat(&brush, INK) } else { raster.can_batch(&brush, INK) });
        let mut pen = PreviewSampler::new(brush.clone(), Tool::Brush, INK, 923, dst.size());
        let mut stamps = Vec::new();
        let e = edge as f32;
        pen.push_into(InkPoint::new(e * 0.5, e * 0.5, 1., 10), &mut stamps);
        let at = |x: f32, y: f32| Dab {
            x: e * x, y: e * y, radius: e * 0.48, flow: 0.073, ..stamps[0]
        };
        let run = |r: &mut Raster, s: &mut Rows, d: &[Dab], last| {
            if color { r.coated_packet(s, &brush, INK, 923, d, last); }
            else { r.packet(s, &brush, INK, 923, d, last); }
        };
        run(&mut raster, &mut dst, &[at(0.31, 0.38), at(0.43, 0.5)], false);
        assert!(dst.last_scan.is_none() && dst.bottom.is_none());
        let prefix = dst.lines.clone();
        let bytes = |r: &Raster| { let (a, b) = r.coverage_bytes(); a + b };
        let initial = bytes(&raster);
        assert!(initial > 0);
        let tail: Vec<_> = (0..count).map(|i| if i % 2 == 0 {
            at(0.50, 0.54)
        } else {
            at(0.56, 0.47)
        }).collect();
        DECLINE.set(decline);
        HOLD.set(hold);
        let start = Instant::now();
        run(&mut raster, &mut dst, &tail, true);
        let us = start.elapsed().as_micros();
        HOLD.set(false);
        assert_eq!(DECLINE.replace(0), 0);
        assert_eq!(dst.bottom.is_some(), decline == 0);
        assert!(dst.lines != prefix);
        if max_write != usize::MAX {
            assert_eq!(raster.changes.capacity(), 0, "{kind}");
        }
        let final_bytes = bytes(&raster);
        assert_eq!(final_bytes == 0, !hold && decline == 0);
        if edge >= 1024 {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut digest = DefaultHasher::new();
            dst.lines.hash(&mut digest);
            let status = std::fs::read_to_string("/proc/self/status").unwrap();
            let peak: usize = status.lines().find_map(|s| s.strip_prefix("VmHWM:")?
                .split_whitespace().next()?.parse().ok()).unwrap();
            println!("terminal_pages {kind} {hold} {initial} {final_bytes} {peak} {us} {}", digest.finish());
        }
        dst
    }

    #[test]
    fn bounded_packet_rows_keep_every_pixel_when_writes_split_inside_a_page() {
        for kind in ["full", "a16", "texture", "color"] {
            let reference = paint(kind, false, 271, 5);
            let split = draw_writes(kind, false, 271, 5, 0, 7);
            assert!(split.lines == reference.lines, "{kind}");
            assert_eq!(split.bottom, reference.bottom);
        }
    }

    #[test]
    fn each_refused_group_buffer_preserves_the_entire_existing_prefix() {
        for (kind, allocations) in [("full", 3), ("a16", 3), ("texture", 4), ("color", 2)] {
            let grouped = paint(kind, false, 161, 5);
            for index in 1..=allocations {
                let ungrouped = draw(kind, false, 161, 5, index);
                assert!(grouped.lines == ungrouped.lines, "{kind} buffer {index}");
            }
        }
    }

    #[test]
    fn only_the_consumed_group_can_release_prefix_pages() {
        for kind in ["full", "a16", "color"] {
            // Cross both group limits (48 and 64) with a repeated
            // footprint. The final group still needs the previous one.
            let before = paint(kind, true, 133, 67);
            let after = paint(kind, false, 133, 67);
            assert!(before.lines == after.lines, "{kind}");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run each peak replay in a separate Linux process"]
    fn terminal_page_peak() {
        let kind = std::env::var("MD_TEST_TAIL_KIND").unwrap_or_else(|_| "color".into());
        assert!(matches!(kind.as_str(), "full" | "a16" | "color"));
        paint(&kind, std::env::var_os("MD_TEST_TAIL_HOLD").is_some(), 2048, 3);
    }
}
