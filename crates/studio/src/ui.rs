use crate::{Request, desk::Desk};
use egui::{
    Align, Color32 as C, Context, Frame, Layout, Margin, Response, RichText, Sense, Shape, Stroke,
    Ui, Vec2, pos2, vec2,
};
use mousedraw_canvas::{Blend, Tool};

const PANEL: C = C::from_rgb(43, 43, 47);
const BAR: C = C::from_rgb(36, 36, 40);
const FIELD: C = C::from_rgb(32, 32, 35);
const BOARD: C = C::from_rgb(25, 25, 28);
const ACCENT: C = C::from_rgb(222, 87, 105);
const TEXT: C = C::from_rgb(240, 238, 237);
const SUB: C = C::from_rgb(182, 180, 185);

#[derive(Copy, Clone)]
enum Icon {
    Brush,
    Erase,
    Smudge,
    Hand,
    Pick,
    Undo,
    Redo,
    Fit,
    Panels,
    Layers,
    Plus,
    Eye,
    Closed,
}
fn ink_icon(ui: &Ui, rect: egui::Rect, icon: Icon, color: C) {
    let painter = ui.painter();
    let p = |x: f32, y: f32| rect.center() + vec2(x - 12., y - 12.) * 0.94;
    let line = |points: &[(f32, f32)]| {
        painter.add(Shape::line(
            points.iter().map(|&(x, y)| p(x, y)).collect(),
            Stroke::new(1.6, color),
        ));
    };
    let dot = |x, y, r| {
        painter.circle_filled(p(x, y), r, color);
    };
    match icon {
        Icon::Brush => {
            line(&[
                (8., 13.),
                (16., 3.),
                (20., 3.),
                (21., 6.),
                (11., 16.),
                (8., 13.),
            ]);
            line(&[
                (8., 13.),
                (5., 14.),
                (4., 18.),
                (2., 21.),
                (8., 20.),
                (11., 18.),
                (11., 16.),
            ]);
            line(&[(14., 6.), (18., 10.)]);
        }
        Icon::Erase => {
            line(&[
                (8., 20.),
                (3., 15.),
                (14., 3.),
                (21., 10.),
                (11., 20.),
                (8., 20.),
                (21., 20.),
            ]);
            line(&[(8., 10.), (15., 17.)]);
        }
        Icon::Smudge => {
            line(&[
                (5., 18.),
                (4., 15.),
                (5., 11.),
                (12., 2.),
                (19., 11.),
                (20., 15.),
                (18., 19.),
                (14., 21.),
                (9., 21.),
                (5., 18.),
            ]);
            line(&[(8., 14.), (9., 17.), (12., 18.)]);
        }
        Icon::Hand => {
            line(&[
                (7., 13.),
                (7., 5.),
                (9., 4.),
                (10., 5.),
                (10., 11.),
                (10., 3.),
                (12., 2.),
                (13., 3.),
                (13., 11.),
                (13., 5.),
                (15., 4.),
                (16., 5.),
                (16., 12.),
                (16., 8.),
                (18., 7.),
                (19., 8.),
                (19., 16.),
                (16., 21.),
                (9., 21.),
                (3., 13.),
                (4., 11.),
                (7., 13.),
            ]);
        }
        Icon::Pick => {
            line(&[
                (14., 7.),
                (18., 3.),
                (21., 6.),
                (17., 10.),
                (14., 7.),
                (5., 16.),
                (4., 20.),
                (8., 19.),
                (17., 10.),
            ]);
            line(&[(11., 5.), (19., 13.)]);
        }
        Icon::Undo | Icon::Redo => {
            let map = |x| {
                if matches!(icon, Icon::Undo) {
                    x
                } else {
                    24. - x
                }
            };
            line(&[(map(9.), 4.), (map(3.), 10.), (map(9.), 16.)]);
            line(&[
                (map(3.), 10.),
                (map(15.), 10.),
                (map(19.), 12.),
                (map(21.), 16.),
                (map(21.), 19.),
            ]);
        }
        Icon::Fit => {
            for sx in [-1., 1.] {
                for sy in [-1., 1.] {
                    line(&[
                        (12. + sx * 4., 12. + sy * 8.),
                        (12. + sx * 9., 12. + sy * 8.),
                        (12. + sx * 9., 12. + sy * 3.),
                    ]);
                }
            }
        }
        Icon::Panels => {
            line(&[(3., 4.), (21., 4.), (21., 20.), (3., 20.), (3., 4.)]);
            line(&[(14., 4.), (14., 20.)]);
        }
        Icon::Layers => {
            line(&[(2., 8.), (12., 3.), (22., 8.), (12., 13.), (2., 8.)]);
            for y in [12., 16.] {
                line(&[(2., y), (12., y + 5.), (22., y)]);
            }
        }
        Icon::Plus => {
            line(&[(4., 12.), (20., 12.)]);
            line(&[(12., 4.), (12., 20.)]);
        }
        Icon::Eye => {
            line(&[
                (2., 12.),
                (6., 8.),
                (12., 6.),
                (18., 8.),
                (22., 12.),
                (18., 16.),
                (12., 18.),
                (6., 16.),
                (2., 12.),
            ]);
            dot(12., 12., 3.);
        }
        Icon::Closed => {
            line(&[(3., 10.), (8., 14.), (16., 14.), (21., 10.)]);
            line(&[(5., 4.), (19., 20.)]);
        }
    }
}
fn button(ui: &mut Ui, icon: Icon, hint: &str, on: bool, w: f32) -> Response {
    let (rect, res) = ui.allocate_exact_size(Vec2::splat(w), Sense::click());
    let active = on || res.is_pointer_button_down_on();
    let color = if ui.is_enabled() {
        if active { C::WHITE } else { TEXT }
    } else {
        C::from_gray(94)
    };
    if active || res.hovered() {
        ui.painter().rect_filled(
            rect,
            6.,
            if active {
                C::from_rgb(158, 36, 55)
            } else {
                ui.visuals().widgets.hovered.bg_fill
            },
        );
    }
    ink_icon(ui, rect, icon, color);
    res.on_hover_text(hint)
}
fn frame(color: C, h: i8, v: i8) -> Frame {
    Frame::new()
        .fill(color)
        .inner_margin(Margin::symmetric(h, v))
}
fn label(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).strong().size(13.).color(TEXT));
}
fn slider(ui: &mut Ui, title: &str, v: &mut f32, min: f32, max: f32, log: bool) {
    ui.horizontal(|ui| {
        ui.add_sized(
            [50., 22.],
            egui::Label::new(RichText::new(title).size(12.).color(SUB)),
        );
        ui.spacing_mut().slider_width = (ui.available_width() - 58.).max(45.);
        ui.add(
            egui::Slider::new(v, min..=max)
                .logarithmic(log)
                .max_decimals(2),
        );
    });
}
fn brand(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::splat(29.), Sense::hover());
    ui.painter().rect_filled(r, 8., C::from_rgb(171, 31, 51));
    let p = |x, y| r.min + vec2(x, y);
    ui.painter().add(Shape::line(
        vec![p(5., 20.), p(9., 9.), p(13., 17.), p(21., 8.), p(19., 20.)],
        Stroke::new(2.05, C::WHITE),
    ));
    ui.painter()
        .circle_filled(p(23., 5.), 1.15, C::from_rgb(255, 198, 190));
}
impl Desk {
    pub fn configure_ui(&self) {
        let mut style = (*self.context.style()).clone();
        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.faint_bg_color = FIELD;
        v.extreme_bg_color = FIELD;
        v.override_text_color = Some(TEXT);
        v.selection.bg_fill = C::from_rgb(139, 41, 60);
        v.selection.stroke = Stroke::new(1.25, ACCENT);
        v.widgets.inactive.bg_fill = C::from_rgb(61, 61, 66);
        v.widgets.inactive.weak_bg_fill = C::from_rgb(57, 57, 62);
        v.widgets.hovered.bg_fill = C::from_rgb(76, 75, 81);
        v.widgets.active.bg_fill = ACCENT;
        v.widgets.noninteractive.bg_stroke = Stroke::new(1., C::from_white_alpha(25));
        style.spacing.item_spacing = vec2(6., 6.);
        style.spacing.interact_size = vec2(32., if self.android { 31. } else { 25. });
        style.spacing.button_padding = vec2(9., 4.);
        self.context.set_style(style);
    }
    fn top(&mut self, ui: &mut Ui, compact: bool) {
        ui.horizontal_centered(|ui| {
            brand(ui);
            if !compact {
                ui.label(RichText::new("MouseDraw").strong().size(16.));
                ui.add_space(6.);
                ui.separator();
            }
            ui.add_enabled_ui(self.editor.can_undo() || self.editor.drawing(), |ui| {
                if button(ui, Icon::Undo, "撤销  Ctrl+Z", false, 31.).clicked() {
                    self.undo();
                }
            });
            ui.add_enabled_ui(self.editor.can_redo(), |ui| {
                if button(ui, Icon::Redo, "重做  Ctrl+Shift+Z", false, 31.).clicked() {
                    self.editor.redo();
                }
            });
            if button(ui, Icon::Fit, "适合窗口  Ctrl+0", false, 31.).clicked() {
                self.view.fit();
            }
            if !compact {
                ui.separator();
                let dirty = if self.editor.unsaved() { " •" } else { "" };
                ui.label(RichText::new(format!("未命名画布{dirty}")).size(13.));
                let d = self.editor.doc();
                ui.label(
                    RichText::new(format!("{} × {}   RGB / 16", d.width, d.height))
                        .size(12.)
                        .color(SUB),
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, Icon::Panels, "属性和图层  Tab", self.panel, 31.).clicked() {
                    self.panel = !self.panel;
                }
                ui.color_edit_button_srgb(&mut self.color);
                if ui.available_width() > 76. {
                    ui.label(
                        RichText::new(format!("{:.1}%", self.view.zoom * self.ppp * 100.))
                            .monospace()
                            .color(SUB),
                    );
                }
            });
        });
    }
    fn tools(&mut self, ui: &mut Ui, small: bool) {
        let w = if small { 34. } else { 39. };
        let ink = !self.input.pan_tool && !self.input.picker;
        for (tool, icon, hint) in [
            (Tool::Brush, Icon::Brush, "画笔  B"),
            (Tool::Smudge, Icon::Smudge, "涂抹  R"),
            (Tool::Eraser, Icon::Erase, "橡皮擦  E"),
        ] {
            if button(ui, icon, hint, ink && self.tool == tool, w).clicked() {
                self.select_tool(tool);
            }
        }
        ui.separator();
        if button(ui, Icon::Pick, "取色  I", self.input.picker, w).clicked() {
            self.input.picker = !self.input.picker;
            self.input.pan_tool = false;
        }
        if button(ui, Icon::Hand, "抓手  H", self.input.pan_tool, w).clicked() {
            self.input.pan_tool = !self.input.pan_tool;
            self.input.picker = false;
        }
    }
    fn inspect(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            label(ui, "颜色");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let [r, g, b] = self.color;
                ui.label(
                    RichText::new(format!("#{r:02X}{g:02X}{b:02X}"))
                        .size(12.)
                        .color(SUB)
                        .monospace(),
                );
            });
        });
        let colors = [
            0x201e25, 0x696371, 0xbab6b0, 0xf8f4ee, 0x88233c, 0xe65b62, 0xee9a68, 0xf5ce81,
            0x22314b, 0x466a9b, 0x6eb4cc, 0x88ccbd, 0x467560, 0xa4b970, 0xc18aba, 0x7e6299,
        ];
        for row in colors.chunks(8) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                let side = ((ui.available_width() - 28.) / 8.).clamp(16., 32.);
                for &c in row {
                    let rgb = [(c >> 16) as u8, (c >> 8) as u8, c as u8];
                    let (r, s) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
                    if s.hovered() || rgb == self.color {
                        ui.painter().rect_filled(r.expand(1.3), 4., C::WHITE);
                    }
                    ui.painter()
                        .rect_filled(r, 3., C::from_rgb(rgb[0], rgb[1], rgb[2]));
                    if s.clicked() {
                        self.color = rgb;
                    }
                }
            });
        }
        ui.add_space(3.);
        ui.separator();
        let tool = self.tool;
        ui.horizontal(|ui| {
            label(
                ui,
                match tool {
                    Tool::Brush => "画笔属性",
                    Tool::Eraser => "橡皮属性",
                    Tool::Smudge => "涂抹属性",
                },
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{:.1} px", self.brush().size))
                        .monospace()
                        .color(SUB),
                );
            });
        });
        let brush = self.brush_mut();
        slider(ui, "大小", &mut brush.size, 0.5, 2048., true);
        slider(ui, "不透明度", &mut brush.opacity, 0., 1., false);
        slider(ui, "流量", &mut brush.flow, 0., 1., false);
        slider(ui, "硬度", &mut brush.hardness, 0., 1., false);
        if tool == Tool::Smudge {
            slider(ui, "强度", &mut brush.smudge_strength, 0., 1., false);
        }
        ui.collapsing("笔尖与压感", |ui| {
            slider(ui, "间距", &mut brush.spacing, 0.01, 2., true);
            slider(ui, "长宽比", &mut brush.ratio, 0.02, 1., false);
            slider(
                ui,
                "角度",
                &mut brush.angle,
                0.,
                std::f32::consts::TAU,
                false,
            );
            slider(ui, "防抖", &mut brush.stabilization, 0., 1., false);
            slider(ui, "压感曲线", &mut brush.pressure_curve, 0.1, 5., true);
            slider(ui, "最小直径", &mut brush.minimum_size, 0., 1., false);
            ui.checkbox(&mut brush.pressure_size, "压感控制大小");
            ui.checkbox(&mut brush.pressure_opacity, "压感控制不透明度");
            ui.checkbox(&mut brush.follow_azimuth, "跟随笔尖方向");
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.prediction, "笔迹预测");
            ui.checkbox(&mut self.finger_paint, "手指绘画");
        });
        ui.add_space(2.);
        ui.separator();
        ui.horizontal(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(23.), Sense::hover());
            ink_icon(ui, r, Icon::Layers, SUB);
            label(ui, "图层");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if button(ui, Icon::Plus, "新建图层", false, 26.).clicked()
                    && let Err(e) = self.editor.add_layer()
                {
                    self.message = e;
                }
            });
        });
        let current = self.editor.doc().active_layer();
        let mut blend = current.blend;
        let mut lock = current.alpha_lock;
        let mut opacity = (current.opacity as f32 / 655.35).round();
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("blend")
                .selected_text(blend.name())
                .width(90.)
                .show_ui(ui, |ui| {
                    for &mode in Blend::ALL {
                        ui.selectable_value(&mut blend, mode, mode.name());
                    }
                });
            ui.checkbox(&mut lock, "锁透明");
        });
        ui.horizontal(|ui| {
            ui.label("不透明度");
            ui.spacing_mut().slider_width = (ui.available_width() - 53.).max(36.);
            ui.add(
                egui::Slider::new(&mut opacity, 0.0..=100.)
                    .integer()
                    .suffix("%"),
            );
        });
        if current.blend != blend
            || current.alpha_lock != lock
            || (current.opacity as f32 / 655.35).round() != opacity
        {
            let _ = self.editor.edit("图层属性", |d| {
                let l = d.active_mut();
                l.blend = blend;
                l.alpha_lock = lock;
                l.opacity = (opacity * 655.35).round() as u16;
                Ok(())
            });
        }
        let mut toggle = None;
        let mut activate = None;
        for layer in self.editor.doc().layers.iter().rev() {
            let selected = self.editor.doc().active == layer.id;
            frame(
                if selected {
                    C::from_rgb(84, 45, 56)
                } else {
                    FIELD
                },
                4,
                2,
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if button(
                        ui,
                        if layer.visible {
                            Icon::Eye
                        } else {
                            Icon::Closed
                        },
                        "可见性",
                        false,
                        27.,
                    )
                    .clicked()
                    {
                        toggle = Some(layer.id);
                    }
                    if ui
                        .add_sized(
                            [ui.available_width(), 31.],
                            egui::Button::new(&layer.name).frame(false),
                        )
                        .clicked()
                    {
                        activate = Some(layer.id);
                    }
                });
            });
        }
        if let Some(id) = activate {
            self.editor.activate(id);
        }
        if ui.button("画笔性能…").clicked(){self.timing.open=true;}
        if let Some(id) = toggle {
            let _ = self.editor.edit("图层可见性", |d| {
                if let Some(l) = d.layers.iter_mut().find(|l| l.id == id) {
                    l.visible = !l.visible;
                }
                Ok(())
            });
        }
        if ui.button("清除图层").clicked()
            && let Err(e) = self.editor.clear_layer()
        {
            self.message = e;
        }
    }
    pub fn ui(&mut self, ctx: &Context) {
        let compact = ctx.screen_rect().width() < 750.;
        egui::TopBottomPanel::top("header")
            .exact_height(48.)
            .frame(frame(BAR, 10, 6))
            .show(ctx, |ui| self.top(ui, compact));
        if !compact {
            egui::TopBottomPanel::bottom("status")
                .exact_height(29.)
                .frame(frame(BAR, 12, 2))
                .show(ctx, |ui| {
                    ui.horizontal_centered(|ui| {
                        if !self.message.is_empty() {
                            ui.label(RichText::new(&self.message).color(ACCENT));
                        } else {
                            ui.label(
                                RichText::new(format!(
                                    "{} 个图块   ·   撤销 {:.1} MiB",
                                    self.editor.doc().stored_tiles(),
                                    self.editor.history_bytes() as f32 / 1048576.
                                ))
                                .color(SUB)
                                .size(12.),
                            );
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{}    {:.0} Hz",
                                    self.backend, self.refresh
                                ))
                                .color(SUB)
                                .size(11.5),
                            );
                        });
                    });
                });
        }
        if compact {
            egui::TopBottomPanel::bottom("touch")
                .exact_height(48.)
                .frame(frame(BAR, 8, 5))
                .show(ctx, |ui| {
                    ui.horizontal_centered(|ui| {
                        self.tools(ui, true);
                        if ui.available_width() > 60. {
                            ui.add(
                                egui::DragValue::new(&mut self.brush_mut().size)
                                    .speed(0.5)
                                    .range(0.5..=2048.)
                                    .suffix(" px"),
                            );
                        }
                    });
                });
        } else {
            egui::SidePanel::left("tools")
                .resizable(false)
                .exact_width(55.)
                .frame(frame(PANEL, 8, 12))
                .show(ctx, |ui| self.tools(ui, false));
        }
        if self.panel {
            if compact {
                egui::Window::new("属性与图层")
                    .default_pos(pos2(16., 58.))
                    .default_width(236.)
                    .max_height((ctx.screen_rect().height() - 170.).max(120.))
                    .vscroll(true)
                    .show(ctx, |ui| self.inspect(ui));
            } else {
                let p = egui::SidePanel::right("inspector")
                    .resizable(true)
                    .default_width(self.panel_w)
                    .width_range(233.0..=400.0)
                    .frame(frame(PANEL, 12, 11))
                    .show(ctx, |ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| self.inspect(ui));
                    });
                self.panel_w = p.response.rect.width();
            }
        }
        egui::CentralPanel::default()
            .frame(frame(BOARD, 0, 0))
            .show(ctx, |ui| self.canvas(ui));
        self.timing_panel(ctx);
        if self.close {
            egui::Window::new("未保存的画布")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .show(ctx, |ui| {
                    ui.label("关闭将丢弃当前画布的更改。");
                    ui.horizontal(|ui| {
                        if ui.button("继续绘画").clicked() {
                            self.close = false;
                        }
                        if ui.button("丢弃并退出").clicked() {
                            self.requests.push(Request::Exit);
                        }
                    });
                });
        }
    }
}
