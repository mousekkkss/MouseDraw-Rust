use super::*;
use egui::{
    Painter,
    emath::Rot2,
    epaint::{Mesh, Vertex},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Panel,
    Loupe,
    Reference(usize),
}
#[derive(Default)]
pub(super) struct Gesture {
    target: Option<(Target, Rect)>,
    points: BTreeMap<u64, Pos2>,
    extra: BTreeSet<u64>,
    distance: f32,
    multi: bool,
    tap: Option<(u64, Target, Pos2)>,
}
impl Gesture {
    pub fn active(&self) -> bool {
        self.target.is_some()
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Zoom {
    pub factor: f32,
    pub offset: [f32; 2],
    pub rotation: f32,
    pub flipped: bool,
    pub repeat: Repeat,
    pub guide: bool,
    pub alpha: f32,
}
impl Default for Zoom {
    fn default() -> Self {
        Self {
            factor: 1.,
            offset: [0.; 2],
            rotation: 0.,
            flipped: false,
            repeat: Repeat::None,
            guide: true,
            alpha: 1.,
        }
    }
}
impl Zoom {
    pub fn valid(&self) -> bool {
        (0.03..=96.).contains(&self.factor)
            && self.offset.iter().all(|v| v.is_finite() && v.abs() < 1e6)
            && self.rotation.is_finite()
            && (0.05..=1.).contains(&self.alpha)
    }
    pub fn recenter(&mut self) {
        self.factor = 1.;
        self.offset = [0., 0.];
        self.rotation = 0.;
    }
    pub fn move_view(&mut self, rect: Rect, from: Pos2, to: Pos2, scale: f32, turn: f32) {
        if !from.is_finite()
            || !to.is_finite()
            || !scale.is_finite()
            || !turn.is_finite()
            || scale <= 0.
        {
            return;
        }
        let delta = from - rect.center() - Vec2::from(self.offset);
        let next = (self.factor * scale).clamp(0.04, 64.);
        let pan = to - rect.center() - Rot2::from_angle(turn) * delta * (next / self.factor);
        self.factor = next;
        self.rotation = (self.rotation + turn + std::f32::consts::PI)
            .rem_euclid(std::f32::consts::TAU)
            - std::f32::consts::PI;
        self.offset = pan
            .clamp(vec2(-200_000., -200_000.), vec2(200_000., 200_000.))
            .into();
    }
    fn draw_size(&self, rect: Rect, raw: Vec2) -> Vec2 {
        let fit = (rect.width() / raw.x).min(rect.height() / raw.y);
        let min = if self.repeat == Repeat::None {
            0.
        } else {
            rect.width().max(rect.height()) / raw.x.min(raw.y) / 18.
        };
        raw * (fit * self.factor).max(min)
    }
    fn coordinates(&self, rect: Rect, raw: Vec2, p: Pos2) -> Pos2 {
        let delta =
            Rot2::from_angle(-self.rotation) * (p - rect.center() - Vec2::from(self.offset));
        let size = self.draw_size(rect, raw);
        pos2(delta.x / size.x + 0.5, delta.y / size.y + 0.5)
    }
    fn flip(&self, x: i32, y: i32) -> [bool; 2] {
        let twist = self.repeat == Repeat::Rotate && (x + y).rem_euclid(2) != 0;
        [
            self.flipped ^ (twist || self.repeat == Repeat::Mirror && x % 2 != 0),
            twist || self.repeat == Repeat::Mirror && y % 2 != 0,
        ]
    }
    pub fn uv(&self, rect: Rect, raw: Vec2, p: Pos2) -> Option<Pos2> {
        let pt = self.coordinates(rect, raw, p);
        if !pt.is_finite() {
            return None;
        }
        let (x, y) = (pt.x.floor() as i32, pt.y.floor() as i32);
        if self.repeat == Repeat::None && (x != 0 || y != 0) {
            return None;
        }
        let [fx, fy] = self.flip(x, y);
        let uv = pos2(pt.x - x as f32, pt.y - y as f32);
        Some(
            pos2(
                if fx { 1. - uv.x } else { uv.x },
                if fy { 1. - uv.y } else { uv.y },
            )
            .min(pos2(0.9999999, 0.9999999)),
        )
    }
    pub fn original_region(&self, rect: Rect, raw: Vec2) -> Option<[u32; 4]> {
        if self.repeat != Repeat::None || !rect.is_positive() {
            return None;
        }
        let mut area = Rect::NOTHING;
        for point in [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ] {
            let mut uv = self.coordinates(rect, raw, point);
            if self.flipped {
                uv.x = 1. - uv.x;
            }
            area.extend_with(pos2(uv.x * raw.x, uv.y * raw.y));
        }
        area = area.intersect(Rect::from_min_size(Pos2::ZERO, raw));
        if !area.is_positive() || !area.is_finite() {
            return None;
        }
        let before = |n: f32| n as u32 / 128 * 128;
        let after = |n: f32, cap: f32| ((n.ceil() as u32).div_ceil(128) * 128).min(cap as u32);
        Some([
            before(area.left()),
            before(area.top()),
            after(area.right(), raw.x),
            after(area.bottom(), raw.y),
        ])
    }
    fn paint_region(
        &self,
        painter: &Painter,
        rect: Rect,
        raw: Vec2,
        window: [u32; 4],
        image: &cache::Visual,
    ) {
        let [x, y, r, b] = window.map(|n| n as f32);
        let center = rect.center() + Vec2::from(self.offset);
        let size = self.draw_size(rect, raw);
        let rotation = Rot2::from_angle(self.rotation);
        let mut mesh = Mesh::with_texture(image.texture.id());
        for [u, v] in [[0., 0.], [1., 0.], [1., 1.], [0., 1.]] {
            let a = (x + (r - x) * u) / raw.x - 0.5;
            let d = (y + (b - y) * v) / raw.y - 0.5;
            let pos = center
                + rotation
                    * vec2(
                        if self.flipped {
                            -a * size.x
                        } else {
                            a * size.x
                        },
                        d * size.y,
                    );
            mesh.vertices.push(Vertex {
                pos,
                uv: pos2(u, v),
                color: C::WHITE,
            });
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter
            .with_clip_rect(painter.clip_rect().intersect(rect))
            .add(mesh);
    }
    pub fn paint(&self, painter: &Painter, rect: Rect, raw: Vec2, visual: &cache::Visual) {
        if !rect.is_positive() || !rect.is_finite() || raw.x <= 0. || raw.y <= 0. {
            return;
        }
        let clipped = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
        let mut from = [0, 0];
        let mut end = [0, 0];
        if self.repeat != Repeat::None {
            let corners = [
                rect.left_top(),
                rect.right_top(),
                rect.right_bottom(),
                rect.left_bottom(),
            ];
            let mut range = Rect::NOTHING;
            for p in corners {
                range.extend_with(self.coordinates(rect, raw, p));
            }
            from = [range.min.x.floor() as i32, range.min.y.floor() as i32];
            end = [range.max.x.floor() as i32, range.max.y.floor() as i32];
        }
        let mut mesh = Mesh::with_texture(visual.texture.id());
        let size = self.draw_size(rect, raw);
        let orientation = Rot2::from_angle(self.rotation);
        let center = rect.center() + Vec2::from(self.offset);
        let tint = C::WHITE.gamma_multiply(self.alpha.clamp(0., 1.));
        let corners = [[0., 0.], [1., 0.], [1., 1.], [0., 1.]];
        let corner =
            |x: f32, y: f32| center + orientation * vec2((x - 0.5) * size.x, (y - 0.5) * size.y);
        for j in from[1]..=end[1].min(from[1].saturating_add(32)) {
            for i in from[0]..=end[0].min(from[0].saturating_add(32)) {
                let [fx, fy] = self.flip(i, j);
                let start = mesh.vertices.len() as u32;
                for [x, y] in corners {
                    let pos = corner(x + i as f32, y + j as f32);
                    let uv = pos2(if fx { 1. - x } else { x }, if fy { 1. - y } else { y });
                    mesh.vertices.push(Vertex {
                        pos,
                        uv,
                        color: tint,
                    });
                }
                mesh.add_triangle(start, start + 1, start + 2);
                mesh.add_triangle(start, start + 2, start + 3);
            }
        }
        clipped.add(mesh);
        if self.guide && self.repeat != Repeat::None {
            let points = corners.map(|[x, y]| corner(x, y));
            for i in 0..4 {
                let segment = [points[i], points[(i + 1) % 4]];
                clipped.line_segment(segment, Stroke::new(2.5, C::BLACK.gamma_multiply(0.56)));
                clipped.line_segment(segment, Stroke::new(1., C::WHITE));
            }
        }
    }
}

pub(super) fn backdrop(ui: &Ui, rect: Rect, style: Surface) {
    paint_backdrop(ui, rect, style, false);
}
pub(super) fn material_backdrop(
    ui: &Ui, rect: Rect, style: Surface, card: &Card, preview: Option<&cache::Visual>,
) {
    let bright = if card.origin == Origin::Brush {
        preview.is_some_and(|v| v.light_ink)
    } else {
        card.meta.preview_dark
    };
    paint_backdrop(ui, rect, style, bright);
}
fn paint_backdrop(ui: &Ui, rect: Rect, style: Surface, bright_ink: bool) {
    // A dark workbench still needs a light ground under transparent ink.
    // Bright, translucent source pixels carry their own preview hint.
    let shade = match style {
        Surface::Checks if bright_ink => C::from_rgb(102, 97, 107),
        Surface::Checks => C::from_rgb(242, 241, 239),
        Surface::Light => C::WHITE,
        Surface::Gray => C::from_rgb(166, 168, 173),
        Surface::Dark => C::from_rgb(56, 58, 64),
    };
    let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    p.rect_filled(rect, 4., shade);
    if style != Surface::Checks || bright_ink || !rect.is_positive() {
        return;
    }
    let size = 8f32.max(rect.width().max(rect.height()) / 52.);
    let mut mesh = Mesh::default();
    for row in 0..(rect.height() / size).ceil() as i32 {
        for col in (row % 2..(rect.width() / size).ceil() as i32).step_by(2) {
            let at = rect.min + vec2(col as f32, row as f32) * size;
            mesh.add_colored_rect(
                Rect::from_min_size(at, Vec2::splat(size)),
                C::from_rgb(231, 230, 228),
            );
        }
    }
    p.add(mesh);
}
pub(super) fn raw(card: &Card) -> Vec2 {
    vec2(card.meta.width as f32, card.meta.height as f32)
}

impl Shelf {
    pub fn cancel_gesture(&mut self) {
        self.gesture = Gesture::default();
        self.dragging.cancel();
    }
    fn zoom_at(&mut self, target: Target) -> Option<&mut Zoom> {
        match target {
            Target::Panel | Target::Loupe => Some(&mut self.zoom),
            Target::Reference(i) => self.prefs.refs.get_mut(i).map(|r| &mut r.zoom),
        }
    }
    fn sample_material(&mut self, target: Target, rect: Rect, at: Pos2) -> Option<[u8; 3]> {
        let (n, zoom, size) = match target {
            Target::Reference(i) => {
                let pin = self.prefs.refs.get(i)?;
                let side = self
                    .cache
                    .reference_size(i == self.current_ref, self.prefs.refs.len());
                (*self.results.by_id.get(&pin.id)?, pin.zoom.clone(), side)
            }
            _ => (
                self.selected()?,
                self.zoom.clone(),
                if target == Target::Panel { 960 } else { 2560 },
            ),
        };
        let source = &self.cards[n];
        let visual = self.cache.request(None, source, size)?;
        let uv = zoom.uv(rect, visual.display_size(source), at)?;
        if target == Target::Loupe
            && let Some(color) = self.cache.pick(source, uv)
        {
            return Some(color);
        }
        visual.color(uv)
    }
    pub fn finger(&mut self, p: Pointer, pos: Pos2) -> bool {
        if p.source != Source::Finger || !pos.is_finite() {
            return false;
        }
        let id = p.id;
        let end = matches!(p.phase, Phase::Up | Phase::Leave | Phase::Cancel);
        if p.phase == Phase::Down {
            self.gesture.extra.remove(&id);
            if self.gesture.points.contains_key(&id) {
                return true;
            }
            // Only the first two contacts define the transform. A third
            // finger stays outside the pair even if its pointer id sorts
            // first or one of the original fingers is subsequently lifted.
            if self.gesture.points.len() >= 2 {
                self.gesture.extra.insert(id);
                return true;
            }
            if self.gesture.target.is_none() {
                if self.board_control.is_some_and(|r| r.contains(pos)) {
                    return false;
                }
                let Some(&(target, rect)) = self
                    .viewports
                    .iter()
                    .rev()
                    .find(|(_, rect)| rect.contains(pos))
                else {
                    return false;
                };
                if matches!(target, Target::Reference(_))
                    && pos.x > rect.max.x - 25.
                    && pos.y > rect.max.y - 25.
                {
                    return false;
                }
                if self.form.is_some() || (self.open && matches!(target, Target::Reference(_))) {
                    return false;
                }
                self.gesture.target = Some((target, rect));
                self.gesture.distance = 0.;
                self.gesture.multi = false;
                if let Target::Reference(i) = target {
                    self.current_ref = i;
                    self.board_tools = true;
                }
            } else {
                self.gesture.multi = true;
                self.gesture.tap = None;
            }
            self.gesture.points.insert(id, pos);
            return true;
        }
        if self.gesture.extra.contains(&id) {
            if end {
                self.gesture.extra.remove(&id);
            }
            return true;
        }
        let Some(&previous) = self.gesture.points.get(&id) else {
            return false;
        };
        let Some((target, rect)) = self.gesture.target else {
            return false;
        };
        // Short drags can be delivered as DOWN then UP alone. The UP belongs
        // to the old pair until its last delta has been consumed exactly once.
        // A cancelled or leaving contact never contributes a synthetic delta.
        if matches!(p.phase, Phase::Move | Phase::Up) && previous != pos {
            self.gesture.distance += previous.distance(pos);
            if let Some((_, &anchor)) = self.gesture.points.iter().find(|(other, _)| **other != id)
            {
                let a = previous - anchor;
                let b = pos - anchor;
                if a.length() > 4.
                    && b.length() > 4.
                    && let Some(zoom) = self.zoom_at(target)
                {
                    zoom.move_view(
                        rect,
                        anchor + a * 0.5,
                        anchor + b * 0.5,
                        b.length() / a.length(),
                        b.angle() - a.angle(),
                    );
                }
            } else if !self.pick {
                if let Target::Reference(i) = target {
                    self.shift_reference(i, pos - previous);
                } else if let Some(zoom) = self.zoom_at(target) {
                    zoom.move_view(rect, previous, pos, 1., 0.);
                }
            }
            self.gesture.points.insert(id, pos);
            if matches!(target, Target::Reference(_)) {
                self.reference_changed = true;
            }
        }
        if end {
            self.gesture.points.remove(&id);
            if self.gesture.points.is_empty() {
                if p.phase != Phase::Up || self.gesture.multi || self.pick || self.gesture.distance >= 8. {
                    self.gesture.tap = None;
                }
                if p.phase == Phase::Up && !self.gesture.multi {
                    if self.pick {
                        if let Some(rgb) = self.sample_material(target, rect, pos) {
                            self.target(Action::Pick(rgb));
                        }
                    } else if self.gesture.distance < 8. {
                        let repeat = self.gesture.tap.is_some_and(|(time, t, q)| {
                            t == target
                                && q.distance(pos) < 24.
                                && p.time_us.saturating_sub(time) < 350_000
                        });
                        if repeat && let Some(z) = self.zoom_at(target) {
                            z.recenter();
                            self.reference_changed = true;
                        }
                        self.gesture.tap = (!repeat).then_some((p.time_us, target, pos));
                    }
                }
                self.gesture.target = None;
            }
        }
        true
    }
    pub(super) fn image_stage(&mut self, ui: &mut Ui, rect: Rect, index: usize, target: Target) {
        let card = &self.cards[index];
        let size = if target == Target::Loupe { 2560 } else { 960 };
        let visual = self.cache.show(ui.ctx(), card, size);
        let response = ui.interact(rect, ui.id().with("image-stage"), Sense::click_and_drag());
        material_backdrop(ui, rect, self.prefs.surface, card, visual.as_ref());
        if self.form.is_none() && (!self.loupe || target == Target::Loupe) {
            self.viewports.push((target, rect));
        }
        if response.hovered()
            && let Some(pos) = response.hover_pos()
        {
            let wheel = ui.input(|i| i.raw_scroll_delta.y);
            if wheel != 0. {
                ui.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
                self.zoom
                    .move_view(rect, pos, pos, (wheel * 0.003).exp(), 0.);
            }
        }
        if response.dragged() && !self.pick {
            self.zoom.move_view(
                rect,
                rect.center(),
                rect.center() + response.drag_delta(),
                1.,
                0.,
            );
        }
        if crate::widgets::double(&response) {
            self.zoom.recenter();
        }
        if let Some(v) = visual {
            let raw = v.display_size(card);
            let [w, h] = v.pixels.size;
            let draw = self.zoom.draw_size(rect, raw) * ui.ctx().pixels_per_point();
            if target == Target::Loupe
                && !v.thumbnail
                && card.origin != Origin::Brush
                && (draw.x > w as f32 * 1.08 || draw.y > h as f32 * 1.08)
                && ((w as f32) < raw.x || (h as f32) < raw.y)
                && let Some(window) = self.zoom.original_region(rect, raw)
                && let Some(detail) = self.cache.detail(ui.ctx(), card, window)
            {
                self.zoom
                    .paint_region(ui.painter(), rect, raw, window, &detail);
            } else {
                self.zoom.paint(ui.painter(), rect, raw, &v);
            }
            if self.pick
                && let Some(pos) = response.interact_pointer_pos()
                && let Some(uv) = self.zoom.uv(rect, raw, pos)
                && let Some(rgb) = self.cache.pick(card, uv).or_else(|| v.color(uv))
                && (response.clicked() || response.dragged())
            {
                self.target(Action::Pick(rgb));
            }
        } else {
            let text = self.cache.failure(card, size).unwrap_or("正在载入原图…");
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                text,
                FontId::proportional(12.),
                color(ui).sub,
            );
        }
    }
}
