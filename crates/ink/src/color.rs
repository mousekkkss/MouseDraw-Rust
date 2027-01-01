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

/// Straight RGBA16 source-over for an unlocked, unmasked span. Share one
/// integer divide across all three channels. With M=65535 the rounded
/// numerator n is bounded by M³+M²/2 < 2^48. Thus floor(2^48 / total)
/// can underestimate floor(n / total) by at most one and never overshoot.
/// n * reciprocal is bounded by (M+0.5) * 2^48 < 2^64. The final comparison
/// corrects exactly, including the low words next to half-integer ties.
#[inline]
pub(crate) fn over_span(dst: Color, ink: Color, amount: u16) -> Color {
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
