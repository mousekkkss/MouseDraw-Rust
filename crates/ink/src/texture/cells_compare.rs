//! Compare per-channel arithmetic on identical interior projections before
//! changing any pressure-dependent brush path. No relaxed floating point.
use super::*;

#[inline(always)]
fn rounded<const METHOD: usize>(s: Sample) -> Color {
    if METHOD == 0 || s.total == 0. { return s.ink(INK); }
    let [r, g, b] = if METHOD == 1 {
        // Near a half-integer always use the original division. Compare
        // all results to independent texel sampling below.
        let inv = 1. / s.total;
        s.value.map(|raw| {
            let v = raw * inv;
            let rounded = pigment_word(v);
            if (v - f64::from(rounded)).abs() >= 0.5 - 1e-8 {
                pigment_word(raw / s.total)
            } else { rounded }
        })
    } else {
        let [x, y, z] = s.value.map(|raw| raw / s.total);
        [x, y, z].map(pigment_word)
    };
    [r, g, b, INK[3]]
}

#[inline(always)]
fn lanes<const GROUP: usize>(cache: &mut Cell, view: View<'_>, uv: [f32; 2]) -> Sample {
    if GROUP == 0 { return cache.sample::<true>(view, uv[0], uv[1]); }
    let x = uv[0] * view.w as f32 - 0.5;
    let y = uv[1] * view.h as f32 - 0.5;
    let (col, row) = (x as u32, y as u32);
    let index = (row * view.w + col) as usize;
    if index != cache.index { cache.update(view, index); }
    let tx = x - col as f32;
    let ty = y - row as f32;
    let [a, dx, b, dy] = cache.alpha;
    let top = a + dx * tx;
    let bottom = b + dy * tx;
    let coverage = top + (bottom - top) * ty;
    let (u, v) = (f64::from(tx), f64::from(ty));
    let factors = [(1.-u)*(1.-v), u*(1.-v), (1.-u)*v, u*v];
    let weights: [f64; 4] = std::array::from_fn(|i| factors[i] * cache.weights[i]);
    if GROUP == 1 {
        let mut sums = [0.; 4];
        for (i, w) in weights.into_iter().enumerate() {
            let [r, g, b] = cache.rgb[i];
            for (s, c) in sums.iter_mut().zip([r, g, b, 1.]) { *s += c * w; }
        }
        let [r, g, b, total] = sums;
        Sample { coverage, total, value: [r, g, b] }
    } else {
        let total = weights.into_iter().sum();
        let value = std::array::from_fn(|c| {
            let mut sum = 0.;
            for (i, w) in weights.into_iter().enumerate() { sum += w * cache.rgb[i][c]; }
            sum
        });
        Sample { coverage, total, value }
    }
}

type Output = [(u32, Color); 128];
type Kernel = fn(&Line, &mut Output, View<'_>);

fn apply<const GROUP: usize, const METHOD: usize>(input: &Line, out: &mut Output, view: View<'_>) {
    let mut cache = Cell::EMPTY;
    for (&uv, dst) in input.iter().zip(out) {
        let sample = lanes::<GROUP>(&mut cache, view, uv);
        *dst = (sample.coverage.to_bits(), rounded::<METHOD>(sample));
    }
}

// A lane is always an independent pixel. Its four weighted additions
// stay in the original source order, even when all texels are shared.
#[inline(always)]
fn tap_group<const N: usize>(cell: &mut Cell, view: View<'_>, input: &[[f32; 2]], out: &mut [(u32, Color)]) {
    let mut xx = [0.; N];
    let mut yy = [0.; N];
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
        for (&[u,v], dst) in input.iter().zip(out) {
            *dst = cell.sample::<true>(view, u, v).finish(INK);
        }
        return;
    }
    if cell.index != index[0] { cell.update(view, index[0]); }
    let [a, dx, b, dy] = cell.alpha;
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
                * (if tap < 2 {1. - v[i]} else {v[i]}) * cell.weights[tap];
            total[i] += w;
            for (channel, rgb) in channels.iter_mut().zip(cell.rgb[tap]) { channel[i] += rgb * w; }
        }
    }
    if !total.contains(&0.) {
        for channel in &mut channels {
            for i in 0..N { channel[i] /= total[i]; }
        }
        for i in 0..N {
            let coverage = top[i] + (bottom[i] - top[i]) * yy[i];
            let [r,g,b] = channels.map(|c| pigment_word(c[i]));
            out[i] = (coverage.to_bits(), [r,g,b,INK[3]]);
        }
    } else {
        for i in 0..N {
            let coverage = top[i] + (bottom[i] - top[i]) * yy[i];
            out[i] = Sample { coverage, total: total[i], value: channels.map(|c| c[i]) }.finish(INK);
        }
    }
}

fn grouped<const N: usize>(input: &Line, out: &mut Output, view: View<'_>) {
    let mut cache = Cell::EMPTY;
    for (src, dst) in input.chunks_exact(N).zip(out.chunks_exact_mut(N)) {
        tap_group::<N>(&mut cache, view, src, dst);
    }
}

#[test]
#[ignore = "per-texel ordered RGB interpolation, synthetic inputs only"]
fn measure_ordered_projections() {
    use std::{hint::black_box, time::Instant};
    let data: Vec<u16> = (0..97*89).map(|i| if i%11 < 4 { 0 } else { (i as u16).wrapping_mul(23731) }).collect();
    let colors: Vec<_> = (0..97*89).map(|i| {
        let n = (i as u16).wrapping_mul(7253);
        [n, n.rotate_right(3), n.wrapping_mul(37)]
    }).collect();
    let view = View { w:97,h:89,data:&data,rgb:Some(&colors) };
    let variants: [Kernel; 12] = [
        apply::<0,0>,apply::<0,1>,apply::<0,2>,
        apply::<1,0>,apply::<1,1>,apply::<1,2>,
        apply::<2,0>,apply::<2,1>,apply::<2,2>,
        grouped::<2>, grouped::<4>, grouped::<8>,
    ];
    for size in [256u32,512,1024,2048,4096] {
        let mut rows = Vec::new();
        for y in 0..2048 {
            let row: Line = std::array::from_fn(|x| {
                let dx = (x as f32 - 63.5) / size as f32;
                let angle = 0.13 * (y % 17) as f32;
                [0.38 + ((y * 7349) % 251) as f32 * 0.001 + angle.cos()*dx,
                 0.38 + ((y * 3157) % 239) as f32 * 0.001 + angle.sin()*dx]
            });
            let mut expected = [(0,[0;4]);128];
            pass::<false,0>(&row, &mut expected, view);
            for kernel in variants {
                let mut result = [(0,[0;4]);128];
                kernel(&row, &mut result, view);
                assert_eq!(expected, result);
            }
            rows.push(row);
        }
        let mut ns = [[0u128; 9];12];
        for rep in 0..9 {
            for i in 0..variants.len() {
                let k = (i+rep)%variants.len();
                let mut out = [(0,[0;4]);128];
                let start = Instant::now();
                for input in &rows {
                    variants[k](black_box(input), &mut out, black_box(view));
                    black_box(&out);
                }
                ns[k][rep] = start.elapsed().as_nanos();
            }
        }
        let result = ns.map(|mut t| { t.sort_unstable(); t[4] });
        println!("projection_kernel {size} {result:?}");
    }
}
