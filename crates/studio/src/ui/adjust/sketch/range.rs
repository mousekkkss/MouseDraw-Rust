//! A vertical pan that starts on a slider must not change the setting.
//! Read real touch events before falling back to mouse-compatible events.
use super::*;
use egui::{TouchId, TouchPhase};

#[derive(Clone, Copy, PartialEq)]
enum Axis { Pending, Value, Scroll }

#[derive(Clone, Copy)]
pub(in crate::ui::adjust) struct Slide {
    key: Id,
    id: TouchId,
    start: Pos2,
    last: Pos2,
    bounds: Rect,
    offset: f32,
    initial: f32,
    axis: Axis,
}

#[derive(Clone, Copy)]
pub(super) struct Range {
    name: &'static str,
    unit: &'static str,
    min: f32,
    max: f32,
    step: f32,
}

impl Range {
    pub(super) fn new(name: &'static str, unit: &'static str, min: f32, max: f32, step: f32) -> Self {
        Self { name, unit, min, max, step }
    }

    fn fraction(self, value: f32) -> f32 {
        let t = ((value - self.min) / (self.max - self.min)).clamp(0., 1.);
        if self.unit == "px" { t.cbrt() } else { t }
    }
    fn value(self, track: Rect, x: f32, offset: f32) -> f32 {
        let x = if x <= track.left() || x >= track.right() { x } else { x - offset };
        let t = ((x - track.left()) / track.width().max(1.)).clamp(0., 1.);
        let u = if self.unit == "px" { t * t * t } else { t };
        let raw = self.min + u * (self.max - self.min);
        let scale = self.step.recip();
        ((raw * scale).round() / scale).clamp(self.min, self.max)
    }
    fn offset(self, track: Rect, value: f32, x: f32) -> f32 {
        let dx = x - (track.left() + track.width() * self.fraction(value));
        if dx.abs() < (track.width() * 0.18).min(16.) { dx } else { 0. }
    }

    pub(super) fn show(self, ui: &mut Ui, state: &mut Adjust, current: f32,
        calculator: bool, defer: bool) -> Option<f32>
    {
        let id = ui.make_persistent_id(("sketch-range", self.name));
        let r = row(ui, self.name, 58.);
        let track = cell(r.left(), r.top() + 26., r.width(), 32.);
        let line = track.shrink2(vec2(8., 0.));
        let visible = track.intersect(ui.clip_rect());
        let response = ui.interact(track, id, Sense::click_and_drag());
        let mut touch = state.slide.is_some_and(|p| p.key == id);
        let mut scroll = 0.;
        let mut displayed = current;
        let mut write = false;
        let blocked = !ui.is_enabled() || ui.memory(|m| m.any_popup_open());
        ui.input(|input| {
            if !input.focused || blocked {
                if touch { state.slide = None; }
                return;
            }
            for event in &input.events {
                let egui::Event::Touch { id: finger, pos, phase, .. } = *event else { continue; };
                if phase == TouchPhase::Start {
                    if !visible.contains(pos) { continue; }
                    state.slide = Some(Slide {
                        key: id, id: finger, start: pos, last: pos, bounds: line,
                        offset: self.offset(line, current, pos.x),
                        initial: current, axis: Axis::Pending,
                    });
                    touch = true;
                    continue;
                }
                let Some(mut p) = state.slide.filter(|s| s.key == id && s.id == finger) else { continue; };
                touch = true;
                if phase == TouchPhase::Cancel || !pos.is_finite() {
                    displayed = p.initial;
                    write = p.axis == Axis::Value && !defer;
                    state.slide = None;
                    continue;
                }
                let delta = pos - p.start;
                if p.axis == Axis::Pending && delta.x.abs().max(delta.y.abs()) >= 7. {
                    p.axis = if delta.x.abs() > 1.2 * delta.y.abs() { Axis::Value } else { Axis::Scroll };
                }
                let up = phase == TouchPhase::End;
                match p.axis {
                    Axis::Scroll => scroll += pos.y - p.last.y,
                    Axis::Value | Axis::Pending if up || p.axis == Axis::Value => {
                        let x = if p.axis == Axis::Pending { p.start.x } else { pos.x };
                        displayed = self.value(p.bounds, x, p.offset);
                        write = up || !defer;
                    }
                    _ => {}
                }
                p.last = pos;
                state.slide = (!up).then_some(p);
            }
        });
        if scroll != 0. { ui.scroll_with_delta(vec2(0., scroll)); }
        let finger = state.slide.filter(|s| s.key == id && s.axis == Axis::Value);
        if let Some(s) = finger { displayed = self.value(s.bounds, s.last.x, s.offset); }
        let down = !touch && !blocked && response.is_pointer_button_down_on();
        let finish = response.clicked() || response.drag_stopped();
        if !touch && !blocked && (down || finish)
            && let Some(pos) = response.interact_pointer_pos()
            && pos.is_finite() && (down || ui.ctx().screen_rect().contains(pos))
        {
            displayed = self.value(line, pos.x, 0.);
            write = finish || !defer;
        }

        let c = color(ui);
        let active = down || finger.is_some();
        let end = r.right() - if calculator { 33. } else { 0. };
        let number = cell(end - 76., r.top(), 76., 26.);
        label(ui, cell(r.left(), r.top(), (number.left() - r.left()).max(1.), 26.),
            self.name, 12.5, if active { c.accent } else { c.text });
        let mut numeric = ui.new_child(egui::UiBuilder::new().id_salt(id.with("number")).max_rect(number));
        if numeric.put(number, egui::DragValue::new(&mut displayed).range(self.min..=self.max)
            .clamp_existing_to_range(false)
            .speed(self.step).max_decimals(usize::from(self.step < 1.)).suffix(self.unit)).changed()
        {
            write = displayed.is_finite();
            displayed = if write { displayed.clamp(self.min, self.max) } else { current };
        }
        if calculator && c.icon(ui, cell(end + 2., r.top(), 31., 26.),
            "精确数值", Icon::Calculator, 15., false).clicked()
        {
            state.number = Some(decimal(displayed));
            state.fresh = true;
        }
        let center = pos2(line.left() + self.fraction(displayed) * line.width(), track.center().y);
        let p = ui.painter();
        p.hline(line.left()..=line.right(), center.y, Stroke::new(2., c.edge));
        p.hline(line.left()..=center.x, center.y, Stroke::new(2., c.text));
        p.circle_filled(center + vec2(0., 1.), 9., C::from_black_alpha(24));
        p.circle_filled(center, if active { 8.8 } else { 8. }, c.text);
        if active && visible.is_positive() {
            let text = format!("{}{}", decimal(displayed), self.unit);
            let w = (text.chars().count() as f32 * 7.6 + 14.).max(43.);
            let screen = ui.ctx().screen_rect().shrink(4.);
            let x = center.x.clamp(screen.left() + w * 0.5, (screen.right() - w * 0.5).max(screen.left() + w * 0.5));
            let y = if center.y - 83. > screen.top() { center.y - 60. } else { center.y + 60. };
            let bubble = Rect::from_center_size(pos2(x, y), vec2(w, 43.));
            let hint = ui.ctx().layer_painter(LayerId::new(Order::Tooltip, id.with("value")));
            hint.rect_filled(bubble, 21., c.text);
            hint.text(bubble.center(), egui::Align2::CENTER_CENTER, text,
                egui::FontId::proportional(12.), c.sheet);
        }
        if write && displayed != current {
            ui.ctx().request_repaint();
            Some(displayed)
        } else { None }
    }
}
