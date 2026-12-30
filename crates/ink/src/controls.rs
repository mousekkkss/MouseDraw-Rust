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

/// Multiplicative controls for spacing, head aspect, particle count,
/// scatter and foreground/background interpolation. Angles use radians.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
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
        }
    }
}

impl Controls {
    pub(crate) fn normalize(&mut self) {
        let range = std::f32::consts::TAU;
        self.angle_range = finite(self.angle_range, 0.0).clamp(-range, range);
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
                let v = self.value(d.source);
                let amount = d.curve.sample(if d.invert { 1.0 - v } else { v });
                result *= d.minimum + (1.0 - d.minimum) * amount;
            }
            if d.jitter > 0.0 {
                result *= 1.0 - d.jitter * random();
            }
        }
        result
    }
}
