//! A bitmap shares the round kernel's ordinary foreground-over and
//! per-stroke coverage logic. Only image stamps can change ink per pixel.
use super::{Alpha, Block, Color, Deposit, Raster, SIDE, over_span};
use crate::Dab;
use crate::head::ImageRow;

#[derive(Clone, Copy)]
struct Stamp<A> {
    amount: A,
    ink: Color,
}

impl<A: Alpha> Alpha for Stamp<A> {
    #[inline]
    fn empty(self) -> bool { self.amount.empty() }

    #[inline]
    fn color(self, _: Color) -> Color { self.ink }

    #[inline]
    fn deposit(self, d: &mut Deposit, old: Color, ink: Color) {
        self.amount.deposit(d, old, ink);
    }
}

impl Raster {
    pub(in crate::raster) fn image_row(
        &mut self, row: &ImageRow<'_>, x: u32, y: u32, pixels: &[Color],
        dab: Dab, cap: u16, fine: bool,
    ) -> (usize, usize) {
        self.changes.clear();
        self.changes.extend_from_slice(pixels);
        let sample = |i| row.sample(x as f32 + i as f32 + 0.5, dab.flow, dab.color);
        if !fine && cap == u16::MAX {
            let mut changed = (pixels.len(), 0);
            for (i, pixel) in self.changes.iter_mut().enumerate() {
                let (amount, _, ink) = sample(i);
                if amount == 0 { continue; }
                let color = over_span(*pixel, ink, amount);
                if color != *pixel {
                    *pixel = color;
                    changed.0 = changed.0.min(i);
                    changed.1 = i + 1;
                }
            }
            return changed;
        }
        let block = Block {
            pixels: &mut self.changes,
            ink: dab.color, cap,
            key: (x / SIDE as u32, y / SIDE as u32),
            offset: (y as usize % SIDE) * SIDE + x as usize % SIDE,
            pages: &mut self.pages,
            epoch: self.epochs.last_mut(),
        };
        let changed = if fine {
            block.blend(|i| {
                let (_, coverage, ink) = sample(i);
                Stamp { amount: f64::from(coverage) * f64::from(dab.flow), ink }
            })
        } else {
            block.blend(|i| {
                let (amount, _, ink) = sample(i);
                Stamp { amount, ink }
            })
        };
        changed.unwrap_or((pixels.len(), 0))
    }
}
