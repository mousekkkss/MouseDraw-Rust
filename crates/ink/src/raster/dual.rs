//! Two independent stamp trains. A contains pigment and its untouched base,
//! B only an A16 mask. Either train can revisit a pixel many packets later.
//! Resolve dirty bits, never the entire accumulated bounding rectangle.
//! For single-head smudges, only B is needed: accumulate the contact
//! without duplicating the underlying RGBA planes in temporary memory.
use super::*;
use crate::{DualTip, dynamics::Mark, symmetry::Arm};

#[derive(Default)]
struct Masks {
    a: Option<Page>,
    b: Option<Box<[u16]>>,
    ceiling: Option<Box<[u16]>>,
    rows: [u32; SIDE],
    listed: bool,
}

#[derive(Default)]
pub(super) struct Layers {
    planes: Vec<Plane>,
    pending: [f32; 2],
}

pub(super) struct Plane {
    pages: HashMap<Key, Masks>,
    dirty: Vec<Key>,
    arm: Arm,
}

impl Layers {
    // Non-transporting tools share plane zero across all symmetry arms.
    pub(super) fn ink(&self, key: Key) -> Option<(&Page, Option<&[u16]>)> {
        let p = self.planes.first()?.pages.get(&key)?;
        Some((p.a.as_ref()?, p.b.as_deref()))
    }

    pub(super) fn plane(&mut self, index: usize, arm: Arm) -> &mut Plane {
        if index >= self.planes.len() {
            self.planes.resize_with(index + 1, || Plane {
                pages: HashMap::new(), dirty: Vec::new(), arm,
            });
        }
        let plane = &mut self.planes[index];
        plane.arm = arm;
        plane
    }
}

#[inline]
fn ready<T>(slot: &mut Option<T>, create: impl FnOnce() -> Option<T>) -> Option<&mut T> {
    if slot.is_none() { *slot = create(); }
    slot.as_mut()
}

impl Plane {
    /// Look up a page at most once per span. A scatter particle completely
    /// outside a selection or the tip footprint allocates no mask page.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record(
        &mut self, surface: &impl Surface, x: u32, stop: u32, y: u32, tool: Tool,
        mark: Mark, head: &Head<'_>, variants: &[Head<'_>], dynamic: bool,
        material: bool, fine: bool, wet: bool, single_pull: bool, share: bool,
        mem: &crate::StrokeMemory,
    ) {
        if mark.secondary() || single_pull {
            self.stamp::<true>(surface, x, stop, y, tool, mark, head, variants, dynamic,
                material, fine, wet, single_pull, false, mem);
        } else {
            self.stamp::<false>(surface, x, stop, y, tool, mark, head, variants, dynamic,
                material, fine, wet, false, share, mem);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn stamp<const MASK: bool>(
        &mut self, surface: &impl Surface, mut x: u32, stop: u32, y: u32, tool: Tool,
        mark: Mark, head: &Head<'_>, variants: &[Head<'_>], dynamic: bool,
        material: bool, fine: bool, wet: bool, single_pull: bool, share: bool,
        mem: &crate::StrokeMemory,
    ) {
        let dab = mark.dab;
        let row = y as usize % SIDE;
        let py = y as f32 + 0.5;
        let image = if share && variants.is_empty() && dab.flow > 0. {
            head.image_row(y)
        } else { None };
        let mut current_scan = crate::EMPTY_SCAN;
        while x < stop {
            let column = x as usize % SIDE;
            // B only records coverage. When A borrows a snapshot, its
            // deposit equation never uses the underlying colour. Look up
            // that colour once, at the actual A/B transfer.
            const BLANK: [Color; SIDE] = [[0; 4]; SIDE];
            let src = if MASK || share {
                &BLANK[..]
            } else {
                surface.scan(x, y, &mut current_scan)
            };
            let selection = if wet { None } else { surface.mask(x, y) };
            let mut n = (stop - x) as usize;
            n = n.min(SIDE - column);
            n = n.min(src.len());
            if let Some(mask) = selection { n = n.min(mask.len()); }
            assert_ne!(n, 0, "empty surface span");
            let key = (x / SIDE as u32, y / SIDE as u32);
            let mut store = Some(&mut self.pages);
            let mut cached: Option<&mut Masks> = None;
            for i in 0..n {
                if selection.is_some_and(|m| m[i] == 0) { continue; }
                let px = (x as usize + i) as f32 + 0.5;
                let (amount, cover, color) = if let Some(line) = &image {
                    line.sample::<true, false>(px, dab.flow, dab.color, None)
                } else {
                    let mut coverage = head.coverage(px, py);
                    for other in variants { coverage = coverage.max(other.coverage(px, py)); }
                    (unit(coverage * dab.flow), coverage, dab.color)
                };
                if amount == 0 && !(fine && dynamic && cover > 0. && !mark.secondary()) {
                    continue;
                }
                if let Some(pages) = store.take() {
                    if !mem.room(pages) { return; }
                    cached = Some(pages.entry(key).or_default());
                }
                let masks = cached.as_deref_mut().unwrap();
                let k = row * SIDE + column + i;
                if MASK {
                    let Some(mask) = ready(&mut masks.b, || mem.words(0, SIDE * SIDE)) else { return; };
                    let prior = mask[k];
                    let mut raised = false;
                    if single_pull && dynamic {
                        let Some(peaks) = ready(&mut masks.ceiling, || mem.words(0, SIDE * SIDE)) else { return; };
                        let paper = if material { head.shared_limit(variants, px, py) } else { 1. };
                        let limit = unit(dab.ceiling * paper);
                        raised = peaks[k] < limit;
                        peaks[k] = peaks[k].max(limit);
                    }
                    if fine {
                        let density = f64::from(cover) * f64::from(dab.flow);
                        mask[k] = (f64::from(prior) + f64::from(u16::MAX - prior) * density).round() as u16;
                    } else {
                        mask[k] = prior + mul(u16::MAX - prior, amount);
                    }
                    if !raised && prior == mask[k] { continue; }
                } else {
                    let ink = if image.is_some() || tool != Tool::Brush {
                        color
                    } else if variants.is_empty() {
                        head.source(px, py, dab.color)
                    } else {
                        head.shared_source(variants, px, py, cover, dab.color)
                    };
                    let Some(page) = ready(&mut masks.a, || {
                        Page::allocate(dynamic, share, (ink[..3] == dab.color[..3]).then_some(ink), mem)
                    }) else { return; };
                    let mut raised = false;
                    if let Some(peaks) = &mut page.peaks {
                        let paper = if material { head.shared_limit(variants, px, py) } else { 1. };
                        let limit = unit(dab.ceiling * paper);
                        let Some((_, changed)) = peaks.raise(mem, k, limit) else { return; };
                        raised = changed;
                    }
                    let update = |deposit: &mut Deposit| {
                        let prior = deposit.paint;
                        if fine {
                            deposit.add_density(src[i], ink, f64::from(cover) * f64::from(dab.flow));
                        } else {
                            deposit.add(src[i], ink, amount);
                        }
                        prior != deposit.paint
                    };
                    let changed = if !share {
                        update(&mut page.data[k])
                    } else if let Some(mono) = page.mono.as_mut().filter(|m| m.tint[..3] == ink[..3]) {
                        let old = mono.alpha[k];
                        mono.alpha[k] = if fine {
                            let density = f64::from(cover) * f64::from(dab.flow);
                            (f64::from(old) + f64::from(!old) * density + 0.5) as u16
                        } else {
                            old + mul(!old, amount)
                        };
                        old != mono.alpha[k]
                    } else {
                        if page.mono.is_some() && !page.expand_pigment(mem) { return; }
                        let mut d = Deposit { original: [0; 4], paint: page.pigment[k] };
                        let changed = update(&mut d);
                        page.pigment[k] = d.paint;
                        changed
                    };
                    if !raised && !changed { continue; }
                }
                masks.rows[row] |= 1 << (column + i);
                if !masks.listed {
                    if self.dirty.len() == self.dirty.capacity() && self.dirty.try_reserve(1).is_err() {
                        mem.refuse();
                        if mem.refused() { return; }
                    }
                    self.dirty.push(key);
                    masks.listed = true;
                }
            }
            x += n as u32;
        }
    }
}

impl Raster {
    pub(crate) fn clear_dual(&mut self) {
        self.dual = None;
    }

    pub(crate) fn defer_mask(&mut self, movement: [f32; 2]) {
        if let Some(layers) = &mut self.dual {
            layers.pending[0] += movement[0];
            layers.pending[1] += movement[1];
        }
    }

    pub(crate) fn resolve_masks(
        &mut self, surface: &mut impl Surface, brush: &Brush, tip: Option<&DualTip>,
        tool: Tool, alpha: u16, movement: [f32; 2],
    ) {
        if self.memory.refused() { self.dual = None; return; }
        let Some(mut layers) = self.dual.take() else { return };
        let transport = tool == Tool::Smudge;
        let mut source = [0.; 2];
        if transport {
            layers.pending[0] += movement[0];
            layers.pending[1] += movement[1];
            let [x, y] = layers.pending;
            let distance = x.hypot(y);
            // Down collects a mask but never moves pigment, even when a
            // dozen scattered copies land at different positions. A move
            // shorter than the spacing carries its displacement forward.
            if distance == 0. || layers.planes.iter().all(|p| p.dirty.is_empty()) {
                self.dual = Some(layers);
                return;
            }
            let reach = (brush.size * 0.25).max(2.).max(movement[0].hypot(movement[1]));
            let gain = 2. * brush.drag * reach / distance.max(reach);
            source = [x * gain, y * gain];
            layers.pending = [0.; 2];
        }
        let mask = surface.mask_paint();
        let locked = !mask && surface.alpha_lock();
        let cap = match tool {
            Tool::Brush => mul(unit(brush.opacity), alpha),
            Tool::Eraser => unit(brush.opacity),
            Tool::Smudge => u16::MAX,
        };
        let paint = Resolve { tool, brush, tip, mask, locked, cap };
        for plane in &mut layers.planes {
            if self.memory.refused() { return; }
            if plane.dirty.is_empty() { continue; }
            if transport {
                let delta = plane.arm.vector(source);
                if delta != [0.; 2] {
                    self.transport_masks(surface, plane, &paint, delta);
                }
                // A pickup consumes both temporary planes. A later mark
                // must never drag through an old secondary footprint.
                plane.dirty.clear();
                plane.pages.clear();
            } else {
                for (i, j) in plane.dirty.drain(..) {
                    if self.memory.refused() { return; }
                    let masks = plane.pages.get_mut(&(i, j)).unwrap();
                    masks.listed = false;
                    if masks.a.is_some() {
                        for row in 0..SIDE {
                            if masks.rows[row] != 0 {
                                let x = i * SIDE as u32;
                                let y = j * SIDE as u32 + row as u32;
                                if brush.has_wet_edges(tool) {
                                    let first = masks.rows[row].trailing_zeros();
                                    let end = SIDE as u32 - masks.rows[row].leading_zeros();
                                    self.wet.get_or_insert_with(|| crate::wet::Pending::new(&self.memory))
                                        .touch(x + first, y, (end - first) as usize);
                                } else {
                                    self.combine_dual(surface, masks, &paint, x, y, x);
                                }
                            }
                        }
                    }
                    masks.rows.fill(0);
                }
            }
        }
        self.dual = Some(layers);
    }

    /// Pin the full horizontal source span before changing the first tile
    /// of a scanline. Reverse the vertical order for upward source offsets.
    fn transport_masks(
        &mut self, surface: &mut impl Surface, plane: &mut Plane,
        paint: &Resolve<'_>, delta: [f32; 2],
    ) {
        let [w, h] = surface.size();
        let reverse = delta[1] < 0.;
        let mut left = w;
        let mut right = 0;
        plane.dirty.retain(|key| {
            if paint.tip.is_some() && plane.pages[key].a.is_none() { return false; }
            let x = key.0 * SIDE as u32;
            left = left.min(x);
            right = right.max(x.saturating_add(SIDE as u32).min(w));
            true
        });
        if right <= left { return; }
        plane.dirty.sort_unstable_by_key(|&(_, j)| if reverse { !j } else { j });
        let diameter = paint.brush.size.ceil() as u32;
        self.drag.begin(paint.brush, diameter, diameter);
        self.drag.lower &= !paint.mask;
        for strip in plane.dirty.chunk_by(|a, b| a.1 == b.1) {
            if self.memory.refused() { return; }
            for pos in 0..SIDE {
                let row = if reverse { SIDE - pos - 1 } else { pos };
                let y = strip[0].1 * SIDE as u32 + row as u32;
                if y >= h { continue; }
                let mut read = false;
                for key in strip {
                    let masks = &plane.pages[key];
                    if masks.rows[row] == 0 { continue; }
                    if !read {
                        self.drag.read(surface, left, right, y, delta, !self.scalar, 0..(right-left) as usize);
                        read = true;
                    }
                    self.combine_dual(surface, masks, paint, key.0 * SIDE as u32, y, left);
                }
            }
        }
    }

    // Shared A never reads B until a transfer. Specialize the common
    // source-over span outside the pixel loop, preserving the exact
    // order of both u16 products and the secondary density function.
    #[allow(clippy::too_many_arguments)]
    fn transfer_dry(
        dst: &mut [Color], before: &[Color], page: &Page, b: Option<&[u16]>,
        tip: &DualTip, cap: u16, offset: usize, bits: u32,
    ) -> (usize, usize) {
        let mut span = (dst.len(), 0);
        let mut paint = |i: usize, ink: Color| {
            if ink[3] == 0 { return; }
            let k = offset + i;
            let second = b.map_or(0, |m| m[k]);
            let peak = page.peaks.as_ref().map_or(cap, |p| mul(cap, p[k]));
            let weight = mul(tip.density(ink[3], second), peak);
            let pixel = crate::color::over_span(before[i], ink, weight);
            if pixel != dst[i] {
                dst[i] = pixel;
                span.0 = span.0.min(i);
                span.1 = i + 1;
            }
        };
        if let Some(m) = &page.mono {
            let [r, g, b, _] = m.tint;
            for (i, &a) in m.alpha[offset..offset + before.len()].iter().enumerate() {
                if bits & (1 << i) != 0 { paint(i, [r, g, b, a]); }
            }
        } else {
            for (i, &c) in page.pigment[offset..offset + before.len()].iter().enumerate() {
                if bits & (1 << i) != 0 { paint(i, c); }
            }
        }
        span
    }

    fn combine_dual(
        &mut self, surface: &mut impl Surface, masks: &Masks, paint: &Resolve<'_>,
        start: u32, y: u32, source_x: u32,
    ) {
        let a = masks.a.as_ref();
        let deposition = paint.brush.deposition(paint.tool, paint.mask);
        let row = y as usize % SIDE;
        let bits = masks.rows[row];
        let mut col = bits.trailing_zeros() as usize;
        let end = SIDE - bits.leading_zeros() as usize;
        let mut current_scan = crate::EMPTY_SCAN;
        let mut baseline = crate::EMPTY_SCAN;
        let shared = a.is_some_and(|p| p.data.is_empty());
        let plain = shared && !paint.mask && !paint.locked && deposition.is_none()
            && paint.brush.ink_mode() == crate::PaintMode::default();
        // Secondary coverage is monotonically increasing. No B page means
        // the first nonzero transfer is still in the future.
        if plain && masks.b.is_none() && paint.tip.is_some_and(|tip| tip.strength == 1.) {
            return;
        }
        while col < end {
            let x = start + col as u32;
            let src = surface.scan(x, y, &mut current_scan);
            let selection = surface.mask(x, y);
            let mut n = (end - col).min(src.len());
            let original_row = if shared {
                let row = surface.scan_baseline(x, y, &mut baseline).expect("snapshot for dual masks");
                n = n.min(row.len());
                row
            } else { &[] };
            if let Some(s) = selection { n = n.min(s.len()); }
            assert_ne!(n, 0, "empty surface span");
            self.changes.clear();
            self.changes.extend_from_slice(&src[..n]);
            if plain && selection.is_none() {
                let (first, last) = Self::transfer_dry(
                    &mut self.changes, &original_row[..n], a.unwrap(), masks.b.as_deref(),
                    paint.tip.unwrap(), paint.cap, row * SIDE + col, bits >> col,
                );
                self.flush(surface, x, y, first, last);
                col += n;
                continue;
            }
            let (mut first, mut last) = (n, 0);
            for i in 0..n {
                if bits & (1 << (col + i)) == 0 { continue; }
                let k = row * SIDE + col + i;
                let second = masks.b.as_ref().map_or(0, |b| b[k]);
                let (original, ink, density, peak) = if let Some(tip) = paint.tip {
                    let primary = a.expect("resolved primary");
                    let (original, ink) = if shared {
                        let ink = match &primary.mono {
                            Some(mono) => mono.color(k),
                            None => primary.pigment[k],
                        };
                        (original_row[i], ink)
                    } else {
                        let deposit = primary.data[k];
                        (deposit.original, deposit.paint)
                    };
                    if ink[3] == 0 { continue; }
                    let peak = primary.peaks.as_ref().map_or(u16::MAX, |peaks| peaks[k]);
                    (original, ink, tip.density(ink[3], second), peak)
                } else {
                    debug_assert_eq!(paint.tool, Tool::Smudge);
                    let peak = masks.ceiling.as_ref().map_or(u16::MAX, |peaks| peaks[k]);
                    (src[i], [0; 4], second, peak)
                };
                if paint.locked && original[3] == 0 { continue; }
                let cap = selection.map_or(paint.cap, |m| mul(paint.cap, m[i]));
                let weight = if let Some(effect) = deposition {
                    mul(effect.coverage(density, peak, original[3]), cap)
                } else {
                    mul(density, mul(cap, peak))
                };
                // Subtraction can remove an earlier deposit. Smudge masks
                // are single-use: an empty overlap must not undo the work
                // of another arm which already transported this pixel.
                let pixel = match paint.tool {
                    Tool::Smudge if weight == 0 => continue,
                    _ if weight == 0 => original,
                    Tool::Smudge => {
                        let pick = self.drag.sample((x - source_x) as usize + i);
                        let gain = f64::from(weight) / 65535. * paint.brush.smudge_gain();
                        if paint.mask {
                            let mut p = src[i];
                            let old = f64::from(p[3]);
                            p[3] = (old + (pick.alpha - old) * gain).round() as u16;
                            p
                        } else {
                            pick.blend(src[i], gain, paint.locked)
                        }
                    }
                    _ if paint.mask => paint_mask(original, ink, weight, paint.tool == Tool::Eraser),
                    Tool::Eraser => erase(original, weight),
                    Tool::Brush if paint.brush.ink_mode() != crate::PaintMode::default() => {
                        paint.brush.lay_ink(original, ink, weight, paint.locked, x + i as u32, y)
                    }
                    Tool::Brush => over(original, ink, weight, paint.locked),
                };
                if pixel != src[i] {
                    self.changes[i] = pixel;
                    first = first.min(i);
                    last = i + 1;
                }
            }
            self.flush(surface, x, y, first, last);
            col += n;
        }
    }
}

struct Resolve<'a> {
    tool: Tool,
    brush: &'a Brush,
    tip: Option<&'a DualTip>,
    mask: bool,
    locked: bool,
    cap: u16,
}

impl DualTip {
    pub(crate) fn density(&self, a: u16, b: u16) -> u16 {
        use crate::DualMode::*;
        // Both masks are already A16. Keep their full codes until the final
        // interpolation: f32 can round a product onto the wrong half integer.
        if self.strength == 1. && self.mode == Multiply { return mul(a, b); }
        let base = f64::from(a);
        let second = f64::from(b);
        let x = second / 65535.;
        let target = if b == 0 { 0. } else {
            match self.mode {
                Multiply => base * x,
                Minimum => base.min(second),
                Burn => (base + second - 65535.).max(0.),
                Subtract => (base - second).max(0.),
                Overlay => base * x * (2. - x),
                Hard if b < 32768 => base * 2. * x * x,
                Hard => base * (1. - 2. * (1. - x).powi(2)),
                Screen => base * x.sqrt(),
                Mix if a >= 65535 - b => base,
                Mix => 0.,
            }
        };
        (base + f64::from(self.strength) * (target - base)).round() as u16
    }
}

#[test]
fn independent_modes_preserve_zero_and_the_exact_complement_boundary() {
    use crate::DualMode::*;
    let mut tip = DualTip::default();
    // Primary = 2/3, secondary = 1/3. In Mix the exact complement
    // belongs to the opaque side of the threshold.
    for (mode, expected) in [
        (Multiply, 14563), (Minimum, 21845), (Burn, 0), (Subtract, 21845),
        (Overlay, 24272), (Hard, 9709), (Screen, (43690. / 3_f64.sqrt()).round() as u16),
        (Mix, 43690),
    ] {
        tip.mode = mode;
        assert_eq!(tip.density(43690, 21845), expected, "{mode:?}");
        assert_eq!(tip.density(43690, 0), 0);
        assert_eq!(tip.density(0, 21845), 0);
    }
    assert_eq!(tip.density(43690, 21844), 0);
    tip.mode = Multiply;
    tip.strength = 0.5;
    // In the second case the blend target is just over 0.5, so rounding
    // it first would yield 2 instead of rounding 1.25 to 1.
    assert_eq!(tip.density(1, 32767), 1);
    assert_eq!(tip.density(2, 16384), 1);
}
