//! Independent secondary heads are local editable data. Old two-head
//! presets and binary replay packets keep their original ten-field layout.

use crate::controls::normalize_drivers;
use crate::{Brush, Driver, DualMode, DualTip, InputSource, Texture, TipShape, finite};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// Dynamics of a separate second stroke. Spacing and scatter are relative
/// to the second diameter. The tip shape and blend remain on [DualTip].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DualStroke {
    pub spacing: f32,
    pub flow: f32,
    pub count: u32,
    pub scatter: f32,
    pub both: bool,
    pub press: bool,
    pub follow: bool,
    pub diameter: Vec<Driver>,
    pub amount: Vec<Driver>,
    pub spread: Vec<Driver>,
}

impl Default for DualStroke {
    fn default() -> Self {
        Self {
            spacing: 0.23,
            flow: 1.,
            count: 1,
            scatter: 0.12,
            both: true,
            press: true,
            follow: false,
            diameter: Vec::new(),
            amount: Vec::new(),
            spread: Vec::new(),
        }
    }
}

impl DualStroke {
    pub(crate) fn normalize(&mut self) {
        self.spacing = finite(self.spacing, 0.23).clamp(0.012, 5.);
        self.flow = finite(self.flow, 1.).clamp(0., 1.);
        self.count = self.count.clamp(1, 12);
        self.scatter = finite(self.scatter, 0.12).clamp(0., 5.);
        normalize_drivers(&mut self.diameter, true);
        normalize_drivers(&mut self.amount, false);
        normalize_drivers(&mut self.spread, false);
    }

    pub(crate) fn needs_length(&self) -> bool {
        [&self.diameter, &self.amount, &self.spread].into_iter().flatten()
            .any(|term| term.source == InputSource::Progress)
    }
}

impl Brush {
    /// The visible brush requires two independently accumulated masks.
    /// Geometry-only previews cannot reconstruct it from primary dabs.
    #[inline]
    pub fn independent_dual(&self) -> bool {
        self.second().is_some()
    }

    #[inline]
    pub(crate) fn second(&self) -> Option<(&DualTip, &DualStroke)> {
        let tip = self.dual.as_ref().filter(|v| v.strength > 0.)?;
        Some((tip, tip.independent.as_ref()?))
    }
}

// Do not silently drop an unsupported mask or append a new field to an
// INK6 sequence. The caller can instead transmit the committed image tiles.
pub(super) fn serialize_extension<S: Serializer>(
    data: &Option<DualStroke>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    if !serializer.is_human_readable() {
        return Err(serde::ser::Error::custom("独立副笔尖须通过图块同步"));
    }
    data.serialize(serializer)
}

impl<'de> Deserialize<'de> for DualTip {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        if !d.is_human_readable() {
            // Read exactly the old sequence. Asking a positional decoder for
            // an optional eleventh value would consume the next brush field.
            let (mode, shape, tip, scale, ratio, angle, strength, hardness, offset_x, offset_y) =
                Deserialize::deserialize(d)?;
            return Ok(Self {
                mode, shape, tip, scale, ratio, angle, strength, hardness, offset_x, offset_y,
                independent: None,
            });
        }
        // A direct named map keeps the existing texture decoder's limits.
        // Avoid flattening a potentially large bitmap via an untyped value.
        #[derive(Deserialize)]
        struct Named {
            mode: Option<DualMode>,
            shape: Option<TipShape>,
            tip: Option<Texture>,
            scale: Option<f32>,
            ratio: Option<f32>,
            angle: Option<f32>,
            strength: Option<f32>,
            hardness: Option<f32>,
            offset_x: Option<f32>,
            offset_y: Option<f32>,
            #[serde(default)]
            independent: Option<DualStroke>,
        }
        let named = Named::deserialize(d)?;
        let defaults = Self::default();
        Ok(Self {
            mode: named.mode.unwrap_or(defaults.mode),
            shape: named.shape.unwrap_or(defaults.shape),
            tip: named.tip,
            scale: named.scale.unwrap_or(defaults.scale),
            ratio: named.ratio.unwrap_or(defaults.ratio),
            angle: named.angle.unwrap_or(defaults.angle),
            strength: named.strength.unwrap_or(defaults.strength),
            hardness: named.hardness.unwrap_or(defaults.hardness),
            offset_x: named.offset_x.unwrap_or(defaults.offset_x),
            offset_y: named.offset_y.unwrap_or(defaults.offset_y),
            independent: named.independent,
        })
    }
}
