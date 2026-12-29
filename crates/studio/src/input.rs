use crate::{
    Phase, Pointer, Source,
    desk::{Desk, slot},
};
use egui::{Key, Order, PointerButton, Pos2, pos2, vec2};
use mousedraw_canvas::{InkPoint, StrokeSpec, Tool, rgba8, sample};
use std::collections::BTreeMap;

#[derive(Default)]
pub struct Input {
    pub hover: Option<Pos2>,
    pub contact: Option<(Source, u64)>,
    pub last: Option<InkPoint>,
    pub pan_tool: bool,
    pub picker: bool,
    pub space: bool,
    pub pan: Option<(u64, Pos2)>,
    pub ui: Option<(Source, u64, PointerButton)>,
    fingers: BTreeMap<u64, Pos2>,
    first_down: u64,
    max_fingers: usize,
    motion: f32,
}
fn ui_button(p: Pointer) -> PointerButton {
    if p.buttons & 2 != 0 {
        PointerButton::Secondary
    } else if p.buttons & 4 != 0 {
        PointerButton::Middle
    } else {
        PointerButton::Primary
    }
}
impl Desk {
    pub fn in_canvas(&self, p: Pos2) -> bool {
        !self.close
            && self.view.rect.contains(p)
            && self
                .context
                .layer_id_at(p)
                .is_none_or(|l| l.order <= Order::Background)
    }
    pub fn shortcut(&mut self, ev: &egui::Event) -> bool {
        let egui::Event::Key {
            key,
            pressed,
            modifiers,
            repeat,
            ..
        } = ev
        else {
            return false;
        };
        if *key == Key::Space && !*pressed {
            self.input.space = false;
        }
        if self.context.wants_keyboard_input() || !*pressed {
            return false;
        }
        if *key == Key::Escape {
            if self.close {
                self.close = false;
            } else {
                self.editor.cancel();
                self.input = Input::default();
            }
            return true;
        }
        if self.editor.drawing() || self.close {
            return false;
        }
        let command = modifiers.command || modifiers.ctrl;
        if *repeat && !matches!(key, Key::OpenBracket | Key::CloseBracket) {
            return true;
        }
        match (*key, command) {
            (Key::Z, true) if !modifiers.shift => {
                self.editor.undo();
            }
            (Key::Z | Key::Y, true) => {
                self.editor.redo();
            }
            (Key::N, true) if modifiers.shift => {
                if let Err(msg) = self.editor.add_layer() {
                    self.message = msg;
                }
            }
            (Key::Num0, true) => self.view.fit(),
            (Key::Num1, true) => {
                let p = self.view.rect.center();
                self.view.gesture(p, p, 1. / self.ppp / self.view.zoom, 0.);
            }
            (Key::Space, false) => self.input.space = true,
            (Key::H, false) => {
                self.input.pan_tool = true;
                self.input.picker = false;
            }
            (Key::I, false) => {
                self.input.pan_tool = false;
                self.input.picker = true;
            }
            (Key::B, false) => self.select_tool(Tool::Brush),
            (Key::E, false) => self.select_tool(Tool::Eraser),
            (Key::R, false) => self.select_tool(Tool::Smudge),
            (Key::D, false) => self.color = [0, 0, 0],
            (Key::OpenBracket, false) => {
                self.brush_mut().size = (self.brush().size / 1.15).max(0.5)
            }
            (Key::CloseBracket, false) => {
                self.brush_mut().size = (self.brush().size * 1.15).min(2048.)
            }
            (Key::Tab, false) => self.panel = !self.panel,
            _ => return false,
        }
        true
    }
    fn send_ui_pointer(&mut self, p: Pointer, pos: Pos2) {
        let id = (p.source, p.id);
        if self.input.ui.is_some_and(|(s, i, _)| (s, i) != id) {
            return;
        }
        if p.phase == Phase::Leave {
            self.raw.events.push(egui::Event::PointerGone);
            return;
        }
        self.raw.events.push(egui::Event::PointerMoved(pos));
        if p.phase == Phase::Down {
            let button = ui_button(p);
            self.input.ui = Some((p.source, p.id, button));
            self.raw.events.push(egui::Event::PointerButton {
                pos,
                button,
                pressed: true,
                modifiers: self.raw.modifiers,
            });
        } else if matches!(p.phase, Phase::Up | Phase::Cancel)
            && let Some((_, _, button)) = self.input.ui.take()
        {
            let end = if p.phase == Phase::Cancel {
                pos2(-2000., -2000.)
            } else {
                pos
            };
            self.raw.events.push(egui::Event::PointerButton {
                pos: end,
                button,
                pressed: false,
                modifiers: self.raw.modifiers,
            });
            if p.source == Source::Finger || p.phase == Phase::Cancel {
                self.raw.events.push(egui::Event::PointerGone);
            }
        }
    }
    fn gesture(&mut self, p: Pointer, pos: Pos2) {
        let input = &mut self.input;
        match p.phase {
            Phase::Down => {
                if input.fingers.is_empty() {
                    input.first_down = p.time_us;
                    input.motion = 0.;
                    input.max_fingers = 0;
                }
                input.fingers.insert(p.id, pos);
                input.max_fingers = input.max_fingers.max(input.fingers.len());
            }
            Phase::Move => {
                let Some(old) = input.fingers.get(&p.id).copied() else {
                    return;
                };
                let other = input
                    .fingers
                    .iter()
                    .find(|(id, _)| **id != p.id)
                    .map(|(_, p)| *p);
                input.motion += old.distance(pos);
                if input.fingers.len() == 1 {
                    self.view.gesture(old, pos, 1., 0.);
                } else if let Some(q) = other
                    && input.fingers.len() == 2
                {
                    let a = old - q;
                    let b = pos - q;
                    if a.length() > 3. && b.length() > 3. {
                        self.view.gesture(
                            q + a * 0.5,
                            q + b * 0.5,
                            b.length() / a.length(),
                            b.angle() - a.angle(),
                        );
                    }
                }
                input.fingers.insert(p.id, pos);
            }
            Phase::Cancel => {
                input.fingers.clear();
                input.max_fingers = 0;
            }
            Phase::Up => {
                if input.fingers.remove(&p.id).is_some()
                    && input.fingers.is_empty()
                    && input.motion < 18.
                    && p.time_us.saturating_sub(input.first_down) < 300000
                {
                    match input.max_fingers {
                        2 => {
                            self.editor.undo();
                        }
                        3 => {
                            self.editor.redo();
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    fn point(&self, p: Pointer, pos: Pos2) -> InkPoint {
        let at = self.view.document(pos);
        let mut tilt = egui::emath::Rot2::from_angle(-self.view.radians) * vec2(p.tilt_x, p.tilt_y);
        let mut azimuth = p.azimuth - self.view.radians;
        if self.view.mirror {
            tilt.x = -tilt.x;
            azimuth = std::f32::consts::PI - azimuth;
        }
        let pressure = if matches!(p.source, Source::Mouse | Source::Finger) {
            1.
        } else if p.phase == Phase::Up && p.pressure <= 0. {
            self.input.last.map_or(0., |v| v.pressure)
        } else {
            p.pressure
        };
        InkPoint {
            x: at.x,
            y: at.y,
            pressure,
            tilt_x: tilt.x,
            tilt_y: tilt.y,
            azimuth,
            time_us: p.time_us,
        }
    }
    fn pick(&mut self, pos: Pos2) {
        if self.view.hit(pos) {
            let p = self.view.document(pos);
            let c = rgba8(sample(self.editor.doc(), p.x as u32, p.y as u32, true));
            self.color = [c[0], c[1], c[2]];
        }
    }
    pub fn pointer(&mut self, p: Pointer) {
        let pos = pos2(p.x, p.y) / self.ppp;
        if !pos.is_finite() {
            return;
        }
        let id = (p.source, p.id);
        let down = p.phase == Phase::Down;
        let release = matches!(p.phase, Phase::Up | Phase::Cancel);
        if let Some(active) = self.input.contact {
            if active != id {
                return;
            }
            if p.phase == Phase::Cancel {
                self.editor.cancel();
                self.input.contact = None;
                self.input.last = None;
                self.input.hover = None;
                return;
            }
            if matches!(p.phase, Phase::Move | Phase::Up) {
                let point = self.point(p, pos);
                self.editor.push(point);
                self.input.last = Some(point);
                self.input.hover = Some(pos);
            }
            if release {
                self.editor.end();
                self.input.contact = None;
                self.input.last = None;
            }
            return;
        }
        if let Some((i, prev)) = self.input.pan
            && i == p.id
        {
            if p.phase == Phase::Move {
                self.view.gesture(prev, pos, 1., 0.);
                self.input.pan = Some((i, pos));
            }
            if release {
                self.input.pan = None;
            }
            return;
        }
        if p.source == Source::Finger && self.input.fingers.contains_key(&p.id) {
            self.gesture(p, pos);
            return;
        }
        if self.input.ui.is_some() || !self.in_canvas(pos) {
            self.input.hover = None;
            self.send_ui_pointer(p, pos);
            return;
        }
        if p.source == Source::Finger && !self.finger_paint {
            self.gesture(p, pos);
            return;
        }
        if p.phase == Phase::Leave {
            self.input.hover = None;
            return;
        }
        self.input.hover = Some(pos);
        if !down {
            self.send_ui_pointer(p, pos);
            return;
        }
        self.input.fingers.clear();
        if self.input.pan_tool || self.input.space || p.buttons & 4 != 0 {
            self.input.pan = Some((p.id, pos));
            return;
        }
        if self.input.picker
            || self.raw.modifiers.alt
            || (p.source == Source::Mouse && p.buttons & 2 != 0)
        {
            self.pick(pos);
            return;
        }
        if !self.view.hit(pos) {
            self.input.pan = Some((p.id, pos));
            return;
        }
        self.message.clear();
        let tool = if p.source == Source::Eraser || p.buttons & (2 | 8) != 0 {
            Tool::Eraser
        } else {
            self.tool
        };
        self.seed = self.seed.wrapping_add(1);
        let brush = self.brushes[slot(tool)].clone();
        let spec = StrokeSpec {
            brush,
            tool,
            color: self.color16(),
            seed: self.seed,
        };
        if self.editor.begin(spec) {
            self.input.contact = Some(id);
            let point = self.point(p, pos);
            self.input.last = Some(point);
            self.editor.push(point);
            self.raw.events.push(egui::Event::PointerGone);
        } else {
            self.message = "当前图层隐藏、透明或已锁定".into();
        }
    }
}
