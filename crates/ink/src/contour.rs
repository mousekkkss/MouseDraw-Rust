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
}

impl Contour {
    pub fn new(a: Dab, b: Dab) -> Self {
        let (x, y) = (b.x-a.x, b.y-a.y);
        let length = x.hypot(y);
        if length <= (b.radius-a.radius).abs() + 1.0e-5 {
            let larger = if a.radius > b.radius { a } else { b };
            return Self { a: larger, b: larger, axis: [1.,0.], length: 0., slope: 0., tangent: 1. };
        }
        let slope = (b.radius - a.radius) / length;
        Self {
            a, b, axis: [x/length, y/length], length, slope,
            tangent: (1.0 - slope*slope).max(0.0).sqrt(),
        }
    }

    pub fn bounds(&self, w:u32, h:u32) -> [u32;4] {
        let (a,b) = (self.a, self.b);
        [
            ((a.x-a.radius).min(b.x-b.radius)-1.).floor() as u32,
            ((a.y-a.radius).min(b.y-b.radius)-1.).floor() as u32,
            (((a.x+a.radius).max(b.x+b.radius)+1.).ceil() as u32).min(w),
            (((a.y+a.radius).max(b.y+b.radius)+1.).ceil() as u32).min(h),
        ]
    }

    pub fn row_span(&self, y:u32, left:u32, right:u32) -> (u32,u32) {
        let dy = self.b.y - self.a.y;
        if dy.abs() < 1.0 { return (left,right); }
        let pad = self.a.radius.max(self.b.radius) + 1.0;
        let y = y as f32 + 0.5 - self.a.y;
        let x = |offset:f32| {
            self.a.x + (self.b.x-self.a.x) * ((y + offset)/dy).clamp(0.,1.)
        };
        let (lo,hi) = (x(-pad),x(pad));
        (
            left.max((lo.min(hi) - pad).floor() as u32),
            right.min((lo.max(hi) + pad).ceil() as u32),
        )
    }

    #[inline]
    pub fn coverage(&self, x:f32, y:f32) -> f32 {
        let dx = x - self.a.x;
        let dy = y - self.a.y;
        let along = dx * self.axis[0] + dy * self.axis[1];
        let across = (dx * self.axis[1] - dy * self.axis[0]).abs();
        let contact = along * self.tangent + across * self.slope;
        if contact <= 0.0 || self.length == 0.0 {
            return disk(dx,dy,self.a.radius);
        }
        if contact >= self.length * self.tangent {
            return disk(x-self.b.x, y-self.b.y, self.b.radius);
        }
        let width = (self.a.radius + self.slope * along).max(0.0);
        let d = across * self.tangent;
        // For a subpixel line, integrate both parallel edges of the stroke.
        (width + 0.5 - d).clamp(0.0,1.0) - (0.5 - width - d).clamp(0.0,1.0)
    }
}

#[inline]
fn disk(dx:f32, dy:f32, radius:f32) -> f32 {
    let r2 = dx*dx + dy*dy;
    if r2 >= (radius + 0.5).powi(2) { 0.0 }
    else if radius >= 0.5 && r2 <= (radius-0.5).powi(2) { 1.0 }
    else { (radius + 0.5 - r2.sqrt()).clamp(0.0,1.0) }
}
