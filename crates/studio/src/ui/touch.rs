//! Compact touch workspaces built from independent, hit-tested native surfaces.
use super::adjust::Param::*;
use super::*;
use super::tray::Page;
use crate::shell::{anchor, position};
use egui::{Area, CornerRadius, Pos2, TopBottomPanel};
mod brush_hold;
mod sketch_drag;
mod sketch_shelf;
pub(crate) use brush_hold::BrushButtons;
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
    fn touch_menu(&mut self,ui:&mut Ui,r:Rect){
        if touch_button(ui,r,"工具箱",Icon::LayoutGrid,self.shell.tray.is(Page::Tools),20.).clicked(){
            self.toggle_tray(Page::Tools);
        }
    }
    fn touch_ai(&mut self,ui:&Ui,r:Rect){
        if touch_button(ui,r,"NovelAI",Icon::Sparkles,self.ai.visible(),21.).clicked(){
            self.shell.tray.close();
            self.run_command(318);
        }
    }
    fn touch_materials(&mut self,ui:&Ui,r:Rect){
        if touch_button(ui,r,"素材库",Icon::Library,self.materials.open,21.).clicked(){
            self.shell.tray.close();
            self.materials.open=true;
        }
    }
    fn smudge_settings(&mut self, ui: &mut Ui, r: Rect) {
        if mix::button(ui, r, self.brush_mut()) {
            self.shell.tray.close();
        }
    }
    fn layer_trigger(&mut self, ui: &Ui, r: Rect) {
        let sketch=self.shell.active_layout==Mode::Sketch&&!self.creative_active();
        let on = self.panel || sketch && self.sketch_names_visible();
        #[cfg(test)]
        if sketch{ui.data_mut(|m|m.insert_temp(egui::Id::new("sketch-layer-trigger"),r));}
        if touch_button(ui, r, "图层", Icon::Layers, on, 21.).clicked() {
            if sketch{
                self.toggle_sketch_names();
                return;
            }
            self.shell.tray.close();
            self.shell.options.rail = true;
            self.panel = !self.panel;
            if self.panel && !self.shell.options.pinned {
                if !self.catalogue.pinned {
                    self.brush_open = false;
                }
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
        self.register_brush_button(ui, r, tool, mode);
        let sketch = mode == Mode::Sketch;
        let on = active && (!sketch || self.brush_open);
        if on || hit.hovered() || self.input.brush_buttons.pressed(tool) {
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
            self.shell.tray.close();
            self.select_tool(tool);
            if self.tool == tool && self.input.ink_tool() {
                self.run_command(313);
            }
        } else if hit.clicked() {
            // Keyboard activation and platform-synthesized clicks.
            self.tap_brush_button(tool, active);
        }
        hit.on_hover_text(if active {
            format!("{tip} · 轻点打开笔刷库，长按编辑，横划切换最近笔刷")
        } else {
            format!("{tip} · 长按沿用当前笔刷")
        });
    }
    fn touch_left(&mut self,ui:&mut Ui,r:Rect){
        let w=r.width();
        let y=r.center().y;
        if w<95.{
            self.touch_menu(ui,cell(r.left(),y-20.,w.min(42.),40.));return;
        }
        let home=if w>=322.&&ui.ctx().screen_rect().width()>=940.{86.}else{46.};
        self.back_to_library(ui,cell(r.left()+5.,y-20.,home,40.),true);
        let x=r.left()+home+14.;
        separator(ui,x,y);
        let available=(w-home-22.).max(30.);
        let n=if available>=194.{5}else if available>=132.{3}else if available>=80.{2}else{1};
        let advance=(available/n as f32).min(47.);
        let rect=|i:usize|cell(x+9.+advance*i as f32,y-21.,(advance-3.).max(28.),42.);
        if n>=2&&touch_button(ui,rect(0),"操作",Icon::Wrench,self.shell.tray.is(Page::Actions),21.).clicked(){
            self.toggle_tray(Page::Actions);
        }
        if n==5{
            let b=rect(1);
            let filter=touch_button(ui,b,"滤镜与调整",Icon::Wand,false,20.);
            glyph(ui,cell(b.center().x-11.,b.center().y-11.,10.,10.),Icon::Sparkles,9.,color(ui).text);
            if filter.clicked(){
                self.shell.tray.close();
                self.run_command(319);
            }
            if touch_button(ui,rect(3),"自由变换",Icon::MousePointer2,self.geometry.active(),22.).clicked(){
                self.shell.tray.close();
                self.toggle_tablet_transform();
            }
        }
        if n>=3&&touch_button(ui,rect(if n==5{2}else{1}),"选择",Icon::Lasso,
            self.shell.tray.is(Page::Selection)||self.selection_tool_id().is_some(),21.).clicked(){
            self.toggle_tray(Page::Selection);
        }
        self.touch_menu(ui,rect(n-1));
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
            self.shell.tray.close();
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
                let layout = if width > 1080. { 71. } else { 36. };
                // Keep the three pen slots fixed while the hold that
                // activated smudge is still down. Fit its settings into
                // the space before them, including portrait layouts.
                let slot: f32 = if width < 795. { 41. } else { 47. };
                let ai = width > 540.;
                let materials = width >= 795.;
                let other = if materials { 2. * slot } else if ai { slot } else { 0. };
                let room = x - r.left() - layout - 7. - 112. - 3. - other;
                let mix = self.tool_id() == 276 && room >= 32.;
                if ai || mix { x -= 3.; }
                if mix {
                    let w = slot.min(room);
                    x -= w;
                    self.smudge_settings(ui, cell(x, y - 21., w - 3., 42.));
                }
                if ai {
                    x -= slot;
                    self.touch_ai(ui, cell(x, y - 21., slot - 3., 42.));
                }
                if materials {
                    x -= slot;
                    self.touch_materials(ui, cell(x, y - 21., slot - 3., 42.));
                }
                x -= layout + 7.;
                self.touch_workspace(ui, cell(x, y - 20., layout, 40.), Mode::Tablet);
                let avail = (x - r.left() - 8.).max(0.);
                let left = if avail > 650. {
                    343.
                } else {
                    (avail - 78.).max(avail.min(165.)).min(302.)
                };
                if left >=95. {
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
                let size = self.adjust_enabled(Size);
                let power = self.adjust_enabled(Power);
                let slots = if size && power { 2. } else { 1. };
                let length = (track - centre) / slots - cap;
                if size {
                    self.slider_value(ui, cell(x, y, w, cap), Size);
                    self.slider_touch(ui, cell(x, y + cap, w, length), Size, true);
                }
                let pipette = cell(x, if size { y + cap + length } else { y }, w, centre);
                if touch_button(ui, pipette, "吸管", Icon::Pipette, self.input.picker, 17.)
                    .clicked()
                {
                    if self.input.picker {
                        self.input.clear_tools();
                    } else {
                        self.run_command(261);
                    }
                }
                if power {
                    self.slider_touch(ui, cell(x, pipette.bottom(), w, length), Power, true);
                    self.slider_value(ui, cell(x, y + track - cap, w, cap), Power);
                }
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
        if mode != Mode::Sketch && self.shell.options.footer && !self.shell.tray.open() && !self.geometry.active() {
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
    pub(crate) fn pad_strip_available(&self)->bool{
        matches!(self.shell.active_layout,Mode::Tablet|Mode::Float) && !self.creative_active()
    }
    pub(crate) fn pad_layer_strip(&self)->bool{
        self.panel && self.shell.options.rail && self.shell.options.pad_layer_strip
            && self.pad_strip_available()
    }
    pub(crate) fn pad_strip_rect(&self,screen:Rect)->Rect{
        let margin=12_f32.min(screen.width()*0.05);
        let width=78_f32.min((screen.width()-2.*margin).max(1.));
        let top=screen.top()+if screen.height()<495.{54.}else{67.};
        let left=screen.left()+margin;
        let right=screen.right()-margin-width;
        let mut bottom=screen.bottom()-12.;
        if self.shell.options.footer{
            let footer=self.footer_rect(screen);
            if footer.bottom()>=screen.bottom()-40.{bottom=footer.top()-5.;}
        }
        let h=(bottom-top).clamp(1.,960.);
        let rail=|x|Rect::from_min_size(pos2(x,top),vec2(width,h));
        let side=self.controls.left_handed;
        let intended=rail(if side{left}else{right});
        if self.shell.options.tools{
            let slider=if self.shell.active_layout==Mode::Tablet{
                self.tablet_rail(screen)
            }else{self.float_rail(screen)};
            let other=rail(if side{right}else{left});
            if intended.intersects(slider)&&!other.intersects(slider){return other;}
        }
        intended
    }
    pub(crate) fn fit_around_controls(&mut self, bounds: Rect) {
        if !self.view.fitted || self.focus {
            return;
        }
        let mode = self.shell.active_layout;
        if mode == Mode::Desktop {
            let free=self.fitted_desktop(bounds);
            if free!=bounds{
                let margin=(free.height()*0.095).min(68.);
                self.view.zoom=self.view.zoom.min((free.width()-margin)/self.view.size.x).max(0.005);
                self.view.pan=free.center()-bounds.center();
            }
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
        if self.pad_layer_strip(){
            let bar=self.pad_strip_rect(full);
            if bar.height()>=166. && bar.intersects(bounds){
                if bar.center().x<full.center().x{
                    left=left.max(bar.right()-bounds.left()+5.);
                }else{
                    right=right.max(bounds.right()-bar.left()+5.);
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
