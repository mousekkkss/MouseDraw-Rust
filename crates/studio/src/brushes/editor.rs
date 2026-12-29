use super::*;
use crate::gesture::{Barrel, Controls};
use crate::widgets::{brush_slider as slider, color, fraction, icon};
use egui::{Align, Layout, Rect, ScrollArea, Shape, Stroke, UiBuilder, Vec2};
use lucide_icons::Icon;
use std::f32::consts::{PI, TAU};

const SECTIONS: [&str; 14] = [
    "笔尖与动态",
    "曲线",
    "画材与混色",
    "多笔尖",
    "纹理与导出",
    "形状动态",
    "散布",
    "传递",
    "颜色动态",
    "双重画笔",
    "纹理动态",
    "湿边与喷枪",
    "起笔与收笔",
    "输入响应",
];
const CURVES: [&str; 20] = [
    "压感 → 大小",
    "压感 → 流量",
    "倾斜 → 大小",
    "倾斜 → 流量",
    "倾斜 → 散布",
    "速度 → 流量",
    "压感 → 纹理",
    "速度 → 纹理",
    "倾斜 → 纹理",
    "笔迹 → 大小",
    "笔迹 → 流量",
    "速度 → 大小",
    "压感 → 散布",
    "速度 → 散布",
    "压感 → 稀释",
    "倾斜 → 稀释",
    "速度 → 稀释",
    "压感 → 笔尖深度",
    "倾斜 → 笔尖深度",
    "速度 → 笔尖深度",
];

fn shape(ui: &mut Ui, tip: &mut TipShape) {
    let opts = [
        (TipShape::Round, "圆形"),
        (TipShape::Rectangle, "矩形"),
        (TipShape::Diamond, "菱形"),
        (TipShape::Pixel, "像素"),
    ];
    ui.horizontal_wrapped(|ui| {
        for (id, name) in opts {
            ui.selectable_value(tip, id, name);
        }
    });
}
fn fixed(ui: &mut Ui, label: &str, value: &mut Option<f32>, lo: f32, hi: f32, unit: &str) {
    let mut enabled = value.is_some();
    if ui.checkbox(&mut enabled, label).changed() {
        *value = enabled.then_some((lo + hi) * 0.5);
    }
    if let Some(v) = value.as_mut() {
        slider(ui, label, v, lo, hi, unit, false);
    }
}
fn curves(ui: &mut Ui, b: &mut Brush, key: &mut usize, drag: &mut Option<usize>) {
    let c = color(ui);
    egui::ComboBox::from_id_salt("curve-list")
        .width(ui.available_width())
        .selected_text(CURVES[*key])
        .show_ui(ui, |ui| {
            for (i, name) in CURVES.iter().enumerate() {
                if ui.selectable_value(key, i, *name).clicked() {
                    *drag = None;
                }
            }
        });
    let d = &mut b.dynamics;
    let curve = match *key {
        0 => &mut d.size,
        1 => &mut d.flow,
        2 => &mut d.tilt_size,
        3 => &mut d.tilt_flow,
        4 => &mut d.tilt_scatter,
        5 => &mut d.velocity_flow,
        6 => &mut d.texture,
        7 => &mut d.velocity_texture,
        8 => &mut d.tilt_texture,
        9 => &mut d.stroke_size,
        10 => &mut d.stroke_flow,
        11 => &mut d.velocity_size,
        12 => &mut d.pressure_scatter,
        13 => &mut d.velocity_scatter,
        14 => &mut d.dilution,
        15 => &mut d.tilt_dilution,
        16 => &mut d.velocity_dilution,
        17 => &mut d.head_depth,
        18 => &mut d.tilt_head_depth,
        _ => &mut d.velocity_head_depth,
    };
    let w = ui.available_width().max(130.);
    let (box_rect, a) = ui.allocate_exact_size(vec2(w, w.min(270.)), Sense::click_and_drag());
    c.field(ui, box_rect);
    let r = box_rect.shrink(12.);
    let pos = |[x, y]: [f32; 2]| pos2(r.left() + r.width() * x, r.bottom() - r.height() * y);
    if let Some(p) = a.interact_pointer_pos() {
        let point = [
            ((p.x - r.left()) / r.width()).clamp(0., 1.),
            ((r.bottom() - p.y) / r.height()).clamp(0., 1.),
        ];
        if a.clicked() || a.drag_started() || a.secondary_clicked() {
            if curve.0.is_empty() {
                curve.0 = vec![[0., 0.], [1., 1.]];
            }
            let index = curve.0.iter().position(|p0| pos(*p0).distance(p) < 14.);
            if a.secondary_clicked() {
                if let Some(i) = index
                    && i > 0
                    && i + 1 < curve.0.len()
                {
                    curve.0.remove(i);
                }
            } else if let Some(i) = index {
                *drag = Some(i);
            } else if curve.0.len() < 128 {
                let i = curve.0.partition_point(|q| q[0] < point[0]);
                if i != 0 && i < curve.0.len() {
                    curve.0.insert(i, point);
                    *drag = Some(i);
                }
            }
        }
        if a.dragged()
            && let Some(i) = *drag
            && i < curve.0.len()
        {
            let last = curve.0.len() - 1;
            let x = if i == 0 || i == last {
                curve.0[i][0]
            } else {
                let x0 = curve.0[i - 1][0];
                let x1 = curve.0[i + 1][0];
                let pad = 0.005_f32.min((x1 - x0) * 0.25);
                point[0].clamp(x0 + pad, x1 - pad)
            };
            curve.0[i] = [x, point[1]];
        }
    }
    if a.drag_stopped() {
        *drag = None;
    }
    for i in 0..=4 {
        let p = pos([i as f32 / 4.; 2]);
        ui.painter()
            .hline(r.x_range(), p.y, Stroke::new(0.8, c.edge));
        ui.painter()
            .vline(p.x, r.y_range(), Stroke::new(0.8, c.edge));
    }
    ui.painter().add(Shape::line(
        (0..=160)
            .map(|i| {
                let t = i as f32 / 160.;
                pos([t, curve.sample(t)])
            })
            .collect(),
        Stroke::new(2., if curve.0.is_empty() { c.sub } else { c.accent }),
    ));
    for p in &curve.0 {
        ui.painter().circle_filled(pos(*p), 4., c.accent);
    }
    ui.horizontal_wrapped(|ui| {
        if ui.button("关闭").clicked() {
            curve.0.clear();
        }
        if ui.button("线性").clicked() {
            *curve = Curve(vec![[0., 0.], [1., 1.]]);
        }
        if ui.button("轻压").clicked() {
            *curve = Curve(vec![[0., 0.], [0.36, 0.65], [1., 1.]]);
        }
        if ui.button("重压").clicked() {
            *curve = Curve(vec![[0., 0.], [0.64, 0.36], [1., 1.]]);
        }
        if ui.button("反向").clicked() {
            if curve.0.is_empty() {
                curve.0 = vec![[0., 0.], [1., 1.]];
            }
            for p in &mut curve.0 {
                p[1] = 1. - p[1];
            }
        }
    });
    ui.small("点击增加节点，拖动调整，右键移除中间节点");
    if !curve.0.is_empty() {
        if *key == 0 {
            b.pressure_size = true;
        }
        if *key == 1 {
            b.pressure_opacity = true;
        }
    }
    slider(ui, "速度上限", &mut b.speed_limit, 0.01, 20., "", true);
    slider(ui, "笔迹跨度", &mut b.profile_span, 0., 24., "", false);
}

fn settings(ui: &mut Ui, b: &mut Brush, tool: Tool, cat: &mut Catalogue) {
    let tab = cat.tab.min(SECTIONS.len() - 1);
    ui.strong(SECTIONS[tab]);
    ui.separator();
    if tool == Tool::Smudge || tab == 2 {
        fraction(ui, "涂抹强度", &mut b.smudge_strength);
        fraction(ui, "涂抹模糊", &mut b.smudge_blur);
        ui.checkbox(&mut b.sample_lower, "采样可见下层");
    }
    match tab {
        0 => {
            shape(ui, &mut b.shape);
            slider(ui, "直径", &mut b.size, 0.1, 4096., "px", true);
            fraction(ui, "不透明度", &mut b.opacity);
            fraction(ui, "流量", &mut b.flow);
            fraction(ui, "硬度", &mut b.hardness);
            slider(ui, "间距", &mut b.spacing, 0.005, 5., "%", true);
            slider(ui, "圆度", &mut b.ratio, 0.01, 1., "%", false);
            slider(ui, "角度", &mut b.angle, 0., TAU, "°", false);
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut b.follow_direction, "跟随方向");
                ui.checkbox(&mut b.tilt, "笔倾角");
                ui.checkbox(&mut b.follow_azimuth, "方位角");
            });
            fraction(ui, "混色", &mut b.color_pickup);
            fraction(ui, "防抖", &mut b.stabilization);
        }
        1 => curves(ui, b, &mut cat.curve_key, &mut cat.curve_drag),
        2 => {
            fraction(ui, "湿度", &mut b.wetness);
            fraction(ui, "混色", &mut b.color_pickup);
            fraction(ui, "稀释", &mut b.dilution);
            fraction(ui, "颜料负载", &mut b.pigment_load);
            fraction(ui, "拖拽", &mut b.drag);
            fraction(ui, "取色模糊", &mut b.pickup_blur);
            ui.checkbox(&mut b.wet_alpha, "拾取透明度");
        }
        3 => {
            shape(ui, &mut b.shape);
            if let Some(s) = &mut b.sequence {
                use mousedraw_ink::SequenceMode as Mode;
                ui.label(format!("{} 个笔尖", s.tips.len()));
                ui.add(egui::Slider::new(&mut s.repeat, 1..=64).text("重复次数"));
                ui.horizontal_wrapped(|ui| {
                    for (mode, label) in [
                        (Mode::Cycle, "循环"),
                        (Mode::Bounce, "往返"),
                        (Mode::Random, "随机"),
                        (Mode::Shuffle, "洗牌"),
                        (Mode::Pressure, "压力"),
                        (Mode::Tilt, "倾斜"),
                        (Mode::Speed, "速度"),
                    ] {
                        ui.selectable_value(&mut s.mode, mode, label);
                    }
                });
            }
            fraction(ui, "笔尖深度", &mut b.head_depth);
            if ui
                .checkbox(&mut b.classic_random, "使用经典版随机序列")
                .changed()
            {
                cat.preview.reset();
            }
            ui.checkbox(&mut b.tilt, "倾斜投影");
            ui.checkbox(&mut b.follow_azimuth, "跟随 S Pen 方位角");
        }
        4 | 10 => {
            fraction(ui, "纹理深度", &mut b.texture_strength);
            fraction(ui, "颗粒", &mut b.grain);
            slider(
                ui,
                "纹理缩放",
                &mut b.texture_scale,
                1. / 512.,
                256.,
                "%",
                true,
            );
            slider(ui, "纹理旋转", &mut b.texture_angle, 0., TAU, "°", false);
            if ui.button("纹理压感曲线").clicked() {
                cat.tab = 1;
                cat.curve_key = 6;
            }
        }
        5 => {
            if ui.checkbox(&mut b.pressure_size, "压感控制大小").changed() && !b.pressure_size
            {
                b.dynamics.size.0.clear();
            }
            fraction(ui, "最小直径", &mut b.minimum_size);
            slider(ui, "压力指数", &mut b.pressure_curve, 0.1, 5., "", true);
            fraction(ui, "大小抖动", &mut b.size_jitter);
            slider(ui, "角度抖动", &mut b.angle_jitter, 0., PI, "°", false);
            ui.checkbox(&mut b.follow_direction, "匹配路径方向");
            ui.checkbox(&mut b.follow_initial, "保持落笔方向");
            slider(ui, "方向跟随", &mut b.rotation, -1., 1., "%", false);
            slider(ui, "倾斜偏移", &mut b.tilt_offset, -1., 1., "%", false);
            ui.checkbox(&mut b.projection, "倾斜投影");
            ui.checkbox(&mut b.tilt, "倾斜影响圆度");
            ui.checkbox(&mut b.follow_azimuth, "方位角");
        }
        6 => {
            slider(ui, "散布", &mut b.scatter, 0., 4., "%", false);
            ui.add(egui::Slider::new(&mut b.count, 1..=12).text("每次盖章数量"));
            ui.checkbox(&mut b.scatter_both, "双轴散布");
            if ui.button("压力散布").clicked() {
                cat.tab = 1;
                cat.curve_key = 12;
            }
            if ui.button("速度散布").clicked() {
                cat.tab = 1;
                cat.curve_key = 13;
            }
        }
        7 => {
            if ui
                .checkbox(&mut b.pressure_opacity, "压感控制流量")
                .changed()
                && !b.pressure_opacity
            {
                b.dynamics.flow.0.clear();
            }
            fraction(ui, "流量", &mut b.flow);
            fraction(ui, "流量抖动", &mut b.flow_jitter);
            fraction(ui, "不透明度", &mut b.opacity);
            if ui.button("流量压感曲线").clicked() {
                cat.tab = 1;
                cat.curve_key = 1;
            }
        }
        8 => {
            ui.checkbox(&mut b.color_per_tip, "每个笔印重新取色");
            fraction(ui, "前景与背景", &mut b.background_mix);
            slider(ui, "色温", &mut b.temperature, -1., 1., "%", false);
            slider(ui, "纯度", &mut b.purity, -1., 1., "%", false);
            slider(ui, "色相偏移", &mut b.hue_shift, -PI, PI, "°", false);
            slider(ui, "色相抖动", &mut b.hue_jitter, 0., PI, "°", false);
            fraction(ui, "饱和度抖动", &mut b.saturation_jitter);
            fraction(ui, "明度抖动", &mut b.value_jitter);
        }
        9 => {
            let mut enabled = b.dual.is_some();
            if ui.checkbox(&mut enabled, "启用第二笔尖").changed() {
                b.dual = enabled.then(DualTip::default);
            }
            if let Some(d) = &mut b.dual {
                use mousedraw_ink::DualMode as Mode;
                ui.horizontal_wrapped(|ui| {
                    for (m, n) in [
                        (Mode::Multiply, "正片叠底"),
                        (Mode::Minimum, "变暗"),
                        (Mode::Burn, "加深"),
                        (Mode::Subtract, "减去"),
                        (Mode::Overlay, "叠加"),
                        (Mode::Hard, "强光"),
                        (Mode::Screen, "滤色"),
                        (Mode::Mix, "混合"),
                    ] {
                        ui.selectable_value(&mut d.mode, m, n);
                    }
                });
                shape(ui, &mut d.shape);
                slider(ui, "缩放", &mut d.scale, 0.01, 8., "%", true);
                slider(ui, "圆度", &mut d.ratio, 0.01, 1., "%", false);
                slider(ui, "角度", &mut d.angle, 0., TAU, "°", false);
                fraction(ui, "强度", &mut d.strength);
                fraction(ui, "硬度", &mut d.hardness);
                slider(ui, "水平偏移", &mut d.offset_x, -4., 4., "%", false);
                slider(ui, "垂直偏移", &mut d.offset_y, -4., 4., "%", false);
            }
        }
        11 => {
            slider(ui, "喷枪速率", &mut b.airbrush_hz, 0., 240., "Hz", false);
            fraction(ui, "喷枪流量", &mut b.spray_flow);
            fraction(ui, "湿度", &mut b.wetness);
            fraction(ui, "取色", &mut b.color_pickup);
            ui.checkbox(&mut b.wet_alpha, "透明湿混");
        }
        12 => {
            use mousedraw_ink::TaperUnit as Unit;
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut b.taper_unit, Unit::Pixels, "像素");
                ui.selectable_value(&mut b.taper_unit, Unit::Percent, "百分比");
                ui.selectable_value(&mut b.taper_unit, Unit::Fade, "淡出");
            });
            let (max, unit) = match b.taper_unit {
                Unit::Percent => (100., "％"),
                Unit::Fade => (2048., ""),
                _ => (2048., "px"),
            };
            slider(ui, "起笔", &mut b.taper_start, 0., max, unit, false);
            slider(ui, "收笔", &mut b.taper_end, 0., max, unit, false);
            ui.checkbox(&mut b.keep_point, "保持笔锋");
            ui.add(
                egui::Slider::new(&mut b.fade_steps, 1..=10000)
                    .logarithmic(true)
                    .text("淡出步数"),
            );
            fraction(ui, "最细", &mut b.taper_minimum);
            fraction(ui, "流量", &mut b.taper_flow);
            slider(ui, "缓动", &mut b.taper_ease, 0.05, 20., "", true);
        }
        _ => {
            fraction(ui, "防抖", &mut b.stabilization);
            ui.checkbox(&mut b.adaptive_stabilization, "智能防抖");
            slider(ui, "速度上限", &mut b.speed_limit, 0.01, 20., "", true);
            slider(ui, "压力响应", &mut b.pressure_curve, 0.1, 5., "", true);
            slider(ui, "压力下限", &mut b.pressure_low, 0., 0.98, "%", false);
            slider(
                ui,
                "压力上限",
                &mut b.pressure_high,
                (b.pressure_low + 0.02).min(0.9999),
                1.,
                "%",
                false,
            );
            slider(
                ui,
                "压力平滑",
                &mut b.pressure_smoothing,
                0.,
                0.97,
                "%",
                false,
            );
            slider(
                ui,
                "倾斜上限",
                &mut b.max_tilt,
                10_f32.to_radians(),
                PI * 0.5,
                "°",
                false,
            );
            slider(ui, "速度阻尼", &mut b.speed_damping, 0., 0.995, "%", false);
            fixed(ui, "固定压力", &mut b.fixed_pressure, 0., 1., "%");
            fixed(
                ui,
                "固定水平倾角",
                &mut b.fixed_tilt_x,
                -PI * 0.5,
                PI * 0.5,
                "°",
            );
            fixed(
                ui,
                "固定垂直倾角",
                &mut b.fixed_tilt_y,
                -PI * 0.5,
                PI * 0.5,
                "°",
            );
            fixed(ui, "固定方向", &mut b.fixed_angle, 0., TAU, "°");
            if ui.button("笔与触摸…").clicked() {
                cat.pen_open = true;
            }
        }
    }
}

pub(super) fn pen(
    ui: &mut Ui,
    p: &mut Controls,
    prediction: &mut bool,
    finger: &mut bool,
    pressure: f32,
) {
    ui.strong("本机压感校准");
    ui.checkbox(&mut p.pressure_enabled, "启用笔压");
    let n = p.pressure(pressure);
    ui.add(egui::ProgressBar::new(n).show_percentage());
    slider(ui, "起始压力", &mut p.floor, 0., 0.4, "%", false);
    slider(ui, "最大压力", &mut p.peak, p.floor + 0.1, 1., "%", false);
    slider(ui, "响应曲线", &mut p.exponent, 0.3, 3., "", true);
    ui.separator();
    ui.strong("手写笔侧键");
    ui.horizontal_wrapped(|ui| {
        for (v, n) in [
            (Barrel::Pick, "吸管"),
            (Barrel::Erase, "橡皮"),
            (Barrel::Smudge, "涂抹"),
            (Barrel::Undo, "撤销"),
            (Barrel::Recent, "最近笔刷"),
            (Barrel::Ignore, "忽略"),
        ] {
            ui.selectable_value(&mut p.barrel, v, n);
        }
    });
    ui.separator();
    ui.checkbox(prediction, "笔迹预测");
    ui.checkbox(&mut p.hover, "悬停显示笔尖");
    ui.checkbox(finger, "手指绘画");
    ui.checkbox(&mut p.hold_pick, "长按取色");
    ui.checkbox(&mut p.tap_undo, "双指轻点撤销");
    ui.checkbox(&mut p.tap_redo, "三指轻点重做");
    ui.checkbox(&mut p.tap_focus, "四指轻点专注");
    ui.checkbox(&mut p.left_handed, "左手模式");
    if ui.button("恢复本机默认设置").clicked() {
        *p = Controls::default();
        *prediction = true;
        *finger = false;
    }
}

fn section(ui: &mut Ui, id: &str, r: Rect) -> Ui {
    let r = r.shrink2(vec2(12., 6.));
    let mut content = ui.new_child(
        UiBuilder::new()
            .id_salt(id)
            .max_rect(r)
            .layout(Layout::top_down(Align::Min)),
    );
    content.set_clip_rect(ui.clip_rect().intersect(r));
    content
}
impl Desk {
    pub(super) fn studio_window(&mut self, ctx: &egui::Context) {
        let cat = &mut self.catalogue;
        let mut open = cat.studio;
        if !open {
            return;
        }
        let size = (ctx.screen_rect().size() - Vec2::splat(30.))
            .min(vec2(1110., 752.))
            .max(vec2(266., 215.));
        let mut close = false;
        let index = slot(self.tool);
        let b = &mut self.brushes[index];
        egui::Window::new("笔刷设置     BRUSH  STUDIO")
            .open(&mut open)
            .default_pos(ctx.screen_rect().center() - size * 0.5)
            .fixed_size(size)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                let c = color(ui);
                ui.set_min_size((size - vec2(16., 48.)).max(Vec2::splat(72.)));
                ui.horizontal(|ui| {
                    ui.strong("画笔");
                    ui.add(
                        egui::TextEdit::singleline(&mut cat.name)
                            .char_limit(96)
                            .desired_width(size.x.min(640.) * 0.4),
                    );
                    if icon(ui, Icon::RotateCcw, "恢复笔刷参数", false, 30.).clicked() {
                        cat.reset_brush(self.tool, b);
                    }
                    if size.x > 640. {
                        ui.label(RichText::new(&cat.status).size(11.).color(c.sub));
                    }
                });
                ui.separator();
                let compact = size.x < 800.;
                if compact {
                    egui::ComboBox::from_id_salt("settings-category")
                        .selected_text(SECTIONS[cat.tab])
                        .width(192.)
                        .show_ui(ui, |ui| {
                            for (i, name) in SECTIONS.iter().enumerate() {
                                ui.selectable_value(&mut cat.tab, i, *name);
                            }
                        });
                }
                let h = (ui.available_height() - 54.).max(78.);
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
                if !compact {
                    let a = rect.left() + 148.;
                    let z = a + (rect.width() * 0.37).max(310.);
                    for x in [a, z] {
                        ui.painter()
                            .vline(x, rect.y_range(), Stroke::new(1., c.edge));
                    }
                    let mut list = section(
                        ui,
                        "categories",
                        Rect::from_min_max(rect.min, pos2(a, rect.bottom())),
                    );
                    ScrollArea::vertical().show(&mut list, |ui| {
                        for (i, name) in SECTIONS.iter().enumerate() {
                            if i == 5 {
                                ui.separator();
                            }
                            let ink = if cat.tab == i { c.accent } else { c.sub };
                            if ui
                                .add_sized(
                                    [ui.available_width(), 29.],
                                    egui::Button::new(RichText::new(*name).color(ink))
                                        .selected(cat.tab == i)
                                        .frame(cat.tab == i),
                                )
                                .clicked()
                            {
                                cat.tab = i;
                            }
                        }
                    });
                    let mut center = section(
                        ui,
                        "settings",
                        Rect::from_min_max(pos2(a, rect.top()), pos2(z, rect.bottom())),
                    );
                    ScrollArea::vertical()
                        .id_salt(cat.tab)
                        .show(&mut center, |ui| settings(ui, b, self.tool, cat));
                    let mut right = section(
                        ui,
                        "preview",
                        Rect::from_min_max(pos2(z, rect.top()), rect.max),
                    );
                    ScrollArea::vertical().show(&mut right, |ui| {
                        cat.preview
                            .panel(ui, b, self.tool, &mut self.color, &mut self.background)
                    });
                } else {
                    let mut column = section(ui, "settings", rect);
                    ScrollArea::vertical()
                        .id_salt(cat.tab)
                        .show(&mut column, |ui| {
                            settings(ui, b, self.tool, cat);
                            ui.separator();
                            cat.preview.panel(
                                ui,
                                b,
                                self.tool,
                                &mut self.color,
                                &mut self.background,
                            );
                        });
                }
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if ui.button("恢复默认").clicked() {
                        cat.reset_brush(self.tool, b);
                    }
                    if ui.button("另存副本").clicked() {
                        let mut p = raw_preset(&cat.name, b.clone());
                        p.group = Some("我的笔刷".into());
                        cat.post(Job::Save(Box::new(p)));
                        close = true;
                    }
                    if ui.button("导出").clicked() {
                        cat.export(self.tool, b, false, &mut self.requests);
                    }
                    if ui
                        .add(egui::Button::new("保存修改").fill(Color32::from_rgb(158, 24, 43)))
                        .clicked()
                    {
                        cat.remember(self.tool, b);
                        let name = cat.name.trim().to_owned();
                        if !name.is_empty() {
                            cat.choices
                                .names
                                .insert(cat.choices.active[index].clone(), name.clone());
                            cat.title[index] = name;
                        }
                        close = true;
                    }
                });
            });
        cat.studio = open && !close;
        if !cat.studio {
            self.end_tryout();
        }
    }
}
