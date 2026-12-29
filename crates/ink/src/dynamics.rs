use crate::{Brush, Color, Dab, InkPoint, fraction};
use crate::color::unit;
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;

/// Input and output are normalized, with increasing y meaning a stronger
/// response. File importers invert screen-space y before creating this curve.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Curve(pub Vec<[f32; 2]>);

impl Curve {
    fn normalize(&mut self) {
        self.0.retain(|p| p[0].is_finite() && p[1].is_finite());
        self.0.truncate(128);
        for p in &mut self.0 {
            p[0] = fraction(p[0]);
            p[1] = fraction(p[1]);
        }
        self.0.sort_by(|a, b| a[0].total_cmp(&b[0]));
        self.0.dedup_by(|later, earlier| {
            if later[0] == earlier[0] {
                earlier[1] = later[1];
                true
            } else {
                false
            }
        });
        if self.0.len() < 2 {
            self.0.clear();
        }
    }

    /// Cubic Hermite response. Harmonic slopes avoid overshooting a local
    /// maximum, even for short segments next to long flat sections.
    pub fn sample(&self, input: f32) -> f32 {
        let x = fraction(input);
        let points = &self.0;
        if points.len() < 2 {
            return x;
        }
        let right = points.partition_point(|p| p[0] < x);
        if right == 0 {
            return fraction(points[0][1]);
        }
        if right == points.len() {
            return fraction(points[right - 1][1]);
        }
        let left = right - 1;
        let span = (points[right][0] as f64 - points[left][0] as f64).max(1e-5);
        let t = ((x as f64 - points[left][0] as f64) / span).clamp(0., 1.);
        let y0 = points[left][1] as f64;
        let y1 = points[right][1] as f64;
        let slope = |i: usize| {
            let a = points[i];
            let b = points[i + 1];
            (b[1] as f64 - a[1] as f64) / (b[0] as f64 - a[0] as f64).max(1e-5)
        };
        let tangent = |i: usize| {
            if i == 0 || i + 1 == points.len() {
                return y1 - y0;
            }
            let (a, b) = (slope(i - 1), slope(i));
            if a * b <= 0.0 { 0.0 } else { span * 2.0 * a * b / (a + b) }
        };
        let s = 1.0 - t;
        let result = s * s * ((1.0 + 2.0 * t) * y0 + t * tangent(left))
            + t * t * ((1.0 + 2.0 * s) * y1 - s * tangent(right));
        fraction(result as f32)
    }

    fn factor(&self, value: f32) -> f32 {
        if self.0.is_empty() { 1.0 } else { self.sample(value) }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Dynamics {
    pub size: Curve,
    pub flow: Curve,
    pub tilt_size: Curve,
    pub tilt_flow: Curve,
    pub tilt_scatter: Curve,
    pub velocity_flow: Curve,
    pub texture: Curve,
    pub velocity_texture: Curve,
    pub tilt_texture: Curve,
    pub stroke_size: Curve,
    pub stroke_flow: Curve,
    pub velocity_size: Curve,
    pub pressure_scatter: Curve,
    pub velocity_scatter: Curve,
    pub dilution: Curve,
    pub tilt_dilution: Curve,
    pub velocity_dilution: Curve,
    pub head_depth: Curve,
    pub tilt_head_depth: Curve,
    pub velocity_head_depth: Curve,
}

impl Dynamics {
    pub(crate) fn normalize(&mut self) {
        for curve in [
            &mut self.size,
            &mut self.flow,
            &mut self.tilt_size,
            &mut self.tilt_flow,
            &mut self.tilt_scatter,
            &mut self.velocity_flow,
            &mut self.texture,
            &mut self.velocity_texture,
            &mut self.tilt_texture,
            &mut self.stroke_size,
            &mut self.stroke_flow,
            &mut self.velocity_size,
            &mut self.pressure_scatter,
            &mut self.velocity_scatter,
            &mut self.dilution,
            &mut self.tilt_dilution,
            &mut self.velocity_dilution,
            &mut self.head_depth,
            &mut self.tilt_head_depth,
            &mut self.velocity_head_depth,
        ] {
            curve.normalize();
        }
    }

    pub(crate) fn needs_length(&self) -> bool {
        !self.stroke_size.0.is_empty() || !self.stroke_flow.0.is_empty()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Signals {
    pub point: InkPoint,
    pub distance: f64,
    pub total: Option<f64>,
    pub speed: f32,
    pub direction: f32,
    pub spray: bool,
}

/// Derived values for one impression. No bitmap or brush is cloned per dab.
#[derive(Clone, Copy)]
pub(crate) struct Mark {
    pub dab: Dab,
    pub flow: f32,
    pub dilution: f32,
    pub seed: u64,
}

/// The archived brushes use the 13/17/5 xorshift32 recurrence. Preserve its
/// unsigned 32-bit wrap and one saved state per dynamic channel group.
#[derive(Clone, Copy)]
struct Sequence(u32);

impl Sequence {
    #[inline]
    fn next(&mut self) -> f32 {
        let mut v = self.0;
        v ^= v.wrapping_shl(13);
        v ^= v.wrapping_shr(17);
        self.0 = v ^ v.wrapping_shl(5);
        (self.0 as f64 / 4294967296.0) as f32
    }
    fn jitter(&mut self, extent: f32) -> f32 {
        if extent == 0.0 {0.0} else {(self.next() * 2.0 - 1.0) * extent}
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Streams {
    picker: crate::sequence::Picker,
    shape: Sequence,
    scatter: Sequence,
    color: Sequence,
    flow: Sequence,
    classic: Sequence,
}

impl Streams {
    pub(crate) fn new(seed: u64) -> Self {
        let key = seed as u32;
        let stream = |mask: u32| {
            let n = key ^ mask;
            Sequence(if n == 0 {114067} else {n})
        };
        Self {
            picker: crate::sequence::Picker::default(),
            shape: stream(0x5ac2_991d),
            scatter: stream(0x7de6_0ba9_u32.wrapping_neg()),
            color: stream(0x5443_8b03_u32.wrapping_neg()),
            flow: stream(0x65cd_87cd),
            classic: Sequence(if key == 0 {12345} else {key}),
        }
    }
}

impl Default for Streams {
    fn default() -> Self { Self::new(0) }
}

fn jitter_color(source: Color, hue: f32, saturation: f32, light: f32) -> Color {
    let [r, g, b, _] = source.map(|v| v as f32 / 65535.0);
    let value = r.max(g).max(b);
    let range = value - r.min(g).min(b);
    let sector = if range == 0.0 {
        0.0
    } else if r == value {
        (g - b) / range
    } else if g == value {
        (b - r) / range + 2.0
    } else {
        (r - g) / range + 4.0
    };
    let h = (sector + 6.0 * hue / TAU).rem_euclid(6.0);
    let s = fraction(range / value.max(1e-8) + saturation);
    let v = fraction(value + light);
    let rgb = |k: f32| {
        let t = (k + h).rem_euclid(6.0);
        unit(v * (1.0 - s * (2.0 - (t - 3.0).abs()).clamp(0.0, 1.0)))
    };
    [rgb(0.0), rgb(4.0), rgb(2.0), source[3]]
}

impl Brush {
    pub(crate) fn needs_length(&self) -> bool {
        self.dynamics.needs_length() || match self.taper_unit {
            crate::TaperUnit::Pixels => self.taper_end > 0.0,
            crate::TaperUnit::Percent => self.taper_start > 0.0 || self.taper_end > 0.0,
            crate::TaperUnit::Fade => false,
        }
    }

    /// A profile with a physical span keeps its two outside thirds fixed in
    /// canvas pixels on long lines. Short lines use proportional progress.
    fn profile(&self, curve: &Curve, input: Signals) -> f32 {
        if curve.0.is_empty() {
            return 1.0;
        }
        let length = input.distance;
        let span = self.size as f64 * self.profile_span as f64;
        let u = match input.total {
            None if span == 0.0 => return 1.0,
            None => (length / span).min(1.0) / 3.0,
            Some(total) if span == 0.0 || total <= 3.0 * span => length / total.max(0.001),
            Some(total) if length >= total - span => 1.0 - (total - length) / (3.0 * span),
            Some(_) if length <= span => length / (3.0 * span),
            Some(total) => (1.0 + (length - span) / (total - 2.0 * span)) / 3.0,
        };
        curve.sample(u as f32)
    }

    fn taper(&self, s: Signals) -> f32 {
        let mut factor = 1.0_f32;
        let scale = match self.taper_unit {
            crate::TaperUnit::Pixels => 1.0,
            crate::TaperUnit::Percent => match s.total {
                Some(n) if n > 0.0 => n / 100.0,
                _ => return 1.0,
            },
            crate::TaperUnit::Fade => {
                if self.taper_end <= 0.0 { return 1.0; }
                return fraction(1.0 - (s.distance / self.taper_end as f64) as f32).powf(self.taper_ease);
            }
        };
        if self.taper_start > 0.0 {
            factor = factor.min((s.distance / (scale * self.taper_start as f64)) as f32);
        }
        if self.taper_end > 0.0 && let Some(total) = s.total {
            factor = factor.min(((total - s.distance) / (scale * self.taper_end as f64)) as f32);
        }
        if factor == 1.0 {1.0} else {fraction(factor).powf(self.taper_ease)}
    }

    pub(crate) fn evaluate(&self, s: Signals, seed: u64, random: &mut Streams, color: Color) -> (Mark, f64) {
        let point = s.point;
        let d = &self.dynamics;
        let normalized = fraction((point.pressure-self.pressure_low)/(self.pressure_high-self.pressure_low));
        let p = if self.pressure_curve == 1.0 {normalized} else {normalized.powf(self.pressure_curve)};
        let t = fraction(point.tilt_x.hypot(point.tilt_y) / self.max_tilt);
        let base_size = if self.pressure_size {
            self.minimum_size + (1.0 - self.minimum_size) * d.size.sample(p)
        } else {
            1.0
        };
        let tilt_gain = if self.tilt {
            if d.tilt_size.0.is_empty() { 1.0 + t * 0.86 } else { 1.0 + 1.35 * d.tilt_size.sample(t) }
        } else {
            1.0
        };
        let taper = self.taper(s);
        let shape = self.profile(&d.stroke_size, s);
        let size = (self.size * base_size * tilt_gain * shape * d.velocity_size.factor(s.speed)
            * (self.taper_minimum + (1.0 - self.taper_minimum) * taper)).clamp(if self.keep_point {1.0} else {0.36}, 4100.0);
        let response = if self.pressure_opacity { d.flow.sample(p) } else { 1.0 };
        let flow_variation = if self.flow_jitter > 0.0 { self.flow_jitter * random.flow.next() } else { 0.0 };
        let flow = fraction(self.flow * response
            * if t > 0.0 { d.tilt_flow.factor(t) } else { 1.0 }
            * d.velocity_flow.factor(s.speed)
            * self.profile(&d.stroke_flow, s)
            * (self.taper_flow + (1.0 - self.taper_flow) * taper)
            * if s.spray { self.spray_flow } else { 1.0 }
            * (1.0 - flow_variation));
        let modulate = |pressure: &Curve, tilt: &Curve, speed: &Curve| {
            pressure.factor(p) * tilt.factor(t) * speed.factor(s.speed)
        };
        let tilt_scatter = if d.tilt_scatter.0.is_empty() { 0.0 } else { 0.2 * d.tilt_scatter.sample(t) };
        let spread = (self.scatter + tilt_scatter) * size
            * d.pressure_scatter.factor(p) * d.velocity_scatter.factor(s.speed);
        let rotation = if self.follow_azimuth {
            point.azimuth
        } else if self.follow_initial {
            s.direction
        } else if self.tilt && t * self.max_tilt > 8.0_f32.to_radians() {
            point.tilt_y.atan2(point.tilt_x)
        } else if self.follow_direction {
            s.direction
        } else {
            0.0
        };
        let (variation, offset_x, offset_y, turn) = if self.classic_random {
            let rng = &mut random.classic;
            // A classic dab advances four draws even for zero jitter.
            (rng.next(), (2.0*rng.next()-1.0)*spread, (2.0*rng.next()-1.0)*spread,
                (2.0*rng.next()-1.0)*self.angle_jitter)
        } else {
            (random.shape.next(), random.scatter.jitter(spread), random.scatter.jitter(spread),
                random.shape.jitter(self.angle_jitter))
        };
        let color = if self.hue_jitter + self.saturation_jitter + self.value_jitter > 0.0 {
            let rng = if self.classic_random { &mut random.classic } else { &mut random.color };
            jitter_color(color, rng.jitter(self.hue_jitter), rng.jitter(self.saturation_jitter), rng.jitter(self.value_jitter))
        } else {
            color
        };
        let dab = Dab {
            shape: self.shape,
            tip_index: self.sequence.as_ref().map_or(0, |seq| random.picker.choose(seq, seed as u32, p, t, s.speed)),
            texture: self.texture_strength * modulate(&d.texture, &d.tilt_texture, &d.velocity_texture),
            depth: self.head_depth * modulate(&d.head_depth, &d.tilt_head_depth, &d.velocity_head_depth),
            x: point.x + offset_x,
            y: point.y + offset_y,
            radius: 0.5 * (size * (1.0 - self.size_jitter * variation)).max(0.35),
            ratio: if self.tilt { (self.ratio * (1.0 - t * 0.67)).max(0.02) } else { self.ratio },
            angle: self.fixed_angle.unwrap_or(self.angle + rotation) + turn,
            opacity: self.opacity * flow,
            hardness: self.hardness,
            color,
        };
        let mark = Mark {
            dab,
            flow,
            dilution: self.dilution * modulate(&d.dilution, &d.tilt_dilution, &d.velocity_dilution),
            seed,
        };
        let diameter = size as f64;
        let pitch = (self.spacing as f64).max((diameter * 0.000024).min(0.065));
        (mark, (diameter * pitch).max(0.42))
    }
}
