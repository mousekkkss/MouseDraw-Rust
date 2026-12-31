//! Analytic envelope of two discs with a linearly varying radius. Scanline
//! bounds follow the swept pen even for a long diagonal across a large page.

use crate::Dab;

pub(crate) struct Contour {
    a: Dab,
    b: Dab,
    axis: [f32; 2],
    length: f32,
    slope: f32,
    tangent: f32,
    stationary: bool,
    hard_edge: bool,
}

impl Contour {
    pub fn new(a: Dab, b: Dab) -> Self {
        let (x, y) = (b.x - a.x, b.y - a.y);
        // hypotf may round the sum of squares to f32 before taking the
        // root. Even one bit changes the edge of a remote replay. Both
        // products of finite f32 coordinates fit exactly in f64.
        let (dx, dy) = (f64::from(x), f64::from(y));
        let length = (dx * dx + dy * dy).sqrt() as f32;
        if length <= (b.radius - a.radius).abs() + 1.0e-5 {
            let larger = if a.radius > b.radius { a } else { b };
            return Self {
                a: larger,
                b: larger,
                axis: [1., 0.],
                length: 0.,
                slope: 0.,
                tangent: 1.,
                stationary: length < 1.0e-5,
                hard_edge: false,
            };
        }
        let slope = (b.radius - a.radius) / length;
        Self {
            a,
            b,
            axis: [x / length, y / length],
            length,
            slope,
            tangent: (1.0 - slope * slope).max(0.0).sqrt(),
            stationary: false,
            hard_edge: a.hardness == 1.0 && a.radius.min(b.radius) >= 0.5,
        }
    }

    pub fn bounds(&self, w: u32, h: u32) -> [u32; 4] {
        let (a, b) = (self.a, self.b);
        [
            ((a.x - a.radius).min(b.x - b.radius) - 1.).floor() as u32,
            ((a.y - a.radius).min(b.y - b.radius) - 1.).floor() as u32,
            (((a.x + a.radius).max(b.x + b.radius) + 1.).ceil() as u32).min(w),
            (((a.y + a.radius).max(b.y + b.radius) + 1.).ceil() as u32).min(h),
        ]
    }

    pub fn row_span(&self, y: u32, left: u32, right: u32) -> (u32, u32) {
        let dy = self.b.y - self.a.y;
        if dy.abs() < 1.0 {
            return (left, right);
        }
        let pad = self.a.radius.max(self.b.radius) + 1.0;
        let y = y as f32 + 0.5 - self.a.y;
        let x = |offset: f32| self.a.x + (self.b.x - self.a.x) * ((y + offset) / dy).clamp(0., 1.);
        let (lo, hi) = (x(-pad), x(pad));
        (
            left.max((lo.min(hi) - pad).floor() as u32),
            right.min((lo.max(hi) + pad).ceil() as u32),
        )
    }

    /// The swept discs fit inside a capsule of their maximum radius.
    /// Near either end of a broad stroke its rectangular corners are
    /// mostly empty. Bound their horizontal reach before reading a tile.
    pub fn clipped_row(&self, y: u32, left: u32, right: u32) -> (u32, u32) {
        let (left, right) = self.row_span(y, left, right);
        let r = self.a.radius.max(self.b.radius);
        if r < 16. || self.a.x.abs().max(self.b.x.abs()) > 65536.
            || self.a.y.abs().max(self.b.y.abs()) > 65536.
        {
            return (left, right);
        }
        let dy = y as f32 + 0.5;
        let gap = (self.a.y.min(self.b.y) - dy).max(dy - self.a.y.max(self.b.y));
        if gap <= 0. { return (left, right); }
        // Include the antialiased edge and a guard for binary32 projection.
        let half = ((r + 1.5).powi(2) - gap * gap).max(0.).sqrt();
        (
            left.max((self.a.x.min(self.b.x) - half).floor() as u32),
            right.min((self.a.x.max(self.b.x) + half).ceil() as u32),
        )
    }

    #[inline]
    pub fn coverage(&self, x: f32, y: f32) -> f32 {
        let dx = x - self.a.x;
        let dy = y - self.a.y;
        let along = dx * self.axis[0] + dy * self.axis[1];
        let across = (dx * self.axis[1] - dy * self.axis[0]).abs();
        let contact = along * self.tangent + across * self.slope;
        if contact <= 0.0 || self.length == 0.0 {
            return disk(dx, dy, self.a, self.stationary);
        }
        if contact >= self.length * self.tangent {
            return disk(x - self.b.x, y - self.b.y, self.b, false);
        }
        if self.hard_edge {
            let width = self.a.radius + self.slope * along;
            return (width + 0.5 - across * self.tangent).clamp(0.0, 1.0);
        }
        // For hairlines the visible area of a moving brush scales with
        // diameter. A stationary contact scales with its projected area.
        let distance = across / self.tangent;
        let radius = self.a.radius + self.slope * (along + distance * self.slope);
        falloff(distance, radius, self.a.hardness, false)
    }
}

#[inline]
fn disk(dx: f32, dy: f32, tip: Dab, stationary: bool) -> f32 {
    let r2 = dx * dx + dy * dy;
    if r2 >= (tip.radius.max(0.5) + 0.5).powi(2) {
        0.0
    } else if tip.radius >= 0.5 && r2 <= (tip.hardness * tip.radius - 0.5).max(0.0).powi(2) {
        1.0
    } else {
        falloff(r2.sqrt(), tip.radius, tip.hardness, stationary)
    }
}

#[inline]
fn falloff(distance: f32, radius: f32, hardness: f32, stationary: bool) -> f32 {
    let r = radius.max(0.5);
    let inner = (r * hardness - 0.5).max(0.0);
    let outer = r + 0.5;
    let thin = (radius * 2.0).clamp(0.0, 1.0);
    let area = if stationary { thin * thin } else { thin };
    area * ((outer - distance) / (outer - inner)).clamp(0., 1.)
}
