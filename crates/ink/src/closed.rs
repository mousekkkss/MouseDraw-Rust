//! A live, even-odd path. Appending C replaces the closing edge BA with
//! BC and CA. Only triangle ABC changes parity. The traced edge BC has
//! a one-pixel rim, but the temporary closing edge never has one.
//!
//! Track crossings per arm. Their union, earlier subpaths and the rim
//! are resolved *before* applying a single opacity to the original pixel.
//! Narrow updates never need to revisit a filled rectangle.
use crate::color::{erase, mul, over, paint_mask, unit};
use crate::liquid::Originals;
use crate::symmetry::{Arm, Plan};
use crate::{Brush, Color, InkPoint, Surface, Tool};
use std::collections::HashMap;

const LANES: usize = 8;
const Q: i64 = 65536;
const FULL: i64 = LANES as i64 * Q;
type Span = (i64, i64);
type Point = [f64; 2];

/// Sorted disjoint intervals. Endpoints are in Q16 document space, except
/// for dirty intervals which are aligned to whole pixels.
fn union(spans: &mut Vec<Span>, (mut l, mut r): Span) {
    if l >= r { return; }
    let i = spans.partition_point(|&(_, b)| b < l);
    let mut j = i;
    while j < spans.len() && spans[j].0 <= r {
        l = l.min(spans[j].0);
        r = r.max(spans[j].1);
        j += 1;
    }
    if j == i {
        spans.insert(i, (l,r));
    } else {
        spans[i] = (l,r);
        if j > i+1 { spans.drain(i+1..j); }
    }
}

#[derive(Default)]
struct Band {
    cuts: Vec<(i64,u32)>,
    rim: Vec<Span>,
    dot: Vec<Span>,
}

impl Band {
    fn toggle(&mut self, x: i64, bit: u32) {
        match self.cuts.binary_search_by_key(&x, |v|v.0) {
            Ok(i) => {
                self.cuts[i].1 ^= bit;
                if self.cuts[i].1 == 0 { self.cuts.remove(i); }
            }
            Err(i) => self.cuts.insert(i, (x,bit)),
        }
    }

    fn spans(&self, out: &mut Vec<Span>, memory: &crate::StrokeMemory) -> bool {
        out.clear();
        // Each complete pair of crossings adds at most one interval.
        let count = self.rim.len() + self.dot.len() + self.cuts.len() / 2;
        if !memory.space(out, count) { return false; }
        out.clone_from(&self.rim);
        for &d in &self.dot { union(out, d); }
        let mut arms = 0;
        let mut start = 0;
        for &(x, mask) in &self.cuts {
            if arms == 0 { start = x; }
            arms ^= mask;
            if arms == 0 { union(out, (start,x)); }
        }
        debug_assert_eq!(arms,0);
        true
    }

    fn freeze(&mut self, tmp: &mut Vec<Span>, memory: &crate::StrokeMemory) {
        if self.cuts.is_empty() && self.dot.is_empty() { return; }
        if !self.spans(tmp, memory) { return; }
        self.cuts.clear();
        self.dot.clear();
        std::mem::swap(tmp, &mut self.rim);
    }
}

#[derive(Default)]
struct Row {
    lanes: [Band; LANES],
    dirty: Vec<Span>,
    pending: bool,
}

fn dirty(list: &mut Vec<Span>, (a,b): Span) {
    union(list, (a / Q, (b + Q - 1) / Q));
}

fn clip(lo: f64, hi: f64, (left,right): Span) -> Option<Span> {
    let l = ((lo * Q as f64).round() as i64).max(left);
    let r = ((hi * Q as f64).round() as i64).min(right);
    (l < r).then_some((l,r))
}

fn crossing(mut a: Point, mut b: Point, y: f64) -> Option<f64> {
    if b[1] < a[1] { std::mem::swap(&mut a, &mut b); }
    // The same directed evaluation makes consecutive closing edges cancel
    // exactly, including a vertex on a sample line and reversed contours.
    (a[1] <= y && y < b[1]).then(|| a[0] + (y-a[1]) * (b[0]-a[0]) / (b[1]-a[1]))
}

fn triangle(a: Point, b: Point, c: Point, y: f64, bounds: Span) -> Option<Span> {
    let mut xs = [(a,b), (b,c), (c,a)].into_iter().filter_map(|(p,q)| crossing(p,q,y));
    let (l,r) = (xs.next()?, xs.next()?);
    clip(l.min(r),l.max(r),bounds)
}

struct Edge {
    b: Point,
    c: Point,
    offset: Point,
    radius: f64,
}
impl Edge {
    fn new(b: Point, c: Point, radius: f64) -> Self {
        let (dx,dy) = (c[0]-b[0], c[1]-b[1]);
        let k = radius / dx.hypot(dy).max(1e-15);
        Self { b, c, offset: [-dy*k, dx*k], radius }
    }

    /// Horizontal intersection of a round-ended strip. End discs and the
    /// finite segments of the two parallel sides form its convex hull.
    fn span(&self, y: f64, bounds: Span) -> Option<Span> {
        let (a,b) = (self.b,self.c);
        let r = self.radius;
        if y < a[1].min(b[1])-r || y > a[1].max(b[1])+r { return None; }
        let (mut l,mut h) = (f64::INFINITY, f64::NEG_INFINITY);
        for [cx,cy] in [a,b] {
            let k = r*r - (cy-y)*(cy-y);
            if k >= 0. {
                let x = k.sqrt();
                l = l.min(cx-x);
                h = h.max(cx+x);
            }
        }
        if a[1] != b[1] {
            for sign in [-1.,1.] {
                let t = (y - (a[1] + self.offset[1]*sign)) / (b[1]-a[1]);
                if (0. ..=1.).contains(&t) {
                    let x = a[0] + self.offset[0]*sign + (b[0]-a[0])*t;
                    l = l.min(x);
                    h = h.max(x);
                }
            }
        }
        clip(l,h,bounds)
    }
}

#[derive(Default)]
pub(crate) struct Closed {
    pub(crate) memory: crate::StrokeMemory,
    first: Option<[f32;2]>,
    last: Option<[f32;2]>,
    rows: HashMap<u32,Row>,
    touched: Vec<u32>,
    // An initial tap is slightly wider than the actual stroke. Replace
    // it on the first movement instead of leaving a lump at every start.
    dots: Vec<u32>,
    open: Vec<u32>,
    tmp: Vec<Span>,
    delta: Vec<i32>,
    originals: Originals,
}

fn project(arm: Arm, pivot: [f32;2], p: [f32;2]) -> Point {
    if matches!(arm, Arm::Original) { return p.map(f64::from); }
    let [x,y] = arm.vector([p[0]-pivot[0],p[1]-pivot[1]]);
    [f64::from(x) + f64::from(pivot[0]), f64::from(y) + f64::from(pivot[1])]
}

impl Closed {
    pub(crate) fn lift(&mut self) {
        if self.memory.refused() { return; }
        for y in self.open.drain(..) {
            let row = self.rows.get_mut(&y).unwrap();
            for lane in &mut row.lanes { lane.freeze(&mut self.tmp, &self.memory); }
            row.pending = false;
        }
        self.dots.clear();
        self.first = None;
        self.last = None;
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn push(&mut self, brush: &Brush, tool: Tool, color: Color, seed: u64,
        plan: &Plan, point: InkPoint, dst: &mut impl Surface)
    {
        let mem = &self.memory;
        if mem.refused() { return; }
        let mask = dst.mask_paint();
        let lock = dst.alpha_lock() && !mask;
        let erasing = tool == Tool::Eraser;
        let mut amount = mul(unit(brush.opacity),unit(brush.flow));
        if !erasing { amount = mul(amount,color[3]); }
        if amount == 0 || (erasing && lock) { return; }
        let next = [point.x,point.y];
        if let Some(p) = self.last
            && (p[0]-next[0]).hypot(p[1]-next[1]) < 0.001 { return; }
        let tap = self.last.is_none();
        let start = *self.first.get_or_insert(next);
        let prior = self.last.replace(next).unwrap_or(next);
        let [w,h] = dst.size();
        let pivot = brush.symmetry_center.map_or([w as f32*0.5,h as f32*0.5],
            |[x,y]| [x.min(w as f32),y.min(h as f32)]);
        for y in self.dots.drain(..) {
            let row = self.rows.get_mut(&y).unwrap();
            for lane in &mut row.lanes {
                if !mem.space(&mut row.dirty, lane.dot.len()) { return; }
                for d in lane.dot.drain(..) { dirty(&mut row.dirty,d); }
            }
            if !row.dirty.is_empty() {
                if !mem.space(&mut self.touched, 1) { return; }
                self.touched.push(y);
            }
        }
        plan.outlines(|i,arm,crop| {
            if mem.refused() { return; }
            let a = project(arm,pivot,start);
            let b = project(arm,pivot,prior);
            let c = project(arm,pivot,next);
            let edge = Edge::new(b,c,if tap {0.75} else {0.5});
            let low = (b[1].min(c[1])-edge.radius).min(a[1]).floor() as u32;
            let high = (b[1].max(c[1])+edge.radius).max(a[1]).ceil() as u32;
            let fill = !tap && a != b && a != c;
            for y in low..high.min(h) {
                let (l,r) = crop.map_or((0,w),|gate|gate.row(0,w,y,pivot));
                if l >= r { continue; }
                let bounds = (i64::from(l)*Q, i64::from(r)*Q);
                let mut target = None;
                let mut rows = Some(&mut self.rows);
                for j in 0..LANES {
                    let sy = f64::from(y) + (j as f64+0.5)/LANES as f64;
                    let inner = if fill { triangle(a,b,c,sy,bounds) } else { None };
                    let rim = edge.span(sy,bounds);
                    if inner.is_none() && rim.is_none() { continue; }
                    if let Some(table) = rows.take() {
                        if !mem.room(table) { return; }
                        let row = table.entry(y).or_default();
                        if row.dirty.is_empty() {
                            if !mem.space(&mut self.touched, 1) { return; }
                            self.touched.push(y);
                            if tap {
                                if !mem.space(&mut self.dots, 1) { return; }
                                self.dots.push(y);
                            }
                        }
                        if !row.pending {
                            if !mem.space(&mut self.open, 1) { return; }
                            row.pending = true;
                            self.open.push(y);
                        }
                        target = Some(row);
                    }
                    let row = target.as_deref_mut().unwrap();
                    if !mem.space(&mut row.dirty, 2) { return; }
                    let lane = &mut row.lanes[j];
                    if let Some(span) = inner {
                        if !mem.space(&mut lane.cuts, 2) { return; }
                        lane.toggle(span.0,1<<i);
                        lane.toggle(span.1,1<<i);
                        dirty(&mut row.dirty,span);
                    }
                    if let Some(span) = rim {
                        let dest = if tap { &mut lane.dot } else { &mut lane.rim };
                        if !mem.space(dest, 1) { return; }
                        union(dest, span);
                        dirty(&mut row.dirty,span);
                    }
                }
            }
        });
        if mem.refused() { return; }
        let paper = brush.texture.as_ref().filter(|_| brush.texture_strength > 0.).map(|t| {
            let (basis,scale) = brush.paper_projection(t);
            let view = t.view(scale);
            (view,view.repeat_mode(false),basis)
        });
        let seed = seed as u32 ^ (seed>>32) as u32;
        let modulation = |x:u32,y:u32| {
            let mut factor = 1.;
            if let Some((view,address,[a,b,c,d])) = paper {
                let (x,y) = (x as f32+0.5,y as f32+0.5);
                let mut v = view.sample(a*x+b*y,c*x+d*y,address);
                if let Some(p) = brush.paper {
                    v = ((v-p.depth*0.23)/(1.-p.depth*0.57).max(0.15)).clamp(0.,1.);
                }
                factor *= 1.-brush.texture_strength*(1.-v);
            }
            if brush.grain > 0. { factor *= crate::head::grain(x,y,seed,brush.grain); }
            unit(factor)
        };
        let mut output = [[0;4];128];
        let mut current_scan = crate::EMPTY_SCAN;
        let mut prior_scan = crate::EMPTY_SCAN;
        for y in self.touched.drain(..) {
            let row = self.rows.get_mut(&y).unwrap();
            for (lo,hi) in row.dirty.drain(..) {
                let length = (hi-lo) as usize;
                self.delta.clear();
                if !mem.space(&mut self.delta, length+2) { return; }
                self.delta.resize(length+2,0);
                for lane in &row.lanes {
                    if !lane.spans(&mut self.tmp, mem) { return; }
                    for &(a,b) in &self.tmp {
                        let a = a.max(lo*Q);
                        let b = b.min(hi*Q);
                        if b <= a { continue; }
                        // Each endpoint contributes to at most two columns.
                        // One prefix sum integrates the exact horizontal area.
                        for (x,sign) in [(a,1_i32),(b,-1)] {
                            let col = (x/Q-lo) as usize;
                            let t = (x%Q) as i32;
                            self.delta[col] += sign * (Q as i32-t);
                            self.delta[col+1] += sign*t;
                        }
                    }
                }
                let mut x = lo as u32;
                if dst.baseline_pixel(x,y).is_none() {
                    self.originals.save(dst,x,hi as u32,y);
                }
                let mut sum = 0_i64;
                while x < hi as u32 {
                    let before = dst.scan(x, y, &mut current_scan);
                    let base = dst.scan_baseline(x, y, &mut prior_scan);
                    let selected = dst.mask(x,y);
                    let n = (hi as usize-x as usize).min(output.len()).min(before.len());
                    let n = n.min(base.map_or(n, |b| b.len())).min(selected.map_or(n, |m|m.len()));
                    assert!(n != 0, "empty fill span");
                    let (mut left,mut right) = (n,0);
                    for k in 0..n {
                        let at = x+k as u32;
                        sum += i64::from(self.delta[at as usize-lo as usize]);
                        debug_assert!((0..=FULL).contains(&sum));
                        let orig = base.map_or_else(||self.originals.read(dst,at,y),|p|p[k]);
                        let cov = ((sum*65535+FULL/2)/FULL) as u16;
                        let mut weight = mul(cov, amount);
                        if let Some(m) = selected { weight = mul(weight,m[k]); }
                        if weight != 0 && (paper.is_some() || brush.grain > 0.) {
                            weight = mul(weight,modulation(at,y));
                        }
                        let result = if weight == 0 { orig }
                        else if mask { paint_mask(orig,color,weight,erasing) }
                        else if erasing { erase(orig,weight) }
                        else if brush.ink_mode() != Default::default() {
                            brush.lay_ink(orig,color,weight,lock,at,y)
                        } else { over(orig,color,weight,lock) };
                        output[k] = result;
                        if result != before[k] { left=left.min(k); right=k+1; }
                    }
                    while left < right {
                        let line = dst.row_mut(x+left as u32,y);
                        let m = line.len().min(right-left);
                        assert!(m != 0, "empty writable fill span");
                        line[..m].copy_from_slice(&output[left..left+m]);
                        left += m;
                    }
                    x += n as u32;
                }
            }
        }
    }
}
