//! The colour button owns its contact all the way to lift or cancellation.
//! No temporary tool, brush, history transaction or document edit is required.
use super::{Mode, anchor};
use crate::{Phase, Pointer, Source, desk::Desk, gesture::Profile};
use egui::{Color32 as C, Context, LayerId, Order, Pos2, Rect, Sense, Stroke, Ui, vec2};
use mousedraw_canvas::{sample_span, tiles};
use std::time::Instant;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub struct Target {
    pub button: Rect,
    pub toolbar: Rect,
    pub layer: LayerId,
    pub screen: Rect,
    pub mode: Mode,
    settings_on_tap: bool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Intent {
    Tap,
    Pick,
    Move,
}
#[derive(Clone, Copy)]
pub struct Capture {
    creative:bool,
    project: u64,
    tool: u16,
    layout: Mode,
    requested: Mode,
    profile: Profile,
    scale: f32,
    view: crate::View,
    owner: (Source, u64),
    started: u64,
    feedback: Instant,
    initial: Pos2,
    last: Pos2,
    intent: Intent,
    target: Target,
    original: Option<[f32; 2]>,
    before: [u8; 3],
    preview: Option<[u8; 3]>,
    pending: bool,
}

fn long_drag(profile: Profile, mode: Mode, creative: bool) -> bool {
    creative || mode == Mode::Sketch || profile != Profile::Workbench
}

fn cluster_anchor(prefs: &mut super::Options, mode: Mode, creative: bool) -> &mut Option<[f32; 2]> {
    if creative { return &mut prefs.creative_anchor; }
    match mode {
        Mode::Sketch => &mut prefs.header,
        Mode::Float => &mut prefs.floating,
        _ => &mut prefs.tablet_cluster,
    }
}

impl Capture {
    pub(crate) fn sketch_hint(&self) -> Option<(Instant, &'static str)> {
        if self.creative || self.target.mode != Mode::Sketch || self.intent != Intent::Tap {
            return None;
        }
        Some((self.feedback, if self.target.settings_on_tap { "涂抹设置" } else { "前景色" }))
    }

    pub(crate) fn moving_header(&self) -> bool {
        self.intent == Intent::Move && self.target.mode == Mode::Sketch && !self.creative
    }

    pub(crate) fn rollback_anchor(&self, prefs: &mut super::Options) {
        if self.intent == Intent::Move {
            *cluster_anchor(prefs, self.target.mode, self.creative) = self.original;
        }
    }

    fn valid(&self, d: &Desk) -> bool {
        self.project == d.projects.current.key && self.tool == d.tool_id()
            && self.creative == d.creative_active() && self.profile == d.controls.profile
            && self.layout == d.shell.active_layout && self.requested == d.shell.options.layout
            && self.scale == d.ppp && self.view.rect == d.view.rect
            && self.view.pan == d.view.pan && self.view.zoom == d.view.zoom
            && self.view.radians == d.view.radians && self.view.mirror == d.view.mirror
            && self.view.size == d.view.size
            && !d.gallery.open && !d.close && !d.shell.settings && !d.focus
            && !d.projects.modal() && !d.shortcuts.modal() && !d.lan.open
    }

    fn classify(&self, travel: f32, now: u64) -> Intent {
        if self.intent != Intent::Tap { return self.intent; }
        let held = now.saturating_sub(self.started) >= 400_000
            && long_drag(self.profile, self.target.mode, self.creative);
        let threshold = if held && self.target.mode == Mode::Sketch {
            3.
        } else if self.owner.0 == Source::Finger {
            7.
        } else {
            4.
        };
        if travel < threshold { Intent::Tap }
        else if held { Intent::Move }
        else { Intent::Pick }
    }
}
fn rgb([r, g, b]: [u8; 3]) -> C {
    C::from_rgb(r, g, b)
}
impl Desk {
    pub(crate) fn show_outline(&self) -> bool {
        self.shell.options.brush_outline.unwrap_or(!self.android)
            && (self.controls.hover || !self.input.hovering_pen)
    }
    pub(crate) fn sample_color(&self, pos: Pos2) -> Option<[u8; 3]> {
        if !self.view.hit(pos) {
            return None;
        }
        let p = self.view.document(pos);
        let doc = self.editor.doc();
        if p.x < 0. || p.y < 0. || p.x >= doc.width as f32 || p.y >= doc.height as f32 {
            return None;
        }
        let (x, y) = (p.x as u32, p.y as u32);
        let r = self.shell.options.sample_side.min(101) / 2;
        let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(doc.width));
        let mut words = [[0; 4]; 101];
        let row = &mut words[..(x1 - x0) as usize];
        let mut accum = [0u64; 3];
        let mut weight = 0u64;
        for yy in y.saturating_sub(r)..(y + r + 1).min(doc.height) {
            if self.shell.options.sample_all {
                sample_span(doc, x0, yy, true, row);
            } else if doc.edit_mask {
                let layer = doc.active_layer();
                for (pixel, xx) in row.iter_mut().zip(x0..x1) {
                    let value = layer
                        .mask
                        .as_ref()
                        .and_then(|m| m.tile(tiles::coord(xx, yy)))
                        .map_or(layer.mask_default, |t| t.pixels()[tiles::offset(xx, yy)][3]);
                    *pixel = [value, value, value, u16::MAX];
                }
            } else {
                for (pixel, xx) in row.iter_mut().zip(x0..x1) {
                    *pixel = doc.current_plane().pixel(xx, yy);
                }
            }
            for px in row.iter() {
                let a = u64::from(px[3]);
                for k in 0..3 {
                    accum[k] += u64::from(px[k]) * a;
                }
                weight += a;
            }
        }
        if weight == 0 {
            return None;
        }
        let den = weight * 257;
        Some(accum.map(|sum| ((sum + den / 2) / den) as u8))
    }
    fn clean_pick(&self, p: Pos2, target: Target) -> Option<[u8; 3]> {
        if target.toolbar.contains(p) || !self.in_canvas(p) {
            return None;
        }
        self.sample_color(p)
    }
    pub fn cancel_swatch(&mut self) -> bool {
        let Some(t) = self.input.swatch.take() else {
            return false;
        };
        t.rollback_anchor(&mut self.shell.options);
        self.context.request_repaint();
        true
    }

    fn tap_swatch(&mut self, target: Target) {
        if target.settings_on_tap {
            self.shell.tray.close();
            self.run_command(313);
        } else {
            if self.creative_active() && !self.shell.palette {
                self.dock.color_page(373);
                self.shell.foreground = Some(true);
                self.creative_cancel();
            }
            self.shell.palette = !self.shell.palette;
            if target.mode == Mode::Sketch && self.shell.palette && !self.creative_active()
                && !self.shell.options.pinned
            {
                if !self.catalogue.pinned {
                    self.brush_open = false;
                }
                self.panel = false;
            }
        }
    }

    pub(crate) fn tap_sketch_swatch_at(&mut self, pos: Pos2) -> bool {
        let Some(target) = self.shell.hot.filter(|t| t.mode == Mode::Sketch && t.button.contains(pos))
            else { return false; };
        if self.creative_active() || !self.workbench_available(pos) { return false; }
        self.shell.tray.close();
        self.tap_swatch(target);
        true
    }
    fn capture_cluster(&mut self, p: Pointer, pos: Pos2, target: Target, intent: Intent) {
        let creative = self.creative_active();
        self.shell.tray.close();
        self.input.swatch = Some(Capture {
            creative,
            project: self.projects.current.key,
            tool: self.tool_id(),
            layout: self.shell.active_layout,
            requested: self.shell.options.layout,
            profile: self.controls.profile,
            scale: self.ppp,
            view: self.view,
            owner: (p.source, p.id),
            started: p.time_us,
            feedback: Instant::now(),
            initial: pos,
            last: pos,
            intent,
            target,
            original: *cluster_anchor(&mut self.shell.options, target.mode, creative),
            before: self.color,
            preview: None,
            pending: false,
        });
        self.input.hover = None;
    }

    /// Transfer a held brush button or dial to the same drag owner as the
    /// colour button. The caller must reject a previous swipe or adjustment.
    pub(crate) fn take_sketch_drag(
        &mut self, p: Pointer, pos: Pos2, origin: Pos2, elapsed_us: u64, layer: LayerId,
    ) -> bool {
        let delta = pos - origin;
        if elapsed_us < 400_000 || delta.x.abs().max(delta.y.abs()) < 3.
            || !matches!(p.phase, Phase::Move | Phase::Up) || !pos.is_finite()
            || self.shell.active_layout != Mode::Sketch || self.creative_active()
            || self.input.swatch.is_some() || self.focus || !self.workbench_available(origin)
        {
            return false;
        }
        let Some(target) = self.shell.hot.filter(|target|
            target.mode == Mode::Sketch && target.layer == layer && target.toolbar.contains(origin)
        ) else { return false; };
        if self.context.layer_id_at(origin).is_some_and(|l| l != layer && l.order > Order::Background) {
            return false;
        }
        self.capture_cluster(p, origin, target, Intent::Move);
        self.swatch_pointer(p, pos)
    }

    pub(crate) fn swatch_pointer(&mut self, p: Pointer, pos: Pos2) -> bool {
        let id = (p.source, p.id);
        if self.input.swatch.is_none() {
            if p.phase != Phase::Down
                || p.buttons & 6 != 0
                || self.input.ui.is_some()
                || self.input.contact.is_some()
                || self.input.pan.is_some()
                || self.input.sampling.is_some()
                || self.input.gesture.active()
                || self.close
                || self.lan.open
                || self.projects.modal()
                || self.shell.adjust.modal()
                || self.shell.action_dialog.is_some()
                || self.catalogue.pen_open
                || self.catalogue.studio
                || self.shell.settings
                || self.shortcuts.modal()
                || self.materials.modal()
                || self.gallery.open
                || self.focus
            {
                return false;
            }
            let Some(target) = self.shell.hot.filter(|t| t.button.contains(pos)) else {
                return false;
            };
            if let Some(layer) = self.context.layer_id_at(pos)
                && layer != target.layer
                && layer.order > Order::Background
            {
                return false;
            }
            if self.input.palette_pick.is_some() {
                self.cancel_pick();
            }
            self.capture_cluster(p, pos, target, Intent::Tap);
            self.timing.control();
            self.raw.events.push(egui::Event::PointerGone);
            return true;
        }
        let Some(mut tracker) = self.input.swatch else {
            return false;
        };
        if tracker.owner != id {
            if tracker.owner.0 == Source::Finger && p.phase == Phase::Down
                && matches!(p.source, Source::Pen | Source::Eraser)
            {
                self.cancel_swatch();
                return false;
            }
            return true;
        }
        if !tracker.valid(self) || matches!(p.phase, Phase::Cancel | Phase::Leave | Phase::Hover)
            || !pos.is_finite()
        {
            self.cancel_swatch();
            return true;
        }
        if !matches!(p.phase, Phase::Move | Phase::Up) {
            return true;
        }
        let delta = pos - tracker.initial;
        tracker.intent = tracker.classify(delta.x.abs().max(delta.y.abs()), p.time_us);
        self.timing.control();
        tracker.last = pos;
        let t = tracker.target;
        let done = p.phase == Phase::Up;
        match tracker.intent {
            Intent::Tap if done => self.tap_swatch(t),
            Intent::Pick if done => {
                if let Some(value) = self.clean_pick(pos, t) {
                    self.color = value;
                    self.shell.transparent = false;
                }
            }
            Intent::Pick => tracker.pending = true,
            Intent::Move => {
                let desired = t.toolbar.min + delta;
                let at = if tracker.moving_header() {
                    self.sketch_drop(t.screen, t.toolbar.size(), desired, done)
                } else { desired };
                *cluster_anchor(&mut self.shell.options, t.mode, tracker.creative) =
                    Some(anchor(at, t.screen, t.toolbar.size()));
            }
            _ => {}
        }
        self.input.swatch = (!done).then_some(tracker);
        true
    }
    /// Coalesce a burst into one sample per display frame. The final release
    /// always uses its own position, even if no intermediate frame ran.
    pub(crate) fn prepare_swatch(&mut self) {
        if self.input.swatch.is_some_and(|t| !t.valid(self)) {
            self.cancel_swatch();
        } else if let Some(mut t) = self.input.swatch
            && t.pending
        {
            t.preview = self.clean_pick(t.last, t.target);
            t.pending = false;
            self.input.swatch = Some(t);
        }
        self.shell.hot = None;
    }
    pub(crate) fn register_swatch(
        &mut self, ui: &Ui, button: Rect, toolbar: Rect, screen: Rect, mode: Mode,
        settings_on_tap: bool,
    ) {
        self.shell.hot = Some(Target {
            button, toolbar, screen, mode, settings_on_tap, layer: ui.layer_id(),
        });
    }
    pub(crate) fn color_disc(
        &mut self,
        ui: &Ui,
        button: Rect,
        toolbar: Rect,
        screen: Rect,
        mode: Mode,
    ) {
        self.register_swatch(ui, button, toolbar, screen, mode, false);
        let hit = ui.interact(button, ui.id().with("ink-color"), Sense::hover());
        let value = self
            .input
            .swatch
            .and_then(|t| t.preview)
            .unwrap_or(self.color);
        let sketch = mode == Mode::Sketch;
        let r = (button.height().min(button.width()) * 0.42).min(if sketch { 12.5 } else { 17. });
        let edge = if hit.hovered() {
            ui.visuals().selection.stroke.color
        } else {
            ui.visuals().widgets.noninteractive.bg_stroke.color
        };
        if sketch {
            if hit.hovered() || self.shell.palette {
                ui.painter().circle_filled(
                    button.center(),
                    button.width() * 0.49,
                    ui.visuals().widgets.hovered.weak_bg_fill,
                );
            }
            ui.painter()
                .circle(button.center(), r, rgb(value), Stroke::new(0.7, edge));
        } else {
            ui.painter().circle(
                button.center(),
                r,
                C::from_black_alpha(51),
                Stroke::new(1., edge),
            );
            ui.painter()
                .circle_filled(button.center(), r - 2.4, rgb(value));
        }
        if self.shell.transparent {
            let a = vec2(r * 0.68, -r * 0.68);
            ui.painter().line_segment(
                [button.center() - a, button.center() + a],
                Stroke::new(2., C::WHITE),
            );
        }
        if self.input.swatch.is_none() {
            hit.on_hover_text(if long_drag(self.controls.profile, mode, self.creative_active()) {
                "单击选色，直接拖到画布吸色，长按拖动工具栏"
            } else {
                "单击选色，拖到画布吸色，拖回工具栏放弃取色"
            });
        }
    }
    pub(crate) fn pickup_ring(&self, ctx: &Context) {
        if let Some((center, before, sample)) = self.input.pick_feedback {
            self.paint_pick_ring(ctx, center, before, sample);
            return;
        }
        let Some(t) = self.input.swatch else {
            return;
        };
        if t.intent == Intent::Move {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            return;
        }
        if t.intent != Intent::Pick {
            return;
        }
        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        let Some(color) = t.preview else {
            return;
        };
        self.paint_pick_ring(ctx, t.last, t.before, color);
    }
    fn paint_pick_ring(&self, ctx: &Context, center: Pos2, before: [u8; 3], color: [u8; 3]) {
        ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
        let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, egui::Id::new("live-pick")));
        painter.circle_stroke(center, 32., Stroke::new(16., C::from_black_alpha(146)));
        for (offset, tint) in [(0., rgb(before)), (std::f32::consts::PI, rgb(color))] {
            let pts = (0..=40)
                .map(|i| {
                    center
                        + egui::Vec2::angled(offset + i as f32 * std::f32::consts::PI / 40.) * 32.
                })
                .collect();
            painter.add(egui::Shape::line(pts, Stroke::new(13., tint)));
        }
        painter.circle_stroke(center, 39., Stroke::new(1.2, C::WHITE));
        painter.circle_stroke(center, 3., Stroke::new(2., C::BLACK));
        painter.circle_stroke(center, 3., Stroke::new(1., C::WHITE));
    }
}
