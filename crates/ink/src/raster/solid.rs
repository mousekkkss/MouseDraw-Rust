//! One destination write per span of an opaque continuous round brush.
//! Only the antialiased edge needs a persistent maximum across dabs.
use super::{Color, Head, Page, Raster, SIDE, over_span, unit};

impl Raster {
    pub(super) fn solid_row(
        &mut self,
        head: &Head<'_>,
        x: u32,
        y: u32,
        pixels: &[Color],
        ink: Color,
        interior: (u32, u32),
    ) -> (usize, usize) {
        let n = pixels.len();
        let local = |v: u32| (v.saturating_sub(x) as usize).min(n);
        let (lo, hi) = (local(interior.0), local(interior.1));
        let mut first = n;
        let mut end = 0;
        self.changes.clear();
        if pixels[lo..hi].iter().any(|&p| p != ink) {
            first = lo;
            end = hi;
            self.changes.extend_from_slice(&pixels[..lo]);
            self.changes.resize(hi, ink);
            self.changes.extend_from_slice(&pixels[hi..]);
        } else if lo == 0 && hi == n {
            return (n, 0);
        } else {
            self.changes.extend_from_slice(pixels);
        }
        for i in (0..lo).chain(hi..n) {
            let src = pixels[i];
            if src == ink {
                continue;
            }
            let px = x + i as u32;
            let amount = unit(head.coverage(px as f32 + 0.5, y as f32 + 0.5));
            let target = match amount {
                0 => continue,
                u16::MAX => ink,
                _ => {
                    let key = (px / SIDE as u32, y / SIDE as u32);
                    let page = self.pages.entry(key).or_insert_with(|| Page::new(false));
                    let j = (y as usize % SIDE) * SIDE + px as usize % SIDE;
                    let Some((base, paint)) = page.data[j].grow(src, ink, amount) else {
                        continue;
                    };
                    over_span(base, paint, amount)
                }
            };
            if target != src {
                self.changes[i] = target;
                first = first.min(i);
                end = end.max(i + 1);
            }
        }
        (first, end)
    }
}
