//! Compact touch workspaces built from independent, hit-tested native surfaces.
use super::adjust::Param::*;
use super::*;
use crate::shell::{anchor, position};
use egui::{Area, CornerRadius, Pos2, TopBottomPanel};
mod islands;
use islands::*;

fn surface(
    ctx: &Context,
    id: &'static str,
    at: Pos2,
    size: Vec2,
    body: impl FnOnce(&mut Ui, Rect),
) {
    if size.x < 1. || size.y < 1. {
        return;
    }
    Area::new(id.into())
        .fixed_pos(at)
        .movable(false)
        .constrain(false)
        .fade_in(false)
        .default_size(size)
        .show(ctx, |ui| {
            let origin = ui.min_rect().min;
            let r = Rect::from_min_size(origin, size);
            ui.set_min_size(size);
            ui.set_max_size(size);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            body(ui, r);
        });
}
fn island(ui: &Ui, r: Rect, radius: f32) {
    let c = color(ui);
    let bg = if ui.visuals().dark_mode && c.mist.r() < 50 {
        C::from_rgb(43, 44, 47)
    } else {
        c.mist
    };
    ui.painter().rect_filled(
        r.translate(vec2(0., 2.)).expand(1.),
        radius + 1.,
        C::from_black_alpha(20),
    );
    ui.painter()
        .rect(r, radius, bg, Stroke::new(1., c.edge), StrokeKind::Inside);
}
fn pad_height(screen: Rect) -> f32 {
    if screen.height() <= 680. {
        49.
    } else if screen.width() < 1010. {
        52.
    } else {
        56.
    }
}
fn brush_width(width: f32) -> f32 {
    if width < 390. {
        (width * 0.115).clamp(24., 39.)
    } else if width < 600. {
        40.
    } else if width < 970. {
        44.
    } else {
        47.
    }
}
fn separator(ui: &Ui, x: f32, y: f32) {
    ui.painter()
        .vline(x, y - 10.5..=y + 10.5, Stroke::new(1., color(ui).edge));
}
fn touch_button(ui: &Ui, r: Rect, tip: &str, icon: Icon, active: bool, sz: f32) -> egui::Response {
    let c = color(ui);
    let hit = ui.interact(r, ui.id().with(tip), Sense::click());
    let hot = hit.hovered();
    if active || hot {
        let fill = if active { c.pink } else { c.hover };
        ui.painter().rect_filled(r.shrink(2.), 9., fill);
    }
    glyph(
        ui,
        r,
        icon,
        sz.min(r.width() * 0.58),
        if active { c.accent } else { c.text },
    );
    hit.on_hover_text(tip)
}

impl Desk {
    fn touch_menu(&mut self, ui: &mut Ui, r: Rect) {
        let res = touch_button(ui, r, "工具", Icon::LayoutGrid, false, 20.);
        popup(ui, "tool-menu", &res, |ui| {
            egui::ScrollArea::vertical()
                .max_height((ui.ctx().screen_rect().height() - 130.).max(90.))
                .show(ui, |ui| self.tool_menu(ui));
        });
    }
    fn layer_trigger(&mut self, ui: &Ui, r: Rect) {
        let on = self.panel;
        if touch_button(ui, r, "图层", Icon::Layers, on, 21.).clicked() {
            self.shell.options.rail = true;
            self.panel = !self.panel;
            if self.panel && !self.shell.options.pinned {
                self.brush_open = false;
                if !self.dock.color_pinned() {
                    self.shell.palette = false;
                }
            }
        }
        if on && self.shell.active_layout == Mode::Tablet {
            ui.painter().hline(
                r.center().x - 8.5..=r.center().x + 8.5,
                r.bottom() + 3.,
                Stroke::new(2., color(ui).accent),
            );
        }
    }
    fn paint_tool(&mut self, ui: &Ui, r: Rect, tool: Tool, mode: Mode) {
        let c = color(ui);
        let active = self.input.ink_tool() && self.selection_tool_id().is_none() && self.tool == tool;
        let (symbol, tip) = match tool {
            Tool::Brush => (Icon::Brush, "画笔"),
            Tool::Smudge => (Icon::Fingerprint, "涂抹"),
            Tool::Eraser => (Icon::Eraser, "橡皮擦"),
        };
        let hit = ui.interact(r, ui.id().with(("quick-brush", tip)), Sense::click());
        let sketch = mode == Mode::Sketch;
        let on = active && (!sketch || self.brush_open);
        if on || hit.hovered() {
            let bg = if sketch {
                c.hover
            } else if on {
                c.pink
            } else {
                c.hover
            };
            ui.painter()
                .rect_filled(r.shrink(2.), if sketch { 23. } else { 9. }, bg);
        }
        if mode == Mode::Tablet && active {
            ui.painter().hline(
                r.center().x - 8.5..=r.center().x + 8.5,
                r.bottom() + 3.,
                Stroke::new(2., c.accent),
            );
        }
        let fg = if active {
            if sketch { c.text } else { c.accent }
        } else if sketch && !hit.hovered() {
            c.grip
        } else {
            c.text
        };
        glyph(
            ui,
            r,
            symbol,
            (if sketch { 19_f32 } else { 21. }).min(0.59 * r.width()),
            fg,
        );
        if hit.secondary_clicked() {
            self.select_tool(tool);
            self.run_command(313);
        } else if hit.clicked() {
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
        hit.on_hover_text(format!("{tip} · 再次轻点打开笔刷库"));
    }
    fn touch_left(&mut self, ui: &mut Ui, r: Rect) {
        let w = r.width();
        let y = r.center().y;
        let home = if w > 162. { 86. } else { 46. };
        self.back_to_library(ui, cell(r.left() + 5., y - 20., home, 40.), true);
        let mut x = r.left() + home + 14.;
        if w <= 105. {
            return;
        }
        separator(ui, x, y);
        x += 9.;
        if r.right() - x >= 78. {
            let mut quick = section(ui, "quick", cell(x, y - 19., 38., 38.));
            quick.horizontal(|ui| self.shortcut_bar(ui, true));
            x += 44.;
        }
        for (code, symbol) in [
            (319, Icon::Sparkles),
            (272, Icon::Lasso),
            (264, Icon::MousePointer2),
        ] {
            if r.right() - x < 88. || !self.supports_command(code) {
                continue;
            }
            if touch_button(
                ui,
                cell(x, y - 21., 43., 42.),
                self.shortcuts.title(code),
                symbol,
                self.tool_id() == code,
                21.,
            )
            .clicked()
            {
                self.run_command(code);
            }
            x += 47.;
        }
        if r.right() - x >= 38. {
            self.touch_menu(ui, cell(x, y - 21., 41., 42.));
            x += 43.;
        }
        if r.right() - x > 68. {
            let i = touch_button(
                ui,
                cell(x, y - 21., 41., 42.),
                "选择",
                Icon::SquircleDashed,
                false,
                20.,
            );
            popup(ui, "pad-select", &i, |ui| self.selection_menu(ui));
            x += 47.;
        }
        if r.right() - x >= 42. {
            let i = touch_button(
                ui,
                cell(x, y - 21., 41., 42.),
                "编辑",
                Icon::MousePointer2,
                false,
                20.,
            );
            popup(ui, "pad-edit", &i, |ui| {
                self.command_menu(ui, [26, 27, 109, 110, 115, 116, 117, 127, 213, 214])
            });
            x += 46.;
        }
        if r.right() - x >= 40.
            && touch_button(
                ui,
                cell(x, y - 21., 40., 42.),
                "保存",
                Icon::Save,
                false,
                19.,
            )
            .clicked()
        {
            self.save_project();
        }
    }
    fn touch_workspace(&mut self, ui: &Ui, r: Rect, mode: Mode) {
        let c = color(ui);
        let hit = ui.interact(r, ui.id().with("layout-selector"), Sense::click());
        if self.shell.chooser || hit.hovered() {
            ui.painter().rect_filled(r.shrink(2.), 6., c.hover);
        }
        let tint = if self.shell.chooser { c.accent } else { c.sub };
        if r.width() >= 66. {
            glyph(
                ui,
                cell(r.left() + 2., r.top(), 22., r.height()),
                Icon::Tablet,
                17.,
                tint,
            );
            center(
                ui,
                cell(r.left() + 24., r.top(), 30., r.height()),
                mode.title(),
                12.,
                tint,
            );
            glyph(
                ui,
                cell(r.right() - 16., r.top(), 14., r.height()),
                Icon::ChevronDown,
                11.,
                tint,
            );
        } else {
            glyph(ui, r, Icon::Tablet, 19., tint);
        }
        if hit.on_hover_text("界面布局").clicked() {
            self.shell.chooser = !self.shell.chooser;
        }
    }
    fn tablet_cluster(&mut self, ui: &Ui, r: Rect, screen: Rect, unit: f32) {
        for (i, tool) in [Tool::Brush, Tool::Smudge, Tool::Eraser]
            .into_iter()
            .enumerate()
        {
            self.paint_tool(
                ui,
                cell(r.left() + unit * i as f32, r.top(), unit, r.height()),
                tool,
                Mode::Tablet,
            );
        }
        self.layer_trigger(ui, cell(r.left() + 3. * unit, r.top(), unit, r.height()));
        let disc = cell(r.left() + 4. * unit, r.top(), unit, r.height());
        self.color_disc(ui, disc, r, screen, Mode::Tablet);
    }
    pub(super) fn tablet_bar(&mut self, ctx: &Context) {
        let screen = ctx.screen_rect();
        let height = pad_height(screen);
        let win = self.shell.window_width();
        let width = screen.width() - win;
        let unit = brush_width(width);
        let attached = self.shell.options.tablet_cluster.is_none();
        let size = vec2(5. * unit, height.min(47.));
        let c = Chrome::from_visuals(&ctx.style().visuals);
        TopBottomPanel::top("tablet-bar")
            .exact_height(height)
            .frame(frame(c.sheet, 0, 0))
            .show(ctx, |ui| {
                let r = ui.max_rect();
                let y = r.center().y;
                self.window_buttons(ui, r);
                let mut x = r.right() - win - (if width >= 530. { 11. } else { 2. });
                if attached {
                    x -= size.x;
                    self.tablet_cluster(ui, cell(x, y - size.y / 2., size.x, size.y), screen, unit);
                    x -= 8.;
                    if width > 490. {
                        separator(ui, x, y);
                    }
                }
                if width > 660. {
                    x -= 53.;
                    if touch_button(
                        ui,
                        cell(x, y - 21., 42., 42.),
                        "素材库",
                        Icon::Library,
                        false,
                        20.,
                    )
                    .clicked()
                    {
                        self.materials.open = true;
                    }
                }
                let layout = if width > 688. { 71. } else { 36. };
                x -= layout + 7.;
                self.touch_workspace(ui, cell(x, y - 20., layout, 40.), Mode::Tablet);
                let avail = (x - r.left() - 8.).max(0.);
                let left = if avail > 650. {
                    343.
                } else {
                    (avail - 120.).max(avail.min(165.)).min(302.)
                };
                if left > 88. {
                    self.touch_left(ui, cell(r.left() + 10., r.top(), left, height));
                } else {
                    self.touch_menu(ui, cell(r.left(), y - 19., 38., 38.));
                }
                let gap = cell(r.left() + left + 16., r.top(), avail - left - 10., height);
                if gap.width() > 65. {
                    self.window_drag(ui, gap);
                    let w = gap.width().min(222.);
                    let centre = (r.center().x - 18.).clamp(
                        gap.left() + w * 0.5,
                        (gap.right() - w * 0.5).max(gap.left() + w * 0.5),
                    );
                    self.project_title(ui, cell(centre - w / 2., y - 19., w, 38.), true);
                }
                ui.painter()
                    .hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1., c.edge));
            });
    }
    fn tablet_bodies(&mut self, ctx: &Context, s: Rect) {
        let h = pad_height(s);
        let width = s.width() - self.shell.window_width();
        let unit = brush_width(width);
        if let Some(p) = self.shell.options.tablet_cluster {
            let size = vec2(5. * unit, h.min(47.));
            let at = position(Some(p), s.left_top(), s, size);
            surface(ctx, "tablet-brush-row", at, size, |ui, r| {
                island(ui, r, 12.);
                self.tablet_cluster(ui, r, s, unit);
            });
        }
        if self.shell.options.tools {
            let r = self.tablet_rail(s);
            surface(ctx, "thumb-rails", r.min, r.size(), |ui, r| {
                let y = r.top();
                let x = r.left() + 4.;
                let h = r.height();
                let w = r.width() - 8.;
                let part = if h >= 337. { 100. } else { 0. };
                let track = h - part;
                island(ui, cell(r.left(), y, r.width(), track), 12.);
                let cap = (track * 0.09).clamp(24., 36.);
                let centre = (track * 0.107).clamp(25., 44.);
                let length = (track - centre - 2. * cap) / 2.;
                self.slider_value(ui, cell(x, y, w, cap), Size);
                self.slider_touch(ui, cell(x, y + cap, w, length), Size, true);
                let pipette = cell(x, y + cap + length, w, centre);
                if touch_button(ui, pipette, "吸管", Icon::Pipette, self.input.picker, 17.)
                    .clicked()
                {
                    if self.input.picker {
                        self.input.clear_tools();
                    } else {
                        self.run_command(261);
                    }
                }
                self.slider_touch(ui, cell(x, pipette.bottom(), w, length), Power, true);
                self.slider_value(ui, cell(x, y + track - cap, w, cap), Power);
                if part > 0. {
                    island(ui, cell(r.left(), r.bottom() - 88., r.width(), 88.), 12.);
                    self.undo_icon(ui, cell(x, r.bottom() - 84., w, 40.), false, 18.);
                    self.undo_icon(ui, cell(x, r.bottom() - 44., w, 40.), true, 18.);
                }
            });
        }
    }
    pub(super) fn touch_bars(&mut self, ctx: &Context, mode: Mode) {
        let screen = ctx.screen_rect();
        match mode {
            Mode::Tablet => self.tablet_bodies(ctx, screen),
            Mode::Float => self.float_bodies(ctx, screen),
            Mode::Sketch => self.sketch_bodies(ctx, screen),
            _ => {}
        }
        if mode != Mode::Sketch && self.shell.options.footer {
            self.floating_footer(ctx, screen);
        }
        if !self.message.is_empty() {
            let font = egui::FontId::proportional(13.);
            let paint = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::new("workbench-note"),
            ));
            let galley = paint.layout(
                self.message.chars().take(180).collect(),
                font,
                C::WHITE,
                (screen.width() - 98.).clamp(110., 470.),
            );
            let area = Rect::from_center_size(
                pos2(screen.center().x, screen.bottom() - 84.),
                galley.size() + vec2(24., 15.),
            );
            paint.rect_filled(area, 9., C::from_black_alpha(198));
            paint.galley(area.min + vec2(12., 7.5), galley, C::WHITE);
        }
    }
    pub(crate) fn fit_around_controls(&mut self, bounds: Rect) {
        if !self.view.fitted || self.focus {
            return;
        }
        let mode = self.shell.active_layout;
        if mode == Mode::Desktop {
            return;
        }
        let full = self.context.screen_rect();
        let (w, h) = (bounds.width(), bounds.height());
        let margin = (h * 0.095).min(68.);
        let gap = 10_f32.min(margin * 0.25);
        if mode == Mode::Sketch {
            let top = sketch_size(full, self.shell.window_width()).y;
            self.view.pan.y = top / 2.;
            self.view.zoom = self
                .view
                .zoom
                .min((h - top - margin) / self.view.size.y)
                .max(0.005);
            return;
        }
        let (mut left, mut right, mut bottom) = (0., 0., 0.);
        if self.shell.options.tools {
            let dock = if mode == Mode::Tablet {
                self.tablet_rail(full)
            } else {
                self.float_rail(full)
            };
            let near = dock.width() + 32.;
            let lo = dock.right() - bounds.left();
            let hi = bounds.right() - dock.left();
            if dock.intersects(bounds) {
                if lo > 0. && lo <= near {
                    left = lo;
                } else if hi > 0. && hi <= near {
                    right = hi;
                }
            }
        }
        if self.shell.options.footer {
            let r = self.footer_rect(full);
            if r.intersects(bounds) && r.bottom() >= bounds.bottom() - 40. {
                bottom = (bounds.bottom() - r.top()).max(0.);
            }
        }
        let avail = vec2(w - left - right, h - bottom) - Vec2::splat(2. * gap);
        let v = &mut self.view;
        v.zoom = v
            .zoom
            .min(avail.x / v.size.x)
            .min(avail.y / v.size.y)
            .max(0.005);
        let spare = (bounds.size() - v.size * v.zoom) * 0.5 - Vec2::splat(gap);
        v.pan = vec2(
            0_f32.max(left - spare.x).min(spare.x - right),
            (spare.y - bottom).min(0.),
        );
    }
}
