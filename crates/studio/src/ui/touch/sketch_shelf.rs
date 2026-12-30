//! The transient brush shelf follows the active control. Its coordinates
//! never enter the persistent window state used by detached palettes.
use super::*;
use crate::{Pointer, Source};

const GAP: f32 = 7.;
const TITLE: f32 = 41.;

fn shelf_rect(screen: Rect, bar: Rect, anchor: Pos2, top: f32, dock: Option<Rect>, quick: Rect) -> Rect {
    let mut safe = screen.shrink2(vec2(GAP.min(screen.width() * 0.1), GAP.min(screen.height() * 0.1)));
    if let Some(side) = dock.filter(|r| r.intersects(safe)) {
        if side.center().x < safe.center().x && safe.right() - side.right() >= 256. {
            safe.min.x = side.right() + GAP;
        } else if side.center().x >= safe.center().x && side.left() - safe.left() >= 256. {
            safe.max.x = side.left() - GAP;
        }
    }
    let width = 344_f32.min(safe.width());
    let mut x_min = safe.left();
    let mut x_max = (safe.right() - width).max(x_min);
    if quick.center().x < safe.center().x && quick.right() + GAP <= x_max {
        x_min = x_min.max(quick.right() + GAP);
    } else if quick.center().x >= safe.center().x && quick.left() - GAP - width >= x_min {
        x_max = x_max.min(quick.left() - GAP - width);
    }
    let left = (anchor.x - width * 0.5).clamp(x_min, x_max);
    let first = if safe.bottom() - top >= 220. { top.max(safe.top()) } else { safe.top() };
    let y0 = (bar.bottom() + GAP).max(first);
    let y1 = (bar.top() - GAP).min(safe.bottom());
    let below = safe.bottom() - y0;
    let above = y1 - first;
    let up = below < 616. && above > below;
    let room = if up { above } else { below };
    // If neither side fits, keep the heading and scrollable body available
    // even in a very short split-screen window.
    let height = if room < 220. { safe.bottom() - first } else { room }.min(616.);
    let y = if up { y1 - height } else { y0 }.clamp(first, (safe.bottom() - height).max(first));
    Rect::from_min_size(pos2(left, y), vec2(width, height))
}

impl Desk {
    pub(crate) fn dismiss_sketch_panel(&mut self, p: Pointer, pos: Pos2) -> bool {
        if self.shell.active_layout != Mode::Sketch || self.shell.options.pinned
            || self.focus || self.creative_active() || self.input.ui.is_some()
            || self.input.gesture.active() || self.input.sampling.is_some()
            || self.input.picker || self.input.space || self.raw.modifiers.alt || p.buttons & 6 != 0
        {
            return false;
        }
        let brush = self.brush_open && !self.catalogue.pinned;
        let palette = self.shell.palette && !self.dock.color_pinned();
        let layers = self.panel && self.shell.options.rail && !self.pad_layer_strip();
        if !(brush || palette || layers) || !self.in_canvas(pos) {
            return false;
        }
        if self.context.memory(|m| m.any_popup_open()) {
            // The first outside press belongs to the in-panel menu.
            return true;
        }
        if brush { self.brush_open = false; }
        if palette { self.shell.palette = false; }
        if layers { self.panel = false; }
        self.context.request_repaint();
        matches!(p.source, Source::Finger | Source::Mouse)
    }

    pub(crate) fn sketch_brush_window(&mut self, ctx: &Context) -> bool {
        if self.shell.active_layout != Mode::Sketch || self.creative_active()
            || self.focus || self.shell.options.pinned || self.catalogue.pinned
        {
            return false;
        }
        let Some(button) = self.input.brush_buttons.sketch_anchor(self.tool, self.frame_count)
            else { return false; };
        let Some(hot) = self.shell.hot.filter(|hot| hot.mode == Mode::Sketch)
            else { return false; };
        let s = ctx.screen_rect();
        let top = s.top() + if self.projects.tabs.is_empty() { 57. } else { 102. };
        let bounds = shelf_rect(s, hot.toolbar, button.center(), top, self.ai.dock_bounds(),
            self.sketch_geometry(s).quick);
        let mut close = false;
        let _shown = Area::new("sketch-brush-library".into())
            .fixed_pos(bounds.min)
            .movable(false)
            .constrain(false)
            .fade_in(false)
            .default_size(bounds.size())
            .show(ctx, |ui| {
                ui.set_max_size(bounds.size());
                ui.set_min_size(bounds.size());
                let r = Rect::from_min_size(ui.min_rect().min, bounds.size());
                ui.set_clip_rect(ui.clip_rect().intersect(r));
                let c = color(ui);
                ui.painter().rect(r, 10., c.sheet, Stroke::new(1., c.edge), StrokeKind::Inside);
                let head = cell(r.left() + 13., r.top(), r.width() - 56., TITLE);
                label(ui, head, "笔刷库", 14., c.text);
                close = c.icon(ui, cell(r.right() - 43., r.top() + 1., 39., TITLE - 2.),
                    "关闭笔刷库", Icon::X, 18., false).clicked();
                ui.painter().hline(r.x_range(), head.bottom(), Stroke::new(1., c.edge));
                let content = cell(r.left() + 8., head.bottom() + 4., r.width() - 16., r.height() - TITLE - 10.);
                if !content.is_positive() { return; }
                let mut body = section(ui, "shelf-frame", content);
                let extent = content.size().max(vec2(246., 236.));
                let mut shelf = |ui: &mut Ui| {
                    let (r, _) = ui.allocate_exact_size(extent, Sense::hover());
                    let mut panel = section(ui, "shelf", r);
                    panel.spacing_mut().item_spacing = vec2(4., 3.);
                    close |= self.brush_shelf(&mut panel, None);
                };
                if extent == content.size() {
                    shelf(&mut body);
                } else {
                    egui::ScrollArea::new([extent.x > content.width(), extent.y > content.height()])
                        .auto_shrink([false, false]).show(&mut body, shelf);
                }
            });
        #[cfg(test)]
        ctx.data_mut(|m| m.insert_temp(egui::Id::new("sketch-brush-frame"), _shown.response.rect));
        if close { self.brush_open = false; }
        true
    }
}

#[cfg(test)]
mod tests;
