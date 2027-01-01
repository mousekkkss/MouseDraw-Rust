//! A continuous image strip. A section carries a physical width and a
//! position along one image. An image boundary, not an input event or a
//! triangle, advances the sequence. All drawing stays on the worker.

use crate::color::{erase, mul, over, paint_mask, unit};
use crate::dynamics::{Mark, Signals, Streams};
use crate::head::Head;
use crate::liquid::{Liquid, Originals};
use crate::raster::Deposit;
use crate::sequence::Picker;
use crate::symmetry::{Arm, Plan, Projection};
use crate::texture::{Address, View};
use crate::{Brush, Color, Dab, DualStroke, InkPoint, Surface, Tool, finite};
use serde::{Deserialize, Serialize, de};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ribbon {
    pub enabled: bool,
    /// Original image height / width for each sequence element. Assets
    /// decoded without padding can also use their intrinsic dimensions.
    #[serde(deserialize_with = "ratios")]
    pub aspect: Vec<f32>,
    pub scale: f32,
    pub flip_x: bool,
    pub flip_y: bool,
    /// Continuous desktop strips vary width through pressure, tilt and
    /// roundness. Native presets predating this option keep stamp dynamics.
    #[serde(skip_serializing_if = "disabled")]
    pub stable_width: bool,
}

fn disabled(flag:&bool) -> bool { !*flag }

impl Default for Ribbon {
    fn default() -> Self {
        Self { enabled: true, aspect: Vec::new(), scale: 1., flip_x: false, flip_y: false, stable_width:false }
    }
}

fn ratios<'de, D: de::Deserializer<'de>>(decoder: D) -> Result<Vec<f32>, D::Error> {
    struct Ratios;
    impl<'de> de::Visitor<'de> for Ratios {
        type Value = Vec<f32>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("at most 24 ribbon image proportions in 0.03..=64")
        }
        fn visit_seq<S: de::SeqAccess<'de>>(self, mut seq: S) -> Result<Vec<f32>, S::Error> {
            let mut ratios = Vec::new();
            while let Some(v) = seq.next_element::<f32>()? {
                if ratios.len() == 24 || !(0.03..=64.).contains(&v) {
                    return Err(de::Error::custom("丝带图像比例或数量无效"));
                }
                ratios.push(v);
            }
            Ok(ratios)
        }
    }
    decoder.deserialize_seq(Ratios)
}

impl Ribbon {
    pub(crate) fn normalize(&mut self) {
        self.scale = finite(self.scale, 1.).clamp(0.1, 8.);
        self.aspect.truncate(24);
        for v in &mut self.aspect {
            *v = finite(*v, 1.).clamp(0.03, 64.);
        }
    }

    fn length_ratio(&self, brush: &Brush, index: usize) -> f64 {
        let aspect = self.aspect.get(index).copied().unwrap_or_else(|| {
            brush.tip_at(index).map_or(1., |t| (t.height() as f32 / t.width() as f32).clamp(0.03, 64.))
        });
        (f64::from(aspect) * f64::from(self.scale)).clamp(0.03, 96.)
    }
}

impl Brush {
    /// A style-only copy may retain the switch without an attached image.
    pub fn has_ribbon(&self) -> bool {
        self.controls.ribbon.as_ref().is_some_and(|r| r.enabled)
            && self.tip_at(0).is_some_and(|t| !t.is_generated())
    }
}

/// Only allocate this state for an active strip. A normal brush keeps
/// using the original walker including its own incremental tail cache.
pub(crate) struct Strip {
    pen: Pen,
    cursor: Cursor,
    sheet: Sheet,
    prepared: bool,
    log: Vec<Option<InkPoint>>,
}

struct Pen {
    tool: Tool,
    seed: u64,
    color: Color,
    plan: Plan,
}

struct Cursor {
    last: Option<InkPoint>,
    edge: Option<Edge>,
    selector: Picker,
    image: Option<usize>,
    phase: f64,
    distance: f64,
    total: Option<f64>,
    next_mask: f64,
    heading: f32,
    initial: Option<f32>,
    speed: f32,
    streams: Streams,
    liquid: Liquid,
}

impl Cursor {
    fn new(seed: u64) -> Self {
        Self {
            last: None, edge: None, selector: Picker::default(), image: None, phase: 0.,
            distance: 0., total: None, next_mask: 0., heading: 0., initial: None, speed: 0.,
            streams: Streams::new(seed), liquid: Liquid::default(),
        }
    }

    fn lift(&mut self) {
        self.last = None;
        self.edge = None;
        self.speed = 0.;
        // Keep the pattern phase and both random streams across a dry gap.
    }

    fn signals(&self, point: InkPoint, distance: f64) -> Signals {
        Signals {
            point, distance, total: self.total, speed: self.speed, direction: self.heading,
            initial: self.initial, continuous: true, spray: false,
        }
    }

    fn select(&mut self, brush: &Brush, seed: u64, p: InkPoint) -> usize {
        *self.image.get_or_insert_with(|| {
            brush.sequence.as_ref().map_or(0, |seq| self.selector.choose(
                seq, seed as u32, brush.calibrated_pressure(p.pressure),
                (p.tilt_x.hypot(p.tilt_y) / brush.max_tilt).min(1.), self.speed,
            ))
        })
    }
}

impl Strip {
    pub(crate) fn track(&mut self, memory: &crate::StrokeMemory) {
        self.sheet.memory = memory.clone();
    }

    pub(crate) fn new(brush: &Brush, tool: Tool, color: Color, seed: u64) -> Option<Box<Self>> {
        if tool == Tool::Smudge || !brush.has_ribbon() { return None; }
        Some(Box::new(Self {
            pen: Pen { tool, seed, color, plan: Plan::new(brush.symmetry, brush.symmetry_angle) },
            cursor: Cursor::new(seed),
            sheet: Sheet::default(),
            prepared: false,
            log: Vec::new(),
        }))
    }

    pub(crate) fn lift(&mut self) {
        if self.cursor.last.is_some() && !self.log.is_empty() {
            if !self.sheet.memory.space(&mut self.log, 1) { return; }
            self.log.push(None);
        }
        self.cursor.lift();
    }

    pub(crate) fn push(&mut self, brush: &mut Brush, p: InkPoint, dst: &mut impl Surface, out: &mut Vec<Dab>) {
        if self.sheet.memory.refused() { return; }
        if !self.prepared {
            if brush.has_head_profile() || brush.has_procedural() {
                brush.prepare_procedural();
            }
            // A strip has no stamping centres. A legacy attached mask uses
            // the author's brush spacing unless it owns a separate schedule.
            if let Some(dual) = brush.dual.as_mut()
                && dual.strength > 0. && dual.independent.is_none()
            {
                dual.independent = Some(DualStroke {
                    spacing: brush.spacing, press: brush.pressure_size, scatter: 0.,
                    ..Default::default()
                });
            }
            self.prepared = true;
        }
        self.sheet.journal = !dst.has_baseline() && (brush.needs_length() || brush.uses_liquid());
        if brush.needs_length() {
            if !self.sheet.memory.space(&mut self.log, 1) { return; }
            self.log.push(Some(p));
        }
        self.cursor.step(&self.pen, brush, &mut self.sheet, dst, p, out);
        self.sheet.resolve_wet(brush, &self.pen, dst);
    }

    pub(crate) fn seal(&mut self, b: &mut Brush, end: InkPoint, dst: &mut impl Surface, out: &mut Vec<Dab>) {
        if self.sheet.memory.refused() { return; }
        let tap_contact = self.cursor.last;
        if self.cursor.last != Some(end) { self.push(b, end, dst, out); }
        if !self.log.is_empty() && self.cursor.distance > 0. {
            let length = self.cursor.distance;
            self.cursor = Cursor::new(self.pen.seed);
            self.cursor.total = Some(length);
            if dst.has_baseline() { dst.reset_to_baseline(); }
            else { self.sheet.originals.restore(dst); }
            self.sheet.pages.clear();
            self.sheet.journal = !dst.has_baseline() && b.uses_liquid();
            let mut scratch = Vec::new();
            for p in self.log.drain(..) {
                if let Some(p) = p {
                    self.cursor.step(&self.pen, b, &mut self.sheet, dst, p, &mut scratch);
                    scratch.clear();
                } else {
                    self.cursor.lift();
                }
            }
        }
        // A stationary tap places a complete image centred on the contact.
        if let Some(mut a) = self.cursor.edge
            && a.normal == [0., 0.]
            && let Some(p) = tap_contact
        {
            let index = self.cursor.select(b, self.pen.seed, p);
            let ratio = b.controls.ribbon.as_ref().unwrap().length_ratio(b, index);
            a.width /= ratio.max(1.);
            let length = a.width * ratio;
            a.normal = [1., 0.];
            let mut z = a;
            a.dab.y -= (0.5 * length) as f32;
            z.dab.y += (0.5 * length) as f32;
            self.sheet.draw(&self.pen, b, dst, Patch { a, z, index, start: 0., stop: 1., length });
        }
        self.sheet.resolve_wet(b, &self.pen, dst);
    }
}

#[derive(Clone, Copy)]
struct Edge {
    dab: Dab,
    width: f64,
    normal: [f64; 2],
}

struct Patch {
    a: Edge,
    z: Edge,
    index: usize,
    start: f64,
    stop: f64,
    length: f64,
}

#[inline]
fn lerp(a: f64, b: f64, t: f64) -> f64 { a + (b - a) * t }

impl Edge {
    fn between(self, other: Self, t: f64) -> Self {
        if t >= 1. { return other; }
        let mix = |a: f32, b: f32| lerp(a.into(), b.into(), t) as f32;
        let x = lerp(self.normal[0], other.normal[0], t);
        let y = lerp(self.normal[1], other.normal[1], t);
        let length = x.hypot(y).max(f64::EPSILON);
        Self {
            width: lerp(self.width, other.width, t),
            normal: [x / length, y / length],
            dab: Dab {
                x: mix(self.dab.x, other.dab.x),
                y: mix(self.dab.y, other.dab.y),
                flow: mix(self.dab.flow, other.dab.flow),
                ceiling: mix(self.dab.ceiling, other.dab.ceiling),
                ..other.dab
            },
        }
    }
}

impl Cursor {
    fn step(&mut self, pen: &Pen, b: &Brush, sheet: &mut Sheet, dst: &mut impl Surface,
        p: InkPoint, out: &mut Vec<Dab>)
    {
        let old = self.last.replace(p);
        let a = old.unwrap_or(p);
        let dx = f64::from(p.x) - f64::from(a.x);
        let dy = f64::from(p.y) - f64::from(a.y);
        let length = dx.hypot(dy);
        let base = self.distance;
        self.distance += length;
        if old.is_some() {
            let ms = (p.time_us.saturating_sub(a.time_us) as f64 * 0.001).min(500.);
            let ms = if ms > 0. { ms } else { 8.3333 };
            let speed = (length / ms / f64::from(b.speed_limit)).min(1.) as f32;
            self.speed += (1. - b.speed_damping) * (speed - self.speed);
            if length < 0.00001 {
                // In particular a pressure-zero up does not shrink a tap.
                return;
            }
            self.heading = dy.atan2(dx) as f32;
            self.initial.get_or_insert(self.heading);
        }
        // A malformed jump far outside the canvas must not force hundreds
        // of millions of pattern repetitions. Preserve the visible segment.
        let [w,h] = dst.size();
        let reach = f64::from(w).hypot(f64::from(h)) + 2. * f64::from(b.size) + 6.;
        let mut lo = 0_f64;
        let mut hi = 1_f64;
        if length > 2. * reach {
            for (start, diff, side) in [(a.x, dx, w), (a.y, dy, h)] {
                let x = f64::from(start);
                if diff == 0. {
                    if x < -reach || x > f64::from(side) + reach { hi = -1.; }
                    continue;
                }
                let l = (-reach - x) / diff;
                let r = (f64::from(side) + reach - x) / diff;
                lo = lo.max(l.min(r));
                hi = hi.min(l.max(r));
            }
        }
        if lo > 0. || hi < lo { self.edge = None; }
        if hi < lo {
            self.next_mask = self.distance;
            return;
        }
        let step = (0.14 * f64::from(b.size)).clamp(2., 18.);
        let sections = (length * (hi-lo) / step).ceil().clamp(1., 2048.) as u32;
        let first = if old.is_some() && self.edge.is_none() { 0 } else { 1 };
        // A wide strip may run out of its pixel budget before the next
        // station. Do not grow a second, infallible send buffer afterwards.
        if sheet.memory.refused() || !sheet.memory.space(out, (sections + 1 - first) as usize) {
            return;
        }
        for i in first..=sections {
            let t = lerp(lo, hi, f64::from(i) / f64::from(sections));
            let point = a.between(p, t);
            let s = self.signals(point, base + length * t);
            let mut dab = if b.controls.ribbon.as_ref().is_some_and(|r| r.stable_width) {
                b.ribbon_station(s, pen.seed, &mut self.streams, pen.color)
            } else {
                let frame = b.frame(s, pen.seed, &mut self.streams);
                frame.mark(b, pen.seed, &mut self.streams, pen.color).dab
            };
            dab.x = point.x;
            dab.y = point.y;
            dab.break_before = self.edge.is_none() && base > 0.;
            if pen.tool == Tool::Brush && b.uses_liquid() && !dst.mask_paint() {
                self.liquid.pick(b, &mut dab, pen.color, |x,y| sheet.originals.read(dst,x,y), dst.size());
                dab.opacity = b.opacity * dab.flow;
            }
            let width = (2. * f64::from(dab.radius) * f64::from(dab.ratio)).clamp(0.5, 4100.);
            let mut z = Edge { dab, width, normal: [0., 0.] };
            if let Some(previous) = self.edge {
                self.join(pen, b, sheet, dst, previous, &mut z, point);
                if sheet.memory.refused() { return; }
            }
            z.dab.tip_index = self.image.unwrap_or(0);
            self.edge = Some(z);
            out.push(z.dab);
        }
        if b.independent_dual() {
            self.next_mask = self.next_mask.max(base + length * lo);
            while self.next_mask <= base + length * hi {
                if sheet.memory.refused() { return; }
                let t = if length > 0. { ((self.next_mask-base) / length).clamp(0., 1.) } else { 1. };
                let mut s = self.signals(a.between(p, t), self.next_mask);
                s.continuous = false;
                self.next_mask += b.secondary_marks(s, pen.seed, &mut self.streams, |m| {
                    sheet.mask(pen, b, dst, m);
                });
            }
        }
        if hi < 1. {
            self.edge = None;
            self.next_mask = self.distance;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn join(&mut self, pen: &Pen, b: &Brush, sheet: &mut Sheet, dst: &mut impl Surface,
        mut a: Edge, z: &mut Edge, point: InkPoint)
    {
        let dx = f64::from(z.dab.x) - f64::from(a.dab.x);
        let dy = f64::from(z.dab.y) - f64::from(a.dab.y);
        let travel = dx.hypot(dy);
        if travel < 0.00001 {
            z.normal = a.normal;
            return;
        }
        z.normal = [dy / travel, -dx / travel];
        let turn = a.normal[0] * z.normal[0] + a.normal[1] * z.normal[1];
        // A folded cross-section at a reversal would turn the image inside out.
        if a.normal == [0., 0.] || turn < -0.2 { a.normal = z.normal; }
        let r = b.controls.ribbon.as_ref().unwrap();
        let average = 0.5 * (a.width + z.width);
        let mut cut = a;
        let mut done = 0.;
        while done + 1e-7 < travel {
            let index = self.select(b, pen.seed, point);
            let length = (average * r.length_ratio(b, index)).max(0.75);
            let advance = (travel - done).min((1. - self.phase) * length);
            done += advance;
            let stop = (self.phase + advance / length).min(1.);
            let next = a.between(*z, done / travel);
            sheet.draw(pen, b, dst, Patch { a: cut, z: next, index, start: self.phase, stop, length });
            cut = next;
            if stop >= 1. - 1e-8 {
                self.phase = 0.;
                self.image = None;
            } else { self.phase = stop; }
        }
    }
}

/// Interpolate physical cross-strip distance and width independently.
/// Dividing only at the sample avoids a visible kink on the diagonal of
/// a tapering quad. The two triangles use the same half-open edge rule.
#[derive(Clone, Copy)]
struct Vertex {
    x: f64,
    y: f64,
    cross: f64,
    phase: f64,
    width: f64,
    flow: f64,
    limit: f64,
}

impl Vertex {
    fn mix(self, b: Self, t: f64) -> Self {
        Self {
            x: lerp(self.x, b.x, t), y: lerp(self.y, b.y, t),
            cross: lerp(self.cross, b.cross, t), phase: lerp(self.phase, b.phase, t),
            width: lerp(self.width, b.width, t), flow: lerp(self.flow, b.flow, t),
            limit: lerp(self.limit, b.limit, t),
        }
    }

    fn row(self, b: Self, y: f64) -> Self {
        if self.y == b.y { return self; }
        self.mix(b, ((y - self.y) / (b.y - self.y)).clamp(0., 1.))
    }
}

fn cut(v: f64) -> u32 { (v - 0.50000001).ceil() as u32 }

const TILE: usize = crate::wet::SIDE;
const AREA: usize = TILE * TILE;
#[derive(Default)]
struct Sheet {
    memory: crate::StrokeMemory,
    pages: HashMap<(u32, u32), Page>,
    originals: Originals,
    journal: bool,
    wet: Option<Box<crate::wet::Pending>>,
}
#[derive(Default)]
struct Page {
    ink: Option<Box<[Pigment]>>,
    // Dry editor spans can borrow the exact pre-stroke plane. Standalone
    // targets and deferred wet transfers retain their original values here.
    base: Option<Box<[Color]>>,
    mask: Option<Box<[u16]>>,
    // Only tiles reached by a non-original arm need these two bytes
    // per pixel. A 24-way fan does not require 24 colour planes.
    owners: Option<Box<[[u8; 2]]>>,
}
#[derive(Clone, Copy, Default)]
struct Pigment {
    paint: Color,
    peak: u16,
}
struct Sample {
    density: f64,
    color: Color,
    peak: u16,
}

fn directions<'a>(p: &Projection<'a>) -> impl Iterator<Item = (u8, Arm)> + 'a {
    let mut pending = p.overlaps;
    let arms = p.all;
    std::iter::once((p.index as u8, p.arm)).chain(std::iter::from_fn(move || {
        if pending == 0 { return None; }
        let i = pending.trailing_zeros() as usize;
        pending &= pending - 1;
        Some((i as u8, arms[i]))
    }))
}

impl Sheet {
    fn resolve_wet(&mut self, brush: &Brush, pen: &Pen, dst: &mut impl Surface) {
        if let Some(mut pending) = self.wet.take() {
            pending.resolve(self, dst, brush, pen.tool, pen.color[3]);
            self.wet = Some(pending);
        }
    }

    fn draw(&mut self, pen: &Pen, b: &Brush, dst: &mut impl Surface, patch: Patch) {
        let Patch { a, z, index, start, stop, length } = patch;
        let Some(source) = b.tip_at(index) else { return; };
        let ribbon = b.controls.ribbon.as_ref().unwrap();
        let width = 0.5 * (a.width + z.width);
        let scale = (width / f64::from(source.width())).max(length / f64::from(source.height()));
        let image = source.view(scale as f32);
        let mark = Mark::fixed(z.dab, pen.seed);
        // Visiting as a swept path compares *both* section centres at a
        // symmetry axis. A coincident pair should not double the flow.
        pen.plan.visit(b, Tool::Smudge, dst.size(), mark, Some(a.dab), |pr| {
            let vertex = |arm: Arm, e: Edge, at: Dab, side: f64, t: f64| {
                let normal = arm.vector(e.normal.map(|v| v as f32));
                let d = side * (e.width + 1.) * 0.5;
                Vertex {
                    x: f64::from(at.x) + f64::from(normal[0]) * d,
                    y: f64::from(at.y) + f64::from(normal[1]) * d,
                    cross: if ribbon.flip_x { -d } else { d },
                    phase: if ribbon.flip_y { 1. - t } else { t },
                    width: e.width, flow: f64::from(e.dab.flow), limit: f64::from(e.dab.ceiling),
                }
            };
            let first = pr.prior.unwrap();
            let last = pr.mark.dab;
            for (id, arm) in directions(&pr) {
                let tl = vertex(arm, a, first, -1., start);
                let tr = vertex(arm, a, first, 1., start);
                let br = vertex(arm, z, last, 1., stop);
                let bl = vertex(arm, z, last, -1., stop);
                for triangle in [[tl, tr, br], [tl, br, bl]] {
                    if pen.tool == Tool::Brush && image.colored() {
                        self.triangle::<true>(pen, b, dst, &pr, id, image, triangle);
                    } else {
                        self.triangle::<false>(pen, b, dst, &pr, id, image, triangle);
                    }
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn triangle<const RGB: bool>(&mut self, pen: &Pen, b: &Brush, dst: &mut impl Surface, pr: &Projection<'_>,
        id: u8, image: View<'_>, mut triangle: [Vertex; 3])
    {
        let [w,h] = dst.size();
        triangle.sort_unstable_by(|u,v| u.y.total_cmp(&v.y));
        let [a, m, z] = triangle;
        if z.y - a.y < 1e-8 { return; }
        let tint = pr.mark.dab.color;
        for y in cut(a.y)..cut(z.y).min(h) {
            let center = f64::from(y) + 0.5;
            let mut left = a.row(z, center);
            let mut right = if center < m.y { a.row(m, center) } else { m.row(z, center) };
            if right.x < left.x { std::mem::swap(&mut left, &mut right); }
            let width = right.x - left.x;
            if width < 1e-8 { continue; }
            let start = cut(left.x);
            let end = cut(right.x).min(w);
            let (x, stop) = pr.crop.map_or((start, end), |(c, pivot)| c.row(start, end, y, pivot));
            if x >= stop { continue; }
            self.row(pen, b, dst, x, stop, y, id, false, |x| {
                let t = ((f64::from(x) + 0.5 - left.x) / width).clamp(0., 1.);
                let q = left.mix(right, t);
                let fringe = ((q.width + 1.) * 0.5 - q.cross.abs()).clamp(0., 1.);
                if fringe == 0. || q.flow <= 0. { return None; }
                let u = (0.5 + q.cross / q.width).clamp(0., 1.) as f32;
                let v = q.phase.clamp(0., 1.) as f32;
                // A coloured strip needs the very same four texels for the
                // alpha and its premultiplied pigment. Preserve the f32 alpha
                // interpolation, then the ordered f64 colour weights.
                let (density, color) = if RGB {
                    let stamp = image.stamp(u, v);
                    let density = f64::from(stamp.coverage()) * fringe * q.flow;
                    if density <= 0. { return None; }
                    (density, stamp.ink(tint))
                } else {
                    let density = f64::from(image.sample(u, v, Address::Clamp)) * fringe * q.flow;
                    if density <= 0. { return None; }
                    (density, tint)
                };
                Some(Sample { density, color, peak: (65535. * q.limit).round() as u16 })
            });
        }
    }

    fn mask(&mut self, pen: &Pen, b: &Brush, dst: &mut impl Surface, mark: Mark) {
        let [w,h] = dst.size();
        pen.plan.visit(b, pen.tool, [w,h], mark, None, |p| {
            for (id, arm) in directions(&p) {
                let head = Head::new(b, p.mark, false, arm, [w,h]);
                let [l,t,r,bottom] = head.bounds(w,h);
                for y in t..bottom {
                    let (x, stop) = p.crop.map_or((l,r), |(c,pivot)| c.row(l,r,y,pivot));
                    self.row(pen, b, dst, x, stop, y, id, true, |x| {
                        let coverage = head.coverage(x as f32 + 0.5, y as f32 + 0.5);
                        (coverage > 0.).then(|| Sample {
                            density: f64::from(coverage) * f64::from(mark.dab.flow),
                            color: [0;4], peak: 0,
                        })
                    });
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn row(&mut self, pen: &Pen, b: &Brush, dst: &mut impl Surface, mut x: u32, end: u32,
        y: u32, arm: u8, secondary: bool, mut sample: impl FnMut(u32) -> Option<Sample>)
    {
        let mask = dst.mask_paint();
        let locked = !mask && dst.alpha_lock();
        let deposition = b.deposition(pen.tool, mask);
        let wet = b.has_wet_edges(pen.tool);
        if locked && pen.tool == Tool::Eraser { return; }
        let cap = if pen.tool == Tool::Eraser { unit(b.opacity) } else { mul(unit(b.opacity), pen.color[3]) };
        if cap == 0 { return; }
        let mut output = [[0;4]; TILE];
        let mut current_scan = crate::EMPTY_SCAN;
        let mut baseline_scan = crate::EMPTY_SCAN;
        let shared = !wet && dst.immutable_pickup();
        while x < end {
            let old = dst.scan(x, y, &mut current_scan);
            let selection = if wet { None } else { dst.mask(x, y) };
            let col = x as usize % TILE;
            let n = (end - x) as usize;
            let baseline = if shared {
                Some(dst.scan_baseline(x, y, &mut baseline_scan).expect("immutable ribbon surface"))
            } else { None };
            let n = n.min(old.len()).min(TILE - col).min(selection.map_or(n, |v| v.len()))
                .min(baseline.map_or(n, |v| v.len()));
            assert!(n > 0, "empty ribbon span");
            let key = (x / TILE as u32, y / TILE as u32);
            if self.memory.refused() { return; }
            let mut pages = Some(&mut self.pages);
            let mut page = None;
            let (mut first, mut last) = (n, 0);
            output[..n].copy_from_slice(&old[..n]);
            for i in 0..n {
                let bound = selection.map_or(cap, |s| mul(cap, s[i]));
                if bound == 0 || (!wet && locked && old[i][3] == 0) { continue; }
                let at = x + i as u32;
                let Some(q) = sample(at) else { continue; };
                if q.density * 65535. < 0.5 { continue; }
                if let Some(table) = pages.take() {
                    if !self.memory.room(table) { return; }
                    page = Some(table.entry(key).or_default());
                }
                let page = page.as_deref_mut().unwrap();
                let k = (y as usize % TILE) * TILE + col + i;
                // Repainting with one arm accumulates. Across arms use a
                // union, including taps whose mirrored ends are reversed.
                // Equal coverage retains the original direction's RGB.
                let channel = usize::from(secondary);
                let owner = page.owners.as_ref().map_or(0, |owners| owners[k][channel]);
                let replace = arm != owner;
                if replace {
                    let before = if secondary {
                        page.mask.as_ref().map_or(0, |m| m[k])
                    } else {
                        page.ink.as_ref().map_or(0, |ink| ink[k].paint[3])
                    };
                    let incoming = (q.density * 65535.).round() as u16;
                    if incoming < before || (incoming == before && owner < arm) { continue; }
                    if page.owners.is_none() { page.owners = self.memory.words([0; 2], AREA); }
                    let Some(owners) = &mut page.owners else { return; };
                    owners[k][channel] = arm;
                }
                if secondary {
                    if page.mask.is_none() { page.mask = self.memory.words(0, AREA); }
                    let Some(plane) = &mut page.mask else { return; };
                    let prior = if replace { 0. } else { f64::from(plane[k]) };
                    plane[k] = (prior + (65535. - prior) * q.density).round() as u16;
                } else {
                    if page.ink.is_none() {
                        if !shared {
                            page.base = self.memory.words([0; 4], AREA);
                            if page.base.is_none() { return; }
                        }
                        page.ink = self.memory.words(Pigment::default(), AREA);
                    }
                    let Some(paint) = &mut page.ink else { return; };
                    let cell = &mut paint[k];
                    if cell.paint[3] == 0 {
                        if let Some(base) = &mut page.base { base[k] = old[i]; }
                    } else if replace {
                        *cell = Pigment::default();
                    }
                    let mut deposit = Deposit { paint: cell.paint, original: [0; 4] };
                    deposit.add_density([0; 4], q.color, q.density);
                    cell.paint = deposit.paint;
                    cell.peak = cell.peak.max(q.peak);
                }
                if wet { continue; }
                let Some(plane) = &page.ink else { continue; };
                let Pigment { paint, peak } = plane[k];
                if paint[3] == 0 { continue; }
                let original = if let Some(base) = &page.base { base[k] }
                    else { baseline.expect("pre-stroke row")[i] };
                let mut amount = paint[3];
                if let Some(tip) = b.dual.as_ref().filter(|d| d.strength > 0.) {
                    amount = tip.density(amount, page.mask.as_ref().map_or(0, |m| m[k]));
                }
                let weight = if let Some(effect) = deposition {
                    mul(effect.coverage(amount, peak, original[3]), bound)
                } else {
                    mul(amount, mul(bound, peak))
                };
                let result = if weight == 0 { original }
                else if mask { paint_mask(original, paint, weight, pen.tool == Tool::Eraser) }
                else if pen.tool == Tool::Eraser { erase(original, weight) }
                else if b.ink_mode() != Default::default() {
                    b.lay_ink(original, paint, weight, locked, at, y)
                } else { over(original, paint, weight, locked) };
                if result != old[i] {
                    output[i] = result;
                    first = first.min(i);
                    last = i + 1;
                }
            }
            if wet && page.is_some() {
                self.wet.get_or_insert_with(|| crate::wet::Pending::new(&self.memory)).touch(x, y, n);
            }
            if first < last && self.journal {
                self.originals.save(dst, x + first as u32, x + last as u32, y);
            }
            while first < last {
                let row = dst.row_mut(x + first as u32, y);
                let size = row.len().min(last-first);
                assert!(size > 0, "empty writable ribbon span");
                row[..size].copy_from_slice(&output[first..first+size]);
                first += size;
            }
            x += n as u32;
        }
    }
}

impl crate::wet::Source for Sheet {
    fn contains_ink(&self, key: (u32,u32)) -> bool {
        self.pages.get(&key).is_some_and(|p| p.ink.is_some())
    }

    fn read_ink(&self, key: (u32,u32), patch: crate::wet::Patch<'_>,
        brush: &Brush, transfer: crate::deposition::Transfer)
    {
        let Some(page) = self.pages.get(&key) else { return };
        let Some(plane) = &page.ink else { return };
        let original = page.base.as_deref().expect("wet ribbon originals");
        let tip = brush.dual.as_ref().filter(|d| d.strength > 0.);
        patch.read(|k| {
            let p = plane[k];
            let second = page.mask.as_ref().map_or(0, |v| v[k]);
            let deposit = Deposit { original: original[k], paint: p.paint };
            crate::wet::Cell::from(deposit, p.peak, second, tip, transfer)
        });
    }

    fn apply_ink(&mut self, dst: &mut impl Surface, x: u32, y: u32, pixels: &[Color]) {
        if self.journal {
            self.originals.save(dst, x, x + pixels.len() as u32, y);
        }
        let mut i = 0;
        while i < pixels.len() {
            let row = dst.row_mut(x + i as u32, y);
            let n = row.len().min(pixels.len() - i);
            assert!(n > 0, "empty writable ribbon span");
            row[..n].copy_from_slice(&pixels[i..i+n]);
            i += n;
        }
    }
}
