use crate::{
    Request,
    desk::{Desk, slot},
    dock::chrome::*,
    widgets::*,
};
use egui::{
    Align, Color32 as C, Context, Frame, Layout, Margin, Rect, RichText, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};
use lucide_icons::Icon;
use mousedraw_canvas::{Blend, Depth, Tool};

const PANEL: C = C::from_rgb(43, 43, 46);
const BAR: C = C::from_rgb(33, 33, 36);
const FIELD: C = C::from_rgb(30, 30, 32);
const BOARD: C = C::from_rgb(25, 25, 27);
const ACCENT: C = C::from_rgb(255, 149, 161);
const TEXT: C = C::from_rgb(241, 239, 238);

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
    pub fn configure_ui(&self) {
        let mut style = (*self.context.style()).clone();
        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = PANEL;
        v.window_fill = C::from_rgb(48, 49, 53);
        v.faint_bg_color = FIELD;
        v.extreme_bg_color = FIELD;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = C::from_rgb(98, 46, 61);
        v.selection.stroke = Stroke::new(1.2, ACCENT);
        v.widgets.inactive.bg_fill = C::from_rgb(56, 56, 60);
        v.widgets.inactive.weak_bg_fill = C::from_rgb(49, 49, 53);
        v.widgets.hovered.bg_fill = C::from_rgb(76, 75, 81);
        v.widgets.active.bg_fill = C::from_rgb(132, 35, 53);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1., C::from_white_alpha(30));
        style.spacing.item_spacing = vec2(6., 6.);
        style.spacing.interact_size = vec2(32., if self.android { 31. } else { 25. });
        style.spacing.button_padding = vec2(8., 4.);
        self.context.set_style(style);
    }
    fn menus(&mut self, ui: &mut Ui) {
        ui.menu_button("文件", |ui| {
            self.project_menu(ui);
            if ui.button("导入笔刷…").clicked() {
                self.catalogue.import_next = true;
                self.requests.push(Request::Open);
                ui.close_menu();
            }
            if ui.button("迁移本机笔刷备份…").clicked() {
                self.catalogue.migration_next = true;
                self.requests.push(Request::Open);
                ui.close_menu();
            }
            ui.separator();
            if ui.button("退出").clicked() {
                self.event(crate::Event::Back);
                ui.close_menu();
            }
        });
        ui.menu_button("编辑", |ui| {
            if ui.button("撤销     Ctrl+Z").clicked() {
                self.undo();
                ui.close_menu();
            }
            if ui.button("重做     Ctrl+Shift+Z").clicked() {
                self.redo();
                ui.close_menu();
            }
            if ui.button("清空图层").clicked() {
                if let Err(msg) = self.editor.clear_layer() {
                    self.message = msg;
                }
                ui.close_menu();
            }
            ui.separator();
            if ui.button("笔刷设置…    F5").clicked() {
                self.catalogue.studio = true;
                ui.close_menu();
            }
            if ui.button("笔与触摸…").clicked() {
                self.catalogue.pen_open = true;
                ui.close_menu();
            }
        });
        ui.menu_button("图层", |ui| {
            for (n, action) in [
                ("新建图层", 0),
                ("复制图层", 1),
                ("上移图层", 2),
                ("下移图层", 3),
                ("向下合并", 4),
                ("删除图层", 5),
            ] {
                if ui.button(n).clicked() {
                    self.finish_ink();
                    let result = match action {
                        0 => self.editor.add_layer(),
                        1 => self.editor.duplicate_layer(),
                        2 => self.editor.move_layer(1),
                        3 => self.editor.move_layer(-1),
                        4 => self.editor.merge_down(),
                        _ => self.editor.remove_layer(),
                    };
                    if let Err(msg) = result {
                        self.message = msg;
                    }
                    ui.close_menu();
                }
            }
        });
        ui.menu_button("视图", |ui| {
            if ui.button("适合窗口    Ctrl+0").clicked() {
                self.view.fit();
                ui.close_menu();
            }
            if ui.button("实际像素    Ctrl+1").clicked() {
                let p = self.view.rect.center();
                self.view.gesture(p, p, 1. / self.ppp / self.view.zoom, 0.);
                ui.close_menu();
            }
            ui.checkbox(&mut self.view.mirror, "水平翻转");
            ui.checkbox(&mut self.rulers, "标尺");
            ui.checkbox(&mut self.grid, "网格");
            ui.checkbox(&mut self.focus, "专注模式   Tab");
        });
        ui.menu_button("窗口", |ui| {
            ui.checkbox(&mut self.brush_open, "笔刷库");
            if ui.button("颜色   F6").clicked() {
                self.dock.toggle_color_editor();
                ui.close_menu();
            }
            ui.checkbox(&mut self.panel, "图层   F7");
            ui.checkbox(&mut self.history_open, "历史记录");
            ui.checkbox(&mut self.timing.open, "绘画性能");
            ui.checkbox(&mut self.resources.settings, "性能设置");
            if ui.button("复位右侧面板").clicked() {
                self.dock.reset_layout();
                self.panel = true;
                ui.close_menu();
            }
        });
    }
    fn actions(&mut self, ui: &mut Ui, w: f32) {
        let key = self.projects.current.key;
        ui.add_enabled_ui(
            self.lan
                .history(key, false)
                .unwrap_or_else(|| self.editor.can_undo())
                || self.editor.drawing(),
            |ui| {
                if icon(ui, Icon::Undo2, "撤销  Ctrl+Z", false, w).clicked() {
                    self.undo();
                }
            },
        );
        ui.add_enabled_ui(
            self.lan
                .history(key, true)
                .unwrap_or_else(|| self.editor.can_redo()),
            |ui| {
                if icon(ui, Icon::Redo2, "重做  Ctrl+Shift+Z", false, w).clicked() {
                    self.redo();
                }
            },
        );
    }
    fn header(&mut self, ui: &mut Ui, small: bool) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            let c = color(ui);
            let (r, _) = ui.allocate_exact_size(Vec2::splat(29.), Sense::hover());
            brand(ui, r);
            if small {
                ui.menu_button("工程", |ui| self.project_menu(ui));
            }
            if !small {
                if ui
                    .button("工程")
                    .on_hover_text("已打开的工程  Ctrl+Tab")
                    .clicked()
                {
                    self.projects.manage = true;
                }
                sep(ui, 31.);
                self.menus(ui);
                let middle = ui.max_rect().center();
                let title = Rect::from_center_size(middle, vec2(238., 32.));
                if title.left() > ui.cursor().left() + 10. {
                    let status = self.projects.current.status(self.editor.unsaved());
                    let name = &self.projects.current.title;
                    let clipped = if name.chars().count() > 15 {
                        format!("{}…", name.chars().take(14).collect::<String>())
                    } else {
                        name.clone()
                    };
                    center(ui, title, &format!("{clipped}   {status}"), 13., c.text);
                    let title_click = ui
                        .interact(title, ui.id().with("projects"), Sense::click())
                        .on_hover_text(name);
                    if title_click.clicked() {
                        self.projects.manage = true;
                    }
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon(
                    ui,
                    Icon::SlidersHorizontal,
                    "绘画性能",
                    self.timing.open,
                    32.,
                )
                .clicked()
                {
                    self.timing.open = !self.timing.open;
                }
                if icon(ui, Icon::Layers, "显示或收起图层", self.panel, 32.).clicked() {
                    self.panel = !self.panel;
                }
                if !small
                    && ui.available_width() > 470.
                    && icon(
                        ui,
                        Icon::MonitorSmartphone,
                        "局域网同步",
                        self.lan.active(),
                        32.,
                    )
                    .clicked()
                {
                    self.network_window();
                }
                if small {
                    ui.color_edit_button_srgb(&mut self.color);
                }
                if icon(ui, Icon::Brush, "笔刷库", self.brush_open, 32.).clicked() {
                    self.brush_open = !self.brush_open;
                }
                if !small || ui.available_width() > 136. {
                    self.save_icon(ui);
                }
                sep(ui, 20.);
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add_space((ui.available_width() - 72.).max(0.));
                    self.actions(ui, 31.);
                });
            });
        });
    }
    fn options(&mut self, ui: &mut Ui) {
        let c = color(ui);
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 8.;
            let (name, symbol) = match self.tool {
                Tool::Brush => ("画笔", Icon::Brush),
                Tool::Eraser => ("橡皮", Icon::Eraser),
                Tool::Smudge => ("涂抹", Icon::Fingerprint),
            };
            let (r, _) = ui.allocate_exact_size(vec2(56., 32.), Sense::hover());
            glyph(ui, cell(r.left(), r.top(), 19., 32.), symbol, 16., c.accent);
            label(
                ui,
                cell(r.left() + 24., r.top(), 32., 32.),
                name,
                13.,
                c.text,
            );
            sep(ui, 22.);
            let i = slot(self.tool);
            let (r, pick) = ui.allocate_exact_size(vec2(151., 31.), Sense::click());
            ui.painter().rect(
                r,
                4.,
                if pick.hovered() { c.hover } else { PANEL },
                Stroke::new(1., c.edge),
                StrokeKind::Inside,
            );
            self.catalogue.option_strip(
                ui,
                &self.brushes[i],
                cell(r.left() + 8., r.top() + 3., 59., 25.),
            );
            label(
                ui,
                cell(r.left() + 76., r.top(), 56., 31.),
                &self.catalogue.title[i],
                12.5,
                c.text,
            );
            glyph(
                ui,
                cell(r.right() - 21., r.top(), 16., 31.),
                Icon::ChevronDown,
                12.,
                c.sub,
            );
            if pick.clicked() {
                self.brush_open = !self.brush_open;
            }
            if ui.available_width() > 920. {
                let mut mode = self.editor.doc().active_layer().blend;
                egui::ComboBox::from_id_salt("active-layer-mode")
                    .width(120.)
                    .selected_text(mode.name())
                    .show_ui(ui, |ui| {
                        for &t in Blend::ALL {
                            ui.selectable_value(&mut mode, t, t.name());
                        }
                    })
                    .response
                    .on_hover_text("当前图层混合模式");
                if mode != self.editor.doc().active_layer().blend
                    && let Err(msg) = self.editor.edit("混合模式", |d| {
                        d.active_mut().blend = mode;
                        Ok(())
                    })
                {
                    self.message = msg;
                }
            }
            let count = if ui.available_width() > 760. {
                4
            } else if ui.available_width() > 510. {
                3
            } else if ui.available_width() > 394. {
                2
            } else {
                1
            };
            let w = ((ui.available_width() - 205.) / count as f32 - 9.).clamp(132., 223.);
            let brush = &mut self.brushes[i];
            for (title, value, bounds, unit, log) in [
                ("大小", &mut brush.size, (0.1, 4096.), "px", true),
                ("不透明度", &mut brush.opacity, (0., 1.), "%", false),
                ("防抖", &mut brush.stabilization, (0., 1.), "%", false),
                ("流量", &mut brush.flow, (0., 1.), "%", false),
            ]
            .into_iter()
            .take(count)
            {
                let (r, _) = ui.allocate_exact_size(vec2(w, 30.), Sense::hover());
                control(ui, r, title, value, bounds, unit, log);
            }
            if icon(ui, Icon::PenTool, "压感控制大小", brush.pressure_size, 31.).clicked() {
                brush.pressure_size = !brush.pressure_size;
                if !brush.pressure_size {
                    brush.dynamics.size.0.clear();
                }
            }
            if icon(
                ui,
                Icon::SlidersHorizontal,
                "笔刷设置",
                self.catalogue.studio,
                31.,
            )
            .clicked()
            {
                self.catalogue.name = self.catalogue.title[i].clone();
                self.catalogue.studio = !self.catalogue.studio;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("笔与触摸").clicked() {
                    self.catalogue.pen_open = true;
                }
            });
        });
    }
    fn tools(&mut self, ui: &mut Ui, pad: bool) {
        let drawing = self.input.ink_tool();
        let mut show = |ui: &mut Ui, id: usize| {
            let (symbol, tip, on) = match id {
                0 => (Icon::Brush, "画笔  B", drawing && self.tool == Tool::Brush),
                1 => (
                    Icon::Eraser,
                    "橡皮擦  E",
                    drawing && self.tool == Tool::Eraser,
                ),
                2 => (Icon::Pipette, "吸管  I", self.input.picker),
                3 => (Icon::Hand, "抓手  H", self.input.pan_tool),
                5 => (Icon::ZoomIn, "缩放  Z", self.input.zoom_tool),
                6 => (Icon::RotateCw, "旋转画布  R", self.input.turn_tool),
                _ => (
                    Icon::Fingerprint,
                    "涂抹",
                    drawing && self.tool == Tool::Smudge,
                ),
            };
            let (r, res) = ui.allocate_exact_size(vec2(34., 34.), Sense::click());
            let c = color(ui);
            if on || res.hovered() {
                ui.painter().rect_filled(
                    r,
                    4.,
                    if on {
                        C::from_rgb(166, 29, 48)
                    } else {
                        c.hover
                    },
                );
            }
            glyph(ui, r, symbol, 18., c.text);
            let res = res.on_hover_text(tip);
            if res.clicked() {
                self.input.clear_tools();
                match id {
                    0 => self.select_tool(Tool::Brush),
                    1 => self.select_tool(Tool::Eraser),
                    2 => {
                        self.input.picker = true;
                        self.input.pan_tool = false;
                    }
                    3 => {
                        self.input.pan_tool = true;
                        self.input.picker = false;
                    }
                    5 => self.input.zoom_tool = true,
                    6 => self.input.turn_tool = true,
                    _ => self.select_tool(Tool::Smudge),
                }
            }
            if res.double_clicked() && matches!(id, 0 | 1 | 4) {
                self.brush_open = true;
            }
        };
        if pad {
            for id in [0, 4, 1, 2, 3] {
                show(ui, id);
            }
        } else {
            ui.spacing_mut().item_spacing = vec2(1., 3.);
            for pair in [[0, 1], [2, 3], [4, 5]] {
                ui.horizontal(|ui| {
                    for id in pair {
                        show(ui, id);
                    }
                });
            }
            show(ui, 6);
            ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                ui.horizontal(|ui| {
                    ui.color_edit_button_srgb(&mut self.color);
                    if icon(
                        ui,
                        Icon::ArrowLeftRight,
                        "交换前景色和背景色  X",
                        false,
                        24.,
                    )
                    .clicked()
                    {
                        std::mem::swap(&mut self.color, &mut self.background);
                    }
                });
                ui.color_edit_button_srgb(&mut self.background);
                ui.separator();
            });
        }
    }
    fn status(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            let doc = self.editor.doc();
            ui.spacing_mut().item_spacing.x = 4.;
            let sub = color(ui).sub;
            let depth = if doc.depth == Depth::Eight { 8 } else { 16 };
            ui.small(format!("{} × {} px", doc.width, doc.height));
            sep(ui, 13.);
            ui.small(format!("{:.0} DPI", doc.dpi));
            sep(ui, 13.);
            ui.small(format!("RGB／{depth} 位"));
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
                    egui::Label::new(RichText::new(&self.message).color(ACCENT)).truncate(),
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
    fn bars(&mut self, ctx: &Context) {
        let pad = self.android || ctx.screen_rect().width() < 748.;
        egui::TopBottomPanel::top("header")
            .exact_height(if pad { 55. } else { 49. })
            .frame(frame(PANEL, 11, 4))
            .show(ctx, |ui| self.header(ui, pad));
        if pad {
            egui::TopBottomPanel::bottom("touch")
                .exact_height(49.)
                .frame(frame(BAR, 7, 4))
                .show(ctx, |ui| {
                    ui.horizontal_centered(|ui| {
                        self.tools(ui, true);
                        if ui.available_width() > 70. {
                            ui.add(
                                egui::DragValue::new(&mut self.brush_mut().size)
                                    .range(0.1..=4096.)
                                    .speed(0.5)
                                    .suffix(" px"),
                            );
                        }
                        if icon(
                            ui,
                            Icon::SlidersHorizontal,
                            "笔刷设置",
                            self.catalogue.studio,
                            30.,
                        )
                        .clicked()
                        {
                            self.catalogue.studio = true;
                        }
                    });
                });
        } else {
            egui::TopBottomPanel::top("options")
                .exact_height(46.)
                .frame(frame(BAR, 14, 3))
                .show(ctx, |ui| self.options(ui));
            egui::TopBottomPanel::bottom("status")
                .exact_height(35.)
                .frame(frame(BAR, 12, 2))
                .show(ctx, |ui| self.status(ui));
            egui::SidePanel::left("tools")
                .resizable(false)
                .exact_width(79.)
                .frame(frame(BAR, 4, 7))
                .show(ctx, |ui| self.tools(ui, false));
        }
        if !pad || self.panel {
            self.desktop_dock(ctx);
        }
    }
    pub fn ui(&mut self, ctx: &Context) {
        if !self.focus {
            self.bars(ctx);
        }
        egui::CentralPanel::default()
            .frame(frame(BOARD, 0, 0))
            .show(ctx, |ui| self.canvas(ui));
        if self.focus {
            egui::Area::new("leave-focus".into())
                .fixed_pos(pos2(8., 8.))
                .show(ctx, |ui| {
                    if icon(ui, Icon::Minimize2, "退出专注模式  Tab", true, 34.).clicked() {
                        self.focus = false;
                    }
                });
        }
        self.brush_windows(ctx);
        self.timing_panel(ctx);
        self.resource_panel(ctx);
        if self.history_open {
            let mut open = true;
            egui::Window::new("历史记录")
                .default_width(245.)
                .open(&mut open)
                .vscroll(true)
                .show(ctx, |ui| {
                    self.actions(ui, 30.);
                    ui.separator();
                    for (i, s) in self.editor.history().enumerate() {
                        ui.label(format!("{}   {}", i + 1, s));
                    }
                });
            self.history_open = open;
        }
        self.project_windows(ctx);
        self.lan_panel(ctx);
    }
}
