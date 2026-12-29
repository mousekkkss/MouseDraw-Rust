//! Choose trajectory semantics at pen-down, independently of random draws.
//! Never infer these choices from a preset's title, id, or file path.

use crate::{Brush, Controls};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Sampling {
    /// Native and professional brushes interpolate pen pose along a segment.
    #[default]
    Native,
    /// A 0.10 series plain brush. Resolve once against the destination depth.
    Legacy,
    /// A resolved or explicitly selected classic segment walker.
    Classic,
}

impl Brush {
    /// Resolve a temporary stroke copy. The original preset retains its source
    /// semantics, including when switching from a 16-bit to an 8-bit document.
    /// Repeating this on an already resolved copy is a no-op.
    pub fn for_precision(mut self, sixteen: bool) -> Self {
        if self.sampling == Sampling::Legacy {
            let advanced = self.controls != Controls::default()
                || self.dual.is_some()
                || self.sequence.is_some()
                || self.tip.as_ref().is_some_and(|t| t.rgb().is_some())
                || self.projection
                || self.follow_initial
                || self.follow_azimuth
                || self.rotation != 0.
                || self.fixed_angle.is_some()
                || self.fixed_pressure.is_some()
                || self.fixed_tilt_x.is_some()
                || self.fixed_tilt_y.is_some()
                || self.pressure_low != 0.
                || self.pressure_high != 1.
                || self.pressure_smoothing != 0.
                || self.speed_damping != 0.68
                || self.speed_limit != 2.7
                || self.max_tilt != 70_f32.to_radians()
                || self.taper_start != 0.
                || self.taper_end != 0.
                || self.profile_span != 0.
                || self.airbrush_hz != 0.
                || self.flow_jitter != 0.
                || self.tilt_offset != 0.
                || self.background_mix != 0.
                || self.dilution != 0.
                || self.color_pickup != 0.
                || !self.dynamics.velocity_size.0.is_empty()
                || !self.dynamics.pressure_scatter.0.is_empty()
                || !self.dynamics.velocity_scatter.0.is_empty();
            let fine = sixteen
                && self.wetness == 0.
                && (self.flow < 1.
                    || self.pressure_opacity
                    || !self.dynamics.flow.0.is_empty()
                    || self.hardness < 0.995
                    || self.tip.is_some()
                    || self.texture_strength > 0.);
            self.sampling = if advanced || fine { Sampling::Native } else { Sampling::Classic };
        }
        self
    }

    #[inline]
    pub(crate) fn classic(&self) -> bool {
        self.sampling == Sampling::Classic
    }
}
