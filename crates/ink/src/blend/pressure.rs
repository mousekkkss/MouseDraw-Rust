use super::*;
use std::time::Instant;

fn samples(n: usize, opaque: bool) -> Vec<(Color, Color, u16)> {
    let mut r = 0x6417_8125_u32;
    let mut next = || {
        r = r.wrapping_mul(1664525).wrapping_add(1013904223);
        (r >> 16) as u16
    };
    (0..n).map(|i| {
        let edge = [0, 1, 2, 32767, 32768, 65534, 65535];
        let mut d = std::array::from_fn(|_| next());
        let mut s = std::array::from_fn(|_| next());
        let mut opacity = next();
        if i < 343 {
            d[3] = edge[i / 49];
            s[3] = edge[i / 7 % 7];
            opacity = edge[i % 7];
        }
        if opaque { d[3] = 65535; }
        (d, s, opacity)
    }).collect()
}

#[test]
fn deep_layers_keep_exact_words_at_opacity_boundaries() {
    for opaque in [false, true] {
        for (d, s, f) in samples(16384, opaque) {
            for &mode in Blend::ALL {
                for strength in [1., 0.37, 0.] {
                    assert_eq!(compute::<false>(d, s, f, mode, 0, 0, strength),
                               compute::<true>(d, s, f, mode, 0, 0, strength));
                }
            }
        }
    }
}

#[inline(never)]
fn run<const FAST: bool>(values: &[(Color, Color, u16)], output: &mut [Color], mode: Blend) {
    for (&(d, s, f), p) in values.iter().zip(output) {
        *p = compute::<FAST>(d, s, f, mode, 0, 0, 1.);
    }
}

#[test]
#[ignore = "matched saturated and unsaturated layer arithmetic"]
fn paired_deep_layer_words() {
    const N: usize = 262144;
    for opaque in [false, true] {
        let input = samples(N, opaque);
        let mut a = vec![[0; 4]; N];
        let mut b = a.clone();
        for mode in [Blend::Normal, Blend::Multiply, Blend::Screen, Blend::Overlay] {
            let mut before = Vec::new();
            let mut after = Vec::new();
            for i in 0..18 {
                for fast in [i % 2 == 0, i % 2 != 0] {
                    let now = Instant::now();
                    if fast {
                        run::<true>(&input, &mut a, std::hint::black_box(mode));
                        if i > 1 { after.push(now.elapsed().as_nanos()); }
                    } else {
                        run::<false>(&input, &mut b, std::hint::black_box(mode));
                        if i > 1 { before.push(now.elapsed().as_nanos()); }
                    }
                }
                assert_eq!(a, b);
            }
            before.sort_unstable();
            after.sort_unstable();
            println!("layer_math {mode:?} {opaque} {N} {} {}", before[8], after[8]);
        }
    }
}

#[test]
fn equal_alpha_adjustments_match_premultiplied_interpolation() {
    for fade in 0..=65535u16 {
        for alpha in [0,1,2,5799,32768,65534,65535] {
            let a = [0, 65535, fade.rotate_left(5), alpha];
            let b = [65535, 0, fade.rotate_right(3), alpha];
            let lo = u64::from(alpha) * (65535 - u64::from(fade));
            let hi = u64::from(alpha) * u64::from(fade);
            let total = lo + hi;
            let ch = |i: usize| ((lo * u64::from(a[i]) + hi * u64::from(b[i]) + total / 2) / total) as u16;
            let expected = if fade == 65535 { b } else if total == 0 { a }
                else { [ch(0),ch(1),ch(2),alpha] };
            assert_eq!(interpolate(a, b, fade), expected);
        }
    }
}
