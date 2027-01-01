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

fn grouped<const N: usize>(input: &Line, out: &mut Output, view: View<'_>) {
    let mut cache = Cell::EMPTY;
    for (src, dst) in input.chunks_exact(N).zip(out.chunks_exact_mut(N)) {
        let input: [[f32; 2]; N] = src.try_into().unwrap();
        let taps = cache.group(view, input, INK);
        for ((coverage, color), record) in taps.into_iter().zip(dst) {
            *record = (coverage.to_bits(), color);
        }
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

#[test]
fn adjacent_words_match_scalar_even_at_transparent_and_half_word_boundaries() {
    for alpha in [0, 1, 32767, 65535] {
        let mut data = [alpha; 16];
        data[1] = 0;
        data[4] = 0;
        data[5] = 0;
        let colors = std::array::from_fn::<_, 16, _>(|i| {
            let v = (i as u16).wrapping_mul(12107);
            [v, v ^ 65535, 1 + (i % 2) as u16]
        });
        let view = View { w: 4, h: 4, data: &data, rgb: Some(&colors) };
        let mut cell = Cell::EMPTY;
        for origin in [0.125f32, 0.24999999, 0.25, 0.375, 0.49999997, 0.5, 0.62499] {
            for step in [0., 0.00001, 0.025, 0.0625] {
                for y in [0.125, 0.25, 0.375, 0.5, 0.624] {
                    let xy: [_; 4] = std::array::from_fn(|i| [origin + step * i as f32, y]);
                    // Also cross row boundaries and revisit earlier cells
                    // with a different fractional phase in the same group.
                    let diagonal = xy.map(|[x, _]| [x, x]);
                    let braid = [[xy[0][0], y], [xy[3][0], 0.85], [xy[1][0], y], [xy[2][0], 0.125]];
                    for pts in [xy, [xy[3], xy[2], xy[1], xy[0]], diagonal, braid] {
                        let result = cell.group(view, pts, INK);
                        for ((a, c), [u, v]) in result.into_iter().zip(pts) {
                            let truth = view.interior_stamp(u, v);
                            assert_eq!((a.to_bits(), c), (truth.coverage().to_bits(), truth.ink(INK)));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn every_lane_checks_both_texel_edges_even_when_the_endpoints_match() {
    fn check<const N: usize>(cell: &mut Cell, view: View<'_>, points: [[f32; 2]; N]) {
        assert!(points.iter().all(|&[u, v]| view.interior(u, v)));
        let values = cell.group(view, points, INK);
        for ((coverage, color), [u, v]) in values.into_iter().zip(points) {
            let sample = view.interior_stamp(u, v);
            assert_eq!((coverage.to_bits(), color), (sample.coverage().to_bits(), sample.ink(INK)));
        }
        let [u, v] = points[N - 1];
        assert_eq!(cell.index, view.interior_stamp(u, v).indices[0]);
    }

    for byte in [false, true] {
        let word = |n: u16| if byte { (n & 255) * 257 } else { n };
        let data: Vec<_> = (0..4096 * 4).map(|i| {
            if i % 7 == 0 { 0 } else { word((i as u16).wrapping_mul(13871)) }
        }).collect();
        let colors: Vec<_> = (0..data.len()).map(|i| {
            let n = (i as u16).wrapping_mul(53281);
            [word(n), word(!n), word(n.rotate_right(3))]
        }).collect();
        for flip in [false, true] {
            let (w, h) = if flip { (4, 4096) } else { (4096, 4) };
            let view = View { w, h, data: &data, rgb: Some(&colors) };
            let mut cell = Cell::EMPTY;
            let point = |x, y| if flip { [y, x] } else { [x, y] };
            for edge in [1, 2, 127, 128, 2047, 2048, 4094] {
                let x = (edge as f32 + 0.5) / 4096.;
                let y = 0.375f32;
                let a = point(x, y);
                let b = point(x.next_up(), y.next_up());
                let c = point(x.next_down(), y);
                let d = point(x, y.next_down());
                // Only the middle lanes leave the candidate cell. Also
                // cross backwards and finish a group on a different row.
                check(&mut cell, view, [a, b, b, a]);
                check(&mut cell, view, [a, c, b, a]);
                check(&mut cell, view, [a, b, d, a]);
                check(&mut cell, view, [c, a, c, c]);
                check(&mut cell, view, [d, d, a, d]);
                check(&mut cell, view, [c, b, a, d]);
                check(&mut cell, view, [b, c]);
                check(&mut cell, view, [a, b, c, d, c, b, d, a]);
            }
        }
    }
}
