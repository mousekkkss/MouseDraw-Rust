//! Full-strength Multiply with one immutable source tint. Both entry points
//! take the already quantized coverage, never an intermediate opacity.
use super::{Brush, Color};
use crate::{PaintMode, blend::Blend};

#[cfg(test)]
thread_local! {
    pub(super) static DIRECT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static PACKETS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) struct Fixed {
    rgb: [u16; 3],
    tint: [f64; 3],
}

const WHITE: f64 = 65535.;

impl Fixed {
    // Only the explicit toolbar mode. A stored pigment can have a partial
    // strength. The dry packet gate also excludes color-changing controls.
    pub(super) fn bitmap(b: &Brush, ink: Color) -> Option<Self> {
        (b.paint_mode == PaintMode::Color(Blend::Multiply) && b.size >= 256.
            && b.tip.as_ref().is_some_and(|tip| tip.rgb().is_none())
            && b.supports_coated_packets(ink)).then(|| Self::new(ink))
    }

    pub(super) fn new([r, g, b, _]: Color) -> Self {
        let rgb = [r, g, b];
        Self { rgb, tint: rgb.map(|v| f64::from(v) / WHITE) }
    }

    // Keep the f64 operation order of blend::compute, including both
    // divisions by the full-scale opacity factors and the final half word.
    #[inline]
    pub(super) fn apply(&self, base: Color, weight: u16) -> Color {
        if weight == 0 { return base; }
        if base[3] == 0 {
            let [r, g, b] = self.rgb;
            return [r, g, b, weight];
        }
        let da = f64::from(base[3]) / WHITE;
        let sa = (f64::from(weight) * WHITE) / (WHITE * WHITE);
        let remain = da * (1. - sa);
        let cov = remain + sa;
        let pack = |v: f64| (v * WHITE + 0.5) as u16;
        let channel = |i: usize| {
            let a = f64::from(base[i]) / WHITE;
            let mixed = a * self.tint[i];
            if da == 1. && cov == 1. {
                pack(a * remain + sa * mixed)
            } else {
                pack((a * remain + sa * ((1. - da) * self.tint[i] + da * mixed)) / cov)
            }
        };
        [channel(0), channel(1), channel(2), pack(cov)]
    }
}

// Direct image rows can revisit a stored deposit. Even if its nominal
// brush is unchanged, only specialize the actual matching pigment.
pub(super) struct Custom<'a> {
    brush: &'a Brush,
    fixed: Option<Fixed>,
}

impl<'a> Custom<'a> {
    pub(super) fn new(brush: &'a Brush, ink: Color) -> Self {
        Self { brush, fixed: Fixed::bitmap(brush, ink) }
    }

    #[inline]
    pub(super) fn apply(&self, base: Color, pigment: Color, weight: u16, x: u32, y: u32) -> Color {
        if let Some(fixed) = &self.fixed && pigment[..3] == fixed.rgb {
            #[cfg(test)]
            DIRECT.with(|n| n.set(n.get() + 1));
            return fixed.apply(base, weight);
        }
        self.brush.lay_ink(base, pigment, weight, false, x, y)
    }
}
