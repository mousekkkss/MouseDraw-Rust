use crate::raster::Raster;
use crate::{Brush, Color, Dab, InkPoint, Surface, Tool, finite};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

impl InkPoint {
    fn checked(mut self) -> Option<Self> {
        // Reject invalid device coordinates before computing segment lengths.
        if !self.x.is_finite() || !self.y.is_finite() {
            return None;
        }
        self.pressure = finite(self.pressure, 1.0).clamp(0.0, 1.0);
        self.tilt_x = finite(self.tilt_x, 0.0).clamp(-FRAC_PI_2, FRAC_PI_2);
        self.tilt_y = finite(self.tilt_y, 0.0).clamp(-FRAC_PI_2, FRAC_PI_2);
        self.azimuth = finite(self.azimuth, 0.0).rem_euclid(TAU);
        Some(self)
    }

    fn between(self, to: Self, t: f64) -> Self {
        if t >= 1.0 {
            return to;
        }
        let lerp = |a: f32, b: f32| (a as f64 + (b as f64 - a as f64) * t) as f32;
        let turn = (to.azimuth - self.azimuth + PI).rem_euclid(TAU) - PI;
        let dt = to.time_us.saturating_sub(self.time_us);
        Self {
            x: lerp(self.x, to.x),
            y: lerp(self.y, to.y),
            pressure: lerp(self.pressure, to.pressure),
            tilt_x: lerp(self.tilt_x, to.tilt_x),
            tilt_y: lerp(self.tilt_y, to.tilt_y),
            azimuth: self.azimuth + turn * t as f32,
            time_us: self.time_us.saturating_add((dt as f64 * t) as u64),
        }
    }
}

/// The preview path can ask for a prediction without consuming a real sample.
/// On pointer-up, submit the last actual sample and then call finish exactly
/// once. For cancellation the document can discard the in-progress transaction.
pub struct Stroke {
    brush: Brush,
    tool: Tool,
    color: Color,
    seed: u64,
    previous: Option<InkPoint>,
    latest: Option<InkPoint>,
    filtered: Option<InkPoint>,
    last_dab: Option<Dab>,
    remaining: f64,
    raster: Raster,
}

impl Stroke {
    pub fn new(brush: Brush, tool: Tool, color: Color, seed: u64) -> Self {
        Self {
            brush: brush.normalized(),
            tool,
            color,
            seed,
            previous: None,
            latest: None,
            filtered: None,
            last_dab: None,
            remaining: 0.0,
            raster: Raster::default(),
        }
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn push(&mut self, point: InkPoint, surface: &mut impl Surface) -> Vec<Dab> {
        let mut out = Vec::new();
        self.push_into(point, surface, &mut out);
        out
    }

    /// Append into reusable storage when processing a batch of historical points.
    pub fn push_into(&mut self, point: InkPoint, surface: &mut impl Surface, out: &mut Vec<Dab>) {
        let Some(point) = point.checked() else {
            return;
        };
        if self.latest == Some(point) {
            return;
        }
        let filtered = self.filter(point);
        self.previous = self.latest.replace(point);
        self.trace(filtered, surface, out);
    }

    /// Seal the path and catch up any stabilization lag. A duplicate release
    /// point must not apply a second impression on a tap.
    pub fn finish(mut self, surface: &mut impl Surface) -> Vec<Dab> {
        let mut out = Vec::new();
        if let Some(end) = self.latest {
            self.trace(end, surface, &mut out);
            if self
                .last_dab
                .is_none_or(|dab| dab.x != end.x || dab.y != end.y)
            {
                self.stamp(end, surface, &mut out);
            }
        }
        out
    }

    pub fn predict(&self, horizon_us: u64) -> Option<InkPoint> {
        let (a, b) = (self.previous?, self.latest?);
        let dt = b.time_us.checked_sub(a.time_us)?;
        if dt == 0 || dt > 80_000 || horizon_us == 0 {
            return None;
        }
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let distance = dx.hypot(dy);
        if !distance.is_finite() || distance < 0.001 {
            return None;
        }
        let horizon = horizon_us.min(24_000);
        let limit = self.brush.size.clamp(12.0, 48.0);
        let t = (horizon as f32 / dt as f32).min(limit / distance);
        Some(InkPoint {
            x: b.x + dx * t,
            y: b.y + dy * t,
            time_us: b.time_us.saturating_add(horizon),
            ..b
        })
    }

    fn filter(&self, point: InkPoint) -> InkPoint {
        let (Some(prev), Some(base)) = (self.latest, self.filtered) else {
            return point;
        };
        let s = self.brush.stabilization;
        if s == 0.0 {
            return point;
        }
        let dt = (point.time_us.saturating_sub(prev.time_us) as f32 * 0.001).clamp(0.25, 100.0);
        let speed = (point.x - prev.x).hypot(point.y - prev.y) / dt;
        let lag_ms = 55.0 * s * s / (1.0 + 2.0 * speed);
        let weight = (dt / (dt + lag_ms)) as f64;
        let follow = |a: f32, b: f32| (a as f64 + (b as f64 - a as f64) * weight) as f32;
        InkPoint {
            x: follow(base.x, point.x),
            y: follow(base.y, point.y),
            ..point
        }
    }

    fn trace(&mut self, point: InkPoint, surface: &mut impl Surface, out: &mut Vec<Dab>) {
        let Some(start) = self.filtered.replace(point) else {
            self.stamp(point, surface, out);
            return;
        };
        let dx = point.x as f64 - start.x as f64;
        let dy = point.y as f64 - start.y as f64;
        let length = dx.hypot(dy);
        if length == 0.0 {
            // A fixed contact can still gain pressure. Never double a tap
            // merely because the release sample has a lower pressure.
            if point.pressure > start.pressure
                && (self.brush.pressure_size || self.brush.pressure_opacity)
            {
                self.stamp(point, surface, out);
            }
            return;
        }
        // Distances are carried across packets in document pixels. A large
        // out-of-window jump must not generate unbounded invisible work.
        let mut next = self.remaining;
        let mut limit = length;
        let [w, h] = surface.size();
        if length > w as f64 + h as f64 + self.brush.size as f64 + 4.0 {
            let pad = self.brush.size as f64 * 0.5 + 2.0;
            for (pos, dir, size) in [(start.x, dx, w), (start.y, dy, h)] {
                if dir == 0.0 {
                    if (pos as f64) < -pad || pos as f64 > size as f64 + pad {
                        return;
                    }
                    continue;
                }
                let a = (-pad - pos as f64) / dir * length;
                let b = (size as f64 + pad - pos as f64) / dir * length;
                next = next.max(a.min(b));
                limit = limit.min(a.max(b));
            }
        }
        while next <= limit {
            self.stamp(start.between(point, next / length), surface, out);
            let after = next + self.remaining;
            if after <= next {
                break;
            }
            next = after;
        }
        if limit == length {
            self.remaining = (next - length).max(0.0);
        }
    }

    fn stamp(&mut self, point: InkPoint, surface: &mut impl Surface, out: &mut Vec<Dab>) {
        let brush = &self.brush;
        let response = point.pressure.powf(brush.pressure_curve);
        let diameter = if brush.pressure_size {
            brush.size * (brush.minimum_size + (1.0 - brush.minimum_size) * response)
        } else {
            brush.size
        };
        let pressure = if brush.pressure_opacity {
            response
        } else {
            1.0
        };
        let angle = brush.angle
            + if brush.follow_azimuth {
                point.azimuth
            } else {
                0.0
            };
        let flow = brush.flow * pressure;
        let dab = Dab {
            x: point.x,
            y: point.y,
            radius: diameter * 0.5,
            ratio: brush.ratio,
            angle,
            opacity: brush.opacity * flow,
            hardness: brush.hardness,
            color: self.color,
        };
        self.remaining = (diameter as f64 * brush.spacing as f64).max(0.0625);
        let prior = self.last_dab.replace(dab);
        if dab.radius > 0.0 && dab.opacity > 0.0 {
            self.raster
                .draw(surface, self.tool, brush, dab, prior, flow);
            out.push(dab);
        }
    }
}
