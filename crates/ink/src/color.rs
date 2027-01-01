use crate::Color;

const MAX: u32 = u16::MAX as u32;

#[inline]
pub(crate) fn unit(value: f32) -> u16 {
    (value * MAX as f32 + 0.5) as u16
}

#[inline]
pub(crate) fn mul(x: u16, y: u16) -> u16 {
    ((x as u32 * y as u32 + MAX / 2) / MAX) as u16
}

/// Interpolate straight colors using their associated contributions, keeping
/// both products at full precision until the final unassociation.
#[inline]
fn combine(a: Color, b: Color, wa: u32, wb: u32) -> Color {
    let total = wa + wb;
    if total == 0 {
        return [0; 4];
    }
    let channel = |i: usize| {
        let sum = a[i] as u64 * wa as u64 + b[i] as u64 * wb as u64;
        ((sum + total as u64 / 2) / total as u64) as u16
    };
    [
        channel(0),
        channel(1),
        channel(2),
        ((total + MAX / 2) / MAX) as u16,
    ]
}

#[inline]
pub(crate) fn mix_rgb(a: Color, b: Color, t: u16) -> Color {
    let t = t as u32;
    let channel = |i: usize| ((a[i] as u32 * (MAX - t) + b[i] as u32 * t + MAX / 2) / MAX) as u16;
    [channel(0), channel(1), channel(2), a[3]]
}

/// The source alpha is already included in the effective coverage.
#[inline]
pub(crate) fn over(dst: Color, src: Color, alpha: u16, locked: bool) -> Color {
    if alpha == 0 || (locked && dst[3] == 0) {
        return dst;
    }
    if locked || dst[3] == u16::MAX {
        return mix_rgb(dst, src, alpha);
    }
    if dst[3] == 0 || alpha == u16::MAX {
        return [src[0], src[1], src[2], alpha];
    }
    combine(
        dst,
        src,
        dst[3] as u32 * (MAX - alpha as u32),
        MAX * alpha as u32,
    )
}

#[inline]
pub(crate) fn erase(mut dst: Color, strength: u16) -> Color {
    if dst[3] != 0 {
        dst[3] = mul(dst[3], u16::MAX - strength);
        if dst[3] == 0 {
            return [0; 4];
        }
    }
    dst
}

/// Straight RGBA16 source-over on an unlocked, unmasked span. The scalar
/// over() independently computes the reference with three integer divides.
#[inline]
pub(crate) fn over_span(dst: Color, ink: Color, amount: u16) -> Color {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    { binary_over(dst, ink, amount) }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    { integer_over(dst, ink, amount) }
}

// A fixed straight tint lets the row share its three rounding offsets.
// For q = tint + (dst - tint) * old / total, a non-tie is at least
// 1/(2*total) > 2^-33 from a half-integer (total <= 65535²). Binary64
// division, multiplication and the small addition together incur < 2^-35
// absolute error. Adding 2^-34 before the final rounding breaks ties
// upward, including for negative differences, without moving a neighbour.
#[cfg(any(test, target_arch = "x86_64", target_arch = "aarch64"))]
#[inline(always)]
fn fixed_channel(bias: f64, delta: i32, ratio: f64) -> u16 {
    let correction = f64::from(delta) * ratio + 1.0 / 17_179_869_184.0;
    (bias + correction).to_bits() as u16
}

/// Source-over for one published Mono span. Coverage already includes
/// the two independently rounded A16 pressure and opacity products.
pub(crate) struct FixedTint {
    tint: Color,
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    bias: [f64; 4],
}

#[inline]
pub(crate) fn fixed_over(tint: Color) -> FixedTint {
    FixedTint {
        tint,
        // Keep the final addition in [2^52, 2^53) at unit spacing. The
        // extra 65536 vanishes when taking the low word of the result.
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        bias: tint.map(|v| 4_503_599_627_370_496.0 + 65_536.0 + f64::from(v)),
    }
}

impl FixedTint {
    // A closure returned per span could leave one call per pixel
    // on x86-64. Inline the arithmetic into the consuming row instead.
    #[inline(always)]
    pub(crate) fn apply(&self, dst: Color, amount: u16) -> Color {
        let tint = self.tint;
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        { integer_over(dst, tint, amount) }
        #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
        {
            let bias = self.bias;
            if amount == 0 { return dst; }
            if amount == u16::MAX || dst[3] == 0 { return [tint[0], tint[1], tint[2], amount]; }
            if dst[3] == u16::MAX { return mix_rgb(dst, tint, amount); }
            let old = u32::from(dst[3]) * (MAX - u32::from(amount));
            let total = old + MAX * u32::from(amount);
            let ratio = f64::from(old) / f64::from(total);
            let c = |i: usize| fixed_channel(bias[i], i32::from(dst[i]) - i32::from(tint[i]), ratio);
            [c(0), c(1), c(2), ((total + MAX / 2) / MAX) as u16]
        }
    }
}

// For total t in 1..=65535² the exact rounded quotient is floor(s/t + 1/2).
// s <= 65535*t, so s + 1/4 and t are exact in binary64. Adding 1/4 moves
// ties up and leaves either side >= 1/(4*t) > 2^-34 from a half-integer.
// The two rounded operations (reciprocal and product) together contribute
// < 2^-35 absolute error below 65536. Adding 2^52 rounds once to unit
// spacing, with that integer in the low bits. No approximated alpha or
// intermediate channel quantization. Keep these as separate IEEE operations.
#[cfg(any(test, target_arch = "x86_64", target_arch = "aarch64"))]
#[inline(always)]
fn rounded_channel(sum: u64, inverse: f64) -> u16 {
    let q = (sum as i64 as f64 + 0.25) * inverse;
    (4_503_599_627_370_496.0 + q).to_bits() as u16
}

#[cfg(any(test, target_arch = "x86_64", target_arch = "aarch64"))]
#[inline]
fn binary_over(dst: Color, ink: Color, amount: u16) -> Color {
    if amount == 0 {
        return dst;
    }
    if amount == u16::MAX || dst[3] == 0 {
        return [ink[0], ink[1], ink[2], amount];
    }
    if dst[3] == u16::MAX {
        return mix_rgb(dst, ink, amount);
    }
    let old = dst[3] as u32 * (MAX - amount as u32);
    let new = MAX * amount as u32;
    let total = old + new;
    let inverse = f64::from(total).recip();
    let channel = |i: usize| {
        let sum = dst[i] as u64 * old as u64 + ink[i] as u64 * new as u64;
        rounded_channel(sum, inverse)
    };
    [channel(0), channel(1), channel(2), ((total + MAX / 2) / MAX) as u16]
}

#[cfg(any(test, not(any(target_arch = "x86_64", target_arch = "aarch64"))))]
/// Straight RGBA16 source-over for an unlocked, unmasked span. Share one
/// integer divide across all three channels. With M=65535 the rounded
/// numerator n is bounded by M³+M²/2 < 2^48. Thus floor(2^48 / total)
/// can underestimate floor(n / total) by at most one and never overshoot.
/// n * reciprocal is bounded by (M+0.5) * 2^48 < 2^64. The final comparison
/// corrects exactly, including the low words next to half-integer ties.
#[inline]
fn integer_over(dst: Color, ink: Color, amount: u16) -> Color {
    if amount == 0 {
        return dst;
    }
    if amount == u16::MAX || dst[3] == 0 {
        return [ink[0], ink[1], ink[2], amount];
    }
    if dst[3] == u16::MAX {
        return mix_rgb(dst, ink, amount);
    }
    let old = dst[3] as u32 * (MAX - amount as u32);
    let new = MAX * amount as u32;
    let total = (old + new) as u64;
    let reciprocal = (1u64 << 48) / total;
    let channel = |i: usize| {
        let n = dst[i] as u64 * old as u64 + ink[i] as u64 * new as u64 + total / 2;
        let q = (n * reciprocal) >> 48;
        (q + u64::from((q + 1) * total <= n)) as u16
    };
    [
        channel(0),
        channel(1),
        channel(2),
        ((old + new + MAX / 2) / MAX) as u16,
    ]
}

/// Luminance and coverage share one rounding step. Mask values are scalar
/// coverage data, so a white mark may also restore a fully hidden pixel.
#[inline]
pub(crate) fn paint_mask(mut dst: Color, ink: Color, weight: u16, erase: bool) -> Color {
    let luminance = if erase {
        0
    } else {
        30 * ink[0] as u64 + 59 * ink[1] as u64 + 11 * ink[2] as u64
    };
    let scale = 100 * MAX as u64;
    let kept = dst[3] as u64 * 100 * (u16::MAX - weight) as u64;
    dst[3] = ((luminance * weight as u64 + kept + scale / 2) / scale) as u16;
    dst
}

#[cfg(test)]
mod measure;
