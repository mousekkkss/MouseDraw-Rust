use crate::dynamics::Mark;
use crate::texture::View;
use crate::{Brush, Dab, Texture, TipShape};

pub(crate) struct Head<'a> {
    pub contour: Option<crate::contour::Contour>,
    primary: Footprint<'a>,
    secondary: Option<(Footprint<'a>, f32, crate::DualMode)>,
    paper: Option<Paper<'a>>,
    grain: f32,
    seed: u32,
    depth: f32,
}

impl<'a> Head<'a> {
    pub fn new(brush: &'a Brush, mark: Mark) -> Self {
        let dab = mark.dab;
        let primary = Footprint::new(dab, brush.shape, brush.tip_at(dab.tip_index));
        let secondary = brush.dual.as_ref().filter(|v| v.strength > 0.0).map(|dual| {
            let (s, c) = dab.angle.sin_cos();
            let width = dab.radius * 2.0;
            let second = Dab {
                x: dab.x + width * (dual.offset_x * c - dual.offset_y * s),
                y: dab.y + width * (dual.offset_x * s + dual.offset_y * c),
                radius: dab.radius * dual.scale,
                ratio: dual.ratio,
                angle: dab.angle + dual.angle,
                hardness: dual.hardness,
                ..dab
            };
            (Footprint::new(second, dual.shape, dual.tip.as_ref()), dual.strength, dual.mode)
        });
        let paper = brush.texture.as_ref().filter(|_| dab.texture > 0.0).map(|tex| {
            let (s, c) = brush.texture_angle.sin_cos();
            Paper {
                view: tex.view(brush.texture_scale),
                u: [c / (tex.width() as f32 * brush.texture_scale), s / (tex.width() as f32 * brush.texture_scale)],
                v: [-s / (tex.height() as f32 * brush.texture_scale), c / (tex.height() as f32 * brush.texture_scale)],
                strength: dab.texture,
            }
        });
        Self {
            contour: None,
            primary,
            secondary,
            paper,
            grain: brush.grain,
            seed: mark.seed as u32 ^ (mark.seed >> 32) as u32,
            depth: dab.depth,
        }
    }

    #[inline]
    pub fn source(&self, x: f32, y: f32, ink: crate::Color) -> crate::Color {
        let p = &self.primary;
        if let Some(view) = p.tip && view.colored() {
            let (dx, dy) = (x - p.x, y - p.y);
            let u = (dx * p.cos + dy * p.sin) * p.inv_x;
            let v = (dy * p.cos - dx * p.sin) * p.inv_y;
            if let Some([r,g,b]) = view.color((u+1.)*0.5, (v+1.)*0.5) {
                return [r,g,b,ink[3]];
            }
        }
        ink
    }

    pub fn bounds(&self, w: u32, h: u32) -> [u32; 4] {
        if let Some(contour) = &self.contour { return contour.bounds(w,h); }
        let p = &self.primary;
        let rx = 1.0 / p.inv_x;
        let ry = 1.0 / p.inv_y;
        let (half_x, half_y) = if p.shape == TipShape::Round && p.tip.is_none() {
            (rx, rx)
        } else {
            (rx * p.cos.abs() + ry * p.sin.abs(), ry * p.cos.abs() + rx * p.sin.abs())
        };
        [
            (p.x - half_x - 1.0).floor() as u32,
            (p.y - half_y - 1.0).floor() as u32,
            ((p.x + half_x + 1.0).ceil() as u32).min(w),
            ((p.y + half_y + 1.0).ceil() as u32).min(h),
        ]
    }

    #[inline]
    pub fn coverage(&self, x: f32, y: f32) -> f32 {
        if let Some(contour) = &self.contour { return contour.coverage(x,y); }
        let mut c = self.primary.coverage(x, y);
        if c == 0.0 {
            return 0.0;
        }
        if self.depth > 0.0 {
            c *= 1.0 - self.depth * (1.0 - c);
        }
        if let Some((second, amount, mode)) = &self.secondary {
            let constrained = mode.combine(c, second.coverage(x, y));
            c = c * (1.0 - amount) + constrained * amount;
        }
        if let Some(paper) = &self.paper {
            let u = x * paper.u[0] + y * paper.u[1];
            let v = x * paper.v[0] + y * paper.v[1];
            c *= 1.0 - paper.strength * (1.0 - paper.view.sample(u, v, true));
        }
        if self.grain > 0.0 {
            // Document coordinates keep the grain fixed across zoom and tiles.
            let mut bits = (x as u32).wrapping_mul(0x85eb_ca6b)
                ^ (y as u32).wrapping_mul(0x9e37_79b9) ^ self.seed;
            bits = (bits ^ (bits >> 16)).wrapping_mul(0x7feb_352d);
            bits = (bits ^ (bits >> 15)).wrapping_mul(0x846c_a68b);
            c *= 1.0 - self.grain * ((bits >> 8) as f32 / 16_777_216.0);
        }
        c
    }
}

struct Paper<'a> {
    view: View<'a>,
    u: [f32; 2],
    v: [f32; 2],
    strength: f32,
}

struct Footprint<'a> {
    shape: TipShape,
    tip: Option<View<'a>>,
    x: f32,
    y: f32,
    hardness: f32,
    sin: f32,
    cos: f32,
    inv_x: f32,
    inv_y: f32,
    inner_sq: f32,
    outer_sq: f32,
    area: f32,
}

impl<'a> Footprint<'a> {
    fn new(dab: Dab, shape: TipShape, tip: Option<&'a Texture>) -> Self {
        let mut a = dab.radius;
        let mut b = dab.radius * dab.ratio;
        let mut shape = shape;
        let mut center = [dab.x, dab.y];
        let (sin, cos) = if shape == TipShape::Pixel && tip.is_none() {
            a = (2.0 * a).round().max(1.0) * 0.5;
            b = (2.0 * b).round().max(1.0) * 0.5;
            center = [(center[0] - a).round() + a, (center[1] - b).round() + b];
            (0.0, 1.0)
        } else {
            dab.angle.sin_cos()
        };
        let view = tip.map(|t| {
            let span = t.width().max(t.height()) as f32;
            a *= t.width() as f32 / span;
            b *= t.height() as f32 / span;
            shape = TipShape::Rectangle;
            t.view(2.0 * dab.radius / span)
        });
        let rx = a.max(0.5);
        let ry = b.max(0.5);
        let fringe = 0.5 / rx.min(ry);
        Self {
            shape,
            tip: view,
            x: center[0],
            y: center[1],
            hardness: if view.is_some() { 1.0 } else { dab.hardness },
            sin,
            cos,
            inv_x: 1.0 / rx,
            inv_y: 1.0 / ry,
            inner_sq: (dab.hardness - fringe).max(0.0).powi(2),
            outer_sq: (1.0 + fringe).powi(2),
            area: (a / rx) * (b / ry),
        }
    }

    #[inline]
    fn coverage(&self, x: f32, y: f32) -> f32 {
        let dx = x - self.x;
        let dy = y - self.y;
        let u = (dx * self.cos + dy * self.sin) * self.inv_x;
        let v = (dy * self.cos - dx * self.sin) * self.inv_y;
        let (d, half) = match self.shape {
            TipShape::Pixel => return if u.abs() < 1.0 && v.abs() < 1.0 { 1.0 } else { 0.0 },
            TipShape::Rectangle => {
                let half = 0.5 * if u.abs() > v.abs() { self.inv_x } else { self.inv_y };
                (u.abs().max(v.abs()), half)
            }
            TipShape::Diamond => (u.abs() + v.abs(), 0.5 * self.inv_x.hypot(self.inv_y)),
            TipShape::Round => {
                let d2 = u * u + v * v;
                if d2 <= self.inner_sq {
                    return self.area;
                }
                if d2 >= self.outer_sq {
                    return 0.0;
                }
                let d = d2.sqrt();
                let half = if self.inv_x == self.inv_y {
                    0.5 * self.inv_x
                } else {
                    0.5 * ((u * self.inv_x).powi(2) + (v * self.inv_y).powi(2)).sqrt() / d
                };
                (d, half)
            }
        };
        let start = (self.hardness - half).max(0.0);
        let end = 1.0 + half;
        let base = self.area * ((end - d) / (end - start)).clamp(0.0, 1.0);
        match self.tip {
            Some(view) if base > 0.0 => base * view.sample(0.5 * (u + 1.0), 0.5 * (v + 1.0), false),
            _ => base,
        }
    }
}
