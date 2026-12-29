//! Canvas-space input and the authoritative, straight RGBA16 brush renderer.
//!
//! One stroke owns its spacing, input filter and raster scratch buffers.
//! Document ownership and undo transactions remain with the caller.

#![forbid(unsafe_code)]

mod color;
mod path;
mod raster;
#[cfg(test)]
mod tests;

pub use path::Stroke;
use serde::{Deserialize, Serialize};

/// Unassociated sRGB channels. Display projections must never be written back.
pub type Color = [u16; 4];

/// Rows may end at the next tile boundary. Every returned slice starts at
/// (x, y), contains at least one pixel, and ends no later than the right edge.
/// Coordinates supplied by the renderer are within size(). Missing tiles can
/// return a shared transparent row. A write may detach a copy-on-write page.
pub trait Surface {
    fn size(&self) -> [u32; 2];
    fn row(&self, x: u32, y: u32) -> &[Color];
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color];

    /// A selection may have different tile boundaries from the color plane.
    fn mask(&self, _x: u32, _y: u32) -> Option<&[u16]> {
        None
    }

    fn alpha_lock(&self) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tool {
    Brush,
    Eraser,
    Smudge,
}

/// Document coordinates in pixels, normalized pressure, tilt and azimuth in
/// radians, and a monotonic device timestamp in microseconds. Positive y is down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct InkPoint {
    pub x: f32,
    pub y: f32,
    pub pressure: f32,
    pub tilt_x: f32,
    pub tilt_y: f32,
    pub azimuth: f32,
    pub time_us: u64,
}

impl InkPoint {
    pub fn new(x: f32, y: f32, pressure: f32, time_us: u64) -> Self {
        Self {
            x,
            y,
            pressure,
            time_us,
            ..Self::default()
        }
    }
}

/// Size is the full diameter in document pixels. Spacing is a fraction of
/// that diameter. Flow affects each impression, opacity limits the stroke.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brush {
    pub size: f32,
    pub opacity: f32,
    pub flow: f32,
    pub hardness: f32,
    pub spacing: f32,
    pub stabilization: f32,
    pub minimum_size: f32,
    pub pressure_curve: f32,
    pub ratio: f32,
    pub angle: f32,
    pub smudge_strength: f32,
    pub pressure_size: bool,
    pub pressure_opacity: bool,
    pub follow_azimuth: bool,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            size: 12.0,
            opacity: 1.0,
            flow: 1.0,
            hardness: 0.94,
            spacing: 0.12,
            stabilization: 0.0,
            minimum_size: 0.12,
            pressure_curve: 1.0,
            ratio: 1.0,
            angle: 0.0,
            smudge_strength: 0.75,
            pressure_size: true,
            pressure_opacity: false,
            follow_azimuth: false,
        }
    }
}

fn finite(value: f32, fallback: f32) -> f32 {
    if value.is_finite() { value } else { fallback }
}

impl Brush {
    pub fn normalized(mut self) -> Self {
        self.size = finite(self.size, 12.0).clamp(0.0625, 4096.0);
        self.opacity = finite(self.opacity, 1.0).clamp(0.0, 1.0);
        self.flow = finite(self.flow, 1.0).clamp(0.0, 1.0);
        self.hardness = finite(self.hardness, 1.0).clamp(0.0, 1.0);
        self.spacing = finite(self.spacing, 0.12).clamp(0.005, 5.0);
        self.stabilization = finite(self.stabilization, 0.0).clamp(0.0, 1.0);
        self.minimum_size = finite(self.minimum_size, 0.12).clamp(0.0, 1.0);
        self.pressure_curve = finite(self.pressure_curve, 1.0).clamp(0.05, 20.0);
        self.ratio = finite(self.ratio, 1.0).clamp(0.01, 1.0);
        self.angle = finite(self.angle, 0.0).rem_euclid(std::f32::consts::TAU);
        self.smudge_strength = finite(self.smudge_strength, 0.75).clamp(0.0, 1.0);
        self
    }
}

/// One real, unpredicted impression. Angle is clockwise in radians. Opacity
/// includes flow and pressure, while color retains its original alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dab {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub ratio: f32,
    pub angle: f32,
    pub opacity: f32,
    pub hardness: f32,
    pub color: Color,
}
