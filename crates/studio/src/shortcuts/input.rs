use super::{
    CATALOG, Desk, Page, Pos2,
    catalog::{self, SEARCH},
    config::Wheel,
};
use egui::{Event, ImeEvent, Modifiers, vec2};
use mousedraw_canvas::Tool;
use std::time::{Duration, Instant};

const TEMPORARY: Duration = Duration::from_millis(390);
const NUMBER_WINDOW: Duration = Duration::from_millis(700);

#[derive(Clone, Copy, PartialEq, Eq)]
struct ToolChoice {
    paint: Tool,
    extra:Option<u16>,
    selection:Option<u16>,
    hand: bool,
    picker: bool,
    background: bool,
    turn: bool,
    zoom: bool,
}
impl ToolChoice {
    fn of(d: &Desk) -> Self {
        Self {
            paint: d.tool,
            extra:d.input.extra,
            selection:d.selection_tool_id(),
            hand: d.input.pan_tool,
            picker: d.input.picker,
            background: d.input.pick_background,
            turn: d.input.turn_tool,
            zoom: d.input.zoom_tool,
        }
    }
    fn restore(self, d: &mut Desk) {
        d.tool = self.paint;
        d.input.extra=self.extra;
        d.selection_restore_tool(self.selection);
        d.input.pan_tool = self.hand;
        d.input.picker = self.picker;
        d.input.pick_background = self.background;
        d.input.turn_tool = self.turn;
        d.input.zoom_tool = self.zoom;
    }
}
struct Held {
    key: String,
    prior: ToolChoice,
    active: ToolChoice,
    at: Instant,
    revision: u64,
    seed: u64,
    released: bool,
}

#[derive(Default)]
pub(super) struct Keyboard {
    held: Option<Held>,
    digits: Option<(Instant, bool, u8)>,
    composing: bool,
}
impl Keyboard {
    pub fn reset_numbers(&mut self) {
        self.digits = None;
    }
    fn percentage(&mut self, now: Instant, shift: bool, n: u8) -> u8 {
        if let Some((start, group, first)) = self.digits.take()
            && shift == group
            && now.saturating_duration_since(start) <= NUMBER_WINDOW
        {
            return first * 10 + n;
        }
        self.digits = Some((now, shift, n));
        if n == 0 { 100 } else { n * 10 }
    }
}

fn decimal(key: &str) -> Option<u8> {
    let digit = key.strip_prefix("Numpad").unwrap_or(key);
    if digit.len() == 1 && digit.as_bytes()[0].is_ascii_digit() {
        Some(digit.as_bytes()[0] - b'0')
    } else {
        None
    }
}

impl Desk {
    pub(super) fn other_shortcut_modal(&self) -> bool {
        (self.gallery.open && !self.shortcuts.modal()) || self.overlay_blocks_shortcuts()
    }

    fn overlay_blocks_shortcuts(&self) -> bool {
        self.lan.open
            || self.filters.modal()
            || self.edits.modal()
            || self.selections.modal()
            || self.interchange.modal()
            || self.typography.modal()
            || self.ai.modal()
            || self.repeat.active()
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
            || self.projects.modal()
            || self.close
            || self.catalogue.studio
            || self.catalogue.pen_open
            || self.materials.modal()
            || self.shell.settings
            || self.shell.action_dialog.is_some()
            || self.shell.adjust.modal()
    }
    fn shortcut_dragging(&self) -> bool {
        self.input.contact.is_some()
            || self.input.ruler_drag.is_some()
            || self.drafting.captured()
            || self.selection_captured()
            || self.repeat.captured()
            || self.geometry.captured()
            || self.paths_captured()
            || self.guides_captured()
            || self.retouch_captured()
            || self.gradient.captured()
            || self.bucket.captured()
            || self.measure_captured()
            || self.input.pan.is_some()
            || self.input.turn.is_some()
            || self.input.resize.is_some()
            || self.input.sampling.is_some()
            || self.input.gesture.active()
            || self.input.swatch.is_some()
            || self.shell.adjust.dragging()
    }
    pub(super) fn settle_temporary_tool(&mut self) {
        if self
            .shortcuts
            .keys
            .held
            .as_ref()
            .is_some_and(|h| h.released)
            && !self.shortcut_dragging()
            && let Some(held) = self.shortcuts.keys.held.take()
            && ToolChoice::of(self) == held.active
        {
            held.prior.restore(self);
            self.context.request_repaint();
        }
    }
    fn release_tool(&mut self, key: Option<&str>, now: Instant) -> bool {
        let dragging = self.shortcut_dragging();
        let Some(held) = &mut self.shortcuts.keys.held else {
            return false;
        };
        if key.is_some_and(|k| k != held.key) {
            return false;
        }
        if key.is_some()
            && now.saturating_duration_since(held.at) < TEMPORARY
            && !dragging
            && self.editor.revision() == held.revision
            && self.seed == held.seed
        {
            self.shortcuts.keys.held = None;
        } else {
            held.released = true;
            self.settle_temporary_tool();
        }
        true
    }
    /// Focus loss must not leave a temporary tool or a latched spacebar.
    pub fn release_shortcuts(&mut self) {
        self.shortcuts.keys.reset_numbers();
        self.shortcuts.keys.composing = false;
        self.input.space = false;
        self.release_tool(None, Instant::now());
    }

    /// Both methods accept raw key releases, including releases after a
    /// modal opened or the user let go of Ctrl before the letter key.
    pub fn shortcut_event(&mut self, ev: &Event) -> bool {
        match ev {
            Event::Ime(ime) => {
                self.shortcuts.keys.composing =
                    matches!(ime,ImeEvent::Preedit(text) if !text.is_empty());
            }
            Event::Key {
                key,
                physical_key,
                pressed,
                repeat,
                modifiers,
                ..
            } => {
                if *pressed&&!self.shortcuts.keys.composing&&self.typography.modal()&&self.typography_key(*key,*modifiers){
                    return true;
                }
                if *pressed&&!*repeat&&!self.shortcuts.keys.composing&&!self.shortcuts.modal()&&!self.other_shortcut_modal()
                    &&!self.shortcut_dragging()&&self.actions_key(*key,*modifiers){return true;}
                let name = format!("{:?}", physical_key.unwrap_or(*key));
                if self.shortcut_key(&name, *pressed, *repeat, *modifiers) {
                    return true;
                }
                // The gallery blocks painting shortcuts, but has its own
                // keyboard handler in Desk::shortcut. Do not strand its
                // navigation keys in the widget queue. A focused field,
                // composition or an overlay still owns its input.
                if self.gallery.open && !self.shortcuts.modal()
                    && !self.shortcuts.keys.composing && !self.ime.active()
                    && !self.context.wants_keyboard_input() && !self.overlay_blocks_shortcuts()
                {
                    return false;
                }
                if self.shortcuts.modal()
                    || self.shortcuts.keys.composing
                    || self.other_shortcut_modal() && *key != egui::Key::Escape
                {
                    // Bypass the legacy compatibility layer while keeping
                    // navigation and editing available inside the dialog.
                    self.raw.events.push(ev.clone());
                    return true;
                }
            }
            Event::Copy | Event::Cut | Event::Paste(_)
                if !self.ime.active()
                    && !self.other_shortcut_modal()
                    && !self.shortcuts.modal() =>
            {
                let key = match ev {
                    Event::Copy => "C",
                    Event::Cut => "X",
                    _ => "V",
                };
                if self.shortcut_key(
                    key,
                    true,
                    false,
                    Modifiers {
                        ctrl: true,
                        ..Default::default()
                    },
                ) {
                    return true;
                }
            }
            Event::Text(_) | Event::Copy | Event::Cut | Event::Paste(_)
                if self
                    .shortcuts
                    .draft
                    .as_ref()
                    .is_some_and(|d| d.record.is_some()) =>
            {
                return true;
            }
            _ => {}
        }
        false
    }

    pub fn shortcut_key(
        &mut self,
        name: &str,
        pressed: bool,
        repeat: bool,
        modifiers: Modifiers,
    ) -> bool {
        self.shortcut_at(name, pressed, repeat, modifiers, Instant::now())
    }

    pub(super) fn shortcut_at(
        &mut self,
        name: &str,
        pressed: bool,
        repeat: bool,
        mods: Modifiers,
        now: Instant,
    ) -> bool {
        let key = catalog::canonical(name);
        if !pressed {
            if key == "Space" {
                self.input.space = false;
            }
            return self.release_tool(Some(key), now);
        }
        if self.shortcuts.keys.composing {
            return false;
        }
        if key == "Escape"
            && self.ime.active()
            && !self
                .shortcuts
                .draft
                .as_ref()
                .is_some_and(|edit| edit.record.is_some())
        {
            if !repeat {
                self.dismiss_editor();
            }
            return true;
        }
        if self.other_shortcut_modal() {
            return false;
        }
        if self.shortcuts.modal() {
            if key == "Escape" {
                if !repeat {
                    self.shortcut_back();
                }
                return true;
            }
            if let Some(record) = self
                .shortcuts
                .draft
                .as_mut()
                .and_then(|e| e.record.as_mut())
            {
                if !repeat
                    && !matches!(
                        key,
                        "ControlLeft"
                            | "ControlRight"
                            | "ShiftLeft"
                            | "ShiftRight"
                            | "AltLeft"
                            | "AltRight"
                            | "SuperLeft"
                            | "SuperRight"
                    )
                {
                    let chord = catalog::chord(key, mods);
                    if catalog::valid_chord(&chord) {
                        record.captured = chord;
                        record.modifiers = mods;
                        record.key = key.into();
                        self.shortcuts.status.clear();
                    } else {
                        record.captured.clear();
                        self.shortcuts.status =
                            "空格用于平移，Esc 退出录入。请按字母、数字、功能键或常用符号。".into();
                    }
                }
                return true;
            }
            if self.shortcuts.page == Page::Commands {
                let f = &mut self.shortcuts.filter;
                match key {
                    "ArrowUp" => f.delta -= 1,
                    "ArrowDown" => f.delta += 1,
                    "Enter" | "NumpadEnter" => f.activate = !repeat,
                    _ => return false,
                }
                return true;
            }
            return false;
        }
        if key=="Space"&&self.gradient.captured(){self.input.space=true;return true;}
        if self.ime.active() || self.shortcut_dragging() || key == "Escape"
            || matches!(key, "Space"|"Enter"|"Tab"|"ArrowLeft"|"ArrowRight"|"ArrowUp"|"ArrowDown")
                && self.context.wants_keyboard_input()
        {
            return false;
        }
        self.settle_temporary_tool();
        if key == "Space" {
            self.input.space = true;
            return true;
        }
        if self.transform_key(key,repeat,mods){return true;}
        if matches!(key,"Enter"|"NumpadEnter")&&!repeat&&self.selection_enter(){return true;}
        if !catalog::valid_chord(key) {
            return false;
        }
        let chord = catalog::chord(key, mods);
        let Some(code) = self.shortcuts.index.get(&chord).copied() else {
            if chord == SEARCH {
                if !repeat {
                    self.shortcuts.search();
                }
                return true;
            }
            if !mods.alt
                && !mods.command
                && !mods.ctrl
                && !mods.mac_cmd
                && let Some(digit) = decimal(key)
            {
                if !repeat {
                    let value = self.shortcuts.keys.percentage(now, mods.shift, digit);
                    self.shortcut_amount(value, mods.shift);
                }
                return true;
            }
            // Don't let the fallback resurrect a removed key or execute a
            // different command from the other profile. In particular Ctrl+Y
            // has different meanings in the two default layouts.
            return key.starts_with("Numpad")
                || CATALOG
                    .iter()
                    .any(|c| c.defaults.iter().flatten().any(|k| k == &chord));
        };
        self.shortcuts.keys.reset_numbers();
        let command = catalog::get(code).unwrap();
        if (repeat && !command.repeatable()) || !self.supports_command(code) {
            return true;
        }
        self.timing.control();
        let temporary = command.tool() && self.shortcuts.active.temporary && chord == key;
        let prior = ToolChoice::of(self);
        let revision = self.editor.revision();
        let seed = self.seed;
        if self.run_command(code) && command.tool() {
            let active = ToolChoice::of(self);
            self.shortcuts.keys.held = if temporary && active != prior {
                Some(Held {
                    key: key.into(),
                    prior,
                    active,
                    at: now,
                    revision,
                    seed,
                    released: false,
                })
            } else {
                None
            };
        }
        true
    }

    fn shortcut_amount(&mut self, percent: u8, shift: bool) {
        if self.adjust_special_amount(percent, shift) { return; }
        let value = f32::from(percent) / 100.;
        if self.input.ink_tool() {
            if shift {
                self.brush_mut().flow = value;
            } else if self.tool == Tool::Smudge {
                self.brush_mut().smudge_strength = value;
            } else {
                self.brush_mut().opacity = value;
            }
        } else {
            let label = if shift {
                "图层填充"
            } else {
                "图层不透明度"
            };
            let opacity = ((u32::from(percent) * 65535 + 50) / 100) as u16;
            let layer = self.editor.doc().active_layer();
            if layer.locked {
                self.message = "图层已锁定".into();
                return;
            }
            if (if shift {
                layer.fill_opacity
            } else {
                layer.opacity
            }) == opacity
            {
                return;
            }
            self.finish_ink();
            if let Err(msg) = self.editor.edit(label, |doc| {
                let layer = doc.active_mut();
                if shift {
                    layer.fill_opacity = opacity;
                } else {
                    layer.opacity = opacity;
                }
                Ok(())
            }) {
                self.message = msg;
            }
        }
    }

    pub fn shortcut_wheel(&mut self, at: Pos2, dx: f32, dy: f32) -> bool {
        if !self.in_canvas(at) || self.shortcuts.modal() || self.other_shortcut_modal() {
            return false;
        }
        if self.shortcut_dragging() || self.editor.drawing() || !dy.is_finite() || !dx.is_finite() {
            return true;
        }
        let m = self.raw.modifiers;
        let i = if m.alt {
            1
        } else if m.ctrl || m.command {
            2
        } else if m.shift {
            3
        } else {
            0
        };
        let action = self.shortcuts.active.extras.wheel[i];
        let delta = dy.clamp(-250., 250.);
        if delta == 0. && action != Wheel::ScrollX {
            return true;
        }
        self.timing.transform();
        match action {
            Wheel::Zoom => self.view.gesture(at, at, (delta * 0.0016).exp(), 0.),
            Wheel::Turn => self
                .view
                .gesture(at, at, 1., (-delta.signum() * 5.).to_radians()),
            Wheel::Size => {
                if self.adjust_special_wheel(delta) { return true; }
                let brush = self.brush_mut();
                brush.size = (brush.size * (delta * 0.004).exp()).clamp(0.0625, 4096.);
            }
            Wheel::ScrollY => self.view.gesture(at, at + vec2(0., delta), 1., 0.),
            Wheel::ScrollX => {
                let distance = if dx.abs() > delta.abs() {
                    dx.clamp(-250., 250.)
                } else {
                    delta
                };
                self.view.gesture(at, at + vec2(distance, 0.), 1., 0.);
            }
            Wheel::Disabled => {}
        }
        true
    }
}
