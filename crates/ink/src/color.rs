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
fn mix_rgb(a: Color, b: Color, t: u16) -> Color {
    let t = t as u32;
    let channel = |i: usize| ((a[i] as u32 * (MAX - t) + b[i] as u32 * t + MAX / 2) / MAX) as u16;
    [channel(0), channel(1), channel(2), a[3]]
}

/// Interpolation for the drag sampler. Transparent hidden colors must never
/// tint visible paint, even at the edge of an unallocated tile.
#[inline]
pub(crate) fn mix(a: Color, b: Color, t: u16) -> Color {
    if t == 0 || a == b {
        return a;
    }
    if t == u16::MAX {
        return b;
    }
    if a[3] == b[3] {
        return mix_rgb(a, b, t);
    }
    combine(
        a,
        b,
        a[3] as u32 * (MAX - t as u32),
        b[3] as u32 * t as u32,
    )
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
    combine(dst, src, dst[3] as u32 * (MAX - alpha as u32), MAX * alpha as u32)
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
