//! Only an actual text editor owns an IME session. Candidate text stays
//! outside the user's document, search query, command log and undo history.
use crate::{App, Request, desk::Desk};
use egui::{Context, Event as Ui, Id, ImeEvent, Key, Pos2, Rect, vec2};

mod masked;

/// egui updates animated targets *after* laying out the next pass, even with
/// a zero duration. Apply programmatic scrolling directly so the discarded
/// pass already positions the next one. Gesture scrolling stays unchanged.
pub(crate) fn scroll_form() -> egui::ScrollArea {
    egui::ScrollArea::vertical().animated(false)
}

/// Older Android windows and split-screen changes may still shorten a form.
/// Reveal its focused row in the scroll area before publishing the last pass.
pub(crate) fn reveal_row(ui: &egui::Ui, response: &egui::Response) {
    if response.has_focus() && !ui.clip_rect().intersects(response.rect) {
        ui.scroll_to_rect(response.rect, None);
        ui.ctx().request_discard("reveal focused text row");
    }
}

pub(crate) struct EditorTarget {
    id: Id,
    area: Rect,
    cursor: Rect,
}

// Read the response while the current pass still owns its widget table.
// After Context::run, read_response can return last frame's bounds for a
// moving dialog, turning the keyboard's own resize into a spurious blur.
pub(crate) fn editor_target(ctx: &Context) -> Option<EditorTarget> {
    let output = ctx.output(|o| o.ime)?;
    let id = ctx.memory(|m| m.focused())?;
    let area = output.rect;
    let cursor = output.cursor_rect;
    (area.is_positive() && area.min.is_finite() && area.max.is_finite()
        && cursor.min.is_finite() && cursor.max.is_finite()
        && ctx.read_response(id)?.rect.intersects(area))
        .then_some(EditorTarget { id, area, cursor })
}

#[derive(Default)]
pub struct Editor {
    field: Option<Id>,
    suspended: Option<Id>,
    area: Option<Rect>,
    session: u32,
    sent: (u32, [i32; 4]),
    line: Option<(u32, i32, i32)>,
    retap: bool,
    defer_blur: Option<Id>,
    draft: String,
    protected: masked::Protected,
}

impl App {
    /// Reject stale InputConnection messages even when Java sent them
    /// before receiving the render thread's keyboard-change request.
    pub fn accepts_editor(&self, session: u32) -> bool {
        self.desk.raw.focused && self.desk.ime.accepts(session)
    }

    /// InputConnection edit commands never execute a tool binding or
    /// latch a modifier in the physical keyboard state.
    pub fn editor_strokes(&mut self, session: u32, key: Key, modifiers: egui::Modifiers, count: u32) {
        if !self.accepts_editor(session) || count > 256
            || (!self.desk.ime.draft.is_empty() && !matches!(key, Key::Delete | Key::Backspace)) {
            return;
        }
        self.desk.timing.control();
        for _ in 0..count {
            for pressed in [true,false] {
                self.desk.raw.events.push(Ui::Key {
                    key, physical_key: None, pressed, repeat: false, modifiers,
                });
            }
        }
    }
}

impl Editor {
    fn accepts(&self, session: u32) -> bool {
        self.field.is_some() && session > 0 && self.session == session
    }

    pub fn active(&self) -> bool {
        self.field.is_some()
    }

    pub fn delay_blur(&self, raw: &egui::RawInput) -> bool {
        self.defer_blur.is_some() && raw.events.iter().any(modifies_text)
    }

    pub fn begin(&mut self, ctx: &Context, delay_blur: bool) {
        self.protected.seen = None;
        // Surrender inside the pass, after egui recorded its previous
        // focus, so lost_focus handlers still see the transition.
        if delay_blur {
            ctx.request_repaint();
        } else if let Some(id) = self.defer_blur.take() {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
    }

    pub fn focused_id(&self, ctx: &Context) -> Option<Id> {
        if self.protected.active.is_some() {return None;}
        self.field.or(self.suspended)
            .filter(|&id| self.defer_blur != Some(id) && ctx.memory(|m| m.focused() == Some(id)))
    }

    fn activate(&mut self, id: Id, area: Rect) {
        let protected = self.protected.seen.filter(|seen| *seen == id);
        if self.field != Some(id) || self.protected.active != protected {
            self.protected.reset();
            self.protected.active = protected;
            self.session = (self.session % i32::MAX as u32) + 1;
            self.field = Some(id);
        }
        self.area = Some(area);
        self.suspended = None;
    }

    fn publish(&mut self, requests: &mut Vec<Request>, caret: [i32;4]) {
        let session = if self.active() { self.session } else { 0 };
        if session == 0 { self.line = None; }
        let reopen = std::mem::take(&mut self.retap);
        if self.sent != (session, caret) || (reopen && session != 0) {
            requests.push(Request::Keyboard {
                session, caret, sensitive: session != 0 && self.protected.active.is_some(),
            });
            self.sent = (session, caret);
        }
    }

    /// Draw a bounded, non-interactive composition bubble. The active
    /// TextEdit sees only committed text, so cancelling cannot replace its
    /// selection or trigger live actions bound to Response::changed.
    pub fn draw(&self, ctx: &Context) {
        if self.draft.is_empty() || self.focused_id(ctx).is_none() {
            return;
        }
        let Some(ime) = ctx.output(|o| o.ime) else { return; };
        let viewport = ctx.screen_rect().shrink(3.);
        let cursor = ime.cursor_rect;
        if !viewport.is_positive() || !cursor.min.is_finite() { return; }
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip, Id::new("input-method-draft")
        )).with_clip_rect(viewport);
        let visuals = &ctx.style().visuals;
        let font = egui::FontId::proportional(cursor.height().clamp(13., 21.));
        let line = painter.layout_no_wrap(self.draft.clone(), font, visuals.text_color());
        let size = (line.size() + vec2(12., 6.)).min(viewport.size());
        let x = cursor.left().min(viewport.right() - size.x).max(viewport.left());
        let y = if cursor.top() - size.y - 2. >= viewport.top() {
            cursor.top() - size.y - 2.
        } else {
            (cursor.bottom() + 2.).min(viewport.bottom() - size.y).max(viewport.top())
        };
        let r = Rect::from_min_size(egui::pos2(x,y),size);
        painter.rect_filled(r, 3., visuals.window_fill);
        painter.line_segment([r.left_bottom(), r.right_bottom()], (2., visuals.selection.stroke.color));
        let start = egui::pos2(r.right() - 6. - line.size().x, r.top() + 2.);
        painter.with_clip_rect(r).galley(start, line, visuals.text_color());
    }
}

fn caret_rect(r: Rect, scale: f32) -> [i32;4] {
    [
        (r.left() * scale).round() as i32,
        (r.top() * scale).round() as i32,
        (r.width() * scale).ceil().max(1.) as i32,
        (r.height() * scale).ceil().max(1.) as i32,
    ]
}

fn modifies_text(ev: &Ui) -> bool {
    matches!(ev, Ui::Text(_) | Ui::Paste(_) | Ui::Cut | Ui::Key {
        key: Key::Backspace | Key::Delete | Key::Enter, pressed: true, ..
    })
}

impl Desk {
    fn clear_preedit(&mut self) {
        if !self.ime.draft.is_empty() {
            self.ime.draft.clear();
            self.shortcut_event(&Ui::Ime(ImeEvent::Disabled));
        }
    }

    pub fn suspend_editor(&mut self) {
        self.clear_preedit();
        if self.ime.protected.active.is_some() {
            self.ime.suspended = None;
            self.ime.field = None;
        } else if let Some(id) = self.ime.field.take() {
            self.ime.suspended = Some(id);
        }
        self.ime.protected.reset();
        self.ime.area = None;
        self.ime.publish(&mut self.requests, [0;4]);
    }

    pub fn dismiss_editor(&mut self) -> bool {
        let Some(id) = self.ime.field.take() else {return false;};
        self.clear_preedit();
        self.ime.area = None;
        self.ime.suspended = None;
        self.ime.defer_blur = Some(id);
        true
    }

    pub fn editor_press(&mut self, pos: Pos2) {
        let Some(area) = self.ime.area else {return;};
        if area.contains(pos) {
            // Android may hide an IME itself without moving edit focus.
            self.ime.retap = self.android;
            if !self.ime.draft.is_empty() {
                // Clicking a new insertion point invalidates the old
                // candidate. Keep egui focus so the click can move the caret.
                self.clear_preedit();
                self.ime.field = None;
            }
        } else {
            self.dismiss_editor();
        }
    }

    pub(crate) fn sync_editor(&mut self, target: Option<EditorTarget>) {
        if !self.raw.focused || self.ime.defer_blur.is_some() {
            self.suspend_editor();
            return;
        }
        let mut caret = [0;4];
        let mut line = None;
        if let Some(EditorTarget { id, area, cursor }) = target
            && self.context.memory(|m| m.focused() == Some(id))
        {
            if self.ime.field != Some(id) {
                self.clear_preedit();
            }
            self.ime.activate(id,area);
            if self.android {
                let [_, top, _, height] = caret_rect(cursor, self.ppp);
                line = Some((self.ime.session, top, height));
            } else {
                caret = caret_rect(cursor,self.ppp);
            }
        } else {
            // A clipped editor can still own egui focus with no IME output.
            // Retire that focus before hiding, otherwise a resize can expose
            // the same widget and open the keyboard again without a tap.
            if self.android && let Some(id) = self.ime.field {
                self.context.memory_mut(|m| m.surrender_focus(id));
            }
            self.clear_preedit();
            self.ime.protected.reset();
            self.ime.area = None;
            self.ime.field = None;
            self.ime.suspended = None;
        }
        self.ime.publish(&mut self.requests,caret);
        if let Some((session, top, height)) = line && self.ime.line != line {
            self.ime.line = line;
            self.requests.push(Request::EditorLine { session, top, height });
        }
    }

    fn commit_text(&mut self, text: &str) {
        if text.is_empty() || self.ime.field.is_none() {return;}
        if matches!(text, "\r"|"\n"|"\r\n") {
            // Key::Enter respects both single-line and multiline editors.
            // Do not route an IME action through drawing shortcuts.
            for pressed in [true,false] {
                self.raw.events.push(Ui::Key {
                    key: Key::Enter, physical_key: None, pressed, repeat: false,
                    modifiers: egui::Modifiers::default(),
                });
            }
        } else if text.contains(['\r','\n']) {
            self.raw.events.push(Ui::Paste(text.replace("\r\n","\n").replace('\r',"\n")));
        } else {
            self.raw.events.push(Ui::Text(text.to_owned()));
        }
    }

    pub fn editor_event(&mut self, ev: &mut Ui) -> bool {
        if self.protect_input(ev) {return true;}
        match &*ev {
            Ui::Ime(action) => {
                if !self.ime.active() { return true; }
                self.shortcut_event(ev);
                match action {
                    ImeEvent::Preedit(text) => {
                        self.ime.draft.clear();
                        self.ime.draft.extend(text.chars().filter(|c| !c.is_control()).take(256));
                        if !text.is_empty() && self.ime.draft.is_empty() {
                            self.shortcut_event(&Ui::Ime(ImeEvent::Disabled));
                        }
                    }
                    ImeEvent::Commit(value) => {
                        self.ime.draft.clear();
                        self.commit_text(value);
                    }
                    ImeEvent::Enabled | ImeEvent::Disabled => self.ime.draft.clear(),
                }
                true
            }
            Ui::Text(text) if self.ime.active() => {
                if self.ime.draft.is_empty() {self.commit_text(text);}
                true
            }
            Ui::Key {key, pressed:true, ..} if !self.ime.draft.is_empty() => {
                if *key == Key::Escape {
                    self.clear_preedit();
                    self.ime.field = None;
                }
                // Candidate navigation belongs to the IME. Physical key-up
                // still takes the regular path to release temporary tools.
                true
            }
            _ => false,
        }
    }

    pub fn take_frame_input(&mut self) -> egui::RawInput {
        let mut raw = self.raw.take();
        // In egui 0.31 a pass hit-tests one pointer position. A second
        // click in the same batch could otherwise displace the first.
        // Custom preview painters consume their own complete packet array.
        if raw.focused {
            let at = if self.input.palette_packets.is_empty() {
                next_pass(&raw.events)
            } else if self.input.ui.is_none() {
                preview_hover(&raw.events)
            } else {
                None
            };
            if let Some(at) = at {
                self.raw.events = raw.events.split_off(at);
            }
        }
        raw
    }
}

// Preview surfaces need all native samples in the original pass. Only
// detach a trailing hover after the last release, never a new contact,
// keyboard event, IME action or focus change. This protects the release
// coordinate used by the controls next to the preview.
fn preview_hover(events: &[Ui]) -> Option<usize> {
    let mut start = None;
    for (i, event) in events.iter().enumerate().rev() {
        match event {
            Ui::PointerMoved(_) => start = Some(i),
            Ui::PointerGone => {}
            Ui::PointerButton { pressed: false, .. } => return start,
            _ => return None,
        }
    }
    None
}

fn next_pass(events: &[Ui]) -> Option<usize> {
    let mut released = false;
    let mut edit = false;
    let mut start = None;
    for (i,ev) in events.iter().enumerate() {
        match ev {
            Ui::PointerMoved(..) | Ui::Touch {phase: egui::TouchPhase::Start, ..} => {
                if released {return Some(i);}
                if edit {start.get_or_insert(i);}
            }
            Ui::PointerButton {pressed:true, ..} if released || edit => {
                return Some(start.unwrap_or(i));
            }
            Ui::PointerButton {pressed:false,..} => released = true,
            _ if modifies_text(ev) => {
                edit = true;
                start = None;
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests;
