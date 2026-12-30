use crate::gesture::{Action, Barrel, Gesture};
use crate::{
    Phase, Pointer, Source,
    desk::{Desk, slot},
};
use egui::{Key, Order, PointerButton, Pos2, pos2, vec2};
use mousedraw_canvas::{InkPoint, StrokeSpec, Tool};
mod rulers;
mod finger;
mod edge;

#[derive(Default)]
pub struct Input {
    pub trace: Option<mousedraw_rulers::Trace>,
    pub ruler_drag: Option<(Source,u64)>,
    pub palette_packets: Vec<Pointer>,
    pub pick_feedback: Option<(Pos2, [u8; 3], [u8; 3])>,
    pub swatch: Option<crate::shell::pickup::Capture>,
    pub hovering_pen: bool,
    pub hover: Option<Pos2>,
    pub last_pressure: f32,
    pub contact: Option<(Source, u64)>,
    pub last: Option<InkPoint>,
    pub pan_tool: bool,
    pub picker: bool,
    pub extra: Option<u16>,
    pub pick_background: bool,
    pub zoom_tool: bool,
    pub turn_tool: bool,
    pub resize: Option<(u64, Pos2, f32, f32)>,
    pub turn: Option<(u64, Pos2, f32, f32)>,
    pub space: bool,
    pub pan: Option<(u64, Pos2)>,
    pub ui: Option<(Source, u64, PointerButton)>,
    pub gesture: Gesture,
    pub(crate) finger_hold: Option<finger::Hold>,
    pub(crate) edge: Option<edge::Edge>,
    pub spray: Option<(std::time::Instant, f32)>,
    pub finger_origin: Option<(Pointer, Pos2)>,
    pub(crate) finger_moved: bool,
    pub sampling: Option<(Source, u64)>,
}
impl Input {
    pub fn clear_tools(&mut self) {
        self.cancel_finger_hold();
        self.edge = None;
        self.extra=None;
        self.zoom_tool = false;
        self.pan_tool = false;
        self.picker = false;
        self.pick_background = false;
        self.turn_tool = false;
    }
    pub fn ink_tool(&self) -> bool {
        !self.pan_tool && !self.zoom_tool && !self.turn_tool && !self.picker && matches!(self.extra,None|Some(385|386))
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
            && !self.shell.tray.open()
            && !self.ai.blocks(p)
            && !self.creative_blocked(p)
            && !self.lan.open
            && !self.filters.modal()
            && !self.edits.modal()
            && !self.selections.modal()
            && !self.interchange.modal()
            && !self.typography.modal()
            && !self.geometry.modal()
            && !self.paths.modal()
            && !self.aids.modal()
            && !self.retouch.modal()
            && !self.history_tools.modal()
            && !self.scaling.modal()
            && !self.patterns.modal()
            && !self.gradient.modal()
            && !self.styles.modal()
            && !self.bucket.modal()
            && !self.actions.modal()
            && !self.measures.modal()
            && !self.gallery.open
            && !self.shell.settings
            && self.shell.action_dialog.is_none()
            && !self.shell.adjust.modal()
            && !self.shortcuts.modal()
            && !self.materials.modal()
            && !self.projects.modal()
            && !self.catalogue.studio
            && !self.catalogue.pen_open
            && self.view.rect.contains(p)
            && self
                .context
                .layer_id_at(p)
                .is_none_or(|l| l.order <= Order::Background)
    }
    pub fn shortcut(&mut self, ev: &egui::Event) -> bool {
        let egui::Event::Key {
            key,
            pressed: true,
            modifiers,
            repeat,
            ..
        } = ev
        else {
            return false;
        };
        if self.ime.active() || (matches!(*key, Key::Space | Key::Enter | Key::Tab
            | Key::ArrowLeft | Key::ArrowRight | Key::ArrowUp | Key::ArrowDown)
            && self.context.wants_keyboard_input()) {
            return false;
        }
        if self.shell.tray.open()&&*key==Key::Escape&&!*repeat{
            self.shell.tray.close();
            return true;
        }
        if self.ai_key(*key,*modifiers,*repeat){return true;}
        if self.ai.modal(){return false;}
        if self.repeat.active(){
            if *key==Key::Escape&&!*repeat{return self.repeat_cancel();}
            if *key==Key::Enter&&!*repeat{return self.repeat_accept();}
            return false;
        }
        if self.creative_filling()&&*key==Key::Enter&&!*repeat{return self.creative_fill_close(true);}
        if *key == Key::Escape && !*repeat {
            if self.abort_finger_hold() { return true; }
            if self.creative_cancel()||self.drafting_cancel()||self.cancel_ruler_drag(){return true;}
            if self.cancel_edit() || self.typography_back() || self.cancel_filter() || self.interchange_back(){return true;}
            if self.bucket_cancel()||self.style_cancel()||self.pattern_cancel()||self.gradient_cancel()||self.scale_cancel()||self.history_back()||self.measure_cancel()||self.retouch_cancel()||self.guides_cancel()||self.geometry_cancel()||self.paths_cancel(){return true;}
            if self.selections.modal()&&self.selection_cancel(){return true;}
            if self.escape_side_palette(){return true;}
            if self.input.contact.is_none()&&self.actions_cancel(){return true;}
            if self.cancel_adjust() || self.cancel_swatch() || self.cancel_layer_drag() || self.shortcut_back() {
                return true;
            }
            if self.lan.open {
                self.lan.hide();
            } else if self.projects.new_dialog.take().is_some() || self.close {
                self.cancel_close();
            } else if self.catalogue.pen_open {
                self.catalogue.pen_open = false;
            } else if self.catalogue.studio {
                return false;
            } else if self.brush_open {
                self.brush_open = false;
            } else if self.shell.dismiss() || self.materials.back() || self.gallery_back() {
                self.context.request_repaint();
            } else if self.input.contact.is_some() {
                self.paint.cancel(&mut self.editor);
                self.timing.cancel();
                self.input = Input::default();
            } else if self.selection_cancel()||self.end_layer_view(){
                self.context.request_repaint();
            } else if self.focus {
                self.focus = false;
            } else if self.shell.fullscreen {
                self.fullscreen();
            } else {
                return false;
            }
            return true;
        }
        if self.close
            || self.filters.modal()
            || self.edits.modal()
            || self.selections.modal()
            || self.interchange.modal()
            || self.typography.modal()
            || self.geometry.modal()
            || self.paths.modal()
            || self.aids.modal()
            || self.retouch.modal()
            || self.history_tools.modal()
            || self.scaling.modal()
            || self.patterns.modal()
            || self.gradient.modal()
            || self.styles.modal()
            || self.bucket.modal()
            || self.actions.modal()
            || self.measures.modal()
            || self.lan.open
            || self.shell.settings
            || self.materials.modal()
            || self.shortcuts.modal()
            || self.projects.modal()
            || self.input.swatch.is_some()
        {
            return false;
        }
        if self.gallery.open {
            if self.gallery_key(*key, *modifiers) {
                return true;
            }
            if self.gallery.modal() {
                return false;
            }
            if (modifiers.ctrl || modifiers.command) && !*repeat {
                match key {
                    Key::N => self.new_project_dialog(),
                    Key::O => self.file_picker(false),
                    _ => return false,
                }
                return true;
            }
            return false;
        }
        if self.input.contact.is_some() || self.catalogue.studio || self.catalogue.pen_open {
            return false;
        }
        if *key==Key::Enter && !*repeat && (self.transform_accept()||self.paths_enter()||self.selection_enter()){return true;}
        if self.measure_key(*key,*modifiers){return true;}
        if *key == Key::F8 && !*repeat {
            self.materials.open = true;
            return true;
        }
        false
    }
    fn send_ui_pointer(&mut self, p: Pointer, pos: Pos2) {
        let id = (p.source, p.id);
        if self.input.ui.is_some_and(|(s, i, _)| (s, i) != id) {
            return;
        }
        if p.source == Source::Finger && (self.input.ui.is_some() || p.phase == Phase::Down)
            && let Some(touch) = crate::gesture::ui_touch(p.id, p.phase, pos)
        {
            // Keep mouse-compatible pointer events for ordinary buttons. Only a
            // touch captured by UI may drive egui's direct manipulation state.
            self.raw.events.push(touch);
        }
        if (self.shell.palette || self.filters.paints_mask() || self.retouch.paints_planes() || self.bucket.modal())
            && (self.input.ui.is_some() || p.phase == Phase::Down)
            && p.phase != Phase::Hover
        {
            self.input.palette_packets.push(p);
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
                // egui decides whether this was a click from PointerMoved,
                // before considering the coordinates on the release event.
                self.raw.events.push(egui::Event::PointerMoved(pos2(-2000., -2000.)));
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
    pub(crate) fn gesture(&mut self, p: Pointer, pos: Pos2) {
        if p.phase == Phase::Down {
            self.input.gesture.prepare(self.controls.profile);
        }
        let allow_pick = p.phase == Phase::Down && self.controls.hold_pick
            && (self.controls.profile == crate::gesture::Profile::Auto || self.touch_can_sample());
        self.timing.transform();
        match self
            .input
            .gesture
            .process(p, pos, &mut self.view, allow_pick)
        {
            Action::Tap(2) if self.controls.tap_undo => self.undo(),
            Action::Tap(3) if self.controls.tap_redo => {
                self.redo();
            }
            Action::Tap(4) if self.controls.tap_focus => self.focus = !self.focus,
            Action::Pick(at) if self.controls.profile == crate::gesture::Profile::Auto
                || self.in_canvas(at) => self.pick(at),
            _ => {}
        }
        if !self.input.gesture.sampling() {
            self.input.pick_feedback = None;
        }
    }
    pub(crate) fn point(&self, p: Pointer, pos: Pos2) -> InkPoint {
        let at = self.view.document(pos);
        let mut tilt = egui::emath::Rot2::from_angle(-self.view.radians) * vec2(p.tilt_x, p.tilt_y);
        let mut azimuth = p.azimuth - self.view.radians;
        if self.view.mirror {
            tilt.x = -tilt.x;
            azimuth = std::f32::consts::PI - azimuth;
        }
        let pressure = if !self.controls.pressure_enabled || matches!(p.source, Source::Mouse | Source::Finger) {
            1.
        } else if p.pressure <= 0. || !p.pressure.is_finite() {
            self.input.trace.as_ref().map(|t|t.latest_pressure())
                .unwrap_or_else(||self.input.last.map_or(0.005, |v| v.pressure))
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
        if let Some(rgb) = self.sample_color(pos) {
            let background = self.input.picker && self.input.pick_background;
            let old = self.input.pick_feedback.map_or(
                if background {
                    self.background
                } else {
                    self.color
                },
                |t| t.1,
            );
            self.input.pick_feedback = Some((pos, old, rgb));
            self.input.hover = None;
            if background {
                self.background = rgb;
                return;
            }
            self.color = rgb;
            self.shell.transparent = false;
        } else {
            self.input.pick_feedback = None;
        }
    }
    pub fn pointer(&mut self, p: Pointer) {
        let received = std::time::Instant::now();
        if matches!(p.source, Source::Pen | Source::Eraser) && p.pressure.is_finite() {
            self.input.last_pressure = p.pressure;
        }
        let pos = pos2(p.x, p.y) / self.ppp;
        if self.input.edge.is_some() && self.input.contact == Some((p.source, p.id))
            && (p.phase != Phase::Move || !pos.is_finite())
        {
            self.input.edge = None;
        }
        if self.drafting.captured(){self.drafting_move(p,pos);return;}
        if !pos.is_finite() {
            if matches!(p.phase, Phase::Up | Phase::Cancel) {
                self.abandon_invalid_finger(p);
                if self.input.sampling == Some((p.source,p.id)) {
                    self.input.sampling = None;
                    self.input.pick_feedback = None;
                }
            }
            if self.input.ruler_drag==Some((p.source,p.id))&&matches!(p.phase,Phase::Cancel|Phase::Up){
                self.cancel_ruler_drag();
            }
            return;
        }
        if self.input.ruler_drag.is_some(){self.move_ruler(p,pos);return;}
        // Android rejects these contacts in PointerBatch. Other platforms
        // can dispatch overlapping finger packets during a barrel sample.
        if p.source == Source::Finger && matches!(self.input.sampling,Some((Source::Pen | Source::Eraser,_))) {
            return;
        }
        if self.input.finger_hold.is_some() && self.track_finger(p, pos) { return; }
        if p.phase == Phase::Down && self.input.ui.is_none() && self.input.contact.is_none() {
            self.editor_press(pos);
        }
        if self.input.contact.is_none()&&self.ai_pointer(p,pos){return;}
        if self.input.contact.is_none()&&self.ai.modal(){self.send_ui_pointer(p,pos);return;}
        if self.repeat.active(){
            if !self.repeat_pointer(p,pos){self.send_ui_pointer(p,pos);}
            return;
        }
        if self.measure_captured()&&self.measure_pointer(p,pos){return;}
        if self.bucket.captured()&&self.bucket_pointer(p,pos){return;}
        if self.gradient.captured()&&self.gradient_pointer(p,pos){return;}
        if self.retouch_captured()&&self.retouch_pointer(p,pos){return;}
        if self.guides_captured()&&self.guides_pointer(p,pos){return;}
        if self.geometry.captured()&&self.geometry_pointer(p,pos){return;}
        if self.paths_captured()&&self.paths_pointer(p,pos){return;}
        if self.selection_captured() && self.selection_pointer(p,pos){return;}
        if self.geometry.page_open(){
            if !self.page_pointer(p,pos){self.send_ui_pointer(p,pos);}
            return;
        }
        if self.gradient.modal()&&self.gradient_touch(p,pos){return;}
        if self.typography.modal(){
            self.typography.pointer(p,self.ppp);
            self.send_ui_pointer(p,pos);
            return;
        }
        if self.interchange.modal(){
            self.interchange.pointer(p,self.ppp);
            self.send_ui_pointer(p,pos);
            return;
        }
        if self.touch_layer_pointer(p,pos){return;}
        if self.shell.adjust.dragging() {
            self.adjust_pointer(p, pos);
            return;
        }
        if self.swatch_pointer(p, pos) || self.adjust_pointer(p, pos) {
            return;
        }
        if self.input.contact.is_none() || self.input.contact == Some((p.source, p.id)) {
            self.input.hovering_pen =
                matches!(p.source, Source::Pen | Source::Eraser) && p.phase == Phase::Hover;
        }
        if self.input.contact.is_none()
            && self.input.ui.is_none()
            && !self.shortcuts.modal()
            && !self.shell.settings
            && !self.projects.modal()
            && !self.lan.open
            && !self.close
            && self.materials.finger(p, pos)
        {
            self.timing.transform();
            return;
        }
        if self.split_pointer(p, pos) {
            return;
        }
        if self.gallery.open
            && !self.close
            && !self.projects.modal()
            && !self.shell.settings
            && !self.shortcuts.modal()
            && !self.lan.open
            && !self.materials.modal()
        {
            self.gallery.pointer(p, self.ppp);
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
                self.input.pick_feedback = None;
            }
            return;
        }
        if let Some(active) = self.input.contact {
            if active != id {
                if down
                    && active.0 == Source::Finger
                    && matches!(p.source, Source::Finger | Source::Pen | Source::Eraser)
                {
                    // Never let a contact on a tool strip cancel the
                    // owner's stroke or originate a pinch under the UI.
                    if p.source == Source::Finger && !self.in_canvas(pos) { return; }
                    self.paint.cancel(&mut self.editor);
                    self.timing.cancel();
                    self.input.trace=None;
                    self.input.contact = None;
                    self.input.last = None;
                    self.input.spray = None;
                    if self.guide_locked() { self.guides_interrupt(); }
                    if p.source == Source::Finger {
                        if let Some((start, at)) = self.input.finger_origin.take() {
                            let current=self.input.hover.unwrap_or(at);
                            let moved=self.input.finger_moved;
                            self.join_pinch(start,current,moved);
                        }
                        self.gesture(p, pos);
                    } else {
                        self.input.finger_origin = None;
                        self.pointer(p);
                    }
                }
                return;
            }
            if p.phase == Phase::Cancel {
                self.timing.cancel();
                self.paint.cancel(&mut self.editor);
                self.drafting_interrupt();
                self.input.trace=None;
                self.input.spray=None;
                self.input.contact = None;
                self.input.last = None;
                self.input.hover = None;
                self.input.finger_origin = None;
                return;
            }
            if matches!(p.phase, Phase::Move | Phase::Up) {
                if !release {
                    self.timing.moved(received);
                    if p.source==Source::Finger && !self.input.finger_moved {
                        self.note_finger_motion(pos);
                    }
                }
                let point = self.drafting_point(p, pos);
                if let Some((last, _)) = &mut self.input.spray {
                    *last = received;
                }
                if self.input.trace.is_some(){
                    self.route_ruler_point(point,release.then_some(received));
                }else if release {
                    self.paint.release_at(&mut self.editor, point, received);
                } else {
                    self.paint.point(&mut self.editor, point);
                    self.input.last = Some(point);
                    if self.controls.auto_pan {
                        self.edge_motion(p, pos, received);
                    }
                }
                #[cfg(feature="diagnostics")]
                self.paint.observe_input(p,received,self.projects.current.key);
                self.input.hover = Some(pos);
            }
            if release {
                self.timing.up();
                self.input.contact = None;
                self.input.last = None;
                self.input.finger_origin = None;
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
        if p.phase==Phase::Down && self.input.ui.is_none() && !self.geometry.active() && self.guides_pointer(p,pos){return;}
        if self.scale_pointer(p,pos){return;}
        if self.input.ui.is_some() || !self.in_canvas(pos) {
            self.input.hover = None;
            self.send_ui_pointer(p, pos);
            return;
        }
        if down && p.buttons & 6 == 0 { self.canvas_side_press(); }
        if p.source == Source::Finger && (!self.finger_paint || self.input.gesture.active()
            || self.input.pan_tool && self.controls.profile != crate::gesture::Profile::Auto
            || self.ruler_finger_navigation() || self.drafting.shape().is_some()&&self.input.ink_tool()) {
            if p.phase==Phase::Down&&!self.input.gesture.active()&&self.creative_filling()&&self.creative_fill_touch(p,pos){return;}
            if p.phase==Phase::Down&&!self.input.gesture.active()&&self.drafting.shape().is_some()
                &&self.drafting_begin(p,pos){return;}
            if p.phase==Phase::Down&&self.geometry.active()&&!self.input.gesture.active()
                &&self.geometry_pointer(p,pos){return;}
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
        // A combined barrel press still carries its original raw bits.
        // Prefer the eraser end over the primary button action.
        let side = p.source == Source::Pen && p.buttons & 2 != 0 && p.buttons & 8 == 0;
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
        if self.geometry_pointer(p,pos){return;}
        if self.measure_pointer(p,pos){return;}
        if self.retouch_pointer(p,pos){return;}
        if self.gradient_pointer(p,pos){return;}
        if self.bucket_pointer(p,pos){return;}
        if self.paths_pointer(p,pos){return;}
        if self.input.extra==Some(267){
            if self.view.hit(pos){
                let at=self.view.document(pos);
                let doc=self.editor.doc();
                let layer=doc.active_layer();
                if crate::typography::is_text(layer)&&layer.pixels.pixel(at.x as u32,at.y as u32)[3]>0{
                    self.edit_text(layer.id);
                }else{self.add_text([at.x,at.y]);}
            }
            return;
        }
        if self.selection_pointer(p,pos){return;}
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
        if self.drafting.shape().is_some()&&self.drafting_begin(p,pos){return;}
        if self.tracing.active()&&self.grab_ruler(p,pos){return;}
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
        if p.source == Source::Finger && self.begin_finger_hold(p, pos, tool, received) {
            return;
        }
        self.start_canvas_stroke(p, pos, tool, received);
    }
    fn start_canvas_stroke(&mut self, p: Pointer, pos: Pos2, tool: Tool, received: std::time::Instant) {
        let id = (p.source, p.id);
        self.seed = self.seed.wrapping_add(1);
        let mut brush = self.brushes[slot(tool)].clone();
        brush.symmetry = self.shell.options.symmetry;
        self.guide_brush(&mut brush);
        if self.shell.transparent && tool == Tool::Brush {
            brush.paint_mode = mousedraw_ink::PaintMode::Clear;
        }
        brush.background = self.background.map(|v| u16::from(v) * 257);
        brush.document_per_pixel = 1. / (self.view.zoom * self.ppp);
        if self.drafting.pen_locked(){
            brush.stabilization=0.;
            brush.adaptive_stabilization=false;
        }
        let spray = if brush.path_geometry(tool) { 0. } else { brush.airbrush_hz };
        let spec = StrokeSpec {
            brush,
            tool,
            color: self.color16(),
            seed: self.seed,
        };
        let point = self.drafting_point(p, pos);
        if self.start_history_ink(spec, point) {
            self.start_ruler_trace(point);
            self.shell.chooser = false;
            if !self.shell.options.pinned {
                if !self.dock.color_pinned() {
                    self.shell.palette = false;
                }
                self.shell.tool_window = false;
                if self.shell.active_layout != crate::shell::Mode::Desktop {
                    self.panel = false;
                    if !self.catalogue.pinned {
                        self.brush_open = false;
                    }
                }
            }
            self.timing.begin(received);
            #[cfg(feature="diagnostics")]
            self.paint.observe_input(p,received,self.projects.current.key);
            self.input.contact = Some(id);
            self.input.finger_origin = (p.source == Source::Finger).then_some((p, pos));
            self.input.finger_moved = false;
            self.input.spray = (spray > 0.).then_some((received, spray));
            self.input.last = Some(point);
            self.raw.events.push(egui::Event::PointerGone);
        } else {
            self.drafting_interrupt();
            if !self.message.is_empty(){return;}
            self.message = if mousedraw_canvas::effect::protected(self.editor.doc().active_layer()){
                "当前层带有可编辑效果，请编辑原图或切换到蒙版".into()
            }else{"当前图层隐藏、透明或已锁定".into()};
        }
    }
    pub fn spray(&mut self) -> Option<std::time::Duration> {
        self.input.contact?;
        if self.input.trace.as_ref().is_some_and(|trace|trace.paused()){return None;}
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
