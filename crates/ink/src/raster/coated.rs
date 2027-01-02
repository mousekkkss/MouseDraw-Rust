//! Folding dry contacts with a stable paper or rectangular tip.
//! Every mark is visited in path order and rounded at the original stage.
//! Only the projection onto the immutable base waits for the packet end.
use super::{Brush, Color, Dab, Deposit, Head, Page, Projection, Raster, SIDE, Surface, Tool};
use crate::{
    Contact, PaintMode, Symmetry, TipShape, color::{mul, over_span, unit},
    dynamics::Mark, head::{CircleRow, ImageRow}, symmetry::Arm,
};

mod opening;
mod quad;
#[cfg(test)]
mod fixed;
#[cfg(feature = "heap-trace")]
mod timing;
#[cfg(test)]
thread_local! {
    pub(in crate::raster) static JOINED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(in crate::raster) static RECORDED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(in crate::raster) static FRESH_STANDARD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(in crate::raster) static SEEDED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(in crate::raster) static FIRST_ROOM: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}
pub(super) use opening::Opening;
pub use opening::MultiplyMask;

const CHUNK: usize = 48;
const WIDTH: usize = 128;

impl Brush {
    /// Shared by the rasterizer and the packet scheduler. A compatible
    /// brush is necessary but cannot override destination or pen limits.
    #[doc(hidden)]
    pub fn supports_coated_packets(&self, ink: Color) -> bool {
        let b = self;
        let image = b.tip.is_some();
        if !(128.0..=4096.).contains(&b.size) || b.spacing > 0.35
            || !image && (!b.paper_enabled() || b.shape != TipShape::Round
                || b.ratio != 1. || b.angle != 0. || b.paint_mode != PaintMode::default())
            || b.symmetry != Symmetry::None || b.dual.is_some() || b.sequence.is_some()
            || b.grain != 0. || b.head_depth != 0. || b.uses_liquid() || b.sample_lower
            || b.count != 1 || b.scatter != 0. || b.airbrush_hz != 0.
            || b.tilt || b.projection || b.follow_direction || b.follow_initial || b.follow_azimuth
            || b.rotation != 0. || b.fixed_angle.is_some() || b.start_angle_jitter != 0.
            || b.angle_jitter != 0. || b.background_mix != 0. || b.temperature != 0.
            || b.purity != 0. || b.hue_shift != 0. || b.hue_jitter != 0.
            || b.saturation_jitter != 0. || b.value_jitter != 0. || b.start_hue_jitter != 0.
            || b.start_saturation_jitter != 0. || b.start_value_jitter != 0.
            || b.controls != Default::default() || b.dynamics != Default::default()
            || b.needs_length() || b.continuous(Tool::Brush)
        {
            return false;
        }
        // Standard, uncapped source-over composites after each dab.
        // Only admit strokes already using immutable pigment pages.
        mul(unit(b.opacity), ink[3]) != 0 && (b.dynamic_ceiling()
            || b.contact == Contact::Fine || b.paint_mode != PaintMode::default()
            || unit(b.opacity) != u16::MAX)
    }
}

enum Stamp<'a> {
    Image(ImageRow<'a>),
    Round(CircleRow<'a>),
}

struct Run<'a> {
    stamp: Stamp<'a>,
    dab: &'a Dab,
    left: u32,
    right: u32,
}

struct Line<const N: usize> {
    paint: [Color; N],
    peak: [u16; N],
    touched: [bool; N],
    sheet: [f32; N],
}

impl<const N: usize> Line<N> {
    // Select the transfer once per span. The original high precision
    // deposit and per-pixel ceiling are rounded before either transfer.
    #[inline]
    fn project(&self, output: &mut [Color], cap: u16, peak: bool,
               blend: impl Fn(usize, Color, u16) -> Color) -> (usize, usize) {
        let mut first = output.len();
        let mut limit = 0;
        for (i, dst) in output.iter_mut().enumerate() {
            if !self.touched[i] { continue; }
            let pigment = self.paint[i];
            let ceiling = if peak { mul(cap, self.peak[i]) } else { cap };
            let value = blend(i, pigment, mul(pigment[3], ceiling));
            if *dst != value {
                *dst = value;
                first = first.min(i);
                limit = i + 1;
            }
        }
        (first, limit)
    }

    // No intermediate blend over a layer. A later stamp in this packet
    // depends only on accumulated pigment and the highest local ceiling.
    #[inline]
    fn ink<const FINE: bool, const COLOR: bool>(&mut self, i: usize, c: Color, word: u16, density: f64) {
        let mut paint = self.paint[i];
        if COLOR {
            if FINE {
                let mut d = Deposit { original: [0; 4], paint };
                d.add_density([0; 4], c, density);
                paint = d.paint;
            } else if paint[..3] == c[..3] {
                paint[3] += mul(u16::MAX - paint[3], word);
            } else {
                // Unlocked straight RGB accumulation can share the exact
                // reciprocal across all three numerators.
                paint = over_span(paint, c, word);
            }
        } else {
            let a = paint[3];
            paint = c;
            paint[3] = if FINE {
                let before = f64::from(a);
                (before + (65535. - before) * density + 0.5) as u16
            } else {
                a + mul(u16::MAX - a, word)
            };
        }
        self.paint[i] = paint;
        self.touched[i] = true;
    }

    #[inline]
    fn image<const FINE: bool, const PEAK: bool, const COLOR: bool, const INNER: bool, const CELL: bool>(
        &mut self, row: &ImageRow<'_>, dab: &Dab, x: u32, indices: std::ops::Range<usize>,
        material: bool, per_tip: bool,
    ) {
        let mut cell = crate::texture::cells::Cell::EMPTY;
        let mut at = indices.start;
        let group = if COLOR { CELL && !per_tip } else { indices.len() >= 24 };
        if INNER && group && row.adjacent_samples() {
            if dab.flow == 0. { return; }
            while indices.end - at >= 4 {
                let samples = if COLOR {
                    #[cfg(test)]
                    crate::tests::measurement::RGB_GROUPS.with(|v| v.set(v.get() + 1));
                    row.color_group(x + at as u32, dab.color, &mut cell)
                } else {
                    #[cfg(test)]
                    crate::tests::measurement::MASK_GROUPS.with(|v| v.set(v.get() + 1));
                    row.mask_group(x + at as u32).map(|amount| (amount, dab.color))
                };
                if FINE && PEAK
                    && self.fine_group::<COLOR>(at, samples, dab.flow, dab.ceiling, material, per_tip)
                {
                    at += 4;
                    continue;
                }
                for (lane, (amount, ink)) in samples.into_iter().enumerate() {
                    let i = at + lane;
                    let coverage = if !COLOR && per_tip { amount * self.sheet[i] } else { amount };
                    // A fine deposit may change a local ceiling even if
                    // the equivalent word would round down to zero.
                    let word = if FINE && PEAK {
                        if coverage == 0. { continue; }
                        0
                    } else {
                        let w = unit(coverage * dab.flow);
                        if w == 0 { continue; }
                        w
                    };
                    if PEAK {
                        let factor = if material { self.sheet[i] } else { 1. };
                        self.peak[i] = self.peak[i].max(unit(dab.ceiling * factor));
                    }
                    self.ink::<FINE, COLOR>(i, ink, word, f64::from(coverage) * f64::from(dab.flow));
                }
                at += 4;
            }
        }
        for i in at..indices.end {
            let px = (x + i as u32) as f32 + 0.5;
            let factor = if per_tip { self.sheet[i] } else { 1. };
            let (word, coverage, ink) = row.coated::<FINE, PEAK, COLOR, INNER, CELL>(
                px, dab.flow, dab.color, factor, &mut cell);
            if if FINE { coverage == 0. || dab.flow == 0. } else { word == 0 } {
                continue;
            }
            if PEAK {
                let factor = if material { self.sheet[i] } else { 1. };
                self.peak[i] = self.peak[i].max(unit(dab.ceiling * factor));
            }
            self.ink::<FINE, COLOR>(i, ink, word, f64::from(coverage) * f64::from(dab.flow));
        }
    }

    fn merge<const FINE: bool, const PEAK: bool, const COLOR: bool>(
        &mut self, runs: &[Run<'_>], x: u32, n: usize, material: bool, per_tip: bool,
    ) {
        for run in runs {
            let a = run.left.max(x);
            let b = run.right.min(x + n as u32);
            if a >= b { continue; }
            let dab = run.dab;
            let indices = (a - x) as usize..(b - x) as usize;
            match &run.stamp {
                Stamp::Image(row) => {
                    if row.interior(a, b) {
                        #[cfg(test)]
                        crate::tests::measurement::INTERIOR.with(|v| v.set(v.get() + indices.len()));
                        if COLOR && indices.len() >= 24 && row.repeats_color() {
                            self.image::<FINE, PEAK, true, true, true>(row, dab, x, indices, material, per_tip);
                        } else {
                            self.image::<FINE, PEAK, COLOR, true, false>(row, dab, x, indices, material, per_tip);
                        }
                    } else {
                        self.image::<FINE, PEAK, COLOR, false, false>(row, dab, x, indices, material, per_tip);
                    }
                }
                Stamp::Round(row) => {
                    for i in indices {
                        let px = (x + i as u32) as f32 + 0.5;
                        if FINE {
                            let density = row.material_density(px);
                            if density == 0. { continue; }
                            self.ink::<true, false>(i, dab.color, 0, density);
                        } else {
                            let word = row.textured(px, 1.);
                            if word == 0 { continue; }
                            self.ink::<false, false>(i, dab.color, word, 0.);
                        }
                        self.peak[i] = self.peak[i].max(unit(dab.ceiling * self.sheet[i]));
                    }
                }
            }
        }
    }

    fn apply(&mut self, runs: &[Run<'_>], x: u32, n: usize, material: bool, per_tip: bool,
             fine: bool, peak: bool, color: bool) {
        macro_rules! merge {
            ($fine:literal, $peak:literal) => {
                if color {
                    self.merge::<$fine, $peak, true>(runs, x, n, material, per_tip)
                } else {
                    self.merge::<$fine, $peak, false>(runs, x, n, material, per_tip)
                }
            };
        }
        match (fine, peak) {
            (false, false) => merge!(false, false),
            (false, true) => merge!(false, true),
            (true, false) => merge!(true, false),
            (true, true) => merge!(true, true),
        }
    }
}

impl Raster {
    pub(crate) fn can_coat(&self, b: &Brush, ink: Color) -> bool {
        !self.scalar && !self.capture && self.epochs.is_empty() && b.supports_coated_packets(ink)
    }

    pub(crate) fn coated_packet(&mut self, surface: &mut impl Surface, b: &Brush, ink: Color,
                                seed: u64, dabs: &[Dab], terminal: bool) {
        let [w, h] = surface.size();
        let cap = mul(unit(b.opacity), ink[3]);
        let peak = b.dynamic_ceiling();
        let fine = b.contact == Contact::Fine;
        let color = b.tip.as_ref().is_some_and(|tip| tip.rgb().is_some());
        let custom = b.paint_mode != PaintMode::default();
        let fixed = if custom && !color { super::bitmap_multiply::Fixed::bitmap(b, ink) } else { None };
        #[cfg(feature = "heap-trace")]
        let footprint = super::bitmap_trace::Trace::new(b, ink, self.partition, Some(terminal));
        let recover = !color && custom && surface.recover_multiply()
            && b.ink_mode() == PaintMode::Color(crate::blend::Blend::Multiply)
            && b.pigment_strength() == 1.;
        use super::published::EDGE;
        let publish = (color || self.shared_material) && !custom && b.size >= 1024.
            && self.partition.is_none()
            && surface.share_coats() && surface.immutable_pickup() && surface.unmasked_layer();
        #[cfg(feature = "heap-trace")]
        let mut cost = timing::Timing::new(b.size >= 1024. && color && !dabs.is_empty(), terminal, publish);
        let first_rgb = std::mem::take(&mut self.opening_replay) && publish && !terminal
            && dabs.len() == 1 && self.pages.is_empty() && peak
            && (fine || color && b.size == 4096. && b.contact == Contact::Standard);
        let replay = first_rgb && b.size >= 2048.;
        // Just one new motion dab after a recoverable down. If the
        // address space is tight, its untouched blocks may be replayed
        // independently. Keep the normal deposit for all overlaps.
        let pressure = self.opening_live.is_some() && b.size >= 2048. && publish && !terminal && !replay
            && (1..Opening::LIMIT).contains(&dabs.len())
            && peak && fine && self.tight_motion(b.size >= 4096.);
        let extend = pressure && dabs.len() == 1;
        let prior = if !dabs.is_empty() { self.opening_live.take() } else { None };
        // A 128px checkerboard assigns a complete Multiply table and
        // all sixteen of its 32px blocks to the same writer. Clip spans
        // before recording any block and keep absolute stamp coordinates.
        // Each half must pass both pressure checks independently.
        let whole_weights = self.partition.is_none()
            || (b.size == 4096. && matches!(self.partition, Some((128, _))));
        let weight = recover && b.size >= 3072. && !terminal && !peak && fine
            && dabs.len() == 1 && self.pages.is_empty() && whole_weights
            && surface.immutable_pickup() && surface.unmasked_layer();
        let mut line = Line {
            paint: [[0;4]; WIDTH], peak: [0; WIDTH], touched: [false; WIDTH], sheet: [1.; WIDTH],
        };
        for (index, group) in dabs.chunks(CHUNK).enumerate() {
            let last = terminal && index + 1 == dabs.len().div_ceil(CHUNK);
            let mut heads = Vec::new();
            let mut runs = Vec::new();
            let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
            let mut visits = 0_u64;
            let minimum = if publish || recover || self.shared_material || (last && b.size >= 256.) { 1 } else { 2 };
            let can_group = group.len() >= minimum && super::packet::scratch(&mut heads, group.len());
            let eligible = can_group && group.iter().all(|dab| {
                if dab.color != ink || dab.texture != group[0].texture || dab.depth != 0. {
                    return false;
                }
                let head = Head::new(b, Mark::fixed(*dab, seed), false, Arm::Original, [w, h]);
                let bounds @ [x, y, r, end] = head.bounds(w, h);
                if x >= r || y >= end { return true; }
                if head.texture().is_some_and(|p| !p.stationary()) { return false; }
                let circle = head.material_circle(dab.flow);
                if circle.is_none() && head.image_row(y).is_none() { return false; }
                let rectangle = head.rectangle();
                visits += u64::from(r - x) * u64::from(end - y);
                left = left.min(x); top = top.min(y);
                right = right.max(r); bottom = bottom.max(end);
                heads.push((head, circle, rectangle, dab, bounds));
                true
            });
            let width = right.saturating_sub(left);
            let height = bottom.saturating_sub(top);
            if !eligible || heads.len() < minimum || width > 8192 || height > 8192
                || u64::from(width) * u64::from(height) > visits * 2
                || !super::packet::scratch(&mut runs, heads.len())
            {
                drop((runs, heads));
                for &dab in group {
                    self.draw_at(surface, Tool::Brush, b, Projection {
                        mark: Mark::fixed(dab, seed), prior: None, arm: Arm::Original,
                        index: 0, overlaps: 0, all: &[], crop: None,
                    }, [0.; 2]);
                }
                continue;
            }
            let sheet = heads[0].0.texture();
            // A pressure-managed mono footprint can cross 448 real
            // blocks during the very first packet. Split only the empty
            // directory, preserving the exact alpha and peak of each cell.
            let area = u64::from(width) * u64::from(height);
            if !last && self.pages.is_empty()
                && (recover && b.size >= 3072. && area >= 2048 * 2048
                    || publish && self.shared_material && !color && (1024.0..2048.).contains(&b.size)
                        && area >= 448 * SIDE as u64 * SIDE as u64)
            {
                self.pages.partition();
            }
            // The last group consumes and retires the first stamp in
            // bands. Lend its exact recipe once, before retiring any row.
            if last && index == 0 && recover && b.size == 4096. && fine && !peak
                && whole_weights && surface.unmasked_layer() && surface.immutable_pickup()
                && !self.memory.refused()
                && let Some(mask) = MultiplyMask::terminal(self, surface, ink, cap)
            {
                surface.terminal_multiply_mask(mask);
            }
            let tail = if last {
                super::packet::TailRows::clip(self.pages.maps_mut(), [left, top, right, bottom])
            } else {
                None
            };
            // A group spans at most 8192 pixels plus one partial tile.
            // Complete one horizontal band before opening the next.
            let mut changed = [false; 8192 / EDGE as usize + 1];
            let share = publish && !last;
            let join_stamps = publish && last && fine && color && peak && b.size >= 2048.
                && sheet.is_some_and(|p| p.material()) && Opening::active();
            let material = sheet.is_some_and(|p| p.material());
            let compact = if share && !color && fine && peak && material && self.shared_material {
                sheet.and_then(|p| super::published::Material::capture(surface, b, p, group))
            } else { None };
            let capture = |previous| {
                Opening::capture(b, &heads[0].0, *heads[0].3, heads[0].4, cap, previous)
            };
            let opening = if replay && material { capture(None) } else { None };
            // This captured Standard down began with no registers and a
            // single dab. Rows advance once and each row consumes disjoint
            // spans. A block created earlier in this pass is either still
            // clear at this span or describes this very same impression.
            let fresh_standard = first_rgb && !fine && opening.is_some() && prior.is_none();
            // A retained small deposit can lend an exact view of a
            // complete, short packet on the same fixed paper.
            let display = if first_rgb && !replay && material && color && !self.memory.refused() {
                Opening::first_display(b, &heads[0].0, *heads[0].3, heads[0].4, cap)
            } else if share && !terminal && fine && peak && color && material
                && (1024.0..2048.0).contains(&b.size) && heads.len() == dabs.len()
                && let Some(old) = prior.as_ref()
                && old.len() + heads.len() <= Opening::LIMIT
                && !self.memory.refused() && Opening::keep_display(self.pages.len())
            {
                heads.iter().try_fold(old.clone(), |previous, head| {
                    Opening::follow_display(b, &head.0, *head.3, head.4, cap, previous)
                })
            } else { None };
            if opening.is_some() {
                self.prepare_opening_directory(b.size, width, height);
                self.opening_live = opening.clone();
            }
            // An opening with a deferred tail can produce motion packets faster
            // than a lift. Expanding it into two full-width registers on
            // the very next motion may exhaust the available memory.
            // Capture at most six marks, all accepted by the same fixed
            // paper. Never replace a real register, even a clean one.
            let series = if pressure && b.size >= 2048. && material && color
                && heads.len() == dabs.len() && !self.memory.refused()
                && let Some(old) = prior.as_ref()
                && old.len() + heads.len() <= Opening::LIMIT && (if b.size == 4096. {
                    self.carries_opening(old, cap)
                } else {
                    self.wholly_deferred(old)
                })
            {
                heads.iter().try_fold(old.clone(), |prefix, (head, _, _, dab, bounds)| {
                    Opening::follow(b, head, **dab, *bounds, cap, prefix)
                })
            } else { None };
            let extension = if series.is_some() {
                series.clone()
            } else if extend && material {
                capture(None)
            } else if weight && !material && sheet.is_some() && self.tight_mask(surface, width, height) {
                Opening::multiply(b, &heads[0].0, *heads[0].3, heads[0].4, cap)
            } else { None };
            // Under measured address pressure, a retained second display
            // must not pin the opening during a seal. The first stamp
            // already established a fine RGB tip of at least 2048 px.
            // Newly covered pages still use the cheaper single stamp above.
            let pair = if series.is_some() {
                series.clone()
            } else if extend && extension.is_some() {
                prior.as_ref().and_then(|old| capture(Some(old.clone())))
            } else if !pressure && share && fine && peak && color && material
                && (2048.0..4096.0).contains(&b.size) && dabs.len() == 1
                && let Some(old) = prior.as_ref()
                && old.len() == 1 && self.tight_retained_motion()
            {
                // The move fits, but holding its display can leave too
                // little room for the next writer to detach every block.
                // Only the display gets a recipe. All new blocks are real.
                Opening::follow(b, &heads[0].0, *heads[0].3, heads[0].4, cap, old.clone())
            } else { None };
            let wide = (b.size >= 4096. && color).then_some((left, right));
            let mut tail_recipe = (opening.is_none() || (b.size >= 4096. && !color)).then_some(false);
            if tail_recipe.is_none() && wide.is_some()
                && self.defer_wide_opening([left, top, right, bottom])
            {
                tail_recipe = Some(true);
            }
            // A failed growth probe allows only NEW blocks of a small
            // move to use this exact prefix. Older real registers stay real.
            let growth = display.as_ref().filter(|_| prior.is_some() && self.tight_display_growth());
            let together = prior.as_ref().zip(pair.as_ref().or(growth));
            let mut current_scan = crate::EMPTY_SCAN;
            let mut prior_scan = crate::EMPTY_SCAN;
            // A direct preview may fall back only on the final band, after
            // the writer has already filled most of its address window.
            let mut changed_row = crate::EMPTY_SCAN;
            for y in top..bottom {
                if tail_recipe.is_none() && (y == top || y.is_multiple_of(EDGE)) {
                    tail_recipe = self.opening_pressure(y, wide, color && y == top);
                }
                let deferred = if tail_recipe == Some(true) { opening.as_ref() } else { extension.as_ref().or(growth) };
                runs.clear();
                let (mut x, mut stop) = (right, left);
                for (head, circle, rectangle, dab, [l, t, r, end]) in &heads {
                    if y < *t || y >= *end { continue; }
                    let (stamp, (a, b)) = if let Some(circle) = circle {
                        let row = circle.row(y);
                        let span = row.clip(*l, *r);
                        (Stamp::Round(row), span)
                    } else {
                        let span = rectangle.as_ref().map_or((*l, *r), |v| v.clip(y, *l, *r));
                        (Stamp::Image(head.image_row(y).unwrap()), span)
                    };
                    if a >= b { continue; }
                    x = x.min(a);
                    stop = stop.max(b);
                    runs.push(Run { stamp, dab, left: a, right: b });
                }
                while x < stop {
                    let mut end = stop.min(x.saturating_add(WIDTH as u32));
                    if let Some((edge, odd)) = self.partition {
                        let cell = x / edge;
                        end = end.min((cell + 1).saturating_mul(edge));
                        if (((cell ^ (y / edge)) & 1) != 0) != odd { x = end; continue; }
                    }
                    if publish { end = end.min(x.saturating_add(EDGE - x % EDGE)); }
                    let n = surface.coated_span(x, y).unwrap_or_else(|| {
                        // A confirmed replacement needs no more display reads.
                        // The interval is already clipped to this tile above.
                        if share && changed[(x / EDGE - left / EDGE) as usize] { return WIDTH; }
                        let before = surface.scan_baseline(x, y, &mut prior_scan).expect("immutable deposit");
                        let current = surface.scan(x, y, &mut current_scan);
                        before.len().min(current.len())
                    }).min((end - x) as usize);
                    assert!(n > 0, "empty coated span");
                    // A confirmed publication will use these complete
                    // immutable blocks. Dirty detection and the final
                    // layer projection always visit their original rows.
                    if share && let Some(source) = deferred
                        && changed[(x / EDGE - left / EDGE) as usize]
                        && self.recorded_span(x, y, n, source, pair.as_ref())
                    {
                        #[cfg(test)]
                        super::coated::RECORDED.with(|v| v.set(v.get() + n));
                        x += n as u32;
                        continue;
                    }
                    #[cfg(feature = "heap-trace")]
                    cost.span(n);
                    // A deferred impression can consume these exact
                    // factors too, before the newer marks are applied.
                    if let Some(paper) = sheet {
                        paper.factor_row(&mut self.paper.repeat, x, y, &mut line.sheet[..n]);
                    }
                    line.touched[..n].fill(false);
                    line.paint[..n].fill([0; 4]);
                    if peak { line.peak[..n].fill(0); }
                    #[cfg(test)]
                    if fresh_standard { FRESH_STANDARD.set(FRESH_STANDARD.get() + n); }
                    #[cfg(feature = "heap-trace")]
                    cost.mark(1);
                    // The full terminal pigment is still reconstructed in path
                    // order. A run of adjacent blocks with a single immutable
                    // origin can bind the head and clip the row just once.
                    if join_stamps && n >= 2 * SIDE
                        && let Some(source) = self.terminal_source(x, y, n)
                        && source.seed_row(sheet, x, y, 0..n, &mut line)
                    {
                        #[cfg(test)]
                        JOINED.with(|v| v.set(v.get() + n));
                    } else if !fresh_standard {
                        parts(x, y, n, |key, at, range| {
                            if let Some(page) = self.pages.get(&key) {
                                if let Some(super::published::Stored::Stamp { source, key }) = &page.frozen {
                                    // An earlier row may already represent the entire
                                    // new packet. Reconstruct only the older prefix for
                                    // dirty detection, even on a newly covered block.
                                    let source = match together {
                                        Some((first, both)) if std::sync::Arc::ptr_eq(both, source) => first,
                                        _ if deferred.is_some_and(|s| std::sync::Arc::ptr_eq(s, source)) => return,
                                        _ => source,
                                    };
                                    if !source.seed_row(sheet, x, y, range.clone(), &mut line) {
                                        source.registers(*key, at, &mut line.paint[range.clone()], &mut line.peak[range]);
                                    }
                                    return;
                                }
                                let span = at..at + range.len();
                                let (colors, ceilings) = page.channels();
                                if let Some(mono) = page.read_mono() {
                                    for (dst, i) in line.paint[range.clone()].iter_mut().zip(span.clone()) {
                                        *dst = mono.color(i);
                                    }
                                } else {
                                    line.paint[range.clone()].copy_from_slice(&colors[span.clone()]);
                                }
                                if let Some(v) = ceilings {
                                    line.peak[range].copy_from_slice(&v[span]);
                                } else if let Some(super::published::Stored::Compact(old)) = &page.frozen {
                                    let projected = sheet.map(|p| (p, &line.sheet[range.clone()]));
                                    old.peaks(at, &mut line.peak[range], projected);
                                }
                            }
                        });
                    }
                    #[cfg(test)]
                    crate::tests::measurement::COATED.with(|v| v.set(v.get() + n));
                    #[cfg(feature = "heap-trace")]
                    cost.mark(2);
                    line.apply(&runs, x, n, material, sheet.is_some() && !material, fine, peak, color);
                    #[cfg(feature = "heap-trace")]
                    if footprint.active() {
                        let taps = runs.iter().map(|v|
                            v.right.min(x + n as u32).saturating_sub(v.left.max(x)) as usize
                        ).sum();
                        footprint.packet(n, taps);
                    }
                    #[cfg(feature = "heap-trace")]
                    cost.mark(3);
                    if share {
                        let slot = (x / EDGE - left / EDGE) as usize;
                        debug_assert!(x % EDGE + n as u32 <= EDGE);
                        if !changed[slot] {
                            if self.memory.refused() { return; }
                            let before = surface.scan_baseline(x, y, &mut prior_scan).expect("immutable deposit");
                            let current = surface.scan(x, y, &mut current_scan);
                            changed[slot] = (0..n).any(|i| {
                                if !line.touched[i] { return false; }
                                let p = line.paint[i];
                                let a = if peak { mul(cap, line.peak[i]) } else { cap };
                                over_span(before[i], p, mul(p[3], a)) != current[i]
                            });
                            // The line and all remaining registers belong to
                            // the raster. Release a private display before
                            // thawing even the first changed block of this tile.
                            if changed[slot] {
                                surface.retire_coat([x / EDGE, y / EDGE]);
                            }
                        }
                    }
                    if !last {
                        parts(x, y, n, |key, at, range| {
                            if !line.touched[range.clone()].contains(&true) { return; }
                            if let Some(source) = deferred
                                && self.defer_stamp(key, source, together) { return; }
                            #[cfg(any(test, feature = "heap-trace"))]
                            if share && !color && peak {
                                super::published::trace::span(&self.pages, key, at, ink, cap,
                                    &line.paint[range.clone()], &line.peak[range.clone()]);
                            }
                            if let Some(c) = &compact && c.write(&mut self.pages, key,
                                &self.memory, ink, cap, at, &line.paint[range.clone()],
                                &line.peak[range.clone()], sheet.map(|p| (p,
                                    [x + range.start as u32, y], &line.sheet[range.clone()]))) { return; }
                            let Some(page) = Page::prepare(&mut self.pages, key, &self.memory,
                                peak, true, (!color).then_some(ink)) else { return; };
                            let dst = at..at + range.len();
                            if page.mono.as_ref().is_some_and(|m| color || m.tint[..3] != ink[..3]) {
                                if !page.expand_pigment(&self.memory) { return; }
                            }
                            if let Some(v) = &mut page.peaks {
                                if v.update(&self.memory, at, &line.peak[range.clone()]).is_none() { return; }
                            }
                            let fresh = &line.paint[range];
                            if let Some(mono) = &mut page.mono {
                                for (a, p) in mono.alpha[dst].iter_mut().zip(fresh) {
                                    debug_assert!(p[3] == 0 || mono.tint[..3] == p[..3]);
                                    *a = p[3];
                                }
                            } else {
                                page.pigment[dst].copy_from_slice(fresh);
                            }
                        });
                    }
                    if share {
                        #[cfg(feature = "heap-trace")]
                        cost.mark(6);
                        if self.memory.refused() { return; }
                        x += n as u32;
                        continue;
                    }
                    if last && publish {
                        if self.memory.refused() { return; }
                        if !line.touched[..n].contains(&true) {
                            x += n as u32;
                            continue;
                        }
                        // A previously published color tile keeps its own
                        // immutable preview for holes. Overwrite this span
                        // once from the unprojected prefix plus final marks.
                        if let Some(target) = surface.project_coat(x, y, n) {
                            #[cfg(feature = "heap-trace")]
                            cost.target(n);
                            for (i, dst) in target.iter_mut().enumerate() {
                                let p = line.paint[i];
                                let a = if peak { mul(cap, line.peak[i]) } else { cap };
                                *dst = over_span(*dst, p, mul(p[3], a));
                            }
                            #[cfg(feature = "heap-trace")]
                            cost.mark(5);
                            x += n as u32;
                            continue;
                        }
                    }
                    // The entire coverage row is already available. A compatible
                    // writer can patch it after finding one real pixel change,
                    // without composing two full RGBA rows just to discard them.
                    if recover {
                        let mut weights = [0; WIDTH];
                        let solid = (0..n).all(|i| {
                            if !line.touched[i] { return true; }
                            let ceiling = if peak { mul(cap, line.peak[i]) } else { cap };
                            weights[i] = mul(line.paint[i][3], ceiling);
                            weights[i] == 0 || line.paint[i][..3] == ink[..3]
                        });
                        let rgb = [ink[0], ink[1], ink[2]];
                        #[cfg(feature = "heap-trace")]
                        if last && solid {
                            // The lookup runs only on an observed COW detach.
                            // Never clone a page or keep the opening past TailRows.
                            let probe = |tile, row: &mut dyn FnMut(&[u16; 128])| {
                                if b.size < 3072. || peak || !fine { return None; }
                                let source = self.pages.values().find_map(|p| match &p.frozen {
                                    Some(super::published::Stored::Stamp { source, .. })
                                        if source.mask_tint().is_some_and(|c| c[..3] == rgb) => Some(source),
                                    _ => None,
                                })?;
                                source.trace_projected(tile, row)
                            };
                            if surface.trace_terminal_multiply(x, y, rgb, &weights[..n], &line.touched[..n], &probe) {
                                footprint.weight(&weights[..n]);
                                x += n as u32;
                                continue;
                            }
                        }
                        #[cfg(feature = "heap-trace")]
                        let solid = solid && !last;
                        if solid && surface.update_multiply(x, y, rgb, &weights[..n], &line.touched[..n]) {
                            #[cfg(feature = "heap-trace")]
                            footprint.weight(&weights[..n]);
                            x += n as u32;
                            continue;
                        }
                    }
                    let before = surface.scan_baseline(x, y, &mut prior_scan).expect("immutable deposit");
                    let current = surface.scan(x, y, &mut current_scan);
                    let output = &mut changed_row[..n];
                    output.copy_from_slice(&current[..n]);
                    let (first, limit) = if !custom {
                        line.project(output, cap, peak, |i, pigment, weight|
                            over_span(before[i], pigment, weight))
                    } else if let Some(tint) = &fixed {
                        // Eligible dabs have the same source color. Every
                        // touched mono slot was assigned that RGB by ink().
                        #[cfg(test)]
                        super::bitmap_multiply::PACKETS.with(|v| v.set(v.get() + 1));
                        line.project(output, cap, peak, |i, pigment, weight| {
                            debug_assert_eq!(pigment[..3], ink[..3]);
                            #[cfg(feature = "heap-trace")]
                            footprint.blend(before[i], pigment, weight);
                            tint.apply(before[i], weight)
                        })
                    } else {
                        line.project(output, cap, peak, |i, pigment, weight| {
                            #[cfg(feature = "heap-trace")]
                            footprint.blend(before[i], pigment, weight);
                            b.lay_ink(before[i], pigment, weight, false, x + i as u32, y)
                        })
                    };
                    if recover && last && first < limit {
                        let mut weights = [0; WIDTH];
                        let solid = (first..limit).all(|i| {
                            if !line.touched[i] { return true; }
                            let ceiling = if peak { mul(cap, line.peak[i]) } else { cap };
                            weights[i] = mul(line.paint[i][3], ceiling);
                            weights[i] == 0 || line.paint[i][..3] == ink[..3]
                        });
                        let rgb = [ink[0], ink[1], ink[2]];
                        if solid && surface.write_multiply(x + first as u32, y, rgb, &weights[first..limit])
                        {
                            x += n as u32;
                            continue;
                        }
                    }
                    self.flush_row(surface, x, y, first, limit, Some(output));
                    x += n as u32;
                }
                if share && (y + 1 == bottom || (y + 1).is_multiple_of(EDGE)) {
                    let guard = self.tight_publication();
                    let head = opening.as_ref().or(pair.as_ref());
                    for (i, slot) in changed.iter_mut().enumerate() {
                        if !std::mem::take(slot) { continue; }
                        let tx = left / EDGE + i as u32;
                        let ok = if guard {
                            self.guarded_publish(surface, tx, y / EDGE, cap, head, display.as_ref())
                        } else {
                            self.publish(surface, tx, y / EDGE, cap, head.or(display.as_ref()))
                        };
                        if !ok {
                            self.memory.refuse();
                            return;
                        }
                    }
                    // A single very large initial contact may itself
                    // cover most of a layer. Reuse the heap for the
                    // first 16 MiB of pigment, then allow subsequent
                    // bands to return pages independently of the writer.
                    if opening.is_some() && y + 1 < bottom
                        && self.pages.len() >= (16 << 20) / (SIDE * SIDE * size_of::<Color>())
                    {
                        self.release_color_pages();
                    }
                }
                if let Some(rows) = &tail {
                    rows.finish(self.pages.maps_mut(), y);
                }
                if last { surface.finish_scanline(y); }
            }
            if let (Some(old), Some(next)) = (&prior, series) {
                self.carry_deferred(old, &next);
                self.opening_live = Some(next);
            }
            if let Some((first, next)) = prior.as_ref().zip(growth) {
                self.carry_deferred(first, next);
            }
            if let Some(first) = display && !self.memory.refused() {
                // Keep sparse tips cheap and hand off any live registers.
                if Opening::keep_display(self.pages.len()) {
                    self.opening_live = Some(first);
                } else {
                    surface.finish_opening();
                }
            }
            if last { surface.finish_terminal_band(bottom); }
        }
    }
}

#[inline]
fn parts(x: u32, y: u32, n: usize, mut visit: impl FnMut(super::Key, usize, std::ops::Range<usize>)) {
    let mut i = 0;
    while i < n {
        let col = x as usize + i;
        let end = n.min(i + SIDE - col % SIDE);
        visit(((col / SIDE) as u32, y / SIDE as u32),
            (y as usize % SIDE) * SIDE + col % SIDE, i..end);
        i = end;
    }
}
