//! Procedural fallback for source identifiers without embedded pixels.
//! A periodic value-noise field supplies the broad material texture. The
//! second stream advances only inside the pigment footprint.
use super::{Program, Sequence, alpha};

struct Field {
    samples: Box<[f32]>,
    stream: Sequence,
}

impl Field {
    fn new() -> Self {
        let mut stream = Sequence(274_041);
        let samples = (0..4096).map(|_| stream.unit64() as f32).collect();
        Self { samples, stream }
    }

    fn sample(&self, x: i32, y: i32) -> f64 {
        f64::from(self.samples[((y & 63) * 64 + (x & 63)) as usize])
    }

    fn value(&self, x: f64, y: f64) -> f64 {
        let (i,j) = (x.floor() as i32, y.floor() as i32);
        let (tx,ty) = (x - f64::from(i), y - f64::from(j));
        let row = |index| {
            let first = self.sample(i, index);
            first + (self.sample(i + 1, index) - first) * tx
        };
        row(j) * (1. - ty) + row(j + 1) * ty
    }
}

struct GrainSample {
    intensity: f64,
    texture: f64,
    softness: f64,
}

fn unit(x: f64) -> f64 { x.clamp(0., 1.) }

impl GrainSample {
    fn graphite(&self, fine: bool, micro: f64, r2: f64) -> f64 {
        let edge = unit((1. - r2) / (0.13 + 0.9 * self.softness));
        let density = 0.52 * self.intensity + 0.25 * self.texture + 0.23 * micro;
        let cutoff = if fine { 0.08 } else { 0.21 };
        edge * (0.92 - 0.27*r2) * unit(1.85 * (density - cutoff))
    }

    fn charcoal(&self, loose: bool, lump: f64, r2: f64) -> f64 {
        let edge = unit((1. - r2 - 0.39 * (1. - lump)) / (0.17 + self.softness));
        let tooth = if loose {
            let high = 0.66 * self.intensity + 0.29 * lump + 0.05 * self.texture;
            (0.22 + 0.65*lump) * unit(4. * (high - 0.62))
        } else {
            unit(1.7 * (0.65 * self.intensity + 0.35 * lump - 0.12))
        };
        edge * tooth
    }

    fn wash(&self, tide: f64, r2: f64) -> f64 {
        let r = r2.sqrt() + 0.073 * (tide - 0.5) + 0.027 * (self.texture - 0.5);
        let centre = unit(1.6 * (1. - r));
        let rim = unit(1. - 11. * (r - 0.76).abs());
        let pigment = 0.052 * centre * centre + 0.019 * rim;
        let water = (0.36 + 1.4 * self.intensity) * (0.58 + 0.83 * tide);
        pigment * water * (1. - 0.6 * self.softness)
    }

    fn square_edge(&self, power: f64, roughness: f64) -> f64 {
        let width = (0.67 * self.softness).max(0.008);
        unit((1. - power.sqrt().sqrt().sqrt() - roughness * self.texture) / width)
    }
}

pub(super) fn render(dst: &mut [u16], n: usize, kind: Program, hardness: f64) {
    use Program::*;
    let mut field = Field::new();
    let square = matches!(kind, SquareCharcoal | Marker | StreakMarker);
    let scale = 2. / n as f64;
    let axis: Vec<_> = (0..n).map(|i| {
        let s = (i as f64 + 0.5) * scale - 1.;
        (s, if square { s.powi(8) } else { s*s })
    }).collect();
    for (y, row) in dst.chunks_exact_mut(n).enumerate() {
        let (v, y2) = axis[y];
        let streak = if kind == StreakMarker {
            let stripe = 0.8 * field.value(0., v * 31. + 31.) + 0.2 * field.sample(1,y as i32);
            unit((stripe - 0.27) * 2.48)
        } else { 1. };
        for (x, (slot, &(u, x2))) in row.iter_mut().zip(&axis).enumerate() {
            let measure = x2 + y2;
            if !square && measure >= 1. { continue; }
            let grain = GrainSample {
                intensity: field.stream.unit64(), texture: field.sample(x as i32, y as i32),
                softness: 1. - hardness,
            };
            let value = match kind {
                Pencil | FinePencil => {
                    let micro = field.value(0.27 * x as f64, 0.27 * y as f64);
                    grain.graphite(kind == FinePencil, micro, measure)
                }
                Charcoal | CloudCharcoal => {
                    let lump = 0.63 * field.value(4.*u, 4.*v) + 0.37 * field.value(11.*u, 11.*v);
                    grain.charcoal(kind == CloudCharcoal, lump, measure)
                }
                InkWash => grain.wash(field.value(5.*u + 9., 5.*v + 9.), measure),
                SquareCharcoal => {
                    let fibre = field.value(2.*u + 4., 28.*v + 29.);
                    let tooth = 0.18 + 0.92 * grain.intensity.sqrt() * (0.61 + 0.65 * fibre);
                    grain.square_edge(measure, 0.045) * unit(tooth)
                }
                Marker => grain.square_edge(measure, 0.) * (0.91 + 0.09 * grain.intensity),
                StreakMarker => grain.square_edge(measure, 0.) * streak * (0.72 + 0.28 * grain.intensity),
                _ => unreachable!("not a painter material"),
            };
            *slot = alpha(value);
        }
    }
}
