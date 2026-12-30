//! On an even RGB plane every 2×2 sample has the same footprint. Cancel
//! that common integer weight but retain the original A16 rounding order.
use super::Level;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(super) fn reference() -> bool {
    tests::REFERENCE.get()
}

type Rgb = [u16; 3];

#[inline]
fn average([a, b, c, d]: [u16; 4], [p, q, r, s]: [Rgb; 4]) -> (u16, Rgb) {
    if a == b && b == c && c == d {
        if a == 0 {
            // Hidden RGB has no weight, even on entirely transparent rows.
            return (0, [0; 3]);
        }
        return (a, std::array::from_fn(|i| {
            let sum = u32::from(p[i]) + u32::from(q[i]) + u32::from(r[i]) + u32::from(s[i]);
            ((sum + 2) >> 2) as u16
        }));
    }
    let sum = u64::from(a) + u64::from(b) + u64::from(c) + u64::from(d);
    let color = std::array::from_fn(|i| {
        let weighted = u64::from(a) * u64::from(p[i])
            + u64::from(b) * u64::from(q[i])
            + u64::from(c) * u64::from(r[i])
            + u64::from(d) * u64::from(s[i]);
        ((weighted + sum / 2) / sum) as u16
    });
    (((sum + 2) >> 2) as u16, color)
}

pub(super) fn color(
    width: u32,
    height: u32,
    data: &[u16],
    rgb: &[Rgb],
    mut map: impl FnMut(u16) -> u16,
) -> Level {
    let w = width as usize;
    let count = data.len() / 4;
    let mut alpha = Vec::with_capacity(count);
    let mut colors = Vec::with_capacity(count);
    for (mask, ink) in data.chunks_exact(2 * w).zip(rgb.chunks_exact(2 * w)) {
        let (upper, lower) = mask.split_at(w);
        let (top, bottom) = ink.split_at(w);
        for i in (0..w).step_by(2) {
            let (a, c) = average(
                [map(upper[i]), map(upper[i + 1]), map(lower[i]), map(lower[i + 1])],
                [top[i], top[i + 1], bottom[i], bottom[i + 1]],
            );
            alpha.push(a);
            colors.push(c);
        }
    }
    Level {
        width: width / 2,
        height: height / 2,
        data: alpha.into_boxed_slice(),
        rgb: Some(colors.into_boxed_slice()),
    }
}
