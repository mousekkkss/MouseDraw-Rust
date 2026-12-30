//! Two independent stamp trains. A contains pigment and its untouched base,
//! B only an A16 mask. Either train can revisit a pixel many packets later.
//! Resolve dirty bits, never the entire accumulated bounding rectangle.
use super::*;
use crate::{DualTip, dynamics::Mark, symmetry::Arm};

#[derive(Default)]
struct Masks {
    a: Option<Page>,
    b: Option<Box<[u16]>>,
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

impl Plane {
    /// Look up a page at most once per span. A scatter particle completely
    /// outside a selection or the tip footprint allocates no mask page.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record(
        &mut self, surface: &impl Surface, mut x: u32, stop: u32, y: u32, tool: Tool,
        mark: Mark, head: &Head<'_>, variants: &[Head<'_>], dynamic: bool,
        material: bool, fine: bool,
    ) {
        let dab = mark.dab;
        let row = y as usize % SIDE;
        let py = y as f32 + 0.5;
        while x < stop {
            let column = x as usize % SIDE;
            let src = surface.row(x, y);
            let selection = surface.mask(x, y);
            let mut n = (stop - x) as usize;
            n = n.min(SIDE - column).min(src.len());
            if let Some(mask) = selection { n = n.min(mask.len()); }
            assert_ne!(n, 0, "empty surface span");
            let key = (x / SIDE as u32, y / SIDE as u32);
            let mut store = Some(&mut self.pages);
            let mut cached = None;
            for i in 0..n {
                if selection.is_some_and(|m| m[i] == 0) { continue; }
                let px = (x as usize + i) as f32 + 0.5;
                let mut cover = head.coverage(px, py);
                for other in variants { cover = cover.max(other.coverage(px, py)); }
                let amount = unit(cover * dab.flow);
                if amount == 0 && !(fine && dynamic && cover > 0. && !mark.secondary) {
                    continue;
                }
                let masks = cached.get_or_insert_with(|| {
                    store.take().unwrap().entry(key).or_default()
                });
                let k = row * SIDE + column + i;
                if mark.secondary {
                    let mask = masks.b.get_or_insert_with(|| vec![0; SIDE * SIDE].into_boxed_slice());
                    let prior = mask[k];
                    if fine {
                        let density = f64::from(cover) * f64::from(dab.flow);
                        mask[k] = (f64::from(prior) + f64::from(u16::MAX - prior) * density).round() as u16;
                    } else {
                        mask[k] = prior + mul(u16::MAX - prior, amount);
                    }
                    if prior == mask[k] { continue; }
                } else {
                    let page = masks.a.get_or_insert_with(|| Page::new(dynamic));
                    let ink = if tool != Tool::Brush {
                        dab.color
                    } else if variants.is_empty() {
                        head.source(px, py, dab.color)
                    } else {
                        head.shared_source(variants, px, py, cover, dab.color)
                    };
                    let mut raised = false;
                    if let Some(peaks) = page.peaks.as_deref_mut() {
                        let paper = if material { head.paper_limit(px, py) } else { 1. };
                        let limit = unit(dab.ceiling * paper);
                        raised = peaks[k] < limit;
                        peaks[k] = peaks[k].max(limit);
                    }
                    let deposit = &mut page.data[k];
                    let prior = deposit.paint;
                    if fine {
                        deposit.add_density(src[i], ink, f64::from(cover) * f64::from(dab.flow));
                    } else {
                        deposit.add(src[i], ink, amount);
                    }
                    if !raised && prior == deposit.paint { continue; }
                }
                masks.rows[row] |= 1 << (column + i);
                if !masks.listed {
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

    pub(crate) fn resolve_dual(
        &mut self, surface: &mut impl Surface, brush: &Brush, tip: &DualTip,
        tool: Tool, alpha: u16, movement: [f32; 2],
    ) {
        let Some(mut layers) = self.dual.take() else { return };
        let transport = tool == Tool::Smudge;
        let mut source = [0.; 2];
        if transport {
            layers.pending[0] += movement[0];
            layers.pending[1] += movement[1];
            let [x, y] = layers.pending;
            let distance = x.hypot(y);
            // Down only collects the first pair of masks. Conversely a
            // short move can precede both of the next spaced impressions.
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
            if plane.dirty.is_empty() { continue; }
            if transport {
                let delta = plane.arm.vector(source);
                if delta != [0.; 2] {
                    self.transport_dual(surface, plane, &paint, delta);
                }
                // A pickup consumes both temporary planes. A later mark
                // must never drag through an old secondary footprint.
                plane.dirty.clear();
                plane.pages.clear();
            } else {
                for (i, j) in plane.dirty.drain(..) {
                    let masks = plane.pages.get_mut(&(i, j)).unwrap();
                    masks.listed = false;
                    if masks.a.is_some() {
                        for row in 0..SIDE {
                            if masks.rows[row] != 0 {
                                let x = i * SIDE as u32;
                                let y = j * SIDE as u32 + row as u32;
                                self.combine_dual(surface, masks, &paint, x, y, x);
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
    fn transport_dual(
        &mut self, surface: &mut impl Surface, plane: &mut Plane,
        paint: &Resolve<'_>, delta: [f32; 2],
    ) {
        let [w, h] = surface.size();
        let reverse = delta[1] < 0.;
        let mut left = w;
        let mut right = 0;
        plane.dirty.retain(|key| {
            if plane.pages[key].a.is_none() { return false; }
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
            for pos in 0..SIDE {
                let row = if reverse { SIDE - pos - 1 } else { pos };
                let y = strip[0].1 * SIDE as u32 + row as u32;
                if y >= h { continue; }
                let mut read = false;
                for key in strip {
                    let masks = &plane.pages[key];
                    if masks.rows[row] == 0 { continue; }
                    if !read {
                        self.drag.read(surface, left, right, y, delta, !self.scalar);
                        read = true;
                    }
                    self.combine_dual(surface, masks, paint, key.0 * SIDE as u32, y, left);
                }
            }
        }
    }

    fn combine_dual(
        &mut self, surface: &mut impl Surface, masks: &Masks, paint: &Resolve<'_>,
        start: u32, y: u32, source_x: u32,
    ) {
        let a = masks.a.as_ref().unwrap();
        let row = y as usize % SIDE;
        let bits = masks.rows[row];
        let mut col = bits.trailing_zeros() as usize;
        let end = SIDE - bits.leading_zeros() as usize;
        while col < end {
            let x = start + col as u32;
            let src = surface.row(x, y);
            let selection = surface.mask(x, y);
            let mut n = (end - col).min(src.len());
            if let Some(s) = selection { n = n.min(s.len()); }
            assert_ne!(n, 0, "empty surface span");
            self.changes.clear();
            self.changes.extend_from_slice(&src[..n]);
            let (mut first, mut last) = (n, 0);
            for i in 0..n {
                if bits & (1 << (col + i)) == 0 { continue; }
                let k = row * SIDE + col + i;
                let Deposit { original, paint: ink } = a.data[k];
                if ink[3] == 0 || (paint.locked && original[3] == 0) { continue; }
                let second = masks.b.as_ref().map_or(0, |b| b[k]);
                let density = paint.tip.density(ink[3], second);
                let mut cap = selection.map_or(paint.cap, |m| mul(paint.cap, m[i]));
                if let Some(peaks) = a.peaks.as_ref() { cap = mul(cap, peaks[k]); }
                let weight = mul(density, cap);
                // Subtraction can go all the way back to zero after
                // earlier output. Restore the exact untouched pixel.
                let pixel = match paint.tool {
                    _ if weight == 0 => original,
                    Tool::Smudge => {
                        let pick = self.drag.sample((x - source_x) as usize + i);
                        let gain = f64::from(weight) / 65535. * paint.brush.smudge_gain();
                        if paint.mask {
                            let mut p = original;
                            let old = f64::from(p[3]);
                            p[3] = (old + (pick.alpha - old) * gain).round() as u16;
                            p
                        } else {
                            pick.blend(original, gain, paint.locked)
                        }
                    }
                    _ if paint.mask => paint_mask(original, ink, weight, paint.tool == Tool::Eraser),
                    Tool::Eraser => erase(original, weight),
                    Tool::Brush if paint.brush.paint_mode != crate::PaintMode::default() => {
                        paint.brush.paint_mode.ink(original, ink, weight, paint.locked, x + i as u32, y)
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
    tip: &'a DualTip,
    mask: bool,
    locked: bool,
    cap: u16,
}

impl DualTip {
    fn density(&self, a: u16, b: u16) -> u16 {
        let original = f32::from(a) / 65535.;
        let target = self.mode.combine(original, f32::from(b) / 65535.);
        unit(original + self.strength * (target - original))
    }
}
