//! A quick brush button owns the primary contact until lift. Native timings
//! keep a short tap and a fast swipe distinct even in a single queued batch.
use super::{Context, Desk, Mode, Pos2, Rect, Tool, Ui, slot};
use crate::{Phase, Pointer, Source};
use egui::{LayerId, Order};
use std::time::{Duration, Instant};

const HOLD: Duration = Duration::from_millis(410);

#[derive(Clone, Copy)]
struct Button {
    frame: u64,
    layer: LayerId,
    mode: Mode,
    rect: Rect,
    tool: Tool,
}

#[derive(Default)]
pub(crate) struct BrushButtons {
    visible: [Option<Button>; 3],
    press: Option<Press>,
}

#[derive(PartialEq, Eq)]
enum Intent {
    Tap,
    Swipe,
    Ignore,
}

struct Press {
    owner: (Source, u64),
    target: Button,
    origin: Pos2,
    down: u64,
    started: Instant,
    can_lift: bool,
    intent: Intent,
    active: bool,
    shift: bool,
    project: u64,
    requested: Mode,
    source: Tool,
    tool_id: u16,
    key: String,
    ppp: f32,
}

impl BrushButtons {
    pub(super) fn sketch_anchor(&self, tool: Tool, frame: u64) -> Option<Rect> {
        self.visible[slot(tool)]
            .filter(|button| button.mode == Mode::Sketch && button.frame == frame)
            .map(|button| button.rect)
    }

    pub(super) fn sketch_button_hint(&self) -> Option<(Instant, &'static str)> {
        let hold = self.press.as_ref()?;
        if !hold.can_lift || hold.intent != Intent::Tap { return None; }
        let name = match hold.target.tool {
            Tool::Brush => "画笔", Tool::Eraser => "橡皮擦", Tool::Smudge => "涂抹",
        };
        Some((hold.started, name))
    }

    pub(crate) fn captured(&self) -> bool {
        self.press.is_some()
    }

    pub(super) fn pressed(&self, tool: Tool) -> bool {
        self.press.as_ref().is_some_and(|p| p.target.tool == tool && p.intent == Intent::Tap)
    }

    pub(crate) fn cancel(&mut self) {
        if let Some(p) = &mut self.press {
            // Drain the owner's release instead of forwarding it to a panel
            // that could have appeared under the finger during the hold.
            p.intent = Intent::Ignore;
        }
    }
}

impl Button {
    fn available(&self, d: &Desk, at: Pos2) -> bool {
        self.frame == d.frame_count
            && self.mode == d.shell.active_layout
            && self.rect.contains(at)
            && !d.focus
            && !d.creative_active()
            && d.workbench_available(at)
            && d.context.layer_id_at(at)
                .is_none_or(|l| l == self.layer || l.order == Order::Background)
    }
}

impl Press {
    fn valid(&self, d: &Desk) -> bool {
        let Some(button) = d.input.brush_buttons.visible[slot(self.target.tool)] else {
            return false;
        };
        self.project == d.projects.current.key
            && self.source == d.tool
            && self.tool_id == d.tool_id()
            && self.key == d.catalogue.choices.active[slot(d.tool)]
            && self.requested == d.shell.options.layout
            && self.ppp == d.ppp
            && self.target.mode == button.mode
            && self.target.layer == button.layer
            && button.available(d, self.origin)
    }

    fn motion(&mut self, pos: Pos2, us: u64) {
        let delta = pos - self.origin;
        if self.intent == Intent::Tap && delta.length_sq() > 100. {
            self.intent = if self.active && us < 300_000 && delta.x.abs() > 1.5 * delta.y.abs() {
                Intent::Swipe
            } else {
                Intent::Ignore
            };
        }
        if self.intent == Intent::Swipe && (us >= 340_000 || delta.y.abs() >= 22.) {
            self.intent = Intent::Ignore;
        }
    }
}

impl Desk {
    pub(super) fn register_brush_button(&mut self, ui: &Ui, r: Rect, tool: Tool, mode: Mode) {
        self.input.brush_buttons.visible[slot(tool)] = Some(Button {
            frame: self.frame_count,
            rect: r.intersect(ui.clip_rect()),
            layer: ui.layer_id(),
            mode,
            tool,
        });
    }

    pub(crate) fn start_brush_button(&mut self, p: Pointer, pos: Pos2) -> bool {
        if p.buttons & 14 != 0 || self.input.ui.is_some() || self.input.contact.is_some()
            || self.input.pan.is_some() || self.input.sampling.is_some()
            || self.input.gesture.active() || self.input.resize.is_some()
            || self.input.turn.is_some() || self.input.ruler_drag.is_some()
        {
            return false;
        }
        let Some(target) = self.input.brush_buttons.visible.iter().flatten()
            .find(|b| b.available(self, pos)).copied() else { return false };
        self.input.brush_buttons.press = Some(Press {
            owner: (p.source, p.id),
            target,
            origin: pos,
            down: p.time_us,
            started: Instant::now(),
            can_lift: target.mode == Mode::Sketch,
            intent: Intent::Tap,
            active: self.input.ink_tool() && self.selection_tool_id().is_none() && self.tool == target.tool,
            shift: self.raw.modifiers.shift,
            project: self.projects.current.key,
            requested: self.shell.options.layout,
            source: self.tool,
            tool_id: self.tool_id(),
            key: self.catalogue.choices.active[slot(self.tool)].clone(),
            ppp: self.ppp,
        });
        self.input.hover = None;
        self.timing.control();
        self.raw.events.push(egui::Event::PointerGone);
        true
    }

    pub(crate) fn track_brush_button(&mut self, p: Pointer, pos: Pos2) -> bool {
        let Some(mut hold) = self.input.brush_buttons.press.take() else { return false };
        if hold.owner != (p.source, p.id) {
            if p.phase == Phase::Down {
                if hold.owner.0 == Source::Finger && matches!(p.source, Source::Pen | Source::Eraser) {
                    return false;
                }
                hold.intent = Intent::Ignore;
            }
            self.input.brush_buttons.press = Some(hold);
            return true;
        }
        if !pos.is_finite() || !matches!(p.phase, Phase::Move | Phase::Up) {
            return true;
        }
        let us = p.time_us.saturating_sub(hold.down);
        if hold.can_lift && hold.intent == Intent::Tap {
            let delta = pos - hold.origin;
            let threshold = if p.source == Source::Finger { 7. } else { 4. };
            if us < 400_000 {
                if delta.x.abs().max(delta.y.abs()) >= threshold { hold.can_lift = false; }
            } else if hold.valid(self)
                && self.take_sketch_drag(p, pos, hold.origin, us, hold.target.layer)
            {
                return true;
            }
        }
        hold.motion(pos, us);
        if p.phase == Phase::Move {
            self.input.brush_buttons.press = Some(hold);
            return true;
        }
        if hold.intent == Intent::Ignore || !hold.valid(self) {
            return true;
        }
        self.timing.control();
        match hold.intent {
            Intent::Swipe if (pos.x - hold.origin.x).abs() > 24. => {
                self.shell.tray.close();
                if !self.catalogue.pinned {
                    self.brush_open = false;
                }
                self.last_brush();
                self.message = self.catalogue.title[slot(self.tool)].clone();
            }
            Intent::Tap if hold.shift || Duration::from_micros(us) >= HOLD => self.hold_tool(&hold),
            Intent::Tap => self.tap_brush_button(hold.target.tool, hold.active),
            _ => {}
        }
        true
    }

    pub(crate) fn tick_brush_button(&mut self, ctx: &Context) {
        let Some(hold) = self.input.brush_buttons.press.as_ref() else { return };
        if hold.intent != Intent::Tap {
            return;
        }
        if !hold.valid(self) {
            self.input.brush_buttons.cancel();
            return;
        }
        // The sketch strip can be moved. Wait for release before committing
        // so a slow drag can still cancel the gesture.
        if hold.target.mode == Mode::Sketch {
            return;
        }
        let elapsed = hold.started.elapsed();
        if elapsed < HOLD {
            ctx.request_repaint_after(HOLD - elapsed);
        } else if let Some(mut hold) = self.input.brush_buttons.press.take() {
            hold.intent = Intent::Ignore;
            self.hold_tool(&hold);
            self.input.brush_buttons.press = Some(hold);
            ctx.request_repaint();
        }
    }

    fn hold_tool(&mut self, hold: &Press) {
        self.shell.tray.close();
        if hold.active {
            self.run_command(313);
            return;
        }
        let target = hold.target.tool;
        self.select_tool(target);
        if self.tool != target || !self.input.ink_tool() || self.selection_tool_id().is_some() {
            return;
        }
        if !self.catalogue.copy_to_tool(hold.source, target, &mut self.brushes) {
            self.select_tool(hold.source);
            self.message = "当前笔刷已不可用，请在笔刷库重新选择".into();
            return;
        }
        if !self.catalogue.pinned {
            self.brush_open = false;
        }
        let name = match target {
            Tool::Brush => "画笔",
            Tool::Eraser => "橡皮擦",
            Tool::Smudge => "涂抹",
        };
        self.message = format!("{name} · {}", self.catalogue.title[slot(target)]);
    }

    pub(in crate::ui) fn tap_visible_sketch_tool(&mut self, pos: Pos2) {
        let Some(button) = self.input.brush_buttons.visible.iter().flatten().copied().find(|b|
            b.frame == self.frame_count && b.mode == Mode::Sketch && b.rect.contains(pos)
        ) else { return; };
        let active = self.input.ink_tool() && self.selection_tool_id().is_none() && self.tool == button.tool;
        self.tap_brush_button(button.tool, active);
    }

    pub(super) fn tap_brush_button(&mut self, tool: Tool, active: bool) {
        self.shell.tray.close();
        if active {
            self.brush_open = !self.brush_open;
            if self.brush_open && !self.shell.options.pinned {
                if !self.dock.color_pinned() {
                    self.shell.palette = false;
                }
                self.panel = false;
            }
        } else {
            self.select_tool(tool);
            self.brush_open = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Event;
    use egui::vec2;
    use std::path::PathBuf;

    fn desk(mode: Mode) -> Desk {
        let mut desk = Desk::new(PathBuf::new(), true, None);
        desk.gallery.open = false;
        desk.size = [2560, 1600];
        desk.ppp = 2.;
        desk.choose_layout(mode);
        for n in 1..=3 {
            let _ = desk.run(Duration::from_millis(n * 16));
        }
        desk
    }

    fn button(d: &Desk, tool: Tool) -> Pos2 {
        d.input.brush_buttons.visible[slot(tool)].unwrap().rect.center()
    }

    fn send(d: &mut Desk, source: Source, phase: Phase, at: Pos2, time_us: u64) {
        d.event(Event::Pointer(Pointer {
            id: 7, phase, source, x: at.x * d.ppp, y: at.y * d.ppp,
            pressure: 0.75, tilt_x: 0., tilt_y: 0., azimuth: 0., time_us, buttons: 1,
        }));
    }

    #[test]
    fn tap_switches_without_copy_and_active_tap_toggles_library_once() {
        for mode in [Mode::Tablet, Mode::Float, Mode::Sketch] {
            let mut d = desk(mode);
            let pos = button(&d, Tool::Eraser);
            let keys = d.catalogue.choices.active.clone();
            for (i, source) in [Source::Finger, Source::Pen, Source::Mouse].into_iter().enumerate() {
                let time = i as u64 * 500_000;
                send(&mut d, source, Phase::Down, pos, time);
                assert!(d.input.brush_buttons.captured() && d.input.ui.is_none());
                send(&mut d, source, Phase::Up, pos, time + 409_999);
                assert_eq!(d.brush_open, i == 1);
                assert!(d.tool == Tool::Eraser && !d.catalogue.studio);
                assert_eq!(d.catalogue.choices.active, keys);
            }
            let _ = d.run(Duration::from_millis(2000));
            assert!(!d.brush_open && !d.catalogue.studio && !d.input.brush_buttons.captured());
        }
    }

    #[test]
    fn holding_smudge_keeps_all_pen_slots_and_its_popup_reachable_in_portrait() {
        for mode in [Mode::Tablet, Mode::Float] {
            let mut d = desk(mode);
            let advance = |d: &mut Desk, millis: u64| {
                let _ = d.run(Duration::from_secs_f64(d.now + millis as f64 * 0.001));
            };
            let pen_slots = |d: &Desk| [Tool::Brush, Tool::Smudge, Tool::Eraser]
                .map(|tool| d.input.brush_buttons.visible[slot(tool)].unwrap().rect);
            for (width, height, source) in [(752, 1100, Source::Finger),
                (768, 1024, Source::Pen), (860, 1150, Source::Finger),
                (1280, 800, Source::Pen), (720, 450, Source::Finger)]
            {
                d.size = [width * 2, height * 2];
                d.select_tool(Tool::Brush);
                for _ in 0..4 { advance(&mut d, 16); }
                let original = pen_slots(&d);
                let revision = d.editor.revision();
                let at = original[1].center();
                let t = (d.now * 1e6) as u64;
                send(&mut d, source, Phase::Down, at, t);
                send(&mut d, source, Phase::Up, at, t + 421_000);
                advance(&mut d, 435);
                for _ in 0..3 { advance(&mut d, 16); }
                assert_eq!(d.tool, Tool::Smudge, "{mode:?} {width}");
                assert_eq!(pen_slots(&d), original, "{mode:?} {width}");
                assert!(!d.brush_open && !d.input.brush_buttons.captured());
                let was = d.brush().sample_lower;
                for title in ["涂抹混合", "采样可见下层", "关闭混合"] {
                    let key = egui::Id::new(("smudge-mixture", title));
                    let hit = d.context.read_response(key)
                        .unwrap_or_else(|| panic!("missing {mode:?} {width} {title}"));
                    let r = hit.interact_rect;
                    assert!(r.width() >= 28. && r.height() >= 36., "{mode:?} {width} {title} {r:?}");
                    assert!(d.context.screen_rect().contains_rect(r));
                    assert!(!d.in_canvas(r.center()), "{mode:?} {width} {title}");
                    if title == "涂抹混合" {
                        assert!(original.iter().all(|b| !b.intersects(r)));
                    }
                    let t = (d.now * 1e6) as u64;
                    send(&mut d, source, Phase::Down, r.center(), t);
                    advance(&mut d, 16);
                    send(&mut d, source, Phase::Up, r.center(), t + 24_000);
                    for _ in 0..4 { advance(&mut d, 16); }
                }
                assert_ne!(d.brush().sample_lower, was, "{mode:?} {width}");
                assert!(!d.context.memory(|m| m.any_popup_open()));
                assert_eq!(d.editor.revision(), revision);
                assert!(!d.editor.drawing() && d.input.contact.is_none());
            }
        }
    }

    #[test]
    fn actual_current_tuning_is_copied_to_separate_tool_slots() {
        let mut d = desk(Mode::Tablet);
        d.brush_mut().size = 137.;
        let revision = d.editor.revision();
        for (i, (tool, source)) in [(Tool::Eraser, Source::Pen), (Tool::Smudge, Source::Finger)]
            .into_iter().enumerate()
        {
            let pos = button(&d, tool);
            let time = i as u64 * 500_000;
            send(&mut d, source, Phase::Down, pos, time);
            send(&mut d, source, Phase::Up, pos + vec2(-5., 2.), time + 410_000);
            assert!(d.tool == tool);
            assert_eq!(d.brush().size, 137.);
            assert_eq!(d.catalogue.choices.active[slot(tool)], d.catalogue.choices.active[0]);
            assert_eq!(d.catalogue.title[slot(tool)], d.catalogue.title[0]);
            assert!(!d.brush_open && !d.catalogue.studio);
        }
        d.brush_mut().size = 18.;
        assert_eq!(d.brushes[slot(Tool::Brush)].size, 137.);
        assert_eq!(d.brushes[slot(Tool::Eraser)].size, 137.);
        assert_eq!(d.editor.revision(), revision);
    }

    #[test]
    fn stationary_hold_opens_editor_without_a_move_and_release_never_repeats() {
        for mode in [Mode::Float, Mode::Tablet, Mode::Sketch] {
            let mut d = desk(mode);
            let pos = button(&d, Tool::Brush);
            send(&mut d, Source::Finger, Phase::Down, pos, 50_000);
            d.input.brush_buttons.press.as_mut().unwrap().started -= HOLD;
            let _ = d.run(Duration::from_millis(490));
            assert_eq!(d.catalogue.studio, mode != Mode::Sketch);
            send(&mut d, Source::Finger, Phase::Up, pos, 470_000);
            assert!(d.catalogue.studio && !d.brush_open);
            assert!(!d.input.brush_buttons.captured());
        }
    }

    #[test]
    fn horizontal_swipe_uses_the_first_available_previous_brush() {
        let mut d = desk(Mode::Sketch);
        let pos = button(&d, Tool::Brush);
        d.catalogue.choices.recent[0] = ["base-0", "base-1", "missing", "base-2"]
            .map(String::from).into();
        d.catalogue.choices.hidden.insert("base-1".into());
        send(&mut d, Source::Pen, Phase::Down, pos, 0);
        send(&mut d, Source::Pen, Phase::Move, pos + vec2(17., 2.), 90_000);
        send(&mut d, Source::Pen, Phase::Up, pos + vec2(80., 3.), 320_000);
        assert_eq!(d.catalogue.choices.active[0], "base-2");
        assert!(!d.catalogue.studio && !d.brush_open);
        send(&mut d, Source::Pen, Phase::Down, pos, 400_000);
        send(&mut d, Source::Pen, Phase::Up, pos - vec2(39., 1.), 510_000);
        assert_eq!(d.catalogue.choices.active[0], "base-0");
        assert!(d.tool == Tool::Brush && !d.editor.drawing());
    }

    #[test]
    fn scrolling_vertical_motion_another_contact_and_focus_loss_disarm_the_hold() {
        let mut d = desk(Mode::Sketch);
        let pos = button(&d, Tool::Eraser);
        let keys = d.catalogue.choices.active.clone();
        for case in 0..6 {
            let t = case * 1_000_000;
            send(&mut d, Source::Pen, Phase::Down, pos, t);
            assert!(d.input.brush_buttons.captured());
            match case {
                0 => send(&mut d, Source::Pen, Phase::Move, pos + vec2(2., 26.), t + 500_000),
                1 => d.event(Event::Scroll { x: pos.x * d.ppp, y: pos.y * d.ppp, dx: 0., dy: 30. }),
                2 => {
                    send(&mut d, Source::Finger, Phase::Down, pos, t + 100_000);
                    send(&mut d, Source::Finger, Phase::Up, pos, t + 130_000);
                }
                3 => send(&mut d, Source::Pen, Phase::Cancel, pos, t + 100_000),
                4 => {
                    d.choose_layout(Mode::Float);
                    send(&mut d, Source::Pen, Phase::Up, pos, t + 550_000);
                    d.choose_layout(Mode::Sketch);
                }
                _ => d.event(Event::Focus(false)),
            }
            send(&mut d, Source::Pen, Phase::Up, pos, t + 600_000);
            assert!(d.tool == Tool::Brush && !d.input.brush_buttons.captured());
            assert_eq!(d.catalogue.choices.active, keys);
            assert!(!d.brush_open && !d.catalogue.studio && !d.editor.drawing());
        }
    }
}
