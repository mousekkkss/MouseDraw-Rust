//! Constant-coverage spans within a round contact. Keep the four tight
//! loops isolated for x86-64 and ARM64 vectorization. No FMA or relaxed FP.
use crate::color::unit;

#[inline]
fn word(a: u16, amount: u16) -> u16 {
    // For p <= 65535², t = p + 32768 is positive and fits in u32.
    // floor((t + floor(t/65536))/65536) = floor((t-1)/65535).
    // At multiples of 65535 the tiny downward bias is required for
    // the original integer rounding. The largest sum is 0xffff7fff.
    let t = u32::from(u16::MAX - a) * u32::from(amount) + 32768;
    a + ((t + (t >> 16)) >> 16) as u16
}

#[inline]
fn fine(a: u16, density: f64) -> u16 {
    (f64::from(a) + f64::from(u16::MAX - a) * density + 0.5) as u16
}

#[inline(never)]
fn solid_words(alpha: &mut [u16], amount: u16) {
    for a in alpha {
        *a = word(*a, amount);
    }
}

#[inline(never)]
fn textured_words(alpha: &mut [u16], texture: &[f32], area: f32, flow: f32) {
    for (a, &factor) in alpha.iter_mut().zip(texture) {
        *a = word(*a, unit(area * factor * flow));
    }
}

#[inline(never)]
fn solid_fine(alpha: &mut [u16], density: f64) {
    for a in alpha {
        *a = fine(*a, density);
    }
}

#[inline(never)]
fn textured_fine(alpha: &mut [u16], texture: &[f32], area: f32, flow: f32) {
    for (a, &factor) in alpha.iter_mut().zip(texture) {
        let coverage = area * factor;
        let amount = if unit(coverage * flow) == 0 {
            0.
        } else {
            f64::from(coverage) * f64::from(flow)
        };
        *a = fine(*a, amount);
    }
}

#[inline]
pub(super) fn fill<const FINE: bool>(alpha: &mut [u16], texture: &[f32], area: f32, flow: f32) {
    if texture.is_empty() {
        let amount = unit(area * flow);
        if amount == 0 { return; }
        // Every previous density reaches the same maximum in one step.
        // Test the factors, not the rounded amount: a near-opaque fine
        // contact must still apply both factors before rounding.
        if area == 1. && flow == 1. {
            alpha.fill(u16::MAX);
            return;
        }
        if FINE {
            solid_fine(alpha, f64::from(area) * f64::from(flow));
        } else {
            solid_words(alpha, amount);
        }
    } else if FINE {
        textured_fine(alpha, texture, area, flow);
    } else {
        textured_words(alpha, texture, area, flow);
    }
}

#[test]
fn packet_core_integer_and_fine_lanes_cover_every_old_alpha() {
    use crate::color::mul;
    let base: Vec<u16> = (0..=u16::MAX).collect();
    let texture: Vec<_> = base.iter().map(|a| {
        f32::from(a.wrapping_mul(16379)) / 65535.
    }).collect();
    for q in [0, 1, 2, 3, 15, 257, 32767, 32768, 32769, 65533, 65534, 65535] {
        let mut output = base.clone();
        solid_words(&mut output, q);
        for (&a, &got) in base.iter().zip(&output) {
            assert_eq!(got, a + mul(u16::MAX - a, q));
        }
    }
    for (area, flow) in [
        (1., 1.), (0.78, 0.4017), (0.1395, 0.007), (1., 0.5 / 65535.),
        (0.4999999, 1. / 65535.), (1., 1.0e-10), (0., 0.7),
        (1., 1. - 0.5 / 65535.), (1. - 0.5 / 65535., 1.),
    ] {
        for textured in [false, true] {
            let factors = if textured { texture.as_slice() } else { &[] };
            let mut low = base.clone();
            let mut high = base.clone();
            fill::<false>(&mut low, factors, area, flow);
            fill::<true>(&mut high, factors, area, flow);
            for (i, &a) in base.iter().enumerate() {
                let coverage = area * factors.get(i).copied().unwrap_or(1.);
                let q = unit(coverage * flow);
                let density = if q == 0 { 0. } else { f64::from(coverage) * f64::from(flow) };
                assert_eq!(low[i], a + mul(u16::MAX - a, q));
                assert_eq!(high[i], (f64::from(a) + f64::from(u16::MAX - a) * density + 0.5) as u16);
            }
        }
    }
}
