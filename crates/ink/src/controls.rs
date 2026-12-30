//! One source plus up to two independent multipliers per advanced driver.
//! Empty channels are inert and contain no allocated state.

use crate::{Curve, finite, fraction};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputSource {
    #[default]
    Off,
    Pressure,
    Tilt,
    Speed,
    Fade,
    Progress,
}

#[derive(Clone, Default, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Driver {
    pub source: InputSource,
    pub minimum: f32,
    pub invert: bool,
    pub jitter: f32,
    pub curve: Curve,
}

impl Driver {
    #[inline]
    pub(crate) fn mapped(&self, input: f32) -> f32 {
        let amount = self.curve.sample(if self.invert { 1. - input } else { input });
        self.minimum + (1. - self.minimum) * amount
    }
}

/// Multiplicative controls for spacing, head aspect, particle count,
/// scatter and foreground/background interpolation. Angles use radians.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Controls {
    pub count: Vec<Driver>,
    pub scatter: Vec<Driver>,
    pub background: Vec<Driver>,
    pub spacing: Vec<Driver>,
    pub roundness: Vec<Driver>,
    pub angle: InputSource,
    pub angle_range: f32,
    pub force_direction: bool,
    /// An active first term replaces the basic pressure response. A leading
    /// Off instead keeps it, followed by up to two independent multipliers.
    pub size: Vec<Driver>,
    pub flow: Vec<Driver>,
    /// Peak opacity at each covered pixel, independent of flow accumulation.
    pub opacity: Vec<Driver>,
    /// Transfer of nonzero source alpha, before reduction or interpolation.
    /// Independent of pressure, flow, paper and the head-depth drivers.
    #[serde(skip_serializing_if = "empty", serialize_with = "write_profile")]
    pub head_profile: Curve,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "write_extra")]
    pub ribbon: Option<crate::Ribbon>,
    #[serde(skip_serializing_if = "off", serialize_with = "write_extra")]
    pub closed_fill: bool,
    /// Optional material coordinates. Leave absent on fixed-paper recipes
    /// so the original INK6 tuple can still be read positionally.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "write_extra")]
    pub paper_motion: Option<crate::PaperMotion>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "write_extra")]
    pub paper_surface: Option<crate::PaperSurface>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "write_extra")]
    pub deposition: Option<crate::Deposition>,
    /// Per-contact fading towards the physical tilt of the stylus. Do not
    /// bake this sensor response into the cached material texture.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "write_extra")]
    pub paper_gradation: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "write_extra")]
    pub wet_edges: Option<crate::WetEdges>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "write_extra")]
    pub paper_recipe: Option<crate::PaperRecipe>,
    /// Independent transport amount. The absent legacy field means 100%:
    /// previously saved strengths already contain any imported multiplier.
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "write_extra")]
    pub smudge_flow: Option<f32>,
    /// Roll an independent local-axis reflection on each primary impression.
    /// The saved head and the material source remain unchanged.
    #[serde(skip_serializing_if = "no_mirror", serialize_with = "write_extra")]
    pub mirror_jitter: [bool; 2],
    /// A second, independent saturation and value roll, in that order.
    /// Each channel follows its matching primary roll at the same contact.
    #[serde(skip_serializing_if = "no_pigment", serialize_with = "write_extra")]
    pub pigment_jitter: [f32; 2],
    /// Advanced desktop wetness without the painter reservoir. Sample one
    /// original layer pixel at each scattered contact after colour dynamics.
    #[serde(skip_serializing_if = "off", serialize_with = "write_extra")]
    pub contact_wash: bool,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "write_extra")]
    pub pigment: Option<crate::Pigment>,
    /// Resolve the source's random streams together with its segment
    /// sampler. The working stroke retains only Brush::classic_random.
    #[serde(skip_serializing_if = "off", serialize_with = "write_extra")]
    pub match_sampler_random: bool,
    /// The original smudge contact is a paint-free stencil. Resolve this
    /// before selecting the walker or consuming the first colour roll.
    #[serde(skip_serializing_if = "off", serialize_with = "write_extra")]
    pub neutral_smudge: bool,
    /// The source painter stepped its velocity and physical stroke-size
    /// profiles by real width-dependent spacing, even on a hard round pen.
    #[serde(skip_serializing_if = "off", serialize_with = "write_extra")]
    pub painter_stamps: bool,
}

fn no_pigment(scales: &[f32; 2]) -> bool {
    *scales == [0.; 2]
}

fn no_mirror(flags: &[bool; 2]) -> bool {
    *flags == [false; 2]
}

fn off(flag: &bool) -> bool {
    !*flag
}

fn write_extra<T: Serialize, S: serde::Serializer>(value: &T, s: S) -> Result<S::Ok, S::Error> {
    if !s.is_human_readable() {
        return Err(serde::ser::Error::custom("扩展笔迹须通过图块同步"));
    }
    value.serialize(s)
}

fn empty(curve: &Curve) -> bool {
    curve.0.is_empty()
}

fn write_profile<S: serde::Serializer>(curve: &Curve, s: S) -> Result<S::Ok, S::Error> {
    if !s.is_human_readable() {
        return Err(serde::ser::Error::custom("笔尖覆盖曲线须通过图块同步"));
    }
    curve.serialize(s)
}

impl<'de> Deserialize<'de> for Controls {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        if !d.is_human_readable() {
            // A positional INK6 stream has no field count. Never consume a
            // following brush property as the optional twelfth field.
            let (count, scatter, background, spacing, roundness, angle, angle_range,
                force_direction, size, flow, opacity) = Deserialize::deserialize(d)?;
            return Ok(Self {
                count, scatter, background, spacing, roundness, angle, angle_range,
                force_direction, size, flow, opacity, head_profile: Curve::default(), ribbon: None, closed_fill: false,
                paper_motion: None, paper_surface: None, deposition: None, paper_gradation: None,
                wet_edges: None, paper_recipe: None, smudge_flow: None,
                mirror_jitter: [false; 2],
                pigment_jitter: [0.; 2],
                contact_wash: false,
                pigment: None,
                match_sampler_random: false,
                neutral_smudge: false,
                painter_stamps: false,
            });
        }
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Named {
            count: Vec<Driver>,
            scatter: Vec<Driver>,
            background: Vec<Driver>,
            spacing: Vec<Driver>,
            roundness: Vec<Driver>,
            angle: InputSource,
            angle_range: Option<f32>,
            force_direction: bool,
            size: Vec<Driver>,
            flow: Vec<Driver>,
            opacity: Vec<Driver>,
            head_profile: Curve,
            ribbon: Option<crate::Ribbon>,
            closed_fill: bool,
            paper_motion: Option<crate::PaperMotion>,
            paper_surface: Option<crate::PaperSurface>,
            deposition: Option<crate::Deposition>,
            paper_gradation: Option<f32>,
            wet_edges: Option<crate::WetEdges>,
            paper_recipe: Option<crate::PaperRecipe>,
            smudge_flow: Option<f32>,
            mirror_jitter: [bool; 2],
            pigment_jitter: [f32; 2],
            contact_wash: bool,
            pigment: Option<crate::Pigment>,
            match_sampler_random: bool,
            neutral_smudge: bool,
            painter_stamps: bool,
        }
        let c = Named::deserialize(d)?;
        Ok(Self {
            count: c.count, scatter: c.scatter, background: c.background,
            spacing: c.spacing, roundness: c.roundness, angle: c.angle,
            angle_range: c.angle_range.unwrap_or(std::f32::consts::PI),
            force_direction: c.force_direction, size: c.size, flow: c.flow,
            opacity: c.opacity, head_profile: c.head_profile, ribbon: c.ribbon, closed_fill: c.closed_fill,
            paper_motion: c.paper_motion, paper_surface: c.paper_surface,
            deposition: c.deposition,
            paper_gradation: c.paper_gradation,
            wet_edges: c.wet_edges,
            paper_recipe: c.paper_recipe,
            smudge_flow: c.smudge_flow,
            mirror_jitter: c.mirror_jitter,
            pigment_jitter: c.pigment_jitter,
            contact_wash: c.contact_wash,
            pigment: c.pigment,
            match_sampler_random: c.match_sampler_random,
            neutral_smudge: c.neutral_smudge,
            painter_stamps: c.painter_stamps,
        })
    }
}

impl Default for Controls {
    fn default() -> Self {
        Self {
            count: vec![],
            scatter: vec![],
            background: vec![],
            spacing: vec![],
            roundness: vec![],
            angle: InputSource::Off,
            angle_range: std::f32::consts::PI,
            force_direction: false,
            size: vec![],
            flow: vec![],
            opacity: vec![],
            head_profile: Curve::default(), ribbon: None, closed_fill: false,
            paper_motion: None, paper_surface: None, deposition: None, paper_gradation: None,
            wet_edges: None, paper_recipe: None, smudge_flow: None,
            mirror_jitter: [false; 2],
            pigment_jitter: [0.; 2],
            contact_wash: false,
            pigment: None,
            match_sampler_random: false,
            neutral_smudge: false,
            painter_stamps: false,
        }
    }
}

impl Controls {
    /// Gain-only and final colour adjustments cannot change the stamp walker.
    pub(crate) fn plain(&self) -> bool {
        *self == Self { smudge_flow: self.smudge_flow, pigment:self.pigment, ..Self::default() }
    }

    pub(crate) fn normalize(&mut self) {
        let range = std::f32::consts::TAU;
        self.angle_range = finite(self.angle_range, 0.0).clamp(-range, range);
        if let Some(r) = &mut self.ribbon {
            r.normalize();
        }
        if let Some(motion) = self.paper_motion {
            self.paper_motion = motion.normalized();
        }
        if let Some(surface) = self.paper_surface {
            self.paper_surface = surface.normalized();
        }
        self.deposition = self.deposition.and_then(crate::Deposition::normalized);
        self.paper_gradation = self.paper_gradation.map(fraction).filter(|v| *v > 0.);
        self.wet_edges = self.wet_edges.and_then(crate::WetEdges::normalized);
        self.paper_recipe = self.paper_recipe.take().and_then(crate::PaperRecipe::normalized);
        self.smudge_flow = self.smudge_flow.map(|v| finite(v, 1.).clamp(0., 1.)).filter(|v| *v < 1.);
        self.pigment_jitter = self.pigment_jitter.map(fraction);
        self.pigment = self.pigment.and_then(crate::Pigment::normalized);
        self.head_profile.normalize();
        if self.head_profile.0.as_slice() == [[0., 0.], [1., 1.]] {
            self.head_profile.0.clear();
        }
        for (terms, inherit) in [
            (&mut self.count, false),
            (&mut self.scatter, false),
            (&mut self.background, false),
            (&mut self.spacing, false),
            (&mut self.roundness, false),
            (&mut self.size, true),
            (&mut self.flow, true),
            (&mut self.opacity, false),
        ] {
            normalize_drivers(terms, inherit);
        }
    }

    pub(crate) fn needs_length(&self) -> bool {
        self.angle == InputSource::Progress
            || self.paper_recipe.as_ref().is_some_and(|p| p.attached()
                && p.depth.iter().any(|driver| driver.source == InputSource::Progress))
            || [
                &self.count,
                &self.scatter,
                &self.background,
                &self.spacing,
                &self.roundness,
                &self.size,
                &self.flow,
                &self.opacity,
            ]
            .iter()
            .any(|terms| terms.iter().any(|d| d.source == InputSource::Progress))
    }
}

pub(crate) fn normalize_drivers(terms: &mut Vec<Driver>, inherit: bool) {
    terms.truncate(3);
    for input in &mut *terms {
        input.minimum = fraction(input.minimum);
        input.jitter = fraction(input.jitter);
        input.curve.normalize();
    }
    let active = |d: &Driver| d.source != InputSource::Off || d.jitter > 0.;
    let mut preserve = inherit && terms.iter().skip(1).any(active);
    terms.retain(|d| std::mem::take(&mut preserve) || active(d));
}

#[derive(Clone, Copy)]
pub(crate) struct Sensors {
    pub pressure: f32,
    pub tilt: f32,
    pub speed: f32,
    pub progress: f32,
    pub fade: f32,
}

impl Sensors {
    pub fn value(self, source: InputSource) -> f32 {
        match source {
            InputSource::Off => 1.0,
            InputSource::Pressure => self.pressure,
            InputSource::Tilt => self.tilt,
            InputSource::Speed => self.speed,
            InputSource::Progress => self.progress,
            InputSource::Fade => self.fade,
        }
    }

    #[inline]
    pub fn factor(self, drivers: &[Driver], random: impl FnMut() -> f32) -> f32 {
        self.response(drivers, 1., random)
    }

    #[inline]
    pub fn response(self, drivers: &[Driver], fallback: f32, mut random: impl FnMut() -> f32) -> f32 {
        let mut result = if drivers.first().is_some_and(|d| d.source != InputSource::Off) {
            1.0
        } else {
            fallback
        };
        for d in drivers {
            if d.source != InputSource::Off {
                result *= d.mapped(self.value(d.source));
            }
            if d.jitter > 0.0 {
                result *= 1.0 - d.jitter * random();
            }
        }
        result
    }
}
