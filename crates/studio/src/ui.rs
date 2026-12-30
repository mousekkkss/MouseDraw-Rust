//! Shared native workbench. Only the occupied bounds of an overlay receive input.
pub(crate) mod adjust;
mod desktop;
pub(crate) mod tray;
mod touch;
use crate::{
    Request,
    desk::{Desk, slot},
    dock::chrome::*,
    shell::Mode,
    widgets::*,
};
use egui::{
    Align, Color32 as C, Context, Frame, Layout, Margin, Rect, RichText, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};
use lucide_icons::Icon;
use mousedraw_canvas::{Depth, PaintMode, Tool};

fn frame(color: C, h: i8, v: i8) -> Frame {
    Frame::new()
        .fill(color)
        .inner_margin(Margin::symmetric(h, v))
}
pub fn brand(ui: &Ui, r: Rect) {
    let p = |x: f32, y: f32| r.min + vec2(x * r.width(), y * r.height());
    let pink = C::from_rgb(250, 153, 165);
    stroke_diamond(
        ui,
        r.center(),
        r.width() * 0.41,
        C::from_rgb(145, 87, 100),
        C::from_rgb(52, 46, 52),
    );
    stroke_diamond(ui, r.center(), r.width() * 0.31, pink, pink);
    ui.painter().add(Shape::line(
        vec![
            p(0.36, 0.57),
            p(0.43, 0.43),
            p(0.50, 0.51),
            p(0.58, 0.38),
            p(0.64, 0.56),
        ],
        Stroke::new(1.3, C::WHITE),
    ));
    for d in [vec2(1., 0.), vec2(0., 1.), vec2(0., -1.), vec2(-1., 0.)] {
        ui.painter()
            .circle_filled(r.center() + d * r.width() * 0.44, 1.1, pink);
    }
}
impl Desk {
    fn status(&mut self, ui: &mut Ui) {
        if ui.available_width()<718. {
            self.small_desktop_status(ui);
            return;
        }
        ui.horizontal_centered(|ui| {
            let doc = self.editor.doc();
            ui.spacing_mut().item_spacing.x = if ui.available_width() < 840. { 1. } else { 5. };
            let sub = color(ui).sub;
            let depth = if doc.depth == Depth::Eight { 8 } else { 16 };
            ui.label(
                RichText::new(format!("{} × {} px", doc.width, doc.height))
                    .size(12.)
                    .color(sub),
            );
            sep(ui, 13.);
            ui.label(
                RichText::new(format!("{:.0} DPI", doc.dpi))
                    .size(12.)
                    .color(sub),
            );
            sep(ui, 13.);
            ui.label(
                RichText::new(format!("RGB／{depth} 位"))
                    .size(12.)
                    .color(sub),
            );
            sep(ui, 13.);
            if self.message.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "◇  {}",
                        self.projects.current.status(self.editor.unsaved())
                    ))
                    .color(sub)
                    .size(12.),
                );
            } else {
                ui.add_sized(
                    [(ui.available_width() - 394.).clamp(100., 460.), 25.],
                    egui::Label::new(RichText::new(&self.message).color(color(ui).accent))
                        .truncate(),
                )
                .on_hover_text(&self.message);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon(ui, Icon::Maximize2, "专注模式  Tab", self.focus, 27.).clicked() {
                    self.focus = !self.focus;
                }
                if icon(ui, Icon::Grid2X2, "网格", self.grid, 27.).clicked() {
                    self.grid = !self.grid;
                }
                if icon(ui, Icon::FlipHorizontal2, "水平翻转", self.view.mirror, 27.).clicked()
                {
                    self.view.mirror = !self.view.mirror;
                }
                let p = self.view.rect.center();
                if icon(ui, Icon::RotateCw, "顺时针", false, 27.).clicked() {
                    self.view.gesture(p, p, 1., 15_f32.to_radians());
                }
                if ui
                    .small_button(format!("{:.0}°", self.view.radians.to_degrees()))
                    .clicked()
                {
                    self.view.gesture(p, p, 1., -self.view.radians);
                }
                if icon(ui, Icon::RotateCcw, "逆时针", false, 27.).clicked() {
                    self.view.gesture(p, p, 1., -15_f32.to_radians());
                }
                sep(ui, 14.);
                if icon(ui, Icon::Maximize, "适合窗口  Ctrl+0", false, 27.).clicked() {
                    self.view.fit();
                }
                if icon(ui, Icon::ZoomIn, "放大", false, 27.).clicked() {
                    self.view.gesture(p, p, 1.25, 0.);
                }
                if ui
                    .small_button(format!("{:.1}%", self.view.zoom * self.ppp * 100.))
                    .clicked()
                {
                    self.view.gesture(p, p, 1. / self.view.zoom / self.ppp, 0.);
                }
                if icon(ui, Icon::ZoomOut, "缩小", false, 27.).clicked() {
                    self.view.gesture(p, p, 0.8, 0.);
                }
            });
        });
    }

    fn back_to_library(&mut self, ui: &mut Ui, r: Rect, pad: bool) {
        let c = color(ui);
        let response = ui
            .interact(r, ui.id().with("gallery"), Sense::click())
            .on_hover_text("返回工程库");
        if response.hovered() {
            ui.painter().rect_filled(r, 5., c.hover);
        }
        let y = r.center().y;
        glyph(
            ui,
            cell(r.left(), y - 9., 14., 18.),
            Icon::ChevronLeft,
            14.,
            c.sub,
        );
        brand(ui, cell(r.left() + 17., y - 14., 28., 28.));
        if r.width() > 53. {
            label(
                ui,
                cell(r.left() + 48., y - 14., r.width() - 48., 28.),
                if pad { "图库" } else { "库浏览" },
                if pad { 15. } else { 13. },
                if pad { c.text } else { c.sub },
            );
        }
        if response.clicked() {
            self.show_gallery();
        }
    }
    fn project_title(&mut self, ui: &mut Ui, space: Rect, pad: bool) {
        let c = color(ui);
        let title = &self.projects.current.title;
        let state = self.projects.current.status(self.editor.unsaved());
        let len = |s: &str| {
            s.chars()
                .take(48)
                .map(|c| if c.is_ascii() { 7. } else { 14. })
                .sum::<f32>()
        };
        let end = if pad { 22. } else { 8. };
        let state_w = if space.width() > 114. {
            len(state).min(88.) + 10.
        } else {
            0.
        };
        let used = (len(title) + state_w + end + 11.).min(space.width().max(0.));
        let r = Rect::from_center_size(space.center(), vec2(used, space.height()));
        if r.width() > 50. {
            let text = cell(
                r.left() + 4.,
                r.top(),
                used - state_w - end - 4.,
                r.height(),
            );
            label(ui, text, title, 13., c.text);
            if state_w > 0. {
                label(
                    ui,
                    cell(text.right() + 6., r.top(), state_w - 6., r.height()),
                    state,
                    11.5,
                    c.sub,
                );
            }
            if pad {
                glyph(
                    ui,
                    cell(r.right() - 20., r.top(), 16., r.height()),
                    Icon::ChevronDown,
                    11.,
                    c.sub,
                );
            }
            let hit = ui
                .interact(r, ui.id().with("project-tabs"), Sense::click_and_drag())
                .on_hover_text(title);
            if hit.clicked() {
                if pad {self.toggle_tray(tray::Page::View);}else{self.projects.manage=true;}
            }
            if hit.drag_started() && self.shell.window_width() > 0. {
                self.interrupt();
                self.requests
                    .push(Request::Window(crate::WindowOp::StartDrag));
            }
        }
    }
    fn undo_icon(&mut self, ui: &Ui, r: Rect, redo: bool, side: f32) {
        let key = self.projects.current.key;
        let c = color(ui);
        let ready = self.lan.history(key, redo).unwrap_or_else(|| {
            if redo {
                self.editor.can_redo()
            } else {
                self.editor.can_undo() || self.editor.drawing()
            }
        });
        let response = ui.interact(
            r,
            ui.id().with(("history-step", redo)),
            if ready {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        if response.hovered() && ready {
            ui.painter().rect_filled(r, 5., c.hover);
        }
        glyph(
            ui,
            r,
            if redo { Icon::Redo2 } else { Icon::Undo2 },
            side,
            if ready {
                c.text
            } else {
                c.sub.gamma_multiply(0.39)
            },
        );
        if response
            .on_hover_text(if redo { "重做" } else { "撤销" })
            .clicked()
            && ready
        {
            if redo {
                self.redo();
            } else {
                self.undo();
            }
        }
    }
    fn symmetry(&mut self, ui: &mut Ui) {
        use mousedraw_ink::Symmetry as S;
        let sym = &mut self.shell.options.symmetry;
        let arms = match sym.base() {
            S::Radial(n) => n,
            _ => 6,
        };
        let choices = [
            (S::None, "无对称"),
            (S::X, "左右对称"),
            (S::Y, "上下对称"),
            (S::XY, "四向对称"),
            (S::Radial(arms), "旋转对称"),
        ];
        let (_,_,mirror,clip)=sym.detail();
        let name=if mirror{"万花筒"}else{choices.iter().find_map(|(key,title)|(*key==sym.base()).then_some(*title)).unwrap_or("无对称")};
        egui::ComboBox::from_id_salt("symmetry")
            .width(90.)
            .selected_text(name)
            .show_ui(ui, |ui| {
                for (mode, title) in choices {
                    if ui.selectable_label(mode==sym.base()&&!mirror,title).clicked(){
                        if mode!=sym.base()||mirror{*sym=mode.clipped(clip);}
                        ui.close_menu();
                    }
                }
            })
            .response
            .on_hover_text("对称绘画");
        if let S::Radial(mut n) = sym.base() {
            let (_,span,mirror,clip)=sym.detail();
            if ui.add(egui::DragValue::new(&mut n).range(2..=if mirror{12}else{24}).suffix(" 轴"))
                .on_hover_text("旋转对称轴数").changed(){*sym=S::fan(n,span,mirror,clip);}
        }
    }
    pub(crate) fn tool_id(&self) -> u16 {
        let input = &self.input;
        if let Some(code)=self.selection_tool_id().or(input.extra) {
            code
        }else if input.picker {
            261
        } else if input.pan_tool {
            262
        } else if input.zoom_tool {
            266
        } else if input.turn_tool {
            263
        } else {
            match self.tool {
                Tool::Brush => 259,
                Tool::Smudge => 276,
                Tool::Eraser => 260,
            }
        }
    }
    fn selection_menu(&mut self,ui:&mut Ui){
        ui.menu_button("选区工具",|ui|{
            self.command_menu(ui,[271,328,329,330,0,272,331,332,0,273,333,334,335,336,337,338]);
        });
        ui.menu_button("选区图层",|ui|self.command_menu(ui,171..=175));
        self.command_menu(ui,176..=191);
        ui.menu_button("载入通道选区",|ui|self.command_menu(ui,192..=195));
        ui.menu_button("修改",|ui|self.command_menu(ui,196..=200));
        self.command_menu(ui,201..=208);
        ui.menu_button("通道与直方图",|ui|{
            self.command_menu(ui,354..=360);
            ui.menu_button("编辑通道",|ui|self.command_menu(ui,361..=372));
        });
    }
    fn edit_menu(&mut self, ui:&mut Ui) {
        self.command_menu(ui,26..=35);
        self.system_image_menu(ui);
        ui.menu_button("填充与描边",|ui|self.command_menu(ui,36..=44));
        ui.menu_button("变换",|ui|self.command_menu(ui,45..=57));
    }
    pub(crate) fn tool_menu(&mut self, ui: &mut Ui) {
        ui.set_min_width(182.);
        ui.menu_button("文件", |ui| self.menu_file(ui));
        ui.menu_button("编辑", |ui| {
            self.edit_menu(ui);
            self.command_menu(ui,[0,116,0,303,304,305])
        });
        ui.menu_button("图层", |ui| self.layer_menu(ui));
        ui.menu_button("图像", |ui| self.command_menu(ui, 56..=95));
        ui.menu_button("滤镜", |ui| self.command_menu(ui, [319,320,321,0,287,284,286]));
        ui.menu_button("选择", |ui| self.selection_menu(ui));
        ui.menu_button("视图", |ui| {
            self.command_menu(ui, [209, 210, 211, 212, 213, 214, 215, 217, 235, 238])
        });
        ui.separator();
        self.command_menu(ui, [259, 260, 276, 261, 262, 266, 263, 264, 267, 268, 0, 313, 314, 0, 318, 347]);
        self.symmetry(ui);
        ui.separator();
        if ui.button("素材库").clicked() {
            self.materials.open = true;
            ui.close_menu();
        }
        if ui.button("悬浮参考图…").clicked() {
            self.reference_from_file();
            ui.close_menu();
        }
        self.command_menu(ui, [0, 22, 23, 24, 25]);
    }
    pub fn ui(&mut self, ctx: &Context) {
        self.prepare_swatch();
        self.shell.adjust.begin();
        let mode = self.shell.options.layout;
        self.shell.active_layout = mode;
        let creative=self.creative_active();
        self.dock.check_dividers(ctx, self.focus||self.gallery.open||mode!=Mode::Desktop);
        self.begin_materials_frame();
        if self.ai.full()&&!self.gallery.open{
            self.ai_ui(ctx);self.project_windows(ctx);self.lan_panel(ctx);return;
        }
        if self.gallery.open {
            self.gallery_ui(ctx);
        } else {
            if !self.focus {
                match mode {
                    Mode::Desktop => self.desktop_bars(ctx),
                    Mode::Tablet => {
                        if !creative{self.tablet_bar(ctx);}
                        self.tab_bar(ctx);
                    }
                    Mode::Float | Mode::Sketch => self.tab_bar(ctx),
                }
            }
            egui::CentralPanel::default()
                .frame(frame(self.shell.board(), 0, 0))
                .show(ctx, |ui| {
                    if !self.focus && self.projects.tabs_ui.visible_key().is_some() {
                        let rect = self.split_ui(ui);
                        let mut active = ui.new_child(
                            egui::UiBuilder::new().id_salt("active-view").max_rect(rect),
                        );
                        active.set_clip_rect(ui.clip_rect().intersect(rect));
                        self.canvas(&mut active);
                    } else {
                        self.canvas(ui);
                    }
                });
            if self.focus {
                egui::Area::new("leave-focus".into())
                    .fixed_pos(pos2(8., 8.))
                    .movable(false)
                    .show(ctx, |ui| {
                        if icon(ui, Icon::Minimize2, "退出专注模式  Tab", true, 34.).clicked()
                        {
                            self.focus = false;
                        }
                    });
            } else {
                if mode != Mode::Desktop && !creative {
                    self.touch_bars(ctx, mode);
                }
                self.layer_view_badge(ctx);
                self.dock_windows(ctx, if creative{Mode::Sketch}else{mode});
                if creative&&!self.repeat.active(){self.creative_ui(ctx);}
                self.adjust_panel(ctx);
                if (mode!=Mode::Desktop||ctx.screen_rect().width()<960.)&&self.interchange.psd_updated()&&!self.interchange.modal(){
                    egui::Area::new("psd-update".into()).movable(false)
                        .fixed_pos(self.view.rect.center_top()+vec2(-48.,6.)).show(ctx,|ui|{
                            if ui.button("PSD 有更新").clicked(){self.delivery("exchange");}
                        });
                }
            }
        }
        self.ai_ui(ctx);
        self.materials_ui(ctx);
        if !self.geometry.active()&&!self.geometry.modal(){
            if !self.aids.modal(){
                if !self.paths.modal(){self.selection_ui(ctx);}
                self.paths_ui(ctx);
            }
            self.guides_ui(ctx);
        }
        self.geometry_ui(ctx);
        self.repeat_ui(ctx);
        self.retouch_windows(ctx);
        self.measure_ui(ctx);
        self.fill_windows(ctx);
        self.brush_windows(ctx);
        self.timing_panel(ctx);
        self.resource_panel(ctx);
        self.history_ui(ctx);
        self.actions_ui(ctx);
        self.scale_ui(ctx);
        self.pattern_window(ctx);
        self.gradient_window(ctx);
        self.style_window(ctx);
        self.bucket_windows(ctx);
        self.project_windows(ctx);
        self.lan_panel(ctx);
        self.panel_settings(ctx);
        self.shortcut_windows(ctx);
        self.filter_windows(ctx);
        self.edit_ui(ctx);
        self.interchange_ui(ctx);
        self.typography_ui(ctx);
        self.tablet_tray(ctx);
        self.pickup_ring(ctx);
    }
}
