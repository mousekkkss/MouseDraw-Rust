//! The paint threshold acts on the accumulated contact mask, before the
//! brush opacity is applied. Glaze takes its reference from the untouched
//! layer, never the result of an earlier impression in the same stroke.
use crate::{Brush, Tool, fraction};
use serde::{Deserialize, Serialize};

#[derive(Default, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Deposition {
    /// Fraction of the low end of the contact range withheld from display.
    pub adhesion: f32,
    /// Limit a subsequent stroke over a partially covered substrate.
    pub glaze: f32,
}

impl Deposition {
    pub(crate) fn normalized(self) -> Option<Self> {
        let value = Self { adhesion: fraction(self.adhesion), glaze: fraction(self.glaze) };
        (value.adhesion > 0. || value.glaze > 0.).then_some(value)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Transfer {
    threshold: f64,
    gain: f64,
    opacity: f64,
    glaze: f64,
}

impl Brush {
    /// This coverage transfer needs the true accumulated mask and the
    /// original pixel. A stack of preview dabs cannot reproduce it.
    pub fn has_deposition(&self, tool: Tool) -> bool {
        (self.controls.deposition.is_some() || self.controls.wet_edges.is_some())
            && tool != Tool::Smudge && !self.controls.closed_fill
    }

    pub(crate) fn deposition(&self, tool: Tool, mask: bool) -> Option<Transfer> {
        if !self.has_deposition(tool) { return None; }
        let settings = self.controls.deposition.unwrap_or_default();
        let threshold = f64::from(settings.adhesion) * 0.81 * 65535.;
        // An A16 mask is a grayscale plane, not translucent paint. Erasing
        // may use adhesion but must be able to remove a full-opacity stroke.
        let glaze = if tool == Tool::Brush && !mask && self.opacity > 0. && self.opacity < 1. {
            f64::from(settings.glaze)
        } else { 0. };
        Some(Transfer {
            threshold, gain: (65535. - threshold).recip(), opacity: f64::from(self.opacity), glaze,
        })
    }
}

impl Transfer {
    #[inline]
    pub(crate) fn coverage(self, amount: u16, peak: u16, original: u16) -> u16 {
        self.glazed(self.contact(amount, peak), original)
    }

    #[inline]
    pub(crate) fn contact(self, amount: u16, peak: u16) -> f64 {
        let above = f64::from(amount) - self.threshold;
        if above <= 0. { return 0.; }
        above * f64::from(peak) * self.gain
    }

    #[inline]
    pub(crate) fn glazed(self, mut value: f64, original: u16) -> u16 {
        if self.glaze > 0. && original != 0 && original != u16::MAX {
            // Solve source-over for the largest stroke coverage that
            // keeps the resulting alpha at or below the brush opacity.
            let old = f64::from(original) / 65535.;
            let allowed = (self.opacity - old) / (self.opacity * (1. - old));
            let cap = allowed.clamp(0., 1.) * 65535.;
            if value > cap { value -= (value - cap) * self.glaze; }
        }
        crate::texture::pigment_word(value)
    }
}
