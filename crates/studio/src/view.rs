use egui::emath::Rot2;
use egui::{Pos2, Rect, Vec2, pos2, vec2};

/// The paper centre lives in logical points. Ink samples always live in document pixels.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub rect: Rect,
    pub pan: Vec2,
    pub zoom: f32,
    pub radians: f32,
    pub mirror: bool,
    pub size: Vec2,
    pub fitted: bool,
    /// The optional camera lock blocks interactive transforms only. Opening
    /// or resizing a fitted project must still establish a valid viewport.
    pub(crate) locked:bool,
}
impl View {
    pub fn new(size: [u32; 2]) -> Self {
        Self {
            rect: Rect::NOTHING,
            pan: Vec2::ZERO,
            zoom: 1.,
            radians: 0.,
            mirror: false,
            size: vec2(size[0] as f32, size[1] as f32),
            fitted: true,
            locked:false,
        }
    }
    pub fn layout(&mut self, rect: Rect) {
        self.rect = rect;
        if self.fitted {
            self.fit();
        }
    }
    pub fn fit(&mut self) {
        self.pan = Vec2::ZERO;
        self.radians = 0.;
        let margin = (self.rect.height() * 0.095).min(68.);
        self.zoom = ((self.rect.width() - margin) / self.size.x)
            .min((self.rect.height() - margin) / self.size.y)
            .clamp(0.005, 64.);
        self.fitted = true;
    }
    pub fn screen(&self, p: Pos2) -> Pos2 {
        let mut delta = p.to_vec2() - self.size * 0.5;
        if self.mirror {
            delta.x = -delta.x;
        }
        self.rect.center() + self.pan + Rot2::from_angle(self.radians) * (delta * self.zoom)
    }
    pub fn document(&self, p: Pos2) -> Pos2 {
        let mut delta =
            Rot2::from_angle(-self.radians) * (p - self.rect.center() - self.pan) / self.zoom;
        if self.mirror {
            delta.x = -delta.x;
        }
        (self.size * 0.5 + delta).to_pos2()
    }
    pub fn gesture(&mut self, from: Pos2, to: Pos2, factor: f32, radians: f32) {
        if self.locked{return}
        if !from.is_finite()
            || !to.is_finite()
            || !radians.is_finite()
            || !factor.is_finite()
            || factor <= 0.
        {
            return;
        }
        let anchor = self.document(from);
        self.fitted = false;
        self.zoom = (self.zoom * factor).clamp(0.005, 64.);
        self.radians = (self.radians + radians + std::f32::consts::PI)
            .rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        self.pan += to - self.screen(anchor);
    }
    /// Finger navigation has a physical edge. Keep some of the sheet within
    /// reach, including a very narrow, rotated strip near a viewport corner.
    /// Programmatic poses and tool projections are intentionally unrestricted.
    pub(crate) fn constrain_touch(&mut self) -> bool {
        if self.locked{return false}
        if !self.rect.is_positive() || !self.rect.size().is_finite() || !self.pan.is_finite() {
            return false;
        }
        let bounds = self.rect.size();
        let inset = (bounds * 0.45).min(Vec2::splat(40.));
        let port = bounds * 0.5 - inset;
        let paper = self.size * (0.5 * self.zoom);
        let (s,c) = self.radians.sin_cos();
        let extents = |v: Vec2| vec2(
            c.abs() * v.x + s.abs() * v.y,
            s.abs() * v.x + c.abs() * v.y,
        );
        // Rectangle overlap must hold on both pairs of separating axes.
        // Limit the viewport axes first, then the paper axes at corners.
        let old = self.pan;
        let limit = port + extents(paper);
        let mut p = old.max(-limit).min(limit);
        let local = vec2(c * p.x + s * p.y, c * p.y - s * p.x);
        let limit = paper + extents(port);
        let clipped = local.max(-limit).min(limit);
        if clipped != local {
            p = vec2(c * clipped.x - s * clipped.y, s * clipped.x + c * clipped.y);
        }
        self.pan = p;
        p != old
    }
    pub fn corners(&self, min: Pos2, max: Pos2) -> [Pos2; 4] {
        [min, pos2(max.x, min.y), max, pos2(min.x, max.y)].map(|p| self.screen(p))
    }
    pub fn hit(&self, p: Pos2) -> bool {
        self.rect.contains(p)
            && Rect::from_min_size(Pos2::ZERO, self.size).contains(self.document(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn touch_bounds_keep_the_sheet_reachable_on_all_four_axes() {
        for size in [[50,50], [5600,30], [70,8100], [1600,900]] {
            let mut view = View::new(size);
            view.layout(Rect::from_min_size(pos2(12.,42.),vec2(720.,460.)));
            let inset = view.rect.shrink(40.);
            for deg in [-176_f32,-91.,-45.,0.,21.,88.,90.,135.] {
                view.radians=deg.to_radians();
                let turn=Rot2::from_angle(-view.radians);
                for zoom in [0.01,0.5,1.2,16.] {
                    view.zoom=zoom;
                    for direction in [vec2(1.,1.),vec2(-1.,1.),vec2(-1.,-1.),vec2(1.,-1.),vec2(0.,1.)] {
                        view.pan=direction*400_000.;
                        assert!(view.constrain_touch());
                        let paper = view.corners(Pos2::ZERO,view.size.to_pos2());
                        assert!(Rect::from_points(&paper).expand(0.03).intersects(inset));
                        let local_port = [inset.left_top(),inset.left_bottom(),inset.right_top(),inset.right_bottom()]
                            .map(|p| (turn*(p-view.rect.center()-view.pan)).to_pos2());
                        let local_paper = Rect::from_center_size(Pos2::ZERO,view.size*zoom);
                        assert!(Rect::from_points(&local_port).expand(0.03).intersects(local_paper));
                    }
                }
            }
        }
    }
    #[test]
    fn normal_touch_motion_is_unmodified_and_clamping_does_not_creep() {
        let mut view = View::new([1000,650]);
        view.layout(Rect::from_min_size(pos2(32.,35.),vec2(450.,700.)));
        view.radians=0.63;
        view.pan=vec2(12.5,-37.25);
        assert!(!view.constrain_touch());
        assert_eq!(view.pan,vec2(12.5,-37.25));
        view.pan=vec2(10_000.,10_000.);
        assert!(view.constrain_touch());
        let stopped=view.pan;
        for _ in 0..200 { view.constrain_touch(); }
        assert!((view.pan-stopped).length()<0.005);
    }
    #[test]
    fn moving_pinch_keeps_anchor_in_rotated_mirrored_view() {
        let mut view = View::new([5760, 3240]);
        view.layout(Rect::from_min_size(pos2(45., 55.), vec2(1280., 700.)));
        for flip in [false, true] {
            view.mirror = flip;
            let p = pos2(708., 394.);
            let ink = view.document(p);
            let end = pos2(919., 623.);
            view.gesture(p, end, 0.7, 0.55);
            assert!(view.screen(ink).distance(end) < 0.002);
            assert!(view.document(end).distance(ink) < 0.01);
        }
    }
}
