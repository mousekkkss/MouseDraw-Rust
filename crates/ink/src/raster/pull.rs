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
        let gain = brush.smudge_gain();
        self.drag.begin(brush, right - left, bottom - top);
        self.drag.lower &= !mask_paint;
        let fast = !self.scalar;
        #[cfg(test)]
        let fast = fast && !self.previous_pull;
        #[cfg(test)]
        { self.drag.previous = self.previous_pull; }
        self.pull.weights.resize((right - left) as usize, 0);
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
            self.drag.read(surface, left, right, y, delta, !self.scalar);
            let mut i = begin;
            while i < end {
                let x = left + i as u32;
                let pixels = surface.row(x, y);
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
