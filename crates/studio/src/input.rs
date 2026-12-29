use crate::gesture::{Action, Barrel, Gesture};
use crate::{
    Phase, Pointer, Source,
    desk::{Desk, slot},
};
use egui::{Key, Order, PointerButton, Pos2, pos2, vec2};
use mousedraw_canvas::{InkPoint, StrokeSpec, Tool, rgba8, sample};

#[derive(Default)]
pub struct Input {
    pub hover: Option<Pos2>,
    pub last_pressure: f32,
    pub contact: Option<(Source, u64)>,
    pub last: Option<InkPoint>,
    pub pan_tool: bool,
    pub picker: bool,
    pub zoom_tool: bool,
    pub turn_tool: bool,
    pub resize: Option<(u64, Pos2, f32, f32)>,
    pub turn: Option<(u64, Pos2, f32, f32)>,
    pub space: bool,
    pub pan: Option<(u64, Pos2)>,
    pub ui: Option<(Source, u64, PointerButton)>,
    pub gesture: Gesture,
    pub spray: Option<(std::time::Instant, f32)>,
    pub finger_origin: Option<(Pointer, Pos2)>,
    pub sampling: Option<(Source, u64)>,
}
impl Input {
    pub fn clear_tools(&mut self) {
        self.zoom_tool = false;
        self.pan_tool = false;
        self.picker = false;
        self.turn_tool = false;
    }
    pub fn ink_tool(&self) -> bool {
        !self.pan_tool && !self.zoom_tool && !self.turn_tool && !self.picker
    }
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
            && !self.lan.open
            && !self.projects.modal()
            && !self.catalogue.studio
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
        if self.lan.open {
            if *pressed && *key == Key::Escape {
                self.lan.hide();
                return true;
            }
            return false;
        }
        if *pressed && *key == Key::Escape && (self.projects.new_dialog.is_some() || self.close) {
            self.projects.new_dialog = None;
            self.cancel_close();
            return true;
        }
        if self.context.wants_keyboard_input() || !*pressed || self.projects.modal() || self.close {
            return false;
        }
        if *key == Key::Escape && self.catalogue.studio && !self.catalogue.pen_open {
            return false;
        }
        if *key == Key::Escape {
            if self.catalogue.pen_open {
                self.catalogue.pen_open = false;
            } else if self.catalogue.studio {
                self.end_tryout();
                self.catalogue.studio = false;
            } else if self.brush_open {
                self.brush_open = false;
            } else if self.close {
                self.close = false;
            } else {
                self.paint.cancel(&mut self.editor);
                self.input = Input::default();
            }
            return true;
        }
        if self.input.contact.is_some() || self.close || self.catalogue.studio {
            return false;
        }
        let command = modifiers.command || modifiers.ctrl;
        if *repeat
            && !matches!(
                key,
                Key::OpenBracket
                    | Key::CloseBracket
                    | Key::Period
                    | Key::Comma
                    | Key::Plus
                    | Key::Equals
                    | Key::Minus
                    | Key::Z
                    | Key::Y
            )
        {
            return true;
        }
        match (*key, command) {
            (Key::N, true) if !modifiers.shift => self.new_project_dialog(),
            (Key::O, true) => self.file_picker(false),
            (Key::S, true) if modifiers.shift => self.project_copy(false, true),
            (Key::S, true) => self.save_project(),
            (Key::W, true) => self.prompt_close(false),
            (Key::Tab, true) => self.next_project(modifiers.shift),
            (Key::Z, true) if !modifiers.shift => {
                self.undo();
            }
            (Key::Z | Key::Y, true) => {
                self.redo();
            }
            (Key::N, true) if modifiers.shift => {
                if let Err(msg) = self.editor.add_layer() {
                    self.message = msg;
                }
            }
            (Key::Num0, true) if !modifiers.alt => self.view.fit(),
            (Key::Num1 | Key::Num0, true) => {
                let p = self.view.rect.center();
                self.view.gesture(p, p, 1. / self.ppp / self.view.zoom, 0.);
            }
            (Key::Space, false) => self.input.space = true,
            (Key::H, false) if modifiers.shift => self.view.mirror = !self.view.mirror,
            (Key::R, false) if modifiers.shift => {
                let p = self.view.rect.center();
                self.view.gesture(p, p, 1., -self.view.radians);
            }
            (Key::R, true) if !modifiers.shift => self.rulers = !self.rulers,
            (Key::Quote, true) if !modifiers.shift => self.grid = !self.grid,
            (Key::Equals | Key::Plus | Key::Minus, _) => {
                let p = self.view.rect.center();
                self.view
                    .gesture(p, p, if *key == Key::Minus { 0.8 } else { 1.25 }, 0.);
            }
            (Key::Period | Key::Comma, false) => {
                self.step_brush(if *key == Key::Period { 1 } else { -1 })
            }
            (Key::H, false) => {
                self.input.clear_tools();
                self.input.pan_tool = true;
                self.input.picker = false;
            }
            (Key::I, false) => {
                self.input.clear_tools();
                self.input.pan_tool = false;
                self.input.picker = true;
            }
            (Key::B, false) => self.select_tool(Tool::Brush),
            (Key::E, false) => self.select_tool(Tool::Eraser),
            (Key::R, false) => {
                self.input.clear_tools();
                self.input.turn_tool = true;
            }
            (Key::Z, false) => {
                self.input.clear_tools();
                self.input.zoom_tool = true;
            }
            (Key::D, false) => {
                self.color = [0; 3];
                self.background = [255; 3];
            }
            (Key::X, false) => std::mem::swap(&mut self.color, &mut self.background),
            (Key::OpenBracket | Key::CloseBracket, false) if modifiers.shift => {
                let delta = if *key == Key::OpenBracket {
                    -0.25
                } else {
                    0.25
                };
                self.brush_mut().hardness = (self.brush().hardness + delta).clamp(0., 1.);
            }
            (Key::OpenBracket, false) => {
                self.brush_mut().size = (self.brush().size * 0.87).floor().max(1.)
            }
            (Key::CloseBracket, false) => {
                self.brush_mut().size = (self.brush().size * 1.16).ceil().min(1200.)
            }
            (Key::Tab, false) if modifiers.shift => self.panel = !self.panel,
            (Key::Tab, false) => self.focus = !self.focus,
            (Key::F5, false) => self.catalogue.studio = true,
            (Key::F6, false) => self.dock.toggle_color_editor(),
            (Key::F7, false) => self.panel = !self.panel,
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
        if self.input.ui.is_some() || p.phase == Phase::Down {
            self.timing.control();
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
        self.timing.transform();
        match self
            .input
            .gesture
            .process(p, pos, &mut self.view, self.controls.hold_pick)
        {
            Action::Tap(2) if self.controls.tap_undo => self.undo(),
            Action::Tap(3) if self.controls.tap_redo => {
                self.redo();
            }
            Action::Tap(4) if self.controls.tap_focus => self.focus = !self.focus,
            Action::Pick(at) => self.pick(at),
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
        } else if p.pressure <= 0. || !p.pressure.is_finite() {
            self.input.last.map_or(0.005, |v| v.pressure)
        } else {
            self.controls.pressure(p.pressure)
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
    pub fn pick(&mut self, pos: Pos2) {
        if self.view.hit(pos) {
            let p = self.view.document(pos);
            let c = rgba8(sample(self.editor.doc(), p.x as u32, p.y as u32, true));
            self.color = [c[0], c[1], c[2]];
        }
    }
    pub fn pointer(&mut self, p: Pointer) {
        let received = std::time::Instant::now();
        if matches!(p.source, Source::Pen | Source::Eraser) && p.pressure.is_finite() {
            self.input.last_pressure = p.pressure;
        }
        let pos = pos2(p.x, p.y) / self.ppp;
        if !pos.is_finite() {
            return;
        }
        if self.input.ui.is_none() && self.tryout(p, pos) {
            return;
        }
        let id = (p.source, p.id);
        let down = p.phase == Phase::Down;
        let release = matches!(p.phase, Phase::Up | Phase::Cancel);
        if let Some((id, anchor, initial, hardness)) = self.input.resize {
            self.timing.control();
            if p.id != id {
                return;
            }
            let adjust = if p.phase == Phase::Cancel {
                egui::Vec2::ZERO
            } else {
                pos - anchor
            };
            let diameter = (initial + adjust.x * 2. / self.view.zoom)
                .round()
                .clamp(1., 1200.);
            let b = self.brush_mut();
            b.size = if p.phase == Phase::Cancel {
                initial
            } else {
                diameter
            };
            b.hardness = (hardness + adjust.y / 150.).clamp(0., 1.);
            if release {
                self.input.resize = None;
            }
            return;
        }
        if let Some((id, centre, start, base)) = self.input.turn {
            self.timing.transform();
            if p.id != id {
                return;
            }
            let mut target = base + (pos - centre).angle() - start;
            if self.raw.modifiers.shift {
                target = ((target.to_degrees() / 15.).round() * 15.).to_radians();
            }
            if p.phase == Phase::Cancel {
                target = base;
            }
            self.view
                .gesture(centre, centre, 1., target - self.view.radians);
            if release {
                self.input.turn = None;
            }
            return;
        }
        if self.input.sampling == Some(id) {
            if p.phase != Phase::Cancel {
                self.pick(pos);
            }
            if release {
                self.input.sampling = None;
            }
            return;
        }
        if let Some(active) = self.input.contact {
            if active != id {
                if down
                    && active.0 == Source::Finger
                    && matches!(p.source, Source::Finger | Source::Pen | Source::Eraser)
                {
                    self.paint.cancel(&mut self.editor);
                    self.timing.cancel();
                    self.input.contact = None;
                    self.input.last = None;
                    self.input.spray = None;
                    if p.source == Source::Finger {
                        if let Some((start, at)) = self.input.finger_origin.take() {
                            self.gesture(start, at);
                            if let Some(hover) = self.input.hover
                                && hover != at
                            {
                                self.gesture(
                                    Pointer {
                                        phase: Phase::Move,
                                        ..start
                                    },
                                    hover,
                                );
                            }
                        }
                        self.gesture(p, pos);
                    } else {
                        self.pointer(p);
                    }
                }
                return;
            }
            if p.phase == Phase::Cancel {
                self.timing.cancel();
                self.paint.cancel(&mut self.editor);
                self.input.contact = None;
                self.input.last = None;
                self.input.hover = None;
                return;
            }
            if matches!(p.phase, Phase::Move | Phase::Up) {
                if !release {
                    self.timing.moved(received);
                }
                let point = self.point(p, pos);
                if let Some((last, _)) = &mut self.input.spray {
                    *last = received;
                }
                if release {
                    self.paint.release_at(&mut self.editor, point, received);
                } else {
                    self.paint.point(&mut self.editor, point);
                    self.input.last = Some(point);
                }
                self.input.hover = Some(pos);
            }
            if release {
                self.timing.up();
                self.input.contact = None;
                self.input.last = None;
            }
            return;
        }
        if let Some((i, prev)) = self.input.pan
            && i == p.id
        {
            self.timing.transform();
            if p.phase == Phase::Move {
                self.view.gesture(prev, pos, 1., 0.);
                self.input.pan = Some((i, pos));
            }
            if release {
                self.input.pan = None;
            }
            return;
        }
        if p.source == Source::Finger && self.input.gesture.contains(p.id) {
            self.gesture(p, pos);
            return;
        }
        if self.input.ui.is_some() || !self.in_canvas(pos) {
            self.input.hover = None;
            self.send_ui_pointer(p, pos);
            return;
        }
        if p.source == Source::Finger && (!self.finger_paint || self.input.gesture.active()) {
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
        self.input.gesture = Gesture::default();
        if self.input.pan_tool || self.input.space || p.buttons & 4 != 0 {
            self.input.pan = Some((p.id, pos));
            return;
        }
        let side = p.source == Source::Pen && p.buttons & 2 != 0;
        if self.input.zoom_tool {
            self.view.gesture(
                pos,
                pos,
                if self.raw.modifiers.alt || p.buttons & 2 != 0 {
                    0.8
                } else {
                    1.25
                },
                0.,
            );
            return;
        }
        if self.input.turn_tool {
            let centre = self.view.rect.center();
            if p.buttons & 2 != 0 {
                self.view.gesture(centre, centre, 1., -self.view.radians);
            } else {
                self.input.turn = Some((p.id, centre, (pos - centre).angle(), self.view.radians));
            }
            return;
        }
        if self.raw.modifiers.alt
            && p.buttons & 2 != 0
            && p.source == Source::Mouse
            && self.input.ink_tool()
        {
            self.input.resize = Some((p.id, pos, self.brush().size, self.brush().hardness));
            return;
        }
        if side {
            match self.controls.barrel {
                Barrel::Undo => {
                    self.undo();
                    return;
                }
                Barrel::Ignore => return,
                Barrel::Recent => {
                    self.last_brush();
                    return;
                }
                _ => {}
            }
        }
        if self.input.picker
            || (side && self.controls.barrel == Barrel::Pick)
            || self.raw.modifiers.alt
            || (p.source == Source::Mouse && p.buttons & 2 != 0)
        {
            self.input.sampling = Some(id);
            self.pick(pos);
            return;
        }
        if !self.view.hit(pos) {
            self.input.pan = Some((p.id, pos));
            return;
        }
        self.message.clear();
        let tool = if p.source == Source::Eraser
            || p.buttons & 8 != 0
            || (side && self.controls.barrel == Barrel::Erase)
        {
            Tool::Eraser
        } else if side && self.controls.barrel == Barrel::Smudge {
            Tool::Smudge
        } else {
            self.tool
        };
        self.seed = self.seed.wrapping_add(1);
        let mut brush = self.brushes[slot(tool)].clone();
        brush.background = self.background.map(|v| u16::from(v) * 257);
        brush.document_per_pixel = 1. / (self.view.zoom * self.ppp);
        let spray = brush.airbrush_hz;
        let spec = StrokeSpec {
            brush,
            tool,
            color: self.color16(),
            seed: self.seed,
        };
        let point = self.point(p, pos);
        if self.paint.start(&mut self.editor, spec, point) {
            self.timing.begin(received);
            self.input.contact = Some(id);
            self.input.finger_origin = (p.source == Source::Finger).then_some((p, pos));
            self.input.spray = (spray > 0.).then_some((received, spray));
            self.input.last = Some(point);
            self.raw.events.push(egui::Event::PointerGone);
        } else {
            self.message = "当前图层隐藏、透明或已锁定".into();
        }
    }
    pub fn spray(&mut self) -> Option<std::time::Duration> {
        self.input.contact?;
        let (last, hz) = self.input.spray?;
        let period = std::time::Duration::from_secs_f32(1. / hz.clamp(0.1, 240.));
        let delta = last.elapsed();
        if delta >= period {
            let mut point = self.input.last?;
            point.time_us = point
                .time_us
                .saturating_add(delta.as_micros().min(1000000) as u64);
            self.paint.point(&mut self.editor, point);
            self.input.last = Some(point);
            self.input.spray = Some((std::time::Instant::now(), hz));
            Some(period)
        } else {
            Some(period - delta)
        }
    }
}
