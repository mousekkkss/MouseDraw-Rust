//! A uniform blend mode lets us dispatch the pigment operation once.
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

#[inline]
fn partial(d: Color, s: Color, opacity: u16) -> Color {
    if s[3] == 0 || opacity == 0 { return d; }
    let weight = u64::from(s[3]) * u64::from(opacity);
    if d[3] == u16::MAX { return normal(d, s, weight); }
    if d[3] == 0 { return [s[0], s[1], s[2], mul(s[3], opacity)]; }
    let lo = u64::from(d[3]) * (HIGH * HIGH - weight);
    let hi = weight * HIGH;
    let cov = lo + hi;
    // cov <= M^3 for M=65535. Even the rounded numerator below is less
    // than 2^64. Multiplying by floor((2^64-1)/cov) and taking the high
    // half yields the exact quotient or its predecessor. Both candidates
    // fit since (65535+1)*M^3 < 2^64. Share the one division across RGB.
    let reciprocal = u64::MAX / cov;
    let c = |i: usize| {
        let n = lo * u64::from(d[i]) + hi * u64::from(s[i]) + cov / 2;
        let floor = ((u128::from(n) * u128::from(reciprocal)) >> 64) as u64;
        (floor + u64::from((floor + 1) * cov <= n)) as u16
    };
    [c(0), c(1), c(2), ((cov + HIGH * HIGH / 2) / (HIGH * HIGH)) as u16]
}

/// Normal over arbitrary layers, or multiply over opaque layers.
/// For a variable mask with clipping, let the original loop handle
/// translucent destinations to avoid a second coverage traversal.
/// The callback receives the
/// index and original source alpha in scan order, including zeroes, so
/// clipping state can be updated. On rejection neither it nor dst is touched.
#[inline]
pub fn blend_span<const PARTIAL: bool>(dst: &mut [Color], src: &[Color], mode: Blend,
                   mut opacity: impl FnMut(usize, u16) -> u16) -> bool {
    if !matches!(mode, Blend::Normal | Blend::Multiply) || src.len() != dst.len() {
        return false;
    }
    if !dst.iter().all(|p| p[3] == u16::MAX) {
        if !PARTIAL || mode == Blend::Multiply { return false; }
        for (i, (d, &s)) in dst.iter_mut().zip(src).enumerate() {
            *d = partial(*d, s, opacity(i, s[3]));
        }
        return true;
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
    fn straight_partial_words_match_independent_integer_divisions() {
        let mut state = 17173u32;
        let mut word = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u16
        };
        for i in 0..524288 {
            let mut d = [word(), word(), word(), word()];
            let mut s = [word(), word(), word(), word()];
            let mut k = word();
            if i < 32768 {
                let pick = |n| [0, 1, 32767, 32768, 65533, 65534, 65535, 2][n & 7usize];
                d[3] = pick(i);
                s[3] = pick(i >> 3);
                k = pick(i >> 6);
                d[1] = pick(i >> 9);
                s[1] = pick(i >> 12);
            }
            assert_eq!(partial(d,s,k), compute::<false>(d,s,k,Blend::Normal,0,0,1.));
        }
    }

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
                assert!(blend_span::<true>(&mut actual, &src, m, |i,a| {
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
        assert!(!blend_span::<true>(&mut dst, &src, Blend::Dissolve, refuse));
        assert!(!blend_span::<true>(&mut dst, &src[1..], Blend::Normal, refuse));
        dst[65535][3] = 65534;
        assert!(!blend_span::<true>(&mut dst, &src, Blend::Multiply, refuse));
        assert!(!blend_span::<false>(&mut dst, &src, Blend::Normal, refuse));
        dst[65535][3] = 65535;
        assert!(intact == dst);
    }
}
