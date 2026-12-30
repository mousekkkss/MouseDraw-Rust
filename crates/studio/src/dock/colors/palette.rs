//! A real egui overlay. Keep the header, target colors and navigation outside
//! the scroller so a keyboard or a short landscape viewport cannot hide them.
use super::*;
use crate::shell::{Mode, Theme};
use egui::{Id, Order, Response, Vec2};
use std::time::Duration;

#[derive(Default)]
pub(super) struct Panel {
    visible: bool,
    pin: bool,
    expanded: bool,
    anchor: Option<Pos2>,
    pub extra: bool,
    pub requested: Option<Page>,
    pub lock: Option<Rgb>,
    pub clear_history: bool,
    pub manage: bool,
    pub channels: usize,
    pub coordinates: Option<(Rgb, [f32; 4])>,
    hue_drag: Option<bool>,
    pipette: Option<(Pos2, Rgb)>,
    seed: Option<u64>,
    #[cfg(test)]
    pub wheel: Option<Rect>,
}

fn dock_position(s: Rect, button: Option<Rect>, anchor: Option<Pos2>, size: Vec2) -> Pos2 {
    let mut p = anchor.unwrap_or_else(|| match button {
        Some(b) => {
            let y = if b.bottom() + size.y + 9. <= s.bottom() {
                b.bottom() + 9.
            } else if b.top() - size.y - 7. >= s.top() {
                b.top() - size.y - 7.
            } else {
                (s.bottom() - size.y - 6.).max(s.top())
            };
            pos2(b.center().x - size.x * 0.5, y)
        }
        None => pos2(s.right() - size.x - 12., s.top() + 64.),
    });
    p.x = p.x.clamp(s.left(), (s.right() - size.x).max(s.left()));
    p.y = p.y.clamp(s.top(), (s.bottom() - size.y).max(s.top()));
    p
}

pub(super) fn shade_field(ui: &Ui, field: Rect, h: f32, model: Model) {
    let tint = color(rgb([h, 1., 1.]));
    if model == Model::Hsv {
        gradient(ui, field, [C::WHITE, tint, tint, C::WHITE]);
        gradient(
            ui,
            field,
            [C::TRANSPARENT, C::TRANSPARENT, C::BLACK, C::BLACK],
        );
    } else {
        gradient(ui, field, [C::GRAY, tint, tint, C::GRAY]);
        let mut top = field;
        top.max.y = field.center().y;
        let mut low = field;
        low.min.y = field.center().y;
        gradient(
            ui,
            top,
            [C::WHITE, C::WHITE, C::TRANSPARENT, C::TRANSPARENT],
        );
        gradient(
            ui,
            low,
            [C::TRANSPARENT, C::TRANSPARENT, C::BLACK, C::BLACK],
        );
    }
}

fn ring(ui: &Ui, at: Pos2, r: f32) {
    // One mesh for the six hue sectors and both antialiased edges.
    let mut mesh = Mesh::default();
    let px = 1. / ui.ctx().pixels_per_point().max(0.5);
    let inner = r * 0.78;
    for i in 0..=96u32 {
        let t = i as f32 / 96.;
        let (s, c) = (t * std::f32::consts::TAU).sin_cos();
        let dir = vec2(s, -c);
        let hue = color(rgb([t, 1., 1.]));
        for (d, v) in [
            (inner - px, C::TRANSPARENT),
            (inner, hue),
            (r - px, hue),
            (r, C::TRANSPARENT),
        ] {
            mesh.colored_vertex(at + dir * d, v);
        }
        if i > 0 {
            let a = 4 * i - 4;
            for from in a..a + 3 {
                mesh.add_triangle(from, from + 1, from + 5);
                mesh.add_triangle(from, from + 5, from + 4);
            }
        }
    }
    ui.painter().add(mesh);
}
fn cursor(ui: &Ui, p: Pos2, r: f32) {
    ui.painter()
        .circle_stroke(p, r + 1., Stroke::new(1.4, C::from_black_alpha(132)));
    ui.painter().circle_stroke(p, r, Stroke::new(1.9, C::WHITE));
    ui.painter()
        .circle_stroke(p, r - 1., Stroke::new(0.8, C::from_black_alpha(57)));
}

impl Colors {
    pub(in crate::dock) fn sketch_attached(&self)->bool{
        !self.panel.pin && !self.panel.expanded && (!self.panel.visible || self.panel.anchor.is_none())
    }
    pub fn pinned(&self) -> bool {
        self.panel.pin
    }
    pub fn release_textures(&mut self) {
        self.mix.release_texture();
    }
    /// Changing a page is separate from opening a window. The command dispatcher
    /// can therefore switch tools in an already pinned panel.
    pub fn page(&mut self, code: u16) {
        if let Some(page) = Page::code(code) {
            self.panel.requested = Some(page);
            self.settings.page = page;
            self.panel.clear_history = false;
            self.panel.hue_drag = None;
        }
    }

    pub fn palette(&mut self, ctx: &Context, desk: &mut Desk, swatches: &mut Vec<Rgb>, sketch_rect:Option<Rect>) {
        self.poll_storage(desk);
        let opening = desk.shell.palette && !self.panel.visible;
        let target = desk.shell.foreground.take();
        if opening || target.is_some() {
            self.background = !target.unwrap_or(true);
            self.hex_source = None;
            self.panel.hue_drag = None;
            if !self.panel.pin {
                self.panel.anchor = None;
            }
        }
        self.panel.visible = desk.shell.palette;
        let allowed = !desk.close
            && !desk.projects.modal()
            && !desk.lan.open
            && !desk.catalogue.studio
            && !desk.materials.modal()
            && !desk.gallery.open
            && !desk.shell.settings
            && !desk.shortcuts.modal()
            && !desk.shell.adjust.modal()
            && desk.shell.action_dialog.is_none();
        if self.panel.visible && allowed {
            self.overlay(ctx, desk, swatches, opening,sketch_rect);
        }
        if allowed && desk.input.palette_pick.is_some() && desk.input.sampling.is_none() {
            palette_hint(ctx, desk);
        }
        if !desk.shell.palette || !allowed || self.settings.page != Page::Mix {
            self.mix.end();
        }
        if !desk.shell.palette || !allowed {
            self.panel.pipette = None;
        }
        self.panel.visible = desk.shell.palette;
        let down = ctx.input(|i| i.pointer.any_down());
        let previous = self.settings.history.first().copied();
        let began = self
            .panel
            .seed
            .replace(desk.seed)
            .is_some_and(|seed| seed != desk.seed);
        let (_, foreground, background) = desk.committed_ink();
        if let Some(delay) = self.recent.track(
            &mut self.settings,
            [foreground, background],
            desk.now,
            down,
            (began || desk.input.contact.is_some())
                && desk.input.pick.is_none()
                && !desk.selections.painting()
                && !desk.editor.doc().edit_mask
                && desk.tool == mousedraw_canvas::Tool::Brush
                && !desk.shell.transparent,
        ) {
            ctx.request_repaint_after(Duration::from_secs_f64(delay));
        }
        if let Some(ink) = self.settings.history.first().copied()
            && Some(ink) != previous
        {
            self.auto_color(ink);
        }
        self.flush_library(desk);
        self.save_when_idle(ctx, desk, down);
    }

    fn overlay(&mut self, ctx: &Context, desk: &mut Desk, custom: &mut Vec<Rgb>, opening: bool,
        sketch_rect:Option<Rect>) {
        let screen = ctx.screen_rect();
        if screen.width() < 105. || screen.height() < 100. {
            return;
        }
        let sketch = desk.shell.active_layout == Mode::Sketch||desk.creative_active();
        let tiny = screen.height() < 375.;
        let title = if tiny {
            32.
        } else if sketch {
            42.
        } else {
            49.
        };
        let foot = if tiny { 40. } else { 52. };
        let bar = if tiny { 40. } else { 51. };
        let padding = if screen.width() < 330. { 7. } else { 12. };
        let normal = if sketch {
            vec2(344., 554.)
        } else {
            vec2(358., 708.)
        };
        let desired = if self.panel.expanded {
            vec2(620., 818.)
        } else {
            normal
        };
        let size = desired.min(screen.size() - vec2(8., 8.));
        let button = desk.shell.hot.map(|target| target.button).or_else(||desk.creative_color_button());
        let safe = screen.shrink(4.);
        let (pos, size) = if self.panel.expanded {
            (safe.center() - size * 0.5, size)
        } else if !self.panel.pin && self.panel.anchor.is_none()
            && let Some(bounds) = sketch_rect
        {
            (bounds.min, bounds.size())
        } else {
            (dock_position(safe, button, self.panel.anchor, size), size)
        };
        let mut c = Chrome::from_visuals(&ctx.style().visuals);
        if sketch && desk.shell.options.theme == Theme::Dark {
            c.sheet = C::from_rgb(38, 39, 41);
            c.edge = C::from_rgb(57, 58, 61);
            c.field = C::from_rgb(48, 49, 51);
            c.pink = C::from_rgb(80, 48, 56);
            c.mist = C::from_rgb(35, 36, 38);
        }
        let id = Id::new("studio-color-window");
        let mut close = false;
        let area = egui::Area::new(id)
            .order(Order::Middle)
            .fixed_pos(pos)
            .movable(false)
            .constrain(false)
            .show(ctx, |ui| {
                let (bounds, _) = ui.allocate_exact_size(size, Sense::hover());
                #[cfg(test)]
                ui.data_mut(|m|m.insert_temp(Id::new("sketch-color-frame"),bounds));
                let radius = if sketch { 10. } else { 16. };
                for i in (1..=12).rev() {
                    let v = i as f32;
                    ui.painter().rect_filled(
                        bounds.translate(vec2(0., 4.)).expand(v * 0.95),
                        radius + v * 0.65,
                        C::from_black_alpha(if sketch { 4 } else { 3 }),
                    );
                }
                ui.painter().rect(
                    bounds,
                    radius,
                    c.sheet,
                    Stroke::new(1., c.edge),
                    StrokeKind::Inside,
                );
                let mut sheet = section(ui, "studio-color-sheet", bounds);
                let ui = &mut sheet;
                let (x, y, w) = (bounds.left(), bounds.top(), bounds.width());
                let heading = cell(x + padding, y, (w - 100.).max(1.), title);
                let grab = ui.interact(
                    heading,
                    ui.make_persistent_id("color-title"),
                    Sense::click_and_drag(),
                );
                if grab.dragged() && !self.panel.expanded {
                    self.panel.anchor = Some(pos + grab.drag_delta());
                }
                label(
                    ui,
                    heading.shrink2(vec2(5., 0.)),
                    "颜色",
                    if sketch { 14. } else { 17. },
                    c.text,
                );
                glyph(
                    ui,
                    cell(heading.left() + 39., y, 16., title),
                    Icon::ChevronDown,
                    14.,
                    c.sub,
                );
                popup(ui, "all-color-pages", &grab, |ui| {
                    for (i, page) in Page::ALL.into_iter().enumerate() {
                        if command(ui, page.name(), true) {
                            self.page(373 + i as u16);
                        }
                    }
                });
                if c.icon(
                    ui,
                    cell(bounds.right() - 91., y + 3., 40., title - 6.),
                    "固定调色板",
                    Icon::Pin,
                    17.,
                    self.panel.pin,
                )
                .clicked()
                {
                    self.panel.pin = !self.panel.pin;
                    if self.panel.pin {
                        self.panel.anchor = Some(pos);
                    }
                }
                if c.icon(
                    ui,
                    cell(bounds.right() - 47., y + 3., 38., title - 6.),
                    "关闭调色板",
                    Icon::X,
                    19.,
                    false,
                )
                .clicked()
                {
                    close = true;
                }
                let rule = |at: f32| {
                    ui.painter()
                        .hline(bounds.x_range(), at, Stroke::new(1., c.edge));
                };
                rule(y + title);
                rule(bounds.bottom() - foot);
                self.targets(
                    ui,
                    desk,
                    cell(x + padding, y + title, w - 2. * padding, bar),
                    c,
                    &mut close,
                );
                let content = cell(
                    x + padding,
                    y + title + bar,
                    w - 2. * padding,
                    (size.y - title - bar - foot).max(1.),
                );
                let mut body = section(ui, "color-content", content);
                if content.width() >= 104. && content.height() > 1. {
                    egui::ScrollArea::vertical()
                        .id_salt(("color-page", self.settings.page as u8))
                        .auto_shrink([false, false])
                        .show(&mut body, |ui| {
                            ui.spacing_mut().item_spacing = vec2(5., 5.);
                            self.body(ui, desk, custom, c, sketch);
                        });
                }
                let footer = cell(x + 7., bounds.bottom() - foot + 6., w - 14., foot - 12.);
                self.tabs(ui, footer, c);
                if let Some((at, sample)) = self.panel.pipette {
                    let painter =
                        ctx.layer_painter(egui::LayerId::new(Order::Tooltip, id.with("pick")));
                    let p = at - vec2(0., 46.);
                    painter.circle(p, 22., color(sample), Stroke::new(3., C::WHITE));
                    painter.circle_stroke(at, 6., Stroke::new(1.5, C::BLACK));
                    painter.circle_stroke(at, 5., Stroke::new(1.5, C::WHITE));
                }
            });
        if opening {
            ctx.move_to_top(area.response.layer_id);
        }
        #[cfg(test)]
        ctx.data_mut(|m| m.insert_temp(Id::new("sketch-color-frame"), area.response.rect));
        // Floating popups belong to this panel even outside its rectangle.
        // A batched move can already be on the paper when the press is
        // processed. Use the press coordinate, not the last hover position.
        let outside = ctx.input(|i| i.events.iter().find_map(|event| match event {
            egui::Event::PointerButton { pos, pressed: true, .. } => Some(*pos),
            _ => None,
        }));
        if !opening
            && !self.panel.pin
            && !ctx.memory(|m| m.any_popup_open())
            && outside.is_some_and(|p| {
                !area.response.rect.contains(p) && !button.is_some_and(|r| r.contains(p))
            })
        {
            close = true;
        }
        if close {
            desk.shell.palette = false;
        }
    }

    fn targets(&mut self, ui: &mut Ui, desk: &mut Desk, r: Rect, c: Chrome, close: &mut bool) {
        let pitch = (r.width() / 6.7).clamp(24., 37.);
        let top = r.center().y - pitch * 0.5;
        for i in 0..2 {
            let bg = i == 1;
            let p = cell(r.left() + i as f32 * pitch, top, pitch, pitch);
            let value = if bg { desk.background } else { desk.color };
            let hit = ui
                .interact(p, ui.make_persistent_id(("target", i)), Sense::click())
                .on_hover_text(if bg { "背景色" } else { "前景色" });
            ui.painter().rect(
                p.shrink(1.),
                7.,
                C::TRANSPARENT,
                Stroke::new(
                    1.2,
                    if self.background == bg {
                        c.accent
                    } else if hit.hovered() {
                        c.sub
                    } else {
                        c.edge
                    },
                ),
                StrokeKind::Inside,
            );
            ui.painter().rect_filled(p.shrink(4.), 3., color(value));
            if hit.clicked() {
                self.background = bg;
                self.hex_source = None;
            }
        }
        if c.icon(
            ui,
            cell(r.left() + pitch * 2., top, pitch, pitch),
            "对调主副色",
            Icon::ArrowLeftRight,
            15.,
            false,
        )
        .clicked()
        {
            self.swap(desk);
        }
        let expand = cell(r.right() - pitch, top, pitch, pitch);
        if c.icon(
            ui,
            expand,
            "展开或收起调色板",
            if self.panel.expanded {
                Icon::Minimize2
            } else {
                Icon::Maximize
            },
            16.,
            self.panel.expanded,
        )
        .clicked()
        {
            self.panel.expanded = !self.panel.expanded;
        }
        let pip = expand.translate(vec2(-pitch, 0.));
        #[cfg(test)]
        ui.data_mut(|m| m.insert_temp(Id::new("palette-pipette"), pip));
        let response = ui
            .interact(
                pip,
                ui.make_persistent_id("pick-from-art"),
                Sense::click_and_drag(),
            )
            .on_hover_text("拖到画布取色，也可以点按后在画布上取色");
        if response.hovered() {
            ui.painter().rect_filled(pip, 6., c.hover);
        }
        glyph(ui, pip, Icon::Pipette, 17., c.sub);
        if response.clicked() {
            desk.arm_palette_pick(self.background);
            if !self.panel.pin {
                *close = true;
            }
        }
        self.panel.pipette = None;
        if response.dragged() || response.drag_stopped() {
            // A pen can lift and hover elsewhere before this frame. Only
            // the contact's actual primary release may commit a colour.
            // Cancel/focus-loss releases are deliberately outside the canvas.
            let actual = if response.drag_stopped() {
                ui.input(|i| i.events.iter().find_map(|event| match event {
                    egui::Event::PointerButton {
                        pos, pressed: false, button: egui::PointerButton::Primary, ..
                    } => Some(*pos),
                    _ => None,
                }))
            } else {
                response.interact_pointer_pos()
            };
            if let Some(pos) = actual
                && pos.is_finite() && !ui.clip_rect().contains(pos)
                && desk.in_canvas(pos)
                && let Some(value) = desk.sample_color(pos)
            {
                if response.drag_stopped() {
                    self.set(desk, value);
                } else {
                    self.panel.pipette = Some((pos, value));
                }
            }
        }
        let width = (pip.left() - r.left() - 3. * pitch - 5.).min(81.);
        if width > 40. {
            let field = cell(r.left() + pitch * 3. + 4., top + 1., width, pitch - 2.);
            ui.painter().rect(
                field,
                8.,
                c.field,
                Stroke::new(1., c.edge),
                StrokeKind::Inside,
            );
            let mut slot = section(ui, "bar-hex", field);
            self.hex_edit(&mut slot, desk, width);
        }
    }

    fn tabs(&mut self, ui: &mut Ui, r: Rect, c: Chrome) {
        let page = self.settings.page;
        let step = r.width() / 5.;
        for (i, code) in [373, 374, 375, 379, 0].into_iter().enumerate() {
            let tab = cell(r.left() + i as f32 * step, r.top(), step - 1., r.height());
            let selected = if code == 0 {
                matches!(page, Page::History | Page::Between | Page::Near)
            } else {
                Page::code(code) == Some(page)
            };
            let text =
                Page::code(code).map_or(if selected { page.name() } else { "更多" }, Page::name);
            let hit = button(ui, tab, c, ("tab", i), text, selected);
            if code != 0 {
                if hit.clicked() {
                    self.page(code);
                }
            } else {
                glyph(
                    ui,
                    cell(tab.right() - 15., tab.top(), 14., tab.height()),
                    Icon::ChevronDown,
                    11.,
                    c.sub,
                );
                popup(ui, "more-colors", &hit, |ui| {
                    for id in [378, 376, 377] {
                        if command(ui, Page::code(id).unwrap().name(), true) {
                            self.page(id);
                        }
                    }
                });
            }
        }
    }

    fn body(
        &mut self,
        ui: &mut Ui,
        desk: &mut Desk,
        custom: &mut Vec<Rgb>,
        c: Chrome,
        sketch: bool,
    ) {
        let page = self.settings.page;
        if matches!(page, Page::Wheel | Page::Square) {
            ui.add_space(3.);
            let max = if self.panel.expanded {
                342.
            } else if sketch {
                218.
            } else {
                264.
            };
            let h = (ui.available_width() - 6.).min(max).max(48.);
            let (box_rect, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
            if page == Page::Wheel {
                self.wheel(ui, desk, box_rect);
            } else {
                let field = box_rect.shrink2(vec2(6., 4.));
                self.picker(
                    ui,
                    desk,
                    Rect::from_min_max(field.min, field.max - vec2(32., 0.)),
                    cell(field.right() - 21., field.top(), 19., field.height()),
                );
            }
            ui.add_space(3.);
            self.readout(ui, desk, c);
            let rows = if sketch || self.panel.expanded { 3 } else { 1 };
            self.strip(ui, desk, custom, c, rows);
            let (r, tune) = ui.allocate_exact_size(vec2(ui.available_width(), 42.), Sense::click());
            ui.painter()
                .rect_filled(r, 8., if tune.hovered() { c.hover } else { c.mist });
            glyph(
                ui,
                cell(r.left() + 7., r.top(), 25., r.height()),
                Icon::SlidersHorizontal,
                16.,
                c.sub,
            );
            label(
                ui,
                Rect::from_min_max(r.min + vec2(35., 0.), r.max),
                "精确调色与主副色",
                13.,
                c.text,
            );
            glyph(
                ui,
                cell(r.right() - 32., r.top(), 24., r.height()),
                if self.panel.extra {
                    Icon::ChevronUp
                } else {
                    Icon::ChevronDown
                },
                16.,
                c.sub,
            );
            if tune.clicked() {
                self.panel.extra = !self.panel.extra;
            }
            if self.panel.extra || self.panel.expanded {
                self.target_line(ui, desk);
                self.sliders(ui, desk);
                if tune.clicked() {
                    ui.scroll_to_cursor(Some(egui::Align::Max));
                }
            }
        } else {
            self.target_line(ui, desk);
            match page {
                Page::Book | Page::History => {
                    self.collection(ui, desk, custom, c, page == Page::History)
                }
                Page::Between | Page::Near => {
                    self.relations(ui, desk, custom, c, page == Page::Between)
                }
                Page::Mix => {
                    if self.board_available() {
                        let value = self.get(desk);
                        if let Some(v) = self.mix.ui(ui, desk, &mut self.settings.mix, value, c) {
                            self.set(desk, v);
                        }
                    } else {
                        ui.label("正在读取本机混色盘…");
                        ui.ctx().request_repaint_after(Duration::from_millis(120));
                    }
                }
                _ => {}
            }
        }
        ui.add_space(4.);
    }

    fn wheel(&mut self, ui: &mut Ui, desk: &mut Desk, r: Rect) {
        let radius = r.height().min(r.width()) * 0.5;
        let field = Rect::from_center_size(r.center(), Vec2::splat(radius * 1.073));
        let target = Rect::from_center_size(r.center(), Vec2::splat(radius * 2.));
        #[cfg(test)]
        {
            self.panel.wheel = Some(target);
        }
        let hit = ui
            .interact(
                target,
                ui.make_persistent_id("wheel"),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(egui::CursorIcon::Crosshair);
        let mut q = self.bind(desk);
        if (hit.dragged() || hit.clicked() || hit.is_pointer_button_down_on() || hit.drag_stopped())
            && let Some(at) = hit.interact_pointer_pos()
        {
            let start = ui.input(|i| i.pointer.press_origin()).unwrap_or(at);
            let d = start.distance(r.center());
            if self.panel.hue_drag.is_none() && d <= radius + 7. {
                self.panel.hue_drag = Some(!field.contains(start));
            }
            if let Some(hue) = self.panel.hue_drag {
                if hue {
                    let p = at - r.center();
                    if p.length() > 1. {
                        q[0] = (p.x.atan2(-p.y) / std::f32::consts::TAU).rem_euclid(1.);
                    }
                } else {
                    q[1] = ((at.x - field.left()) / field.width()).clamp(0., 1.);
                    q[2] = ((field.bottom() - at.y) / field.height()).clamp(0., 1.);
                }
                self.apply_coords(desk, q);
            }
        }
        if !hit.is_pointer_button_down_on() {
            self.panel.hue_drag = None;
        }
        ring(ui, r.center(), radius);
        shade_field(ui, field, q[0], self.settings.model);
        let (s, c) = (std::f32::consts::TAU * q[0]).sin_cos();
        cursor(
            ui,
            r.center() + vec2(s, -c) * radius * 0.89,
            (radius * 0.068).clamp(4.5, 11.),
        );
        cursor(
            ui,
            pos2(
                field.left() + q[1] * field.width(),
                field.bottom() - q[2] * field.height(),
            ),
            5.5,
        );
    }

    fn readout(&mut self, ui: &mut Ui, desk: &mut Desk, c: Chrome) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.), Sense::hover());
        let value = self.get(desk);
        let [red, green, blue] = value;
        let copy = cell(r.left(), r.top(), 87., r.height());
        let hit = ui
            .interact(copy, ui.make_persistent_id("copy-hex"), Sense::click())
            .on_hover_text("复制色值");
        if hit.clicked() {
            ui.ctx().copy_text(hex(value));
        }
        ui.painter().rect_filled(
            cell(r.left() + 2., r.center().y - 9., 18., 18.),
            3.,
            color(value),
        );
        label(
            ui,
            Rect::from_min_max(r.min + vec2(25., 0.), copy.max),
            &hex(value),
            11.,
            c.sub,
        );
        end(
            ui,
            Rect::from_min_max(copy.right_top(), r.max - vec2(65., 0.)),
            &format!("RGB {red} · {green} · {blue}"),
            11.,
            c.sub,
        );
        let toggle = cell(r.right() - 56., r.top(), 56., r.height());
        ui.painter()
            .rect_stroke(toggle, 8., Stroke::new(1., c.edge), StrokeKind::Inside);
        let hit = ui
            .interact(toggle, ui.make_persistent_id("hsv-hls"), Sense::click())
            .on_hover_text("切换 HSV 和 HLS");
        glyph(
            ui,
            cell(toggle.left() + 5., r.top(), 18., r.height()),
            Icon::RefreshCw,
            12.,
            c.sub,
        );
        label(
            ui,
            Rect::from_min_max(toggle.min + vec2(25., 0.), toggle.max),
            self.settings.model.label(),
            11.,
            c.text,
        );
        if hit.clicked() {
            self.model(if self.settings.model == Model::Hsv {
                Model::Hls
            } else {
                Model::Hsv
            });
        }
    }

    fn target_line(&mut self, ui: &mut Ui, desk: &mut Desk) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 30.;
            ui.selectable_value(&mut self.background, false, "主色");
            ui.selectable_value(&mut self.background, true, "副色");
            if ui
                .add_enabled(
                    !desk.editor.doc().edit_mask,
                    egui::Button::new("透明色").selected(desk.shell.transparent),
                )
                .clicked()
            {
                desk.shell.transparent = !desk.shell.transparent;
                desk.select_tool(mousedraw_canvas::Tool::Brush);
            }
            if ui.button("记入历史").clicked() {
                self.recent.flush(&mut self.settings);
                let (_, foreground, background) = desk.committed_ink();
                self.settings.remember(if self.background { background } else { foreground });
                desk.message = "已记入颜色历史".into();
            }
        });
    }
}

fn palette_hint(ctx: &Context, desk: &mut Desk) {
    let s = ctx.screen_rect();
    if s.width() < 150. || s.height() < 72. { return; }
    let size = vec2(172_f32.min(s.width() - 12.), 40.);
    let bar = desk.shell.hot.filter(|hot| hot.mode == Mode::Sketch)
        .map_or(desk.view.rect, |hot| hot.toolbar);
    let x = (bar.center().x - size.x * 0.5).clamp(s.left() + 5., s.right() - size.x - 5.);
    let y = if desk.shell.active_layout != Mode::Sketch || desk.creative_active() {
        desk.view.rect.top() + 9.
    } else if bar.bottom() + 7. + size.y <= s.bottom() {
        (bar.bottom() + 7.).max(if desk.projects.tabs.is_empty() { 0. } else { s.top() + 102. })
    } else {
        bar.top() - 7. - size.y
    };
    let at = pos2(x, y.clamp(s.top() + 5., s.bottom() - size.y - 5.));
    egui::Area::new(Id::new("palette-pick-once"))
        .movable(false).fade_in(false).fixed_pos(at).constrain(false)
        .default_size(size)
        .show(ctx, |ui| {
            let (r, hit) = ui.allocate_exact_size(size, Sense::click());
            #[cfg(test)]
            ui.data_mut(|m| m.insert_temp(Id::new("palette-pick-hint"), r));
            let c = Chrome::from_visuals(ui.visuals());
            ui.painter().rect(r, 20., if hit.hovered() { c.hover } else { c.sheet },
                Stroke::new(1., c.edge), StrokeKind::Inside);
            glyph(ui, cell(r.left() + 4., r.top(), 29., r.height()), Icon::Pipette, 16., c.text);
            center(ui, r, "轻点画布取色", 13., c.text);
            glyph(ui, cell(r.right() - 33., r.top(), 29., r.height()), Icon::X, 15., c.text);
            if hit.on_hover_text("取消画布取色").clicked() {
                desk.cancel_pick();
                ctx.request_repaint();
            }
        });
}

#[test]
fn a_native_pick_stays_out_of_recent_colors_until_lift() {
    use crate::{Event, Phase, Pointer, Source};
    let mut d = Desk::new(Default::default(), true, None);
    d.size = [1280, 800];
    d.gallery.open = false;
    d.color = [35, 108, 199];
    for i in 1..=3 { let _ = d.run(Duration::from_millis(i * 16)); }
    let target = [128, 35, 118];
    d.shell.options.sample_side = 1;
    d.shell.options.sample_all = false;
    let p = d.view.rect.center();
    let pos = d.view.document(p);
    d.editor.edit("合成取样", |doc| {
        let width = doc.width;
        doc.active_mut().pixels.row_mut(pos.x as u32, pos.y as u32, width)[0] =
            mousedraw_canvas::rgba16([target[0], target[1], target[2], 255]);
        Ok(())
    }).unwrap();
    d.input.picker = true;
    let packet = |d: &mut Desk, phase, time_us| {
        d.event(Event::Pointer(Pointer {
            source: Source::Pen, id: 19, phase, time_us, x: p.x * d.ppp, y: p.y * d.ppp,
            pressure: 0.7, tilt_x: 0., tilt_y: 0., azimuth: 0., buttons: 1,
        }));
    };
    let before = d.dock.colors.settings.history.clone();
    packet(&mut d, Phase::Down, 100_000);
    assert_eq!(d.color, target);
    for t in [120, 900] { let _ = d.run(Duration::from_millis(t)); }
    assert_eq!(d.dock.colors.settings.history, before);
    packet(&mut d, Phase::Cancel, 910_000);
    for t in [930, 1300] { let _ = d.run(Duration::from_millis(t)); }
    assert_eq!(d.dock.colors.settings.history, before);
    for i in 2..=3 {
        packet(&mut d, Phase::Down, i * 1_000_000);
        packet(&mut d, Phase::Up, i * 1_000_000 + 1);
        for t in [10, 320] { let _ = d.run(Duration::from_millis(i * 1000 + t)); }
    }
    let recent = &d.dock.colors.settings.history;
    assert_eq!(recent.first(), Some(&target));
    assert_eq!(recent.iter().filter(|&&rgb| rgb == target).count(), 1);
}

pub(super) fn button(
    ui: &Ui,
    r: Rect,
    c: Chrome,
    key: impl std::hash::Hash,
    title: &str,
    active: bool,
) -> Response {
    let hit = ui.interact(r, ui.make_persistent_id(key), Sense::click());
    if active || hit.hovered() {
        ui.painter()
            .rect_filled(r, 8., if active { c.pink } else { c.hover });
    }
    center(
        ui,
        r,
        title,
        if r.width() < 54. { 11. } else { 13. },
        if active { c.accent } else { c.text },
    );
    hit
}
