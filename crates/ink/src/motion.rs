//! Velocity and position use distinct state. Screen-space response is frozen
//! at contact start, so zooming on another device cannot alter the replay.

use crate::{Brush, InkPoint, Tool};

#[derive(Default, Clone, Copy)]
pub(crate) struct Motion {
    pub latest: Option<InkPoint>,
    previous: Option<InkPoint>,
    older: Option<InkPoint>,
    velocity: [f64; 2],
    /// The stage's pressure history precedes any brush-specific smoothing.
    /// Feeding the second filter back into the first adds extra lag.
    stage_pressure: f32,
}

impl Motion {
    /// A historical packet may be reported both individually and in the next
    /// coalesced batch. Compare in the same space as the retained contact.
    /// Keep distinct timestamps, even during a stationary airbrush hold.
    #[inline]
    pub fn duplicate(&self, brush: &Brush, point: InkPoint) -> bool {
        self.latest == Some(Self::sensors(brush, point))
    }

    pub fn sensors(brush: &Brush, point: InkPoint) -> InkPoint {
        let mut point = InkPoint {
            pressure: brush.fixed_pressure.unwrap_or(point.pressure),
            tilt_x: brush.fixed_tilt_x.unwrap_or(point.tilt_x),
            tilt_y: brush.fixed_tilt_y.unwrap_or(point.tilt_y),
            ..point
        };
        if brush.follow_azimuth && (brush.fixed_tilt_x.is_some() || brush.fixed_tilt_y.is_some()) {
            point.azimuth = point.tilt_y.atan2(point.tilt_x).rem_euclid(std::f32::consts::TAU);
        }
        point
    }

    pub fn filter(
        &mut self,
        brush: &Brush,
        tool: Tool,
        origin: Option<InkPoint>,
        point: InkPoint,
    ) -> InkPoint {
        let point = Self::sensors(brush, point);
        let prior_pressure = std::mem::replace(&mut self.stage_pressure, point.pressure);
        self.older = self.previous;
        self.previous = self.latest.replace(point);
        let (Some(last), Some(at)) = (self.previous, origin) else {
            return point;
        };
        let amount = brush.stabilization as f64;
        if amount <= 0.0 && brush.pressure_smoothing == 0.0 {
            return point;
        }
        let scale = brush.document_per_pixel as f64;
        let retained = 0.91 * amount;
        let mut gain = retained;
        let mut max_lag = 6.0 * amount * amount * scale;
        let dt = point.time_us.checked_sub(last.time_us);
        if brush.adaptive_stabilization && matches!(dt, Some(1..=75000)) {
            let ms = (dt.unwrap_or(0) as f64 / 1000.0).max(1.0);
            let vx = (point.x as f64 - last.x as f64) / (scale * ms);
            let vy = (point.y as f64 - last.y as f64) / (scale * ms);
            let blend = ms / (ms + 12.0);
            self.velocity[0] += blend * (vx - self.velocity[0]);
            self.velocity[1] += blend * (vy - self.velocity[1]);
            let speed = self.velocity[0].hypot(self.velocity[1]);
            let cutoff = 1.0 + 6.0 * (speed - 0.07).max(0.0);
            let tau = 8.0 * retained / (1.0 - retained);
            let quiet = ((0.145 - speed) / 0.075).clamp(0.0, 1.0);
            gain = (tau / (tau + ms * cutoff)).max(retained * quiet);
            let quick = speed.max(0.78 * vx.hypot(vy));
            max_lag *= 1.0 - 0.86 * ((quick - 0.12) / 1.1).clamp(0.0, 1.0);
        } else if dt.is_none_or(|v| v > 75_000) {
            self.velocity = [0.0; 2];
        }
        let dx = at.x as f64 - point.x as f64;
        let dy = at.y as f64 - point.y as f64;
        gain = gain.min(max_lag / dx.hypot(dy).max(0.0001));
        let mut filtered = InkPoint {
            x: (point.x as f64 + dx * gain) as f32,
            y: (point.y as f64 + dy * gain) as f32,
            ..point
        };
        if tool != Tool::Smudge {
            let smooth = |now: f32, before: f32| {
                (now as f64 + (before as f64 - now as f64) * retained) as f32
            };
            self.stage_pressure = smooth(point.pressure, prior_pressure);
            filtered.pressure = self.stage_pressure;
            filtered.tilt_x = smooth(point.tilt_x, at.tilt_x);
            filtered.tilt_y = smooth(point.tilt_y, at.tilt_y);
        }
        filtered.pressure += (at.pressure - filtered.pressure) * brush.pressure_smoothing;
        filtered
    }

    /// Two successive velocities must agree in both direction and speed
    /// before a display can safely compensate for sample delivery time.
    pub(crate) fn steady(&self) -> bool {
        let (Some(a), Some(b), Some(c)) = (self.older, self.previous, self.latest) else {
            return false;
        };
        let left = b.time_us.saturating_sub(a.time_us);
        let right = c.time_us.saturating_sub(b.time_us);
        // A 60 Hz device produces alternating 16,666/16,667 µs
        // intervals. Allow normal scheduling jitter at that cadence.
        if !(1..=20_000).contains(&left) || !(1..=20_000).contains(&right) {
            return false;
        }
        let velocity = |from: InkPoint, to: InkPoint, dt: u64| {
            [(to.x - from.x) / dt as f32, (to.y - from.y) / dt as f32]
        };
        let [x, y] = velocity(a, b, left);
        let [dx, dy] = velocity(b, c, right);
        let slower = (x * x + y * y).min(dx * dx + dy * dy);
        slower > 0. && 16. * ((x - dx).powi(2) + (y - dy).powi(2)) <= slower
    }

    /// Pure preview. Reversals and abrupt corners shorten the extrapolation
    /// instead of pushing a long, stale tangent into the next frame.
    pub fn predict(&self, brush: &Brush, horizon_us: u64) -> Option<InkPoint> {
        let (a, b) = (self.previous?, self.latest?);
        let dt = b.time_us.checked_sub(a.time_us)?;
        if dt == 0 || dt > 75_000 || horizon_us == 0 {
            return None;
        }
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let distance = dx.hypot(dy);
        if !distance.is_finite() || distance < 0.001 {
            return None;
        }
        let mut confidence = 1.0;
        if let Some(p) = self.older
            && p.time_us < a.time_us
        {
            let (x, y) = (a.x - p.x, a.y - p.y);
            let magnitude = x.hypot(y);
            if magnitude.is_finite() && magnitude > 0.001 {
                let similarity =
                    (x / magnitude) * (dx / distance) + (y / magnitude) * (dy / distance);
                confidence = (0.5 + 0.5 * similarity).clamp(0.0, 1.0);
            }
        }
        let horizon = horizon_us.min(24_000);
        let scale = brush.document_per_pixel;
        let limit = brush.size.clamp(12.0 * scale, 48.0 * scale);
        let t = confidence * (horizon as f32 / dt as f32).min(limit / distance);
        Some(InkPoint {
            x: b.x + dx * t,
            y: b.y + dy * t,
            time_us: b.time_us.saturating_add(horizon),
            ..b
        })
    }
}
