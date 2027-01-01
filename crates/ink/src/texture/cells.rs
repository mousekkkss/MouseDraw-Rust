//! Local interpolation state for large bitmap tips. Interior pixels often see the same
//! four texels with a different subpixel phase. Keep each f32 projection,
//! alpha sample and the four ordered f64 premultiplied additions.
use super::{View, pigment_word};
use crate::Color;

pub(crate) struct Cell {
    index: usize,
    alpha: [f32; 4],
    weights: [f64; 4],
    rgb: [[f64; 3]; 4],
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Sample {
    pub(crate) coverage: f32,
    total: f64,
    value: [f64; 3],
}

impl Sample {
    #[inline(always)]
    pub(crate) fn ink(self, ink: Color) -> Color {
        if self.total == 0. { return ink; }
        let [r,g,b] = self.value.map(|v| pigment_word(v / self.total));
        [r,g,b,ink[3]]
    }

    #[cfg(test)]
    fn finish(self, ink: Color) -> (u32, Color) {
        (self.coverage.to_bits(), self.ink(ink))
    }
}

impl Cell {
    /// Bound estimation only. Each projected address is checked again
    /// against the previous index, even at a wrap or rounded boundary.
    pub(crate) fn useful(view: View<'_>, dx: f32, dy: f32) -> bool {
        view.colored() && dx.abs()*view.w as f32 + dy.abs()*view.h as f32 <= 0.5
    }

    /// Only consider grouping when consecutive samples are likely to
    /// remain in a cell for about seven or more output pixels. The
    /// address of each lane is still checked, including due to rounding.
    #[inline]
    pub(crate) fn adjacent(view: View<'_>, dx: f32, dy: f32) -> bool {
        dx.abs() * view.w as f32 + dy.abs() * view.h as f32 <= 0.14
    }

    // A lane is always an independent pixel. Its four weighted additions
    // stay in the original source order, even when all texels are shared.
    #[inline(always)]
    pub(crate) fn group<const N: usize>(
        &mut self, view: View<'_>, input: [[f32; 2]; N], ink: Color,
    ) -> [(f32, Color); N] {
        let mut out = [(0., ink); N];
        let mut xx = [0.; N];
        let mut yy = [0.; N];
        // x86 benefits from avoiding the extra saturating conversions.
        // AArch64 handles those directly, including on crossing cells.
        if cfg!(target_arch = "x86_64") {
            let points = input.map(|[u, v]| [u * view.w as f32 - 0.5, v * view.h as f32 - 0.5]);
            let [col, row] = points[0].map(|v| v as u32);
            let mut shared = true;
            for p in 0..N {
                xx[p] = points[p][0] - col as f32;
                yy[p] = points[p][1] - row as f32;
                // Interior texel indices (at most 4095) are exact in f32.
                // Subtraction at either integer boundary is exact. A phase
                // below zero has its sign bit set, and one at or above 1
                // cannot round below 1. Check every lane, even on a reversal.
                shared &= (xx[p].to_bits() < 1f32.to_bits()) & (yy[p].to_bits() < 1f32.to_bits());
            }
            if !shared {
                // Keep the original projections, including their low bits.
                // A lane across the seam needs its own address and phase.
                for (p, [x, y]) in points.into_iter().enumerate() {
                    let (col, row) = (x as u32, y as u32);
                    let index = (row * view.w + col) as usize;
                    if index != self.index { self.update(view, index); }
                    let one = self.interpolate(x - col as f32, y - row as f32);
                    out[p] = (one.coverage, one.ink(ink));
                }
                return out;
            }
            let index = (row * view.w + col) as usize;
            if self.index != index { self.update(view, index); }
        } else {
            let mut index = [0; N];
            for p in 0..N {
                let x = input[p][0] * view.w as f32 - 0.5;
                let y = input[p][1] * view.h as f32 - 0.5;
                let (col, row) = (x as u32, y as u32);
                index[p] = (row * view.w + col) as usize;
                xx[p] = x - col as f32;
                yy[p] = y - row as f32;
            }
            if index.iter().any(|&i| i != index[0]) {
                // A boundary breaks shared interpolation, but the per-lane
                // address and both subpixel phases are already exact. Keep
                // the original lane order and update the cache at each seam.
                for p in 0..N {
                    if index[p] != self.index { self.update(view, index[p]); }
                    let one = self.interpolate(xx[p], yy[p]);
                    out[p] = (one.coverage, one.ink(ink));
                }
                return out;
            }
            if self.index != index[0] { self.update(view, index[0]); }
        }
        let [a, dx, b, dy] = self.alpha;
        let mut top = [0.; N];
        let mut bottom = [0.; N];
        let mut u = [0.; N];
        let mut v = [0.; N];
        for i in 0..N {
            top[i] = a + dx * xx[i];
            bottom[i] = b + dy * xx[i];
            u[i] = f64::from(xx[i]);
            v[i] = f64::from(yy[i]);
        }
        let mut total = [0.; N];
        let mut channels = [[0.; N]; 3];
        for tap in 0..4 {
            for i in 0..N {
                let w = (if tap & 1 == 0 {1. - u[i]} else {u[i]})
                    * (if tap < 2 {1. - v[i]} else {v[i]}) * self.weights[tap];
                total[i] += w;
                for (channel, rgb) in channels.iter_mut().zip(self.rgb[tap]) { channel[i] += rgb * w; }
            }
        }
        if !total.contains(&0.) {
            for channel in &mut channels {
                for i in 0..N { channel[i] /= total[i]; }
            }
            for i in 0..N {
                let coverage = top[i] + (bottom[i] - top[i]) * yy[i];
                let [r,g,b] = channels.map(|c| pigment_word(c[i]));
                out[i] = (coverage, [r,g,b,ink[3]]);
            }
        } else {
            for i in 0..N {
                let coverage = top[i] + (bottom[i] - top[i]) * yy[i];
                let sample = Sample { coverage, total: total[i], value: channels.map(|c| c[i]) };
                out[i] = (coverage, sample.ink(ink));
            }
        }
        out
    }

    pub(crate) const EMPTY: Self = Self { index: usize::MAX, alpha:[0.;4], weights:[0.;4], rgb:[[0.;3];4] };

    #[inline]
    fn update(&mut self, view: View<'_>, a: usize) {
        let c = a + view.w as usize;
        let positions = [a, a+1, c, c+1];
        let words = positions.map(|i| view.data[i]);
        let [a0,b0,a1,b1] = words.map(|v| f32::from(v) * (1. / 65535.));
        self.alpha = [a0,b0-a0,a1,b1-a1];
        self.weights = words.map(f64::from);
        let rgb = view.rgb.unwrap();
        self.rgb = positions.map(|i| rgb[i].map(f64::from));
        self.index = a;
    }

    #[inline(always)]
    pub(crate) fn sample<const CACHE: bool>(&mut self, view: View<'_>, u: f32, v: f32) -> Sample {
        let x = u * view.w as f32 - 0.5;
        let y = v * view.h as f32 - 0.5;
        let (col, row) = (x as u32, y as u32);
        let a = (row * view.w + col) as usize;
        if !CACHE || a != self.index { self.update(view, a); }
        self.interpolate(x - col as f32, y - row as f32)
    }

    #[inline(always)]
    fn interpolate(&self, tx: f32, ty: f32) -> Sample {
        let [a,dx,b,dy] = self.alpha;
        let top = a + dx * tx;
        let bottom = b + dy * tx;
        let coverage = top + (bottom - top) * ty;
        let (tx,ty) = (f64::from(tx), f64::from(ty));
        let factors = [(1.-tx)*(1.-ty), tx*(1.-ty), (1.-tx)*ty, tx*ty];
        let mut total = 0.;
        let mut value = [0.;3];
        for (i, f) in factors.into_iter().enumerate() {
            let w = self.weights[i] * f;
            total += w;
            for (out, c) in value.iter_mut().zip(self.rgb[i]) { *out += c * w; }
        }
        Sample { coverage, total, value }
    }
}

#[cfg(test)]
const INK: Color = [62631,341,30217,32341];
#[cfg(test)]
type Line = [[f32; 2];128];

#[cfg(test)]
fn pass<const CACHE: bool, const SHAPE: usize>(
    input: &Line, out: &mut [(u32,Color);128], view: View<'_>,
) {
    let mut cell = Cell::EMPTY;
    if SHAPE == 0 {
        for (&[u,v], dst) in input.iter().zip(out) {
            let s = view.interior_stamp(u,v);
            *dst = (s.coverage().to_bits(), s.ink(INK));
        }
    } else if SHAPE == 1 {
        for (&[u,v], dst) in input.iter().zip(out) {
            *dst = cell.sample::<CACHE>(view,u,v).finish(INK);
        }
    } else {
        for (pixel, dst) in input.chunks_exact(SHAPE).zip(out.chunks_exact_mut(SHAPE)) {
            let mut block = [Sample::default();SHAPE];
            for (&[u,v], sample) in pixel.iter().zip(&mut block) {
                *sample = cell.sample::<CACHE>(view,u,v);
            }
            for (s,p) in block.into_iter().zip(dst) { *p = s.finish(INK); }
        }
    }
}

#[test]
#[ignore = "sampling kernel comparison on synthetic unassociated image stamps"]
fn measure_interior_cells() {
    use std::{hint::black_box, time::Instant};
    let data: Vec<u16> = (0..97*89).map(|i| if i%11 < 4 { 0 } else { (i as u16).wrapping_mul(23731) }).collect();
    let colors: Vec<_> = (0..97*89).map(|i| {
        let n = (i as u16).wrapping_mul(7253);
        [n, n.rotate_right(3), n.wrapping_mul(37)]
    }).collect();
    let view = View { w:97,h:89,data:&data,rgb:Some(&colors) };
    type Kernel = fn(&Line, &mut [(u32,Color);128], View<'_>);
    let kernels: [Kernel;5] = [pass::<false,0>, pass::<true,1>, pass::<false,1>, pass::<true,8>, pass::<true,16>];
    for size in [256u32,512,1024,2048,4096] {
        let mut rows = Vec::new();
        let mut hits = 0;
        for y in 0..2048 {
            let row: Line = std::array::from_fn(|x| {
                let dx = (x as f32 - 63.5) / size as f32;
                let angle = 0.13 * (y % 17) as f32;
                [0.38 + ((y * 7349) % 251) as f32 * 0.001 + angle.cos()*dx,
                 0.38 + ((y * 3157) % 239) as f32 * 0.001 + angle.sin()*dx]
            });
            let mut last = usize::MAX;
            for [u,v] in row {
                assert!(view.interior(u,v));
                let i = view.interior_stamp(u,v).indices[0];
                hits += u64::from(i==last);
                last = i;
            }
            let mut expected = [(0,[0;4]);128];
            kernels[0](&row, &mut expected, view);
            for f in kernels.iter().skip(1) {
                let mut other = [(0,[0;4]);128];
                f(&row, &mut other, view);
                assert_eq!(expected, other);
            }
            rows.push(row);
        }
        let mut time = [[0u128;9];5];
        for rep in 0..9 {
            for i in 0..5 {
                let k = (i+rep)%5;
                let mut out = [(0,[0;4]);128];
                let start = Instant::now();
                for input in &rows {
                    kernels[k](black_box(input), &mut out, black_box(view));
                    black_box(&out);
                }
                time[k][rep] = start.elapsed().as_nanos();
            }
        }
        let result = time.map(|mut t| { t.sort_unstable(); t[4] });
        println!("stamp_cell {size} {hits} {result:?}");
    }
}

#[cfg(test)]
#[path = "cells_compare.rs"]
mod compare;
