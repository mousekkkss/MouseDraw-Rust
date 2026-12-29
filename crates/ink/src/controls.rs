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
        }
    }
}

impl Controls {
    pub(crate) fn normalize(&mut self) {
        let range = std::f32::consts::TAU;
        self.angle_range = finite(self.angle_range, 0.0).clamp(-range, range);
        for terms in [
            &mut self.count,
            &mut self.scatter,
            &mut self.background,
            &mut self.spacing,
            &mut self.roundness,
        ] {
            terms.truncate(3);
            for input in &mut *terms {
                input.minimum = fraction(input.minimum);
                input.jitter = fraction(input.jitter);
                input.curve.normalize();
            }
            terms.retain(|d| d.source != InputSource::Off || d.jitter > 0.0);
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
            ]
            .iter()
            .any(|terms| terms.iter().any(|d| d.source == InputSource::Progress))
    }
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
    pub fn factor(self, drivers: &[Driver], mut random: impl FnMut() -> f32) -> f32 {
        let mut result = 1.0;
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
