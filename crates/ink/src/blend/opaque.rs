//! Whole opaque destinations let us dispatch the pigment operation once.
//! Never replace partial layer opacity with a rounded source alpha.
use super::*;

#[inline]
pub(super) fn normal(d: Color, s: Color, source: u64) -> Color {
    let dest = HIGH * HIGH - source;
    let c = |i: usize| ((u64::from(d[i]) * dest + u64::from(s[i]) * source
        + HIGH * HIGH / 2) / (HIGH * HIGH)) as u16;
    [c(0), c(1), c(2), u16::MAX]
}

#[inline]
fn multiply(d: Color, s: Color, opacity: u16) -> Color {
    // At da == 1 and strength == 1 the existing expression is
    // a * (1 - sa) + sa * (a * b). Keep the parenthesization, divisions,
    // and final conversion even when opacity varies from sample to sample.
    let sa = (f64::from(s[3]) * f64::from(opacity)) / (WHITE * WHITE);
    let remain = 1. - sa;
    let c = |i: usize| {
        let a = f64::from(d[i]) / WHITE;
        let b = f64::from(s[i]) / WHITE;
        ((a * remain + sa * (a * b)) * WHITE + 0.5) as u16
    };
    [c(0), c(1), c(2), u16::MAX]
}

/// Blend over an entirely opaque destination. The callback receives the
/// index and original source alpha in scan order, including zeroes, so
/// clipping state can be updated. On rejection neither it nor dst is touched.
#[inline]
pub fn over_opaque(dst: &mut [Color], src: &[Color], mode: Blend,
                   mut opacity: impl FnMut(usize, u16) -> u16) -> bool {
    if !matches!(mode, Blend::Normal | Blend::Multiply)
        || src.len() != dst.len() || !dst.iter().all(|p| p[3] == u16::MAX)
    {
        return false;
    }
    let iter = dst.iter_mut().zip(src).enumerate();
    if mode == Blend::Normal {
        for (i, (d, &s)) in iter {
            let source = u64::from(s[3]) * u64::from(opacity(i, s[3]));
            *d = normal(*d, s, source);
        }
    } else {
        for (i, (d, &s)) in iter {
            *d = multiply(*d, s, opacity(i, s[3]));
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opaque_spans_keep_all_alpha_and_rounding_boundaries() {
        let mut seed = 571903u32;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u16
        };
        let mut src = Vec::new();
        let mut dst = Vec::new();
        for i in 0..=65535u16 {
            src.push([i, random(), random(), i]);
            dst.push([random(), i, random(), 65535]);
        }
        for m in [Blend::Normal, Blend::Multiply] {
            for w in [0, 1, 17, 32767, 32768, 61439, 65534, 65535] {
                let mut actual = dst.clone();
                let mut calls = 0;
                let factor = |i:usize| if i % 2 == 0 { w } else { (i as u16).wrapping_mul(10539) };
                assert!(over_opaque(&mut actual, &src, m, |i,a| {
                    assert_eq!((i,a), (calls, src[i][3]));
                    calls += 1;
                    factor(i)
                }));
                assert_eq!(calls, dst.len());
                for i in 0..calls {
                    let old = compute::<false>(dst[i], src[i], factor(i), m, 0, 0, 1.);
                    assert_eq!(actual[i], old, "{m:?} {i} {w}");
                }
            }
        }
        let refuse = |_,_| panic!("partial mutation");
        let intact = dst.clone();
        assert!(!over_opaque(&mut dst, &src, Blend::Dissolve, refuse));
        assert!(!over_opaque(&mut dst, &src[1..], Blend::Normal, refuse));
        dst[65535][3] = 65534;
        assert!(!over_opaque(&mut dst, &src, Blend::Multiply, refuse));
        dst[65535][3] = 65535;
        assert!(intact == dst);
    }
}
