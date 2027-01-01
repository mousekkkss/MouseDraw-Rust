//! Combine a short run of radial contact masks before sampling pigment.
//! The scratch footprint is proportional to a row plus the contributing
//! discs. The canvas is never copied, even during a long, dense drag.

use super::Raster;
use crate::{Brush, Dab, Surface};

#[derive(Default)]
pub(super) struct Rows {
    discs: Vec<Disc>,
    weights: Vec<u16>,
    bands: Vec<Band>,
}

struct Disc {
    x: f64,
    y: f64,
    radius: f64,
    inv: f64,
    hardness: f64,
}

/// A bilinear pickup cannot change a constant field. An entirely transparent
/// field can contain different hidden colours: the reference sampler keeps
/// the destination RGB whenever the result alpha rounds to zero.
fn uniform_footprint(
    surface: &impl Surface, [l,t,r,b]: [u32; 4], [dx,dy]: [f32; 2],
) -> bool {
    // Only scan local groups. Do not walk the empty distance between two
    // disjoint footprints on a far off-canvas move.
    if !dx.is_finite() || !dy.is_finite()
        || dx.abs() > (r-l) as f32 || dy.abs() > (b-t) as f32
        || r-l > 2048 || b-t > 2048
    {
        return false;
    }
    let axis = |start: u32, stop: u32, offset: f32, limit: u32| {
        let jump = offset.floor() as i64;
        // Include both neighbours. Source coordinates outside the document
        // sample a clamped edge, already contained in this union.
        let low = (i64::from(start) + jump.min(0)).max(0);
        let high = (i64::from(stop) + (jump+1).max(0)).min(i64::from(limit));
        (low as u32, high as u32)
    };
    let [w,h] = surface.size();
    let (left, right) = axis(l, r, dx, w);
    let (top, bottom) = axis(t, b, dy, h);
    let mid = top + (bottom-top) / 2;
    let first = surface.pixel(left, mid);
    let mut current_scan = crate::EMPTY_SCAN;
    // Start in the middle to reject a detailed area surrounded by a
    // transparent fringe without walking the fringe first.
    for y in (mid..bottom).chain(top..mid) {
        let mut x = left;
        while x < right {
            let pixels = surface.scan(x, y, &mut current_scan);
            let n = pixels.len().min((right-x) as usize);
            assert!(n > 0, "empty smudge probe");
            let equal = if first[3] == 0 {
                pixels[..n].iter().all(|v| v[3] == 0)
            } else {
                pixels[..n].iter().all(|v| *v == first)
            };
            if !equal { return false; }
            x += n as u32;
        }
    }
    true
}

#[test]
fn pickup_probe_covers_each_source_neighbour_and_distinguishes_invisible_rgb() {
    struct Probe([[crate::Color; 32]; 16]);
    impl Surface for Probe {
        fn size(&self) -> [u32; 2] { [32,16] }
        fn row(&self, x:u32, y:u32) -> &[crate::Color] {
            let x = x as usize;
            &self.0[y as usize][x..(x+3).min(32)]
        }
        fn row_mut(&mut self, _:u32, _:u32) -> &mut [crate::Color] {
            panic!("the constant-field test is read-only")
        }
    }
    let mut field = Probe([[[0;4];32];16]);
    for y in 0..16 {
        for x in 0..32 {
            field.0[y][x] = [(y*x) as u16, (x*63) as u16, (y*51) as u16, 0];
        }
    }
    let rect = [8,4,17,10];
    let offsets = [-0.125,0.5];
    assert!(uniform_footprint(&field, rect, offsets));
    for y in 4..=10 {
        for x in 7..=16 {
            field.0[y][x][3] = 1;
            assert!(!uniform_footprint(&field, rect, offsets), "source at {x},{y}");
            field.0[y][x][3] = 0;
        }
    }
    field.0 = [[[109,257,61937,1];32];16];
    assert!(uniform_footprint(&field, [0,0,32,16], [-1.,3.1]));
    for (delta, x, y) in [([-0.1, 0.3],7,10), ([1.1,-1.2],18,2), ([-1.,-1.],7,3)] {
        for k in 0..4 {
            field.0[y][x][k] ^= 1;
            assert!(!uniform_footprint(&field, rect, delta));
            field.0[y][x][k] ^= 1;
        }
    }
}

impl Disc {
    fn new(mark: &Dab) -> Self {
        let r = f64::from(mark.radius);
        Self {
            x: f64::from(mark.x),
            y: f64::from(mark.y),
            radius: r,
            inv: 1. / r,
            hardness: f64::from(mark.hardness).min(0.98),
        }
    }

    #[inline]
    fn add(&self, x: u32, y2: f64, coverage: &mut u16) {
        if *coverage == u16::MAX {
            return;
        }
        let u = (f64::from(x) + 0.5 - self.x) * self.inv;
        let d2 = u * u + y2;
        if d2 >= 1. {
            return;
        }
        if d2 <= self.hardness * self.hardness {
            *coverage = u16::MAX;
            return;
        }
        // Measured soft head has a knee at 48% of the outer ramp.
        // Combine in word space, rounding only the accumulated mask.
        let t = (d2.sqrt() - self.hardness) / (1. - self.hardness);
        let opacity = if t < 0.48 {
            1. - t * (124. / (255. * 0.48))
        } else {
            (1. - t) * (131. / (255. * 0.52))
        };
        let old = f64::from(*coverage);
        *coverage = (old + (65535. - old) * opacity).round() as u16;
    }

    fn row(&self, left: u32, y: u32, weights: &mut [u16], scalar: bool) {
        let v = (f64::from(y) + 0.5 - self.y) * self.inv;
        let y2 = v * v;
        if y2 >= 1. {
            return;
        }
        if scalar {
            for (i, weight) in weights.iter_mut().enumerate() {
                self.add(left + i as u32, y2, weight);
            }
            return;
        }
        let center = self.x - 0.5 - f64::from(left);
        let size = weights.len();
        let edge = (1. - y2).sqrt() * self.radius;
        let start = ((center - edge).floor() as usize).min(size);
        let stop = (((center + edge).ceil() + 1.) as usize).min(size);
        let solid = (self.hardness * self.hardness - y2).max(0.).sqrt() * self.radius;
        // Only bulk-fill the strict interior. Evaluate both boundaries in
        // binary64, exactly as in the scalar path.
        let lo = (((center - solid).ceil() + 1.) as usize).clamp(start, stop);
        let hi = ((center + solid).floor() as usize).clamp(lo, stop);
        weights[lo..hi].fill(u16::MAX);
        for range in [start..lo, hi..stop] {
            for i in range {
                self.add(left + i as u32, y2, &mut weights[i]);
            }
        }
    }
}

impl Raster {
    pub(crate) fn pull(&mut self, surface: &mut impl Surface, brush: &Brush, dabs: &[Dab]) {
        for (i, dab) in dabs.iter().enumerate() {
            if let Some(action) = dab.pickup && action.source != [0., 0.] {
                self.transport(
                    surface,
                    brush,
                    &dabs[i + 1 - action.count as usize..=i],
                    action.source,
                );
            }
        }
    }

    fn transport(
        &mut self,
        surface: &mut impl Surface,
        brush: &Brush,
        group: &[Dab],
        delta: [f32; 2],
    ) {
        let [w, h] = surface.size();
        let [mut left, mut top, mut right, mut bottom] = [w, h, 0, 0];
        self.pull.discs.clear();
        for mark in group {
            let d = Disc::new(mark);
            let padding = d.radius + 2.;
            let l = (d.x - padding).floor() as u32;
            let t = (d.y - padding).floor() as u32;
            let r = ((d.x + padding).ceil() as u32).min(w);
            let b = ((d.y + padding).ceil() as u32).min(h);
            if l >= r || t >= b {
                continue;
            }
            left = left.min(l);
            top = top.min(t);
            right = right.max(r);
            bottom = bottom.max(b);
            self.pull.discs.push(d);
        }
        if self.pull.discs.is_empty() {
            return;
        }
        let mask_paint = surface.mask_paint();
        let locked = !mask_paint && surface.alpha_lock();
        let fast = !self.scalar;
        #[cfg(test)]
        let fast = fast && !self.previous_pull;
        let inspect = fast && !mask_paint && !locked && !brush.sample_lower && brush.smudge_blur == 0.;
        #[cfg(test)]
        let inspect = inspect && !crate::tests::measurement::original_pickup();
        if inspect && uniform_footprint(surface, [left, top, right, bottom], delta) {
            return;
        }
        let gain = brush.smudge_gain();
        self.drag.begin(brush, right - left, bottom - top);
        self.drag.lower &= !mask_paint;
        #[cfg(test)]
        { self.drag.previous = self.previous_pull; }
        self.pull.weights.resize((right - left) as usize, 0);
        let mut current_scan = crate::EMPTY_SCAN;
        for row in 0..bottom - top {
            let y = if delta[1] < 0. { bottom - row - 1 } else { top + row };
            self.pull.weights.fill(0);
            if fast {
                self.pull.cover(left, y);
            } else {
                for disc in &self.pull.discs {
                    disc.row(left, y, &mut self.pull.weights, self.scalar);
                }
            }
            let Some(begin) = self.pull.weights.iter().position(|v| *v != 0) else {
                continue;
            };
            let end = self.pull.weights.iter().rposition(|v| *v != 0).unwrap() + 1;
            self.drag.read(surface, left, right, y, delta, !self.scalar, begin..end);
            let mut i = begin;
            while i < end {
                let x = left + i as u32;
                let pixels = surface.scan(x, y, &mut current_scan);
                let selection = surface.mask(x, y);
                let mut n = pixels.len().min(end - i);
                if let Some(values) = selection {
                    n = n.min(values.len());
                }
                assert!(n > 0, "empty smudge destination span");
                if fast && !locked && !mask_paint && selection.is_none() {
                    let (first,last)=self.drag.blend_pickup(
                        i, &pixels[..n], &self.pull.weights[i..i+n], gain, &mut self.changes);
                    self.flush(surface,x,y,first,last);
                    i+=n;
                    continue;
                }
                let mut first = n;
                let mut last = 0;
                self.changes.clear();
                for (j, &old) in pixels[..n].iter().enumerate() {
                    let k = i + j;
                    let coverage = f64::from(self.pull.weights[k]) / 65535.;
                    let fraction = selection.map_or(1., |s| f64::from(s[j]) / 65535.);
                    let amount = coverage * gain * fraction;
                    let read = self.drag.sample(k);
                    let color = if mask_paint {
                        let a = f64::from(old[3]);
                        let mut result = old;
                        result[3] = (a + amount * (read.alpha - a)).round() as u16;
                        result
                    } else if self.scalar || locked {
                        read.blend(old, amount, locked)
                    } else {
                        read.blend_span(old, amount)
                    };
                    self.changes.push(color);
                    if color != old {
                        first = first.min(j);
                        last = j + 1;
                    }
                }
                self.flush(surface, x, y, first, last);
                i += n;
            }
        }
    }
}

/// Guaranteed solid intervals commute with every other mask because
/// reaching 65535 is absorbing. A later solid contact makes evaluating
/// all earlier soft contacts underneath it redundant. Disconnected
/// intervals are never bridged, even after a fast turn.
struct Band {
    index: usize,
    start: usize,
    end: usize,
    vertical: f64,
}

impl Rows {
    fn cover(&mut self, left: u32, y: u32) {
        let mut low = 0;
        let mut high = 0;
        let size=self.weights.len();
        self.bands.clear();
        for (index,d) in self.discs.iter().enumerate() {
            let v=(f64::from(y)+0.5-d.y)*d.inv;
            let vertical=v*v;
            if vertical>=1. {continue;}
            let center=d.x-0.5-f64::from(left);
            let edge=(1.-vertical).sqrt()*d.radius;
            let start=((center-edge).floor() as usize).min(size);
            let end=(((center+edge).ceil()+1.) as usize).min(size);
            if start>=end {continue;}
            self.bands.push(Band{index,start,end,vertical});
            let remain=d.hardness*d.hardness-vertical;
            if remain<=0. {continue;}
            let core=remain.sqrt()*d.radius;
            // Leave both boundaries for the exact coverage calculation.
            let a=(((center-core).ceil()+1.) as usize).clamp(start,end);
            let b=((center+core).floor() as usize).clamp(a,end);
            if a==b {continue;}
            if a<=high && b>=low {
                low=low.min(a);
                high=high.max(b);
            } else if b-a>high-low {
                low=a;
                high=b;
            }
        }
        self.weights[low..high].fill(u16::MAX);
        for b in &self.bands {
            let d=&self.discs[b.index];
            for range in [b.start..b.end.min(low), b.start.max(high)..b.end] {
                if range.is_empty(){continue;}
                let x0=left+range.start as u32;
                for (i,dst) in self.weights[range].iter_mut().enumerate() {
                    if *dst==u16::MAX {continue;}
                    let dx=(f64::from(x0+i as u32)+0.5-d.x)*d.inv;
                    let r2=dx*dx+b.vertical;
                    if r2>=1. {continue;}
                    if r2<=d.hardness*d.hardness {*dst=u16::MAX;continue;}
                    let t=(r2.sqrt()-d.hardness)/(1.-d.hardness);
                    let weight=if t<0.48 {
                        1.-t*(124./(255.*0.48))
                    } else {
                        (1.-t)*(131./(255.*0.52))
                    };
                    let old=f64::from(*dst);
                    let value=old+(65535.-old)*weight;
                    // Positive nearest, with the same tie rule as f64::round.
                    // Do not add one half to values just below the first tie.
                    *dst=if value<0.5 {0} else {(value+0.5) as u16};
                }
            }
        }
    }
}
