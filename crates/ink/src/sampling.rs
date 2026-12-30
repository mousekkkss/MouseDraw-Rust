//! Choose trajectory semantics at pen-down, independently of random draws.
//! Never infer these choices from a preset's title, id, or file path.

use crate::{Brush, TipShape};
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

/// Sheet material. Texture values remain 16-bit coverage, independent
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
    /// Check the numerical contract of earlier INK6 readers before sending
    /// a normalized stroke. No wire fields are added. A false result asks
    /// the caller to exchange the exact committed tiles instead.
    pub fn supports_ink6(&self) -> bool {
        if self.has_procedural() || self.has_head_profile() || self.controls.ribbon.is_some()
            || self.controls.closed_fill || self.controls.paper_motion.is_some()
            || self.controls.paper_surface.is_some() || self.controls.deposition.is_some()
            || self.controls.paper_gradation.is_some() || self.controls.wet_edges.is_some()
            || self.controls.paper_recipe.is_some() || self.controls.smudge_flow.is_some()
            || self.controls.mirror_jitter != [false; 2]
            || self.controls.pigment_jitter != [0.; 2]
            || self.rolls_unmixed_background()
            || self.controls.contact_wash
            || self.controls.pigment.is_some()
            || self.controls.match_sampler_random || self.controls.neutral_smudge
            || self.controls.painter_stamps
            || self.dual.as_ref().is_some_and(|d| d.independent.is_some())
            || self.classic_wash() || self.pressure_high < (self.pressure_low + 0.02).min(1.) {
            return false;
        }
        let vertical = |curve: &crate::Curve| curve.0.windows(2).any(|w| w[0][0] == w[1][0]);
        let d = &self.dynamics;
        let c = &self.controls;
        if [
            &d.size, &d.flow, &d.tilt_size, &d.tilt_flow, &d.tilt_scatter, &d.velocity_flow,
            &d.texture, &d.velocity_texture, &d.tilt_texture, &d.stroke_size, &d.stroke_flow,
            &d.velocity_size, &d.pressure_scatter, &d.velocity_scatter, &d.dilution,
            &d.tilt_dilution, &d.velocity_dilution, &d.head_depth, &d.tilt_head_depth,
            &d.velocity_head_depth,
        ].into_iter().any(vertical) || [
            &c.count, &c.scatter, &c.background, &c.spacing, &c.roundness, &c.size, &c.flow,
            &c.opacity,
        ].into_iter().flatten().any(|v| vertical(&v.curve)) {
            return false;
        }
        // Bound all possible inputs rather than inspecting just the down
        // packet. Each curve is monotone between successive control points.
        let minimum = |drivers: &[crate::Driver]| {
            drivers.iter().fold(1_f32, |mut value, driver| {
                if driver.source != crate::InputSource::Off {
                    let low = driver.curve.0.iter().map(|p|p[1]).reduce(f32::min).unwrap_or(0.);
                    value *= driver.minimum + (1. - driver.minimum) * low;
                }
                value * (1. - driver.jitter)
            })
        };
        if !c.roundness.is_empty() {
            let projected = self.tilt || self.projection;
            let base = if !projected {
                self.ratio
            } else if self.classic() {
                if self.ratio < 0.02 { 0.12 } else { self.ratio.min(0.12) }
            } else {
                (self.ratio * (1. - 0.67)).max(0.02)
            };
            if base >= 0.02 && base * minimum(&c.roundness) < 0.02 {
                return false;
            }
        }
        if self.tilt && self.tilt_offset != 0. {
            let floor = self.fixed_tilt_x.unwrap_or(0.).hypot(self.fixed_tilt_y.unwrap_or(0.));
            if floor < 0.001 && (floor > 0. || self.fixed_tilt_x.is_none() || self.fixed_tilt_y.is_none())
                && (d.tilt_size.0.is_empty() || d.tilt_size.0.iter().any(|p|p[1] > 0.)) {
                return false;
            }
        }
        if self.sampling != Sampling::Native {
            let spacing = f64::from(self.spacing) * f64::from(minimum(&c.spacing));
            if spacing < 0.065 {
                let gain = if !self.tilt { 1. } else if d.tilt_size.0.is_empty() { 1.86 }
                    else { 1. + 1.35 * d.tilt_size.0.iter().map(|p|p[1]).fold(0_f32, f32::max) };
                let width = f64::from((self.size * gain).clamp(1., 4100.));
                let n = f64::from(self.count) * f64::from(self.symmetry.count());
                let limit = (width * n.sqrt() * 0.000024).min(0.065);
                if limit > spacing && width * limit > 0.42 {
                    return false;
                }
            }
        }
        true
    }

    /// Professional effects that select the advanced walker even on an
    /// 8-bit target. Basic opacity, flow, scattering and grain do not.
    /// Flat flow is checked separately after applying per-tool overrides.
    pub fn painter_effects(&self) -> bool {
        self.tilt || self.has_paper_source() || self.has_head_profile() || self.controls.deposition.is_some()
            || self.controls.wet_edges.is_some()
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
            || self.controls.pigment_jitter != [0.; 2]
            || self.start_hue_jitter != 0. || self.start_saturation_jitter != 0.
            || self.start_value_jitter != 0.
    }

    /// Override automatic selection with a deliberate user choice, even
    /// when that choice happens to match the current document's result.
    pub fn set_classic_random(&mut self, enabled: bool) {
        self.controls.match_sampler_random = false;
        self.classic_random = enabled;
    }

    /// These authored size drivers select the painter's discrete branch.
    /// They may also be used by a native continuous brush, independently.
    pub fn painter_stamp_drivers(&self) -> bool {
        !self.dynamics.velocity_size.0.is_empty()
            || (self.profile_span > 0. && !self.dynamics.stroke_size.0.is_empty())
    }

    /// Compatibility helper for callers preparing a regular painting brush.
    /// Call at_contact for smudging or when the tool isn't known in advance.
    pub fn for_precision(self, sixteen: bool) -> Self {
        self.at_contact(crate::Tool::Brush, sixteen)
    }

    /// Resolve a temporary stroke copy. The original preset retains its source
    /// semantics across tools and document depths. Repeating this on an
    /// already resolved copy is a no-op.
    pub fn at_contact(mut self, tool: crate::Tool, sixteen: bool) -> Self {
        if std::mem::take(&mut self.controls.neutral_smudge) && tool == crate::Tool::Smudge {
            // The old stencil had neither colour jitter nor a wet reservoir.
            // Wetness vetoes fine coverage and hue consumes shared RNG draws
            // even though the visible output uses only the stencil's alpha.
            self.wetness = 0.;
            self.hue_jitter = 0.;
            self.controls.contact_wash = false;
        }
        // The automatic switch is not a dynamic effect. Remove it before
        // inspecting the remaining controls, then freeze the chosen streams
        // when the sampler is known. INK6 transmits just the existing bool.
        let match_sampler = std::mem::take(&mut self.controls.match_sampler_random);
        let painter_stamps = std::mem::take(&mut self.controls.painter_stamps);
        // Keep unconfirmed suggestions, zero gain and overridden choices in
        // the editable preset. A transient stroke can omit these unused fields.
        if self.controls.pigment.is_some() && self.ink_mode() == self.paint_mode {
            self.controls.pigment = None;
        }
        let painter = self.sampling.is_legacy_painter();
        if self.sampling == Sampling::Legacy || painter {
            // A plain desktop paper mask was applied after the classic
            // stamp train. Its presence alone cannot enable interpolation
            // on an 8-bit document. Explicit advanced settings still win.
            let has_controls = if !painter && self.fixed_overlay() {
                let sheet = self.controls.paper_recipe.take();
                let active = !self.controls.plain();
                self.controls.paper_recipe = sheet;
                active
            } else { !self.controls.plain() };
            let advanced = has_controls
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
                    || self.tip.as_ref().is_some_and(|t| !t.generated)
                    || self.texture_strength > 0.)));
            self.sampling = if advanced || fine { Sampling::Native } else { Sampling::Classic };
        }
        if match_sampler {
            self.classic_random = self.classic();
        }
        if self.contact==Contact::Legacy {
            self.contact=if sixteen && self.sampling!=Sampling::Classic {
                Contact::Fine
            } else { Contact::Standard };
        }
        // Drop dormant compatibility metadata on the working copy. Ordinary
        // bitmap tips, soft pens and smudges were already stepped on INK6.
        self.controls.painter_stamps = painter_stamps
            && self.painter_stamp_drivers() && self.continuous(tool);
        self
    }

    #[inline]
    pub fn flat_flow(&self)->bool {
        self.flat_deposit && (self.pressure_opacity || self.flow<1.
            || !self.dynamics.velocity_flow.0.is_empty() || !self.dynamics.tilt_flow.0.is_empty())
    }

    #[inline]
    pub fn paper_enabled(&self)->bool {
        self.paper.is_some() && self.has_paper_source() && self.texture_strength>0. && !self.tip_grain()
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
        } else if let Some(recipe) = &self.controls.paper_recipe {
            let h = 256. * (scale * 2.).clamp(0.6, 8.);
            let w = h * recipe.stretch;
            (w,h,(w/tex.width() as f32).min(h/tex.height() as f32))
        } else {(tex.width() as f32*scale,tex.height() as f32*scale,scale)};
        ([c/w,s/w,-s/h,c/h],level)
    }

    #[inline]
    pub fn dynamic_ceiling(&self)->bool {
        !self.controls.opacity.is_empty() || self.flat_flow() || self.paper_enabled() || self.fixed_overlay()
    }

    #[inline]
    pub(crate) fn classic(&self) -> bool {
        self.sampling == Sampling::Classic
    }
}
