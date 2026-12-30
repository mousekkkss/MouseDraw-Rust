//! Deterministic contact model for a set of bristles. A brush stores the
//! shape and five parameters, never an image or an array of random hairs.
use super::{Sequence, overlay};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BundleShape {
    RoundPoint,
    RoundBlunt,
    RoundCurve,
    RoundAngle,
    RoundFan,
    FlatPoint,
    #[default]
    FlatBlunt,
    FlatCurve,
    FlatAngle,
    FlatFan,
}

impl BundleShape {
    /// Ordered by the numeric type in dynamic brush descriptors.
    pub const ALL: [Self; 10] = [
        Self::RoundPoint, Self::RoundBlunt, Self::RoundCurve, Self::RoundAngle, Self::RoundFan,
        Self::FlatPoint, Self::FlatBlunt, Self::FlatCurve, Self::FlatAngle, Self::FlatFan,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::RoundPoint => "圆尖",
            Self::RoundBlunt => "圆钝",
            Self::RoundCurve => "圆弧",
            Self::RoundAngle => "圆斜",
            Self::RoundFan => "圆扇",
            Self::FlatPoint => "扁尖",
            Self::FlatBlunt => "扁钝",
            Self::FlatCurve => "扁弧",
            Self::FlatAngle => "扁斜",
            Self::FlatFan => "扁扇",
        }
    }

    pub const fn flat(self) -> bool {
        matches!(self, Self::FlatPoint | Self::FlatBlunt | Self::FlatCurve
            | Self::FlatAngle | Self::FlatFan)
    }
}

const DEFAULTS: [f32; 5] = [0.6, 0.55, 0.24, 0.26, 0.62];

/// Canonical finite words form an exact cache key. Coarsening the values
/// to bytes can change both the bristle count and the cluster boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Parameters", into = "Parameters")]
pub struct Bristles {
    pub shape: BundleShape,
    words: [u32; 5],
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
struct Parameters {
    shape: BundleShape,
    density: f32,
    length: f32,
    clumping: f32,
    thickness: f32,
    stiffness: f32,
}

impl Default for Parameters {
    fn default() -> Self { Bristles::default().into() }
}

impl From<Parameters> for Bristles {
    fn from(p: Parameters) -> Self {
        Self::new(p.shape, [p.density, p.length, p.clumping, p.thickness, p.stiffness])
    }
}

impl From<Bristles> for Parameters {
    fn from(v: Bristles) -> Self {
        let [density, length, clumping, thickness, stiffness] = v.values();
        Self { shape: v.shape, density, length, clumping, thickness, stiffness }
    }
}

impl Default for Bristles {
    fn default() -> Self { Self::new(BundleShape::default(), DEFAULTS) }
}

impl Bristles {
    /// Density, length, clumping, thickness, stiffness, each in 0..=1.
    pub fn new(shape: BundleShape, values: [f32; 5]) -> Self {
        let words = std::array::from_fn(|i| {
            let v = crate::finite(values[i], DEFAULTS[i]);
            if v <= 0. { 0 } else { v.min(1.).to_bits() }
        });
        Self { shape, words }
    }

    pub fn values(self) -> [f32; 5] { self.words.map(f32::from_bits) }

    pub(super) fn render(self, words: &mut [u16], n: usize) {
        use BundleShape::*;
        let [density, length, clump, thickness, stiffness] = self.values().map(f64::from);
        let count = (16. + 240. * density).round() as usize;
        let groups = (19. * (1. - clump)).round().max(3.);
        let base = 0.008 + 0.047 * thickness;
        let reach = 0.07 + 0.33 * length;
        let freedom = 0.17 * (1. - stiffness);
        let fan = matches!(self.shape, RoundFan | FlatFan);
        let slant = matches!(self.shape, RoundAngle | FlatAngle);
        let spread = (1.23 - 0.77 * length) * if fan { 0.37 } else { 1. };
        let radius = n as f64 * 0.5;
        let mut canvas = Footprint { words, n, coverage: vec![0.; n] };
        let mut rng = Sequence(107985);
        for j in 0..count {
            // A fixed seven draws per fibre keeps changes in geometry
            // independent of clipping, raster resolution and color dynamics.
            let [site, depth, drift, extent, skew, scale, paint] =
                std::array::from_fn(|_| rng.unit64());
            let t = (j as f64 + site) / count as f64;
            let group = ((t * groups).floor() + 0.5) / groups;
            let u = 2. * (t + (group - t) * clump) - 1.;
            let center = (1. - u * u).max(0.001).sqrt();
            let fullness = match self.shape {
                RoundCurve | FlatCurve => center,
                RoundPoint | FlatPoint => 1. - u.abs(),
                RoundAngle | FlatAngle => (u + 1.) * 0.5,
                _ => 1.,
            };
            let band = if self.shape.flat() { spread } else { spread * center };
            let shift = if slant { 0.23 * u } else { 0. };
            let bend = if fan { 0.7 * u } else { 0. };
            let y = (depth - 0.5) * band + shift + (drift - 0.5) * freedom;
            let origin = [radius * (1. + (0.86 - base) * u), radius * (1. + y)];
            let a = radius * base * (0.45 + scale);
            let b = radius * reach * (0.35 + 0.65 * extent) * (0.25 + 0.75 * fullness);
            canvas.ellipse(origin, a, b, bend + (skew - 0.5) * freedom, 0.43 + 0.57 * paint);
        }
    }
}

struct Footprint<'a> {
    words: &'a mut [u16],
    n: usize,
    coverage: Vec<f64>,
}

#[test]
fn projected_brush_hairs_keep_area_through_rotation_and_subpixel_contact() {
    let n = 64;
    let mut words = vec![0; n * n];
    for (a,b) in [(0.135, 11.1), (3.7, 12.25), (6., 0.38)] {
        for angle in [0., 0.48, 0.85, 1.55] {
            words.fill(0);
            let mut raster = Footprint { n, words: &mut words, coverage: vec![0.; n] };
            raster.ellipse([32.25, 31.75], a, b, angle, 1.);
            let area = words.iter().map(|&q| f64::from(q) / 65535.).sum::<f64>();
            let expected = std::f64::consts::PI * a * b;
            assert!((area - expected).abs() < 0.22, "{a} {b} {angle}: {area} {expected}");
        }
    }
}

impl Footprint<'_> {
    /// Integrate the clipped chords along the longer projection. The
    /// shorter radius may be much smaller than one pixel. Accumulate a
    /// single coverage per pixel before applying this bristle's opacity.
    fn ellipse(&mut self, [cx, cy]: [f64; 2], a: f64, b: f64, angle: f64, ink: f64) {
        let (s, c) = angle.sin_cos();
        let xx = (a*c).powi(2) + (b*s).powi(2);
        let yy = (a*s).powi(2) + (b*c).powi(2);
        let vertical = yy >= xx;
        let (p, q, span2) = if vertical { (cy, cx, yy) } else { (cx, cy, xx) };
        let slope = (a*a - b*b) * s * c / span2;
        let span = span2.sqrt();
        let narrow = a * b / span;
        let n = self.n;
        let lo = (p - span).max(0.);
        let hi = (p + span).min(n as f64);
        for row in lo.floor() as usize..hi.ceil() as usize {
            let l = lo.max(row as f64);
            let h = hi.min((row + 1) as f64) - l;
            let (mut first, mut last) = (n, 0);
            // Four-point Gauss-Legendre rule in a clipped unit strip.
            for (at, weight) in [
                (0.0694318442, 0.1739274226), (0.3300094782, 0.3260725774),
                (0.6699905218, 0.3260725774), (0.9305681558, 0.1739274226),
            ] {
                let d = l + h * at - p;
                let half = narrow * (1. - d*d / span2).max(0.).sqrt();
                let mid = q + slope * d;
                let (start, end) = ((mid - half).max(0.), (mid + half).min(n as f64));
                if start >= end { continue; }
                let from = start.floor() as usize;
                let to = end.ceil() as usize;
                first = first.min(from);
                last = last.max(to);
                for k in from..to {
                    let width = ((k + 1) as f64).min(end) - (k as f64).max(start);
                    self.coverage[k] += width * h * weight;
                }
            }
            for k in first..last {
                let density = std::mem::take(&mut self.coverage[k]);
                let index = if vertical { row * n + k } else { k * n + row };
                self.words[index] = overlay(self.words[index], density * ink);
            }
        }
    }
}
