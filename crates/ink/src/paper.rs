//! Optional paper coordinates. A material uses 256 reference units per
//! repeat, independent of the source resolution and the current view zoom.

use crate::dynamics::{Mark, Sequence};
use crate::symmetry::Arm;
use crate::{Brush, Texture, fraction};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaperMapping {
    #[default]
    Fixed,
    Rotate,
    Warp,
}

/// Relative scale follows the diameter of the actual impression. Phase is
/// fixed for one stroke. Offset, angle and scale vary on each impression.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaperMotion {
    pub mapping: PaperMapping,
    pub relative: bool,
    pub phase: f32,
    pub offset: f32,
    pub angle: f32,
    pub scale: f32,
}

impl Brush {
    /// The GPU fixed sheet projection cannot predict these coordinates.
    /// Retain the recipe when detaching a source from an editable preset.
    pub fn moving_paper(&self) -> bool {
        self.controls.paper_motion.is_some_and(|m| m != PaperMotion::default())
            && self.paper_enabled() && !self.controls.closed_fill && !self.has_ribbon()
    }
}

pub(crate) struct Plane {
    pub basis: [f32; 4],
    pub anchor: [f32; 4],
    pub level: f32,
}

impl PaperMotion {
    pub(crate) fn normalized(mut self) -> Option<Self> {
        self.phase = fraction(self.phase);
        self.offset = fraction(self.offset);
        self.angle = fraction(self.angle);
        self.scale = fraction(self.scale);
        (self != Self::default()).then_some(self)
    }

    /// Save the stream position with a primary mark. Mirrored copies
    /// evaluate identical variation without consuming a second sequence.
    pub(crate) fn advance(self, generator: &mut Sequence) {
        let draws = u8::from(self.scale > 0.) + 2 * u8::from(self.offset > 0.)
            + u8::from(self.angle > 0.);
        for _ in 0..draws { generator.unit64(); }
    }

    pub(crate) fn project(self, brush: &Brush, tex: &Texture, mark: Mark,
        arm: Arm, size: [u32; 2]) -> Plane
    {
        let dab = mark.dab;
        let seed = mark.seed as u32;
        let phase = |factor| f64::from(seed.wrapping_mul(factor)) * f64::from(self.phase)
            / 4294967296.;
        let mut u = phase(0x853a_e93b);
        let mut v = phase(0x9e37_79b9);
        let mut scale = (2. * f64::from(brush.texture_scale)).clamp(0.2, 8.);
        if self.relative {
            scale *= (f64::from(dab.radius) / 32.).clamp(0.125, 12.);
        }
        let mut stream = Sequence(mark.paper_cursor.expect("primary paper").get());
        if self.scale > 0. {
            scale *= ((2. * stream.unit64() - 1.) * f64::from(self.scale)).exp2();
        }
        if self.offset > 0. {
            u += stream.unit64() * f64::from(self.offset);
            v += stream.unit64() * f64::from(self.offset);
        }
        let direction = f64::from(mark.direction);
        let mut theta = f64::from(brush.texture_angle);
        if self.mapping != PaperMapping::Fixed { theta += direction; }
        if self.angle > 0. {
            theta += (2. * stream.unit64() - 1.) * f64::from(self.angle) * std::f64::consts::PI;
        }
        let height = 256. * scale;
        let width = height * f64::from(brush.paper.expect("paper material").stretch);
        let (s, c) = theta.sin_cos();
        let du = [c / width, s / width];
        let dv = [-s / height, c / height];

        // Establish the original trajectory's paper coordinates before
        // rotating or reflecting the local stamp into each symmetry arm.
        let [x, y] = [dab.x, dab.y];
        let (px, py) = if self.mapping == PaperMapping::Warp {
            let (a,b) = direction.sin_cos();
            (dab.distance * b, dab.distance * a)
        } else if matches!(arm, Arm::Original) {
            (f64::from(x), f64::from(y))
        } else {
            let [w, h] = size.map(|v| v as f32);
            let [cx, cy] = brush.symmetry_center.map_or([w * 0.5, h * 0.5],
                |[x, y]| [x.min(w), y.min(h)]);
            let inverse = |axis| {
                let [a, b] = arm.vector(axis);
                (f64::from(x) - f64::from(cx)) * f64::from(a)
                    + (f64::from(y) - f64::from(cy)) * f64::from(b)
            };
            (f64::from(cx) + inverse([1., 0.]), f64::from(cy) + inverse([0., 1.]))
        };
        // Keep only the fractional phase in the f32 scanline hot loop.
        // This avoids throwing away the subpixel part of a very long arc.
        let origin = |offset: f64, axis: [f64; 2]| {
            (offset + px * axis[0] + py * axis[1]).rem_euclid(1.) as f32
        };
        let anchor = [x, y, origin(u, du), origin(v, dv)];
        let [ux, uy] = arm.vector(du.map(|v| v as f32));
        let [vx, vy] = arm.vector(dv.map(|v| v as f32));
        let level = (width / f64::from(tex.width())).min(height / f64::from(tex.height()));
        Plane { basis: [ux, uy, vx, vy], anchor, level: level as f32 }
    }
}
