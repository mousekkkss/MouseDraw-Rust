//! Wet edges are a transfer from the untouched, accumulated pigment.
//! Dirty boxes and a reusable local halo suffice even for a long sparse
//! stroke. Paint never reads the previous output as an edge sample.
use crate::{Brush, Color, DualTip, Surface, Tool, finite, fraction};
use crate::color::{erase, mul, over, paint_mask, unit};
use crate::deposition::Transfer;
use crate::raster::Deposit;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WetEdges {
    pub strength: f32,
    /// Width relative to the nominal diameter, before pressure and taper.
    pub width: f32,
}

impl Default for WetEdges {
    fn default() -> Self {
        Self { strength: 0., width: 0.12 }
    }
}

impl WetEdges {
    pub(crate) fn normalized(self) -> Option<Self> {
        let strength = fraction(self.strength);
        let width = finite(self.width, 0.12).clamp(0.01, 0.45);
        (strength > 0.).then_some(Self { strength, width })
    }

    fn radius(self, size: f32) -> u32 {
        (size * self.width).round().clamp(1., 18.) as u32
    }
}

impl Brush {
    /// A wet boundary is derived from the complete pigment mask. A dab
    /// preview, a smudge pickup and closed shape fills do not use this pass.
    #[inline]
    pub fn has_wet_edges(&self, tool: Tool) -> bool {
        self.controls.wet_edges.is_some() && tool != Tool::Smudge && !self.controls.closed_fill
    }
}

// The ordinary, dual and ribbon accumulators all use 32x32 pages. Only
// addresses cross this boundary. The source pages stay in their owners.
pub(crate) const SIDE: usize = 32;
type Key = (u32, u32);
const STEP: u32 = SIDE as u32;

#[derive(Clone, Copy)]
struct Bounds {
    left: u32,
    top: u32,
    right: u32,
    end: u32,
}

impl Bounds {
    fn include(self, set: &mut HashMap<Key, Self>, key: Key) {
        set.entry(key).and_modify(|other| {
            other.left = other.left.min(self.left);
            other.top = other.top.min(self.top);
            other.right = other.right.max(self.right);
            other.end = other.end.max(self.end);
        }).or_insert(self);
    }
}

#[derive(Default)]
pub(crate) struct Pending {
    memory: crate::StrokeMemory,
    touches: HashMap<Key, Bounds>,
    targets: HashMap<Key, Bounds>,
    halo: Vec<u16>,
    center: Vec<Cell>,
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Cell {
    base: Color,
    ink: Color,
    // Zero with a nonempty ink mask can mean that a secondary brush has
    // removed a previously visible deposit. Restore its original pixels.
    amount: u16,
}

impl Cell {
    #[inline]
    pub(crate) fn from(
        src: Deposit, peak: u16, second: u16, tip: Option<&DualTip>, transfer: Transfer,
    ) -> Self {
        if src.paint[3] == 0 { return Self::default(); }
        let a = tip.map_or(src.paint[3], |d| d.density(src.paint[3], second));
        let amount = crate::texture::pigment_word(transfer.contact(a, peak));
        Self { base: src.original, ink: src.paint, amount }
    }
}

/// A page contributes a rectangle of amounts. Only the page being
/// rendered needs full pigment and original colors. Resolve the page
/// and its second mask once for the whole rectangle.
pub(crate) struct Patch<'a> {
    amounts: &'a mut [u16],
    center: Option<&'a mut [Cell]>,
    stride: usize,
    first: usize,
    width: usize,
    height: usize,
}

impl Patch<'_> {
    #[inline]
    pub(crate) fn read(self, mut sample: impl FnMut(usize) -> Cell) {
        let mut rows = self.amounts.chunks_mut(self.stride).take(self.height);
        if let Some(dst) = self.center {
            for (y, line) in rows.enumerate() {
                let start = self.first + y * SIDE;
                let cells = &mut dst[start..start+self.width];
                for (x, (a, color)) in line[..self.width].iter_mut().zip(cells).enumerate() {
                    *color = sample(start + x);
                    *a = color.amount;
                }
            }
        } else {
            for (y, line) in rows.by_ref().enumerate() {
                let start = self.first + y * SIDE;
                for (x, a) in line[..self.width].iter_mut().enumerate() {
                    *a = sample(start + x).amount;
                }
            }
        }
    }
}

/// Read one contiguous in-page rectangle. Missing pigment stays at zero.
/// Output spans go through the owner's normal checkpoint/undo journal.
pub(crate) trait Source {
    fn contains_ink(&self, key: Key) -> bool;
    fn read_ink(&self, key: Key, patch: Patch<'_>, brush: &Brush, transfer: Transfer);
    fn apply_ink(&mut self, surface: &mut impl Surface, x: u32, y: u32, colors: &[Color]);
}

impl Pending {
    pub(crate) fn new(memory: &crate::StrokeMemory) -> Box<Self> {
        Box::new(Self { memory: memory.clone(), ..Default::default() })
    }

    /// Do not carry a wide dirty set across multiple reports. Check after
    /// each input so a single very long segment retains its usual cost.
    pub(crate) fn can_defer(&self) -> bool {
        let limit = 256;
        #[cfg(test)]
        let limit = if crate::tests::measurement::tiny_wet_budget() { 1 } else { limit };
        self.touches.len() < limit
    }

    /// A writer calls this once per changed span, not once per sample.
    pub(crate) fn touch(&mut self, x: u32, y: u32, n: usize) {
        debug_assert!(n > 0 && x as usize % SIDE + n <= SIDE);
        let rect = Bounds { left: x, top: y, right: x + n as u32, end: y + 1 };
        if !self.memory.room(&mut self.touches) { return; }
        rect.include(&mut self.touches, (x / STEP, y / STEP));
    }

    fn expand(&mut self, source: &impl Source, [w, h]: [u32; 2], r: u32) {
        for (_, b) in self.touches.drain() {
            let x0 = b.left.saturating_sub(r);
            let y0 = b.top.saturating_sub(r);
            let x1 = b.right.saturating_add(r).min(w);
            let y1 = b.end.saturating_add(r).min(h);
            for j in y0 / STEP..y1.div_ceil(STEP) {
                for i in x0 / STEP..x1.div_ceil(STEP) {
                    if !source.contains_ink((i, j)) { continue; }
                    if !self.memory.room(&mut self.targets) { return; }
                    let (x, y) = (i * STEP, j * STEP);
                    Bounds {
                        left: x.max(x0), top: y.max(y0),
                        right: x.saturating_add(STEP).min(x1), end: y.saturating_add(STEP).min(y1),
                    }.include(&mut self.targets, (i, j));
                }
            }
        }
    }

    pub(crate) fn resolve(
        &mut self, source: &mut impl Source, surface: &mut impl Surface, brush: &Brush,
        tool: Tool, alpha: u16,
    ) {
        if self.touches.is_empty() || self.memory.refused() { return; }
        let settings = brush.controls.wet_edges.expect("wet stroke");
        let mask = surface.mask_paint();
        let pass = Pass {
            brush, tool, mask, locked: !mask && surface.alpha_lock(),
            cap: if tool == Tool::Eraser { unit(brush.opacity) } else { mul(unit(brush.opacity), alpha) },
            transfer: brush.deposition(tool, mask).expect("wet coverage"),
            radius: settings.radius(brush.size), strength: f64::from(settings.strength),
        };
        self.expand(source, surface.size(), pass.radius);
        // The outer halo never exceeds one pigment page plus its rim.
        // Claim its storage once before publishing any corrected edge.
        let side = SIDE + 2 * pass.radius as usize;
        self.halo.clear();
        self.center.clear();
        if self.memory.refused() || !self.memory.space(&mut self.halo, side * side)
            || !self.memory.space(&mut self.center, SIDE * SIDE) { return; }
        for (_, b) in self.targets.drain() {
            if self.memory.refused() { return; }
            pass.render(source, surface, b, &mut self.halo, &mut self.center);
        }
    }
}

struct Pass<'a> {
    brush: &'a Brush,
    tool: Tool,
    mask: bool,
    locked: bool,
    cap: u16,
    transfer: Transfer,
    radius: u32,
    strength: f64,
}

impl Pass<'_> {
    fn render(
        &self, source: &mut impl Source, surface: &mut impl Surface, b: Bounds,
        halo: &mut Vec<u16>, center: &mut Vec<Cell>,
    ) {
        let [w, h] = surface.size();
        let r = self.radius;
        let stride = (b.right - b.left + 2 * r) as usize;
        let rows = (b.end - b.top + 2 * r) as usize;
        halo.clear();
        halo.resize(rows * stride, 0);
        // The target page is present by construction. The stored footprint
        // always covers every center offset consumed below.
        center.resize(SIDE * SIDE, Cell::default());
        // Leave the off-document portion at zero, even for a clip through
        // the first row or the final, partly populated column of a page.
        let x0 = b.left.saturating_sub(r);
        let x1 = b.right.saturating_add(r).min(w);
        let y0 = b.top.saturating_sub(r);
        let y1 = b.end.saturating_add(r).min(h);
        let active = (b.left / STEP, b.top / STEP);
        debug_assert_eq!(active, ((b.right - 1) / STEP, (b.end - 1) / STEP));
        let xpad = r - (b.left - x0);
        let ypad = r - (b.top - y0);
        for j in y0 / STEP..y1.div_ceil(STEP) {
            let y = y0.max(j * STEP);
            let end = y1.min((j + 1) * STEP);
            for i in x0 / STEP..x1.div_ceil(STEP) {
                let x = x0.max(i * STEP);
                let right = x1.min((i + 1) * STEP);
                let at = (ypad + (y-y0)) as usize * stride + (xpad + (x-x0)) as usize;
                let first = (y % STEP) as usize * SIDE + (x % STEP) as usize;
                source.read_ink((i,j), Patch {
                    amounts: &mut halo[at..],
                    center: ((i,j) == active).then_some(center.as_mut_slice()),
                    stride, first, width: (right-x) as usize, height: (end-y) as usize,
                }, self.brush, self.transfer);
            }
        }
        let offsets = [1, 2, 3].map(|i| {
            let d = ((r * i + 1) / 3).max(1) as usize;
            let q = ((d * 707 + 500) / 1000).max(1);
            [d, stride * d, q * (stride + 1), q * (stride - 1)]
        });
        let mut colors = [[0; 4]; SIDE];
        let mut current_scan = crate::EMPTY_SCAN;
        for y in b.top..b.end {
            let mut x = b.left;
            let mut index = (r + (y - b.top)) as usize * stride + r as usize;
            let lows = minima(halo, index, (b.right-b.left) as usize, &offsets);
            while x < b.right {
                let old = surface.scan(x, y, &mut current_scan);
                let selection = surface.mask(x, y);
                let mut n = ((b.right - x) as usize).min(old.len());
                if let Some(s) = selection { n = n.min(s.len()); }
                assert!(n > 0, "empty wet edge span");
                let (mut first, mut last) = (n, 0);
                colors[..n].copy_from_slice(&old[..n]);
                for i in 0..n {
                    let cell = center[(y as usize % SIDE) * SIDE + x as usize % SIDE + i];
                    if cell.ink[3] == 0 || (self.locked && cell.base[3] == 0) { continue; }
                    let limit = selection.map_or(self.cap, |s| mul(self.cap, s[i]));
                    if limit == 0 { continue; }
                    let edge = edge(halo[index+i], &lows, (x-b.left) as usize + i);
                    let result = self.color(cell, edge, limit, x + i as u32, y);
                    if result != old[i] {
                        colors[i] = result;
                        first = first.min(i);
                        last = i + 1;
                    }
                }
                if first < last {
                    source.apply_ink(surface, x + first as u32, y, &colors[first..last]);
                }
                x += n as u32;
                index += n;
            }
        }
    }

    #[inline]
    fn color(&self, cell: Cell, edge: f64, limit: u16, x: u32, y: u32) -> Color {
        let a = f64::from(cell.amount) * (1. - self.strength * (1. - edge) * 0.42);
        let weight = mul(self.transfer.glazed(a, cell.base[3]), limit);
        if weight == 0 { return cell.base; }
        let mut ink = cell.ink;
        let keep = 1. - self.strength * edge * 0.47;
        for channel in &mut ink[..3] {
            *channel = crate::texture::pigment_word(f64::from(*channel) * keep);
        }
        if self.mask {
            paint_mask(cell.base, ink, weight, self.tool == Tool::Eraser)
        } else if self.tool == Tool::Eraser {
            erase(cell.base, weight)
        } else if self.brush.ink_mode() != Default::default() {
            self.brush.lay_ink(cell.base, ink, weight, self.locked, x, y)
        } else {
            over(cell.base, ink, weight, self.locked)
        }
    }
}

// Apply the same eight taps per radius to contiguous columns. Keep each
// minimum in integer space, then do the three ordered divisions per cell.
// The temporary is 192 bytes even on a wide canvas.
#[inline]
fn minima(halo: &[u16], index: usize, n: usize, offsets: &[[usize; 4]; 3]) -> [[u16; SIDE]; 3] {
    let mut out = [[0; SIDE]; 3];
    let src = &halo[index..index+n];
    for (row, &axes) in out.iter_mut().zip(offsets) {
        let dst = &mut row[..n];
        dst.copy_from_slice(src);
        for d in axes {
            let l = &halo[index-d..index-d+n];
            let r = &halo[index+d..index+d+n];
            for i in 0..n {
                dst[i] = dst[i].min(l[i]).min(r[i]);
            }
        }
    }
    out
}

#[inline]
fn edge(a: u16, lows: &[[u16; SIDE]; 3], x: usize) -> f64 {
    if a == 0 { return 0.; }
    let mut sum = 0.;
    for low in lows {
        sum += 1. - f64::from(low[x]) / f64::from(a);
    }
    sum / 3.
}

#[test]
fn clipped_edge_spans_equal_independent_24_tap_neighborhoods() {
    for n in 1..=SIDE {
        for r in 1..=18 {
            let stride = n + 2*r;
            let src: Vec<_> = (0..stride*(2*r+3)).map(|k| {
                if (k+7)%29 == 0 { 0 } else { ((k*5317+1453) ^ (k*533)) as u16 }
            }).collect();
            let offsets = [1,2,3].map(|i| {
                let d = ((r*i+1)/3).max(1);
                let q = ((d*707+500)/1000).max(1);
                [d, stride*d, q*(stride+1), q*(stride-1)]
            });
            for y in r..r+3 {
                let start = y*stride+r;
                let lows = minima(&src,start,n,&offsets);
                for x in 0..n {
                    let j = start+x;
                    let a = src[j];
                    let mut sum = 0f64;
                    if a != 0 {
                        for axes in offsets {
                            let mut lo = a;
                            for d in axes { lo = lo.min(src[j-d]).min(src[j+d]); }
                            sum += 1. - f64::from(lo) / f64::from(a);
                        }
                    }
                    assert_eq!(edge(a,&lows,x).to_bits(), (sum/3.).to_bits());
                }
            }
        }
    }
}
