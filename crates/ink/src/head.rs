use crate::dynamics::Mark;
use crate::symmetry::Arm;
use crate::texture::{Address, View, cells::Cell};
use crate::{Brush, Dab, DabShape, Texture};

mod opening;
pub(crate) use opening::{FixedSheet, OpeningHead};

pub(crate) struct Head<'a> {
    pub contour: Option<crate::contour::Contour>,
    primary: Footprint<'a>,
    secondary: Option<(Footprint<'a>, f32, crate::DualMode)>,
    paper: Option<Paper<'a>>,
    grain: f32,
    seed: u32,
    depth: f32,
    fine: bool,
}

impl<'a> Head<'a> {
    pub fn new(brush: &'a Brush, mark: Mark, reference: bool, arm: Arm, size: [u32; 2]) -> Self {
        let dab = mark.dab;
        let image = if mark.secondary() {
            let (tip, _) = brush.second().expect("independent head");
            tip.tip.as_ref()
        } else {
            brush.tip_at(dab.tip_index)
        };
        let mut primary = Footprint::new(dab, image, arm, size);
        let fine=brush.contact==crate::Contact::Fine;
        if fine && primary.shape==DabShape::Round && primary.hardness<0.995 {
            primary.hardness=primary.hardness.min(0.98);
            primary.inner_sq=primary.hardness*primary.hardness;
            primary.outer_sq=1.;
            primary.analytic=true;
        }
        if mark.secondary() {
            // Only coverage is accumulated in the second mask. Colour and
            // canvas texture belong to the primary deposit.
            return Self {
                contour: None, primary, secondary: None, paper: None, grain: 0.,
                seed: 0, depth: 0., fine,
            };
        }
        let secondary = brush
            .dual
            .as_ref()
            .filter(|v| v.strength > 0.0 && v.independent.is_none())
            .map(|dual| {
                let (s, c) = arm.basis(dab.angle);
                let offset_x = if arm.reflected() {
                    -dual.offset_x
                } else {
                    dual.offset_x
                };
                let width = dab.radius * 2.0;
                let second = Dab {
                    mirror: [false; 2],
                    x: dab.x + width * (offset_x * c - dual.offset_y * s),
                    y: dab.y + width * (offset_x * s + dual.offset_y * c),
                    radius: dab.radius * dual.scale,
                    ratio: dual.ratio,
                    angle: dab.angle + dual.angle,
                    hardness: dual.hardness,
                    shape: dual.shape.contact_shape(),
                    ..dab
                };
                (
                    Footprint::new(second, dual.tip.as_ref(), arm, size),
                    dual.strength,
                    dual.mode,
                )
            });
        let paper = brush
            .texture
            .as_ref()
            .filter(|_| dab.texture > 0.0)
            .map(|tex| {
                let local = brush.tip_grain();
                let ([u0,u1,v0,v1],scale,anchor) = if local {
                    let plane = primary.relief(brush, tex);
                    (plane.basis, plane.level, Some(plane.anchor))
                } else if let Some(motion) = brush.controls.paper_motion
                    && brush.moving_paper()
                {
                    let plane = motion.project(brush, tex, mark, arm, size);
                    (plane.basis, plane.level, Some(plane.anchor))
                } else {
                    let (axes, scale) = brush.paper_projection(tex);
                    (axes, scale, None)
                };
                let view = tex.view(scale);
                Paper {
                    view,
                    address: if local && brush.controls.paper_recipe.as_ref()
                        .is_some_and(|p|p.source == Some(crate::PaperKind::TipNoise))
                    { Address::Clamp } else { view.repeat_mode(reference) },
                    u:[u0,u1],v:[v0,v1],
                    anchor,
                    strength: dab.texture,
                    transfer: Transfer::for_brush(brush),
                    gradient: None,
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
            fine,
        }
    }

    #[inline]
    pub fn source(&self, x: f32, y: f32, ink: crate::Color) -> crate::Color {
        let p = &self.primary;
        if let Some(view) = p.tip
            && view.colored()
        {
            let (dx, dy) = (x - p.x, y - p.y);
            let u = p.orient_u((dx * p.cos + dy * p.sin) * p.inv_x);
            let v = (dy * p.cos - dx * p.sin) * p.inv_y;
            if let Some([r, g, b]) = view.color((u + 1.) * 0.5, (v + 1.) * 0.5) {
                return [r, g, b, ink[3]];
            }
        }
        ink
    }

    /// Foreground color already includes the dynamics of this impression.
    /// Only a colored image tip can contribute different colors on the axis.
    /// Average exact ties so a mirrored image cannot win by draw order.
    pub fn shared_source(
        &self,
        others: &[Self],
        x: f32,
        y: f32,
        peak: f32,
        ink: crate::Color,
    ) -> crate::Color {
        if !self.primary.tip.is_some_and(|v| v.colored()) {
            return ink;
        }
        let mut sum = [0u32; 3];
        let mut count = 0;
        for variant in std::iter::once(self).chain(others) {
            if variant.coverage(x, y) == peak {
                let color = variant.source(x, y, ink);
                for i in 0..3 {
                    sum[i] += u32::from(color[i]);
                }
                count += 1;
            }
        }
        let mut color = ink;
        if count > 0 {
            for i in 0..3 {
                color[i] = ((sum[i] + count / 2) / count) as u16;
            }
        }
        color
    }

    /// Specialize only exactly axis-aligned circles. Even a mathematically
    /// equivalent rotation can change rounded edge samples in binary32.
    pub fn circle(&self, flow: f32, allow_texture: bool) -> Option<Circle> {
        self.circle_for(flow, allow_texture, false)
    }

    /// The material variant applies paper to the running local ceiling.
    /// A moving sheet must never enter the document-space row cache.
    pub fn material_circle(&self, flow: f32) -> Option<Circle> {
        let sheet = self.paper.as_ref()?;
        if !sheet.material() { return None; }
        self.circle_for(flow, true, true)
    }

    fn circle_for(&self, flow: f32, allow_texture: bool, material: bool) -> Option<Circle> {
        let p = &self.primary;
        if self.contour.is_some()
            || (p.analytic && !allow_texture)
            || self.secondary.is_some()
            || self.paper.as_ref().is_some_and(|p| !allow_texture || p.material() != material)
            || self.grain != 0.0
            || self.depth != 0.0
            || p.tip.is_some()
            || p.shape != DabShape::Round
            || p.inv_x != p.inv_y
            || p.cos.abs() != 1.0
            || p.sin != 0.0
            || p.x.abs() > 1.0e6
            || p.y.abs() > 1.0e6
        {
            return None;
        }
        let half = 0.5 * p.inv_x;
        let outer = 1.0 + half;
        let inner = (p.hardness - half).max(0.0);
        Some(Circle {
            x: p.x,
            y: p.y,
            inv: p.inv_x,
            analytic: p.analytic,
            hardness: p.hardness,
            inner_sq: p.inner_sq,
            outer_sq: p.outer_sq,
            outer,
            width: outer - inner,
            area: p.area,
            flow,
            solid: crate::color::unit(p.area * flow),
        })
    }

    pub(crate) fn texture(&self) -> Option<&Paper<'a>> {
        self.paper.as_ref()
    }

    pub(crate) fn tilt_paper(&mut self, brush: &Brush, dab: &Dab, arm: Arm, tilt: [f32; 2]) {
        let Some(paper) = &mut self.paper else { return; };
        let [tx, ty] = tilt;
        let length = tx.hypot(ty);
        if length <= 0. || !length.is_finite() { return; }
        let strength = (length / brush.max_tilt).min(1.) * brush.controls.paper_gradation.unwrap_or(0.);
        if strength <= 0. { return; }
        // Project a unit sensor direction on the two tip axes, dividing
        // each component by its own diameter before transforming back.
        // Turning or mirroring the stroke transforms the gradient with it.
        let (s, c) = dab.angle.sin_cos();
        let width = (2. * dab.radius).max(1e-6);
        let height = (width * dab.ratio).max(1e-6);
        let u = (c * tx + s * ty) / length / width;
        let v = (c * ty - s * tx) / length / height;
        let [gx, gy] = arm.vector([c*u - s*v, s*u + c*v]);
        paper.gradient = Some([dab.x, dab.y, gx, gy, strength]);
    }

    pub fn rectangle(&self) -> Option<Rectangle> {
        let p = &self.primary;
        if p.shape != DabShape::Rectangle
            || p.sin == 0.
            || p.cos == 0.
            || p.x.abs() > 65536.
            || p.y.abs() > 65536.
        {
            return None;
        }
        // The fringe width depends on which local coordinate dominates.
        // Use the wider fringe to conservatively bound both axes.
        let bound = 1.0 + 0.5 * p.inv_x.max(p.inv_y);
        Some(Rectangle::project(p, bound))
    }

    /// Conservative support for a rotated, untextured oval. The extrema of
    /// each screen coordinate are the lengths of the two rows of the scaled
    /// rotation matrix. Keep the same outer test as Footprint, including the
    /// wider antialiasing fringe of a very thin minor axis.
    pub fn oval(&self) -> Option<(Rectangle, [u32; 4])> {
        let p = &self.primary;
        if p.shape != DabShape::Round
            || p.inv_x == p.inv_y
            || self.contour.is_some()
            || p.x.abs() > 65536.
            || p.y.abs() > 65536.
        {
            return None;
        }
        let bound = p.outer_sq.sqrt();
        let rx = bound / p.inv_x;
        let ry = bound / p.inv_y;
        let horizontal = (rx * p.cos).hypot(ry * p.sin) + 1.5;
        let vertical = (rx * p.sin).hypot(ry * p.cos) + 1.5;
        let bounds = [
            (p.x - horizontal).floor() as u32,
            (p.y - vertical).floor() as u32,
            (p.x + horizontal).ceil() as u32,
            (p.y + vertical).ceil() as u32,
        ];
        Some((Rectangle::project(p, bound), bounds))
    }

    pub fn bounds(&self, w: u32, h: u32) -> [u32; 4] {
        if let Some(contour) = &self.contour {
            return contour.bounds(w, h);
        }
        let p = &self.primary;
        let rx = 1.0 / p.inv_x;
        let ry = 1.0 / p.inv_y;
        let (half_x, half_y) = if p.shape == DabShape::Round && p.tip.is_none() {
            (rx, rx)
        } else {
            (
                rx * p.cos.abs() + ry * p.sin.abs(),
                ry * p.cos.abs() + rx * p.sin.abs(),
            )
        };
        [
            (p.x - half_x - 1.0).floor() as u32,
            (p.y - half_y - 1.0).floor() as u32,
            ((p.x + half_x + 1.0).ceil() as u32).min(w),
            ((p.y + half_y + 1.0).ceil() as u32).min(h),
        ]
    }

    #[inline]
    pub fn paper_limit(&self,x:f32,y:f32)->f32 {
        self.paper.as_ref().map_or(1.,|paper|paper.factor(x,y))
    }

    #[inline]
    pub fn shared_limit(&self, variants: &[Self], x: f32, y: f32) -> f32 {
        if variants.is_empty() || self.paper.as_ref().is_none_or(|p| p.gradient.is_none()) {
            return self.paper_limit(x,y);
        }
        // On the symmetry axis the same impression may reach a pixel
        // through several directions. Union peaks without duplicating flow.
        std::iter::once(self).chain(variants).filter(|h| h.coverage(x,y) > 0.)
            .map(|h| h.paper_limit(x,y)).fold(0., f32::max)
    }

    #[inline]
    pub fn coverage(&self, x: f32, y: f32) -> f32 {
        if let Some(contour) = &self.contour {
            return contour.coverage(x, y);
        }
        self.modifiers(self.primary.coverage(x, y), x, y, None)
    }

    #[inline]
    fn modifiers(&self, mut c: f32, x: f32, y: f32, sample: Option<f32>) -> f32 {
        if c == 0.0 {
            return 0.0;
        }
        if self.depth > 0.0 {
            if self.fine {
                c=(c-self.depth*self.primary.area).max(0.)/(1.-self.depth).max(0.04);
                if c<=0. {return 0.;}
            } else {
                c *= 1.0 - self.depth * (1.0 - c);
            }
        }
        if let Some((second, amount, mode)) = &self.secondary {
            let constrained = mode.combine(c, second.coverage(x, y));
            c = c * (1.0 - amount) + constrained * amount;
        }
        if let Some(paper) = &self.paper && !paper.material() {
            c *= sample.map_or_else(|| paper.factor(x, y), |raw| paper.modulate(raw));
        }
        if self.grain > 0.0 {
            c *= grain(x as u32, y as u32, self.seed, self.grain);
        }
        c
    }

    pub fn image_row(&self, y: u32) -> Option<ImageRow<'_>> {
        let p = &self.primary;
        let view = p.tip?;
        if self.contour.is_some() || self.secondary.is_some()
            || p.shape != DabShape::Rectangle || p.x.abs() > 1.0e6 || p.y.abs() > 1.0e6
        {
            return None;
        }
        let py = y as f32 + 0.5;
        let dy = py - p.y;
        Some(ImageRow { head: self, view, py, sin_y: dy * p.sin, cos_y: dy * p.cos })
    }
}

pub(crate) struct ImageRow<'a> {
    head: &'a Head<'a>,
    view: View<'a>,
    py: f32,
    sin_y: f32,
    cos_y: f32,
}

impl ImageRow<'_> {
    pub fn paper(&self) -> Option<&Paper<'_>> { self.head.texture() }

    #[inline(always)]
    fn project<const INNER: bool>(&self, x: f32) -> Option<(f32, crate::texture::Stamp<'_>)> {
        let p = &self.head.primary;
        let dx = x - p.x;
        let u = (dx * p.cos + self.sin_y) * p.inv_x;
        let v = (self.cos_y - dx * p.sin) * p.inv_y;
        if INNER {
            return Some((p.area, self.view.interior_stamp(0.5 * (p.orient_u(u) + 1.), 0.5 * (v + 1.))));
        }
        let (d, half) = if u.abs() > v.abs() {
            (u.abs(), 0.5 * p.inv_x)
        } else {
            (v.abs(), 0.5 * p.inv_y)
        };
        let end = 1. + half;
        if d >= end { return None; }
        // The rectangular support of a bitmap always uses hardness 1.
        let start = (1. - half).max(0.);
        let edge = if d <= start { p.area } else {
            p.area * ((end - d) / (end - start)).clamp(0., 1.)
        };
        let tap = self.view.stamp(0.5 * (p.orient_u(u) + 1.), 0.5 * (v + 1.));
        Some((edge, tap))
    }

    /// With y fixed both texture coordinates are monotone along a row.
    /// The narrower of the two full-coverage regions works for either
    /// dominant axis. Test both ends without advancing by a rounded delta.
    #[inline]
    pub(crate) fn interior(&self, left: u32, right: u32) -> bool {
        if right.saturating_sub(left) < 16 { return false; }
        let p = &self.head.primary;
        let full = 1. - 0.5 * p.inv_x.max(p.inv_y);
        let inside = |x: u32| {
            let dx = (x as f32 + 0.5) - p.x;
            let u = (dx * p.cos + self.sin_y) * p.inv_x;
            let v = (self.cos_y - dx * p.sin) * p.inv_y;
            u.abs() <= full && v.abs() <= full
                && self.view.interior(0.5 * (p.orient_u(u) + 1.), 0.5 * (v + 1.))
        };
        inside(left) && inside(right - 1)
    }

    #[inline]
    pub(crate) fn repeats_color(&self) -> bool {
        let p = &self.head.primary;
        Cell::useful(self.view, 0.5*p.cos*p.inv_x, 0.5*p.sin*p.inv_y)
    }

    #[inline]
    pub(crate) fn adjacent_samples(&self) -> bool {
        let p = &self.head.primary;
        Cell::adjacent(self.view, 0.5 * p.cos * p.inv_x, 0.5 * p.sin * p.inv_y)
    }

    /// Interior samples only. Reproject each physical pixel including
    /// reflection. No stepping or rounding of UV increments.
    #[inline(always)]
    fn group_uv(&self, left: u32) -> [[f32; 2]; 4] {
        let p = &self.head.primary;
        std::array::from_fn(|i| {
            let dx = ((left + i as u32) as f32 + 0.5) - p.x;
            let u = (dx * p.cos + self.sin_y) * p.inv_x;
            let v = (self.cos_y - dx * p.sin) * p.inv_y;
            [0.5 * (p.orient_u(u) + 1.), 0.5 * (v + 1.)]
        })
    }

    #[inline(always)]
    pub(crate) fn color_group(
        &self, left: u32, ink: crate::Color, cell: &mut Cell,
    ) -> [(f32, crate::Color); 4] {
        let area = self.head.primary.area;
        cell.group(self.view, self.group_uv(left), ink).map(|(coverage, c)| (area * coverage, c))
    }

    #[inline(always)]
    pub(crate) fn mask_group(&self, left: u32) -> [f32; 4] {
        let area = self.head.primary.area;
        self.view.mask_group(self.group_uv(left)).map(|coverage| area * coverage)
    }

    /// After the interior guard, both axes have two valid neighbours.
    /// Keep one cell per row of one impression, never across tip changes.
    #[inline(always)]
    fn repeated_color(&self, x: f32, cell: &mut Cell) -> crate::texture::cells::Sample {
        let p = &self.head.primary;
        let dx = x - p.x;
        let u = (dx * p.cos + self.sin_y) * p.inv_x;
        let v = (self.cos_y - dx * p.sin) * p.inv_y;
        cell.sample::<true>(self.view, 0.5*(p.orient_u(u)+1.), 0.5*(v+1.))
    }

    /// For stationary sheets the entire pressure-independent transfer has
    /// already been sampled at this pixel. The packet gate excludes dual,
    /// head depth, grain and motion. Do not change arithmetic order here.
    #[inline]
    pub(crate) fn coated<const FINE: bool, const PEAK: bool, const RGB: bool, const INNER: bool, const CELL: bool>(
        &self, x: f32, flow: f32, ink: crate::Color, factor: f32, cell: &mut Cell,
    ) -> (u16, f32, crate::Color) {
        debug_assert!(self.head.depth == 0. && self.head.grain == 0. && self.head.secondary.is_none());
        debug_assert_eq!(FINE, self.head.fine);
        debug_assert_eq!(RGB, self.view.colored());
        let amount = |coverage: f32| {
            if FINE && PEAK {
                // A sub-word density may still raise a fine opacity peak.
                (coverage != 0. && flow != 0.).then_some(0)
            } else {
                let word = crate::color::unit(coverage * flow);
                (word != 0).then_some(word)
            }
        };
        if CELL {
            debug_assert!(INNER && RGB);
            let tap = self.repeated_color(x, cell);
            let coverage = self.head.primary.area * tap.coverage * factor;
            let Some(word) = amount(coverage) else { return (0, 0., ink); };
            (word, coverage, tap.ink(ink))
        } else {
            let Some((edge,tap)) = self.project::<INNER>(x) else { return (0, 0., ink); };
            let coverage = edge * tap.coverage() * factor;
            let Some(word) = amount(coverage) else { return (0, 0., ink); };
            (word, coverage, if RGB { tap.ink(ink) } else { ink })
        }
    }

    /// A sub-word fine deposit may still raise an opacity peak. With
    /// ordinary ceilings preserve the original zero-word rejection.
    #[inline]
    pub fn sample<const PEAK: bool, const INNER: bool>(&self, x: f32, flow: f32, ink: crate::Color,
        sample: Option<f32>) -> (u16, f32, crate::Color)
    {
        let Some((edge, tap)) = self.project::<INNER>(x) else { return (0, 0., ink); };
        let coverage = self.head.modifiers(edge * tap.coverage(), x, self.py, sample);
        let word = crate::color::unit(coverage * flow);
        if word == 0 && !(PEAK && self.head.fine && coverage > 0. && flow > 0.) {
            return (0, 0., ink);
        }
        (word, coverage, tap.ink(ink))
    }
}

/// Document coordinates keep the grain fixed across zoom and tiles.
#[inline]
pub(crate) fn grain(x: u32, y: u32, seed: u32, amount: f32) -> f32 {
    let mut bits = x.wrapping_mul(0x85eb_ca6b) ^ y.wrapping_mul(0x9e37_79b9) ^ seed;
    bits = (bits ^ (bits >> 16)).wrapping_mul(0x7feb_352d);
    bits = (bits ^ (bits >> 15)).wrapping_mul(0x846c_a68b);
    1.0 - amount * ((bits >> 8) as f32 / 16_777_216.0)
}

#[derive(Clone, Copy, PartialEq)]
enum Transfer {
    PerTip,
    Material { depth: f32, invert: bool },
    Filtered,
}

impl Transfer {
    fn for_brush(brush: &Brush) -> Self {
        if brush.tip_grain() { return Self::PerTip; }
        // The historical fixed paper is already tone-mapped. Limit the
        // accumulated coverage without applying a material-depth curve.
        if brush.fixed_overlay() { return Self::Filtered; }
        let Some(sheet) = brush.paper else { return Self::PerTip; };
        if let Some(style) = brush.controls.paper_surface && brush.prepared_paper_required() {
            if style.filters() {
                // Contrast was applied before reducing the prepared sheet.
                return Self::Filtered;
            }
            return Self::Material { depth: sheet.depth, invert: style.invert };
        }
        Self::Material { depth: sheet.depth, invert: false }
    }
}

pub(crate) struct Paper<'a> {
    view: View<'a>,
    address: Address,
    u: [f32; 2],
    v: [f32; 2],
    anchor: Option<[f32; 4]>,
    strength: f32,
    transfer: Transfer,
    gradient: Option<[f32; 5]>,
}

impl Paper<'_> {
    pub(crate) fn material(&self) -> bool {
        !matches!(self.transfer, Transfer::PerTip)
    }

    /// Transformed and randomized sheets carry a per-impression origin.
    /// Even when two successive impressions happen to have equal angles,
    /// their phase, scale and selected reduction level can still differ.
    pub(crate) fn stationary(&self) -> bool {
        self.anchor.is_none()
    }

    #[inline]
    pub(crate) fn sample(&self, x: f32, y: f32) -> f32 {
        let u = x * self.u[0] + y * self.u[1];
        let v = x * self.v[0] + y * self.v[1];
        self.view.sample(u, v, self.address)
    }

    pub(crate) fn raw_row(&self, cache: &mut crate::texture::Repeat, x: u32, y: u32, row: &mut [f32]) {
        debug_assert!(self.stationary());
        let axes = [self.u[0], self.u[1], self.v[0], self.v[1]];
        if cache.project(self.view, self.address, axes, [x, y], row) { return; }
        for (i, dst) in row.iter_mut().enumerate() {
            *dst = self.sample((x + i as u32) as f32 + 0.5, y as f32 + 0.5);
        }
    }

    /// Only the repeating sheet is invariant. Modulate separately for
    /// every pass, retaining pressure, contrast and gradient precision.
    pub(crate) fn factor_row(&self, cache: &mut crate::texture::Repeat, x: u32, y: u32, row: &mut [f32]) {
        self.raw_row(cache, x, y, row);
        if self.gradient.is_some() {
            for (i, dst) in row.iter_mut().enumerate() {
                *dst = self.modulate_at(*dst, (x + i as u32) as f32 + 0.5, y as f32 + 0.5);
            }
        } else {
            for dst in row { *dst = self.modulate(*dst); }
        }
    }

    #[inline]
    pub(crate) fn factor(&self, x: f32, y: f32) -> f32 {
        if let Some([cx, cy, u0, v0]) = self.anchor {
            let (dx, dy) = (x - cx, y - cy);
            let u = u0 + dx * self.u[0] + dy * self.u[1];
            let v = v0 + dx * self.v[0] + dy * self.v[1];
            return self.modulate_at(self.view.sample(u, v, self.address), x, y);
        }
        self.modulate_at(self.sample(x, y), x, y)
    }

    #[inline]
    pub(crate) fn modulate_at(&self, sample: f32, x: f32, y: f32) -> f32 {
        let value = self.modulate(sample);
        let Some([cx, cy, gx, gy, strength]) = self.gradient else { return value; };
        let t = (0.5 + gx * (x - cx) + gy * (y - cy)).clamp(0., 1.);
        value * (1. - strength * t)
    }

    #[inline]
    pub(crate) fn modulate(&self, mut sample: f32) -> f32 {
        if let Transfer::Material { depth, invert } = self.transfer {
            sample = crate::paper::contrast(sample, depth, invert);
        }
        1.-self.strength*(1.-sample)
    }
}

/// Intersect both rotated bands at a scanline before allocating any
/// coverage pages. Actual edge coverage is still evaluated by Footprint.
pub(crate) struct Rectangle {
    x: f32,
    y: f32,
    axes: [(f32, f32); 2],
}

impl Rectangle {
    fn project(p: &Footprint<'_>, bound: f32) -> Self {
        let band = |x: f32, y: f32, inverse: f32| {
            if x.abs() < 0.125 {
                (0., f32::INFINITY)
            } else {
                (-y / x, bound / (inverse * x.abs()) + 1.5)
            }
        };
        Self {
            x: p.x,
            y: p.y,
            axes: [band(p.cos, p.sin, p.inv_x), band(-p.sin, p.cos, p.inv_y)],
        }
    }

    pub fn clip(&self, y: u32, mut left: u32, mut right: u32) -> (u32, u32) {
        let dy = y as f32 + 0.5 - self.y;
        for (slope, half) in self.axes {
            let center = self.x + dy * slope;
            left = left.max((center - half).floor() as u32);
            right = right.min((center + half).ceil() as u32);
        }
        (left, right)
    }
}

/// Hoist the vertical projection and the constant central coverage out of
/// the loop. The fringe keeps the same operation order as Footprint.
pub(crate) struct Circle {
    x: f32,
    y: f32,
    inv: f32,
    analytic: bool,
    hardness: f32,
    inner_sq: f32,
    outer_sq: f32,
    outer: f32,
    width: f32,
    area: f32,
    flow: f32,
    solid: u16,
}

pub(crate) struct CircleRow<'a> {
    circle: &'a Circle,
    vertical_sq: f32,
}

impl Circle {
    pub fn row(&self, y: u32) -> CircleRow<'_> {
        let v = (y as f32 + 0.5 - self.y) * self.inv;
        CircleRow {
            circle: self,
            vertical_sq: v * v,
        }
    }
}

impl CircleRow<'_> {
    /// Rounded limits are only a proposal. Both ends must pass the exact
    /// scalar test. Squared horizontal distance is monotone on each side of
    /// the centre, so all intermediate samples have the same area too.
    pub(crate) fn uniform_core(&self, start: u32, len: usize) -> Option<(usize, usize, f32, f32)> {
        let c = self.circle;
        if len < 32 || c.inner_sq <= self.vertical_sq { return None; }
        let inside = |i: usize| {
            let u = (start as f32 + i as f32 + 0.5 - c.x) * c.inv;
            u * u + self.vertical_sq <= c.inner_sq
        };
        let (first, end) = if inside(0) && inside(len - 1) {
            (0, len)
        } else {
            let half = (c.inner_sq - self.vertical_sq).sqrt() / c.inv;
            let first = ((c.x - half).ceil() as u32).saturating_sub(start) as usize;
            let end = (((c.x + half).floor() as u32).saturating_sub(start) as usize).min(len);
            if end.saturating_sub(first) < 32 || !inside(first) || !inside(end - 1) {
                return None;
            }
            (first, end)
        };
        Some((first, end, c.area, c.flow))
    }

    pub fn clip(&self, left: u32, right: u32) -> (u32, u32) {
        let c = self.circle;
        let rem = c.outer_sq - self.vertical_sq;
        if rem <= 0.0 {
            return (left, left);
        }
        // Leave one pixel beyond the calculated edge to absorb binary32
        // error in the horizontal projection at a near-tangent row.
        let half = rem.sqrt() / c.inv + 1.0;
        (
            left.max((c.x - half).floor() as u32),
            right.min((c.x + half).ceil() as u32),
        )
    }

    #[inline]
    fn amount(&self, x: f32) -> u16 {
        let c = self.circle;
        let u = (x - c.x) * c.inv;
        let d = u * u + self.vertical_sq;
        if d <= c.inner_sq {
            return c.solid;
        }
        if d >= c.outer_sq {
            return 0;
        }
        let base = c.area * ((c.outer - d.sqrt()) / c.width).clamp(0., 1.);
        crate::color::unit(base * c.flow)
    }

    pub(crate) fn soft_span(&self, len: usize) -> bool {
        self.circle.analytic && len >= 32
    }

    // Wide, untextured fine contacts have a fixed flow within this row.
    // Keep projection independent of the sparse destination so the compiler
    // can evaluate a run of distances together. Endpoint tests must use the
    // same squared distances as coverage(); never approximate the falloff.
    pub(crate) fn add_fringe(&self, start: u32, values: &mut [u16]) {
        let c = self.circle;
        debug_assert!(c.analytic);
        for (i, dst) in values.iter_mut().enumerate() {
            let px = start as f32 + i as f32 + 0.5;
            let u = (px - c.x) * c.inv;
            let d = u * u + self.vertical_sq;
            let grad = analytic_coverage(d.sqrt(), c.hardness, c.area);
            let alpha = if d <= c.inner_sq { c.area } else { grad };
            // Same lower cutoff as unit(alpha * flow) != 0.
            let keep = (d < c.outer_sq) & (alpha * c.flow * f32::from(u16::MAX) + 0.5 >= 1.);
            let fraction = if keep { alpha } else { 0. };
            let density = f64::from(fraction) * f64::from(c.flow);
            *dst = (f64::from(*dst) + f64::from(u16::MAX - *dst) * density + 0.5) as u16;
        }
    }

    /// The dab, falloff and flow stay constant for this entire span.
    /// Keep the grain in binary32 and preserve the scalar zero threshold
    /// before computing the remaining fine density in binary64.
    #[inline(never)]
    pub(crate) fn texture_fringe<const FINE: bool>(
        &self, x: u32, values: &mut [u16], sheet: &[f32],
    ) {
        let c = self.circle;
        debug_assert_eq!(values.len(), sheet.len());
        for (i, (a, &factor)) in values.iter_mut().zip(sheet).enumerate() {
            let u = (x as f32 + i as f32 + 0.5 - c.x) * c.inv;
            let d = u * u + self.vertical_sq;
            let edge = if c.analytic {
                analytic_coverage(d.sqrt(), c.hardness, c.area)
            } else {
                c.area * ((c.outer - d.sqrt()) / c.width).clamp(0., 1.)
            };
            let area = if d <= c.inner_sq { c.area } else if d >= c.outer_sq { 0. } else { edge };
            let coverage = area * factor;
            if FINE {
                let density = if coverage * c.flow * f32::from(u16::MAX) + 0.5 >= 1. {
                    f64::from(coverage) * f64::from(c.flow)
                } else { 0. };
                *a = (f64::from(*a) + f64::from(u16::MAX - *a) * density + 0.5) as u16;
            } else {
                *a += crate::color::mul(u16::MAX - *a, crate::color::unit(coverage * c.flow));
            }
        }
    }

    /// Texture multiplies actual coverage before flow and the only
    /// conversion to a 16-bit deposit. Never quantize the intermediate.
    #[inline]
    pub fn textured(&self, x: f32, factor: f32) -> u16 {
        crate::color::unit(self.coverage(x) * factor * self.circle.flow)
    }

    /// Legacy high-depth strokes round the remaining density *after*
    /// applying both factors in f64. Keep the scalar zero cutoff too.
    #[inline]
    pub fn density(&self, x: f32, factor: f32) -> f64 {
        let coverage = self.coverage(x) * factor;
        let flow = self.circle.flow;
        if crate::color::unit(coverage * flow) == 0 {
            return 0.;
        }
        f64::from(coverage) * f64::from(flow)
    }

    /// A sub-word contact can still raise the recorded peak on already
    /// deposited pigment. Only zero coverage or flow skips the update.
    #[inline]
    pub fn material_density(&self, x: f32) -> f64 {
        f64::from(self.coverage(x)) * f64::from(self.circle.flow)
    }

    #[inline]
    fn coverage(&self, x: f32) -> f32 {
        let c = self.circle;
        let u = (x - c.x) * c.inv;
        let d = u * u + self.vertical_sq;
        if d <= c.inner_sq {
            return c.area;
        }
        if d >= c.outer_sq {
            return 0.;
        }
        let distance = d.sqrt();
        if c.analytic {
            return analytic_coverage(distance, c.hardness, c.area);
        }
        c.area * ((c.outer - distance) / c.width).clamp(0., 1.)
    }

    #[inline]
    pub fn apply(
        &self,
        x: u32,
        src: &[crate::Color],
        out: &mut Vec<crate::Color>,
        mut blend: impl FnMut(crate::Color, u16, usize) -> crate::Color,
    ) -> (usize, usize) {
        out.resize(src.len(), [0; 4]);
        let (mut first, mut end) = (src.len(), 0);
        for (i, (&old, pixel)) in src.iter().zip(out).enumerate() {
            let amount = self.amount(x as f32 + i as f32 + 0.5);
            let value = if amount == 0 {
                old
            } else {
                blend(old, amount, i)
            };
            *pixel = value;
            if value != old {
                first = first.min(i);
                end = i + 1;
            }
        }
        (first, end)
    }
}

#[inline]
fn analytic_coverage(distance: f32, hardness: f32, area: f32) -> f32 {
    let t = (distance - hardness) / (1. - hardness);
    let weight = if t < 0.48 {
        1. - t * (124. / (255. * 0.48))
    } else {
        (1. - t) * (131. / (255. * 0.52))
    };
    area * weight
}

struct Footprint<'a> {
    analytic:bool,
    reflected: bool,
    shape: DabShape,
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
    /// Map the actual long and short tip axes into stamp coordinates.
    /// A noise stamp spans the head once. A paper pattern repeats about
    /// its centre with a pitch set in nominal brush units, so the relief
    /// scales with pressure without drifting along the path.
    fn relief(&self, brush: &Brush, tex: &Texture) -> crate::paper::Plane {
        let recipe = brush.controls.paper_recipe.as_ref().expect("tip texture");
        let x = (if self.reflected ^ recipe.flip_x { -0.5 } else { 0.5 }) * self.inv_x;
        let y = (if recipe.flip_y { -0.5 } else { 0.5 }) * self.inv_y;
        let (xx,xy) = (x * self.cos, x * self.sin);
        let (yx,yy) = (-y * self.sin, y * self.cos);
        let (origin, basis) = if recipe.source == Some(crate::PaperKind::TipNoise) {
            (0.5, [xx,xy,yx,yy])
        } else {
            let (s,c) = brush.texture_angle.sin_cos();
            let v = brush.size.max(1.) / (256. * (brush.texture_scale * 2.).clamp(0.6, 8.));
            let u = v / recipe.stretch;
            (0., [
                (c * xx + s * yx) * u, (c * xy + s * yy) * u,
                (c * yx - s * xx) * v, (c * yy - s * xy) * v,
            ])
        };
        let dx = basis[0].hypot(basis[1]) * tex.width() as f32;
        let dy = basis[2].hypot(basis[3]) * tex.height() as f32;
        crate::paper::Plane {
            anchor: [self.x, self.y, origin, origin], basis,
            level: dx.max(dy).max(1e-8).recip(),
        }
    }

    fn new(dab: Dab, tip: Option<&'a Texture>, arm: Arm, size: [u32; 2]) -> Self {
        let mut a = dab.radius;
        let mut b = dab.radius * dab.ratio;
        let mut shape = dab.shape;
        let mut center = [dab.x, dab.y];
        let (sin, cos) = if shape == DabShape::Pixel && tip.is_none_or(Texture::is_generated) {
            a = (2.0 * a).round().max(1.0) * 0.5;
            b = (2.0 * b).round().max(1.0) * 0.5;
            center = arm.pixel_center(center, [a, b], size);
            (0.0, 1.0)
        } else {
            arm.basis(dab.angle)
        };
        // Negating both basis vectors is an exact half turn. Combine it
        // with the existing horizontal sign to express a vertical flip.
        // Both RGB and alpha, including the fast scanline and attached
        // texture paths, now share the same frame without a per-pixel test.
        let [flip_x, flip_y] = dab.mirror;
        let (sin, cos) = if flip_y { (-sin, -cos) } else { (sin, cos) };
        let view = tip.map(|t| {
            let span = t.width().max(t.height()) as f32;
            a *= t.width() as f32 / span;
            b *= t.height() as f32 / span;
            shape = DabShape::Rectangle;
            t.view(2.0 * dab.radius / span)
        });
        let rx = a.max(0.5);
        let ry = b.max(0.5);
        let fringe = 0.5 / rx.min(ry);
        Self {
            analytic:false,
            reflected: arm.reflected() ^ flip_x ^ flip_y,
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
    fn orient_u(&self, u: f32) -> f32 {
        if self.reflected { -u } else { u }
    }

    #[inline]
    fn coverage(&self, x: f32, y: f32) -> f32 {
        let dx = x - self.x;
        let dy = y - self.y;
        let u = (dx * self.cos + dy * self.sin) * self.inv_x;
        let v = (dy * self.cos - dx * self.sin) * self.inv_y;
        let (d, half) = match self.shape {
            // The worker resolves a recipe to a texture before this path.
            // It must never silently paint an ordinary solid substitute.
            DabShape::Procedural => return 0.,
            DabShape::Pixel => {
                return if u.abs() < 1.0 && v.abs() < 1.0 {
                    1.0
                } else {
                    0.0
                };
            }
            DabShape::Rectangle => {
                let half = 0.5
                    * if u.abs() > v.abs() {
                        self.inv_x
                    } else {
                        self.inv_y
                    };
                (u.abs().max(v.abs()), half)
            }
            DabShape::Diamond => (u.abs() + v.abs(), 0.5 * self.inv_x.hypot(self.inv_y)),
            DabShape::Round => {
                let d2 = u * u + v * v;
                if d2 <= self.inner_sq {
                    return self.area;
                }
                if d2 >= self.outer_sq {
                    return 0.0;
                }
                let d = d2.sqrt();
                if self.analytic {
                    return analytic_coverage(d, self.hardness, self.area);
                }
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
            Some(view) if base > 0.0 => {
                base * view.sample(
                    0.5 * (self.orient_u(u) + 1.0),
                    0.5 * (v + 1.0),
                    Address::Clamp,
                )
            }
            _ => base,
        }
    }
}
