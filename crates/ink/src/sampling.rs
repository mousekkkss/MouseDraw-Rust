//! Choose trajectory semantics at pen-down, independently of random draws.
//! Never infer these choices from a preset's title, id, or file path.

use crate::{Brush, Controls, TipShape};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Contact {
    /// Preserve the native edge and accumulation rules.
    #[default]
    Standard,
    /// Resolve the imported contact based on target precision.
    Legacy,
    /// Analytic soft round head and high precision deposition.
    Fine,
}

/// Fixed sheet material. Texture values remain 16-bit coverage, independent
/// of the pressure-controlled amount of material mixed into the ceiling.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Paper {
    pub depth: f32,
    pub stretch: f32,
}

impl Default for Paper {
    fn default() -> Self { Self { depth:0.5,stretch:1. } }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Sampling {
    /// Native and professional brushes interpolate pen pose along a segment.
    #[default]
    Native,
    /// A 0.10 series plain brush. Resolve once against the destination depth.
    Legacy,
    /// A resolved or explicitly selected classic segment walker.
    Classic,
    /// An enabled legacy painter without an always-on professional effect.
    /// This preset choice must be resolved before writing an INK6 packet.
    LegacyPainter,
}

impl Sampling {
    pub fn is_legacy_painter(self) -> bool {
        self == Self::LegacyPainter
    }
}

impl Brush {
    /// Professional effects that select the advanced walker even on an
    /// 8-bit target. Basic opacity, flow, scattering and grain do not.
    /// Flat flow is checked separately after applying per-tool overrides.
    pub fn painter_effects(&self) -> bool {
        self.tilt || self.texture.is_some()
            || self.dilution != 0. || self.color_pickup != 0.
            || self.dryout != 0. || self.bleed_spread != 0. || self.bleed_glaze != 0.
            || self.head_depth != 0.
            || (self.rotation != 0. && (self.ratio != 1. || self.shape != TipShape::Round || self.tip.is_some()))
            || self.flow_jitter != 0. || self.start_angle_jitter != 0.
            || (self.profile_span != 0. && (!self.dynamics.stroke_size.0.is_empty()
                || !self.dynamics.stroke_flow.0.is_empty()))
            || !self.dynamics.velocity_size.0.is_empty()
            || !self.dynamics.pressure_scatter.0.is_empty()
            || !self.dynamics.velocity_scatter.0.is_empty()
            || self.saturation_jitter != 0. || self.value_jitter != 0.
            || self.start_hue_jitter != 0. || self.start_saturation_jitter != 0.
            || self.start_value_jitter != 0.
    }

    /// Resolve a temporary stroke copy. The original preset retains its source
    /// semantics, including when switching from a 16-bit to an 8-bit document.
    /// Repeating this on an already resolved copy is a no-op.
    pub fn for_precision(mut self, sixteen: bool) -> Self {
        let painter = self.sampling.is_legacy_painter();
        if self.sampling == Sampling::Legacy || painter {
            let advanced = self.controls != Controls::default()
                || self.flat_flow()
                || self.paper_enabled()
                || self.dual.is_some()
                || self.sequence.is_some()
                || self.tip.as_ref().is_some_and(|t| t.rgb().is_some())
                || self.projection
                || self.follow_initial
                || self.follow_azimuth
                || (painter && self.painter_effects())
                || (!painter && self.rotation != 0.)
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
                || (!painter && self.profile_span != 0.)
                || self.airbrush_hz != 0.
                || self.flow_jitter != 0.
                || (!painter && self.tilt_offset != 0.)
                || self.background_mix != 0.
                || self.dilution != 0.
                || self.color_pickup != 0.
                || !self.dynamics.velocity_size.0.is_empty()
                || !self.dynamics.pressure_scatter.0.is_empty()
                || !self.dynamics.velocity_scatter.0.is_empty();
            let fine = sixteen
                && (painter || (self.wetness == 0.
                && (self.flow < 1.
                    || self.pressure_opacity
                    || !self.dynamics.flow.0.is_empty()
                    || self.hardness < 0.995
                    || self.tip.is_some()
                    || self.texture_strength > 0.)));
            self.sampling = if advanced || fine { Sampling::Native } else { Sampling::Classic };
        }
        if self.contact==Contact::Legacy {
            self.contact=if sixteen && self.sampling!=Sampling::Classic {
                Contact::Fine
            } else { Contact::Standard };
        }
        self
    }

    #[inline]
    pub fn flat_flow(&self)->bool {
        self.flat_deposit && (self.pressure_opacity || self.flow<1.
            || !self.dynamics.velocity_flow.0.is_empty() || !self.dynamics.tilt_flow.0.is_empty())
    }

    #[inline]
    pub fn paper_enabled(&self)->bool {
        self.paper.is_some() && self.texture.is_some() && self.texture_strength>0.
    }

    /// One mapping for CPU tile sampling and GPU feedback. A legacy material
    /// tile occupies 256 reference units regardless of source resolution.
    pub fn paper_projection(&self, tex:&crate::Texture)->([f32;4],f32) {
        let (s,c)=self.texture_angle.sin_cos();
        let scale=self.texture_scale.clamp(1./512.,256.);
        let (w,h,level)=if let Some(paper)=self.paper {
            let h=256.*(scale*2.).clamp(0.2,8.);
            let w=h*paper.stretch;
            (w,h,(w/tex.width() as f32).min(h/tex.height() as f32))
        } else {(tex.width() as f32*scale,tex.height() as f32*scale,scale)};
        ([c/w,s/w,-s/h,c/h],level)
    }

    #[inline]
    pub fn dynamic_ceiling(&self)->bool {
        !self.controls.opacity.is_empty() || self.flat_flow() || self.paper_enabled()
    }

    #[inline]
    pub(crate) fn classic(&self) -> bool {
        self.sampling == Sampling::Classic
    }
}
