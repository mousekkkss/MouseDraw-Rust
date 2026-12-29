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
