use super::feel::{ADVANCED, Draft, Group, Style};
use super::*;
use crate::dock::chrome::{cell, center, glyph, label};
use crate::gesture::{Barrel, Controls};
use crate::widgets::stroke_diamond;
use crate::widgets::{brush_slider as slider, color, fraction, icon};
use egui::{Align, Layout, Rect, ScrollArea, Shape, Stroke, UiBuilder, Vec2};
use lucide_icons::Icon;
use mousedraw_ink::{Bristles, BundleShape, Driver, InputSource, Program};
use std::f32::consts::{PI, TAU};

const SECTIONS: [&str; 16] = [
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
    "笔刷示例",
    "试笔",
];
const CURVES: [&str; 22] = [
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
    "笔尖深浅曲线",
    "纸面深浅曲线",
];

fn shape(ui: &mut Ui, tip: &mut TipShape) {
    let options = [
        (TipShape::Round, "圆形"),
        (TipShape::Rectangle, "矩形"),
        (TipShape::Diamond, "菱形"),
        (TipShape::Pixel, "像素"),
        (Program::Grain.shape(), "颗粒"),
        (Program::Chalk.shape(), "粉笔"),
        (Program::Pastel.shape(), "粉彩"),
        (Program::Flat.shape(), "扁头"),
        (Program::Bristle.shape(), "鬃毛"),
        (Program::Spray.shape(), "喷溅"),
        (Program::Water.shape(), "水彩"),
        (Program::Pencil.shape(), "铅笔"),
        (Program::FinePencil.shape(), "细铅笔"),
        (Program::Charcoal.shape(), "炭笔"),
        (Program::CloudCharcoal.shape(), "云纹炭笔"),
        (Program::SquareCharcoal.shape(), "方形炭笔"),
        (Program::InkWash.shape(), "水墨"),
        (Program::Marker.shape(), "马克笔"),
        (Program::StreakMarker.shape(), "条纹马克笔"),
        (Program::Star.shape(), "星形"),
        (Program::Ring.shape(), "圆环"),
        (Program::Leaf.shape(), "树叶"),
    ];
    egui::ComboBox::from_id_salt("tip-shape")
        .selected_text(
            options.iter().find(|(v, _)| same_shape(*v,*tip)).map_or("预设笔尖", |p| p.1),
        )
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for (v, title) in options {
                let selected = same_shape(v,*tip);
                if ui.selectable_label(selected,title).clicked() && !selected {
                    *tip=v;
                }
            }
        });
}

fn same_shape(a:TipShape,b:TipShape)->bool {
    let family = |s| match s {
        TipShape::Procedural{kind:Program::Bundle(_),..}=>Program::Bristle.shape(),
        TipShape::Procedural{kind,..}=>kind.shape(),
        plain=>plain,
    };
    family(a)==family(b)
}

fn toggle_bundle(kind:&mut Program,saved:&mut Option<Bristles>,on:bool) {
    match (*kind,on) {
        (Program::Bundle(model),false)=>{
            *saved=Some(model);
            *kind=Program::Bristle;
        }
        (Program::Bristle,true)=>*kind=Program::Bundle(saved.take().unwrap_or_default()),
        _=>{}
    }
}

fn shape_details(ui:&mut Ui, tip:&mut TipShape, saved:&mut Option<Bristles>) {
    let TipShape::Procedural { kind,flip_x,flip_y } = tip else {return};
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(flip_x,"水平翻转");
        ui.checkbox(flip_y,"垂直翻转");
    });
    if !matches!(*kind,Program::Bristle|Program::Bundle(_)){return;}
    ui.strong("鬃毛笔尖");
    let mut enabled=matches!(*kind,Program::Bundle(_));
    if ui.checkbox(&mut enabled,"调整毛束").changed(){
        toggle_bundle(kind,saved,enabled);
    }
    if let Program::Bundle(model)=kind {
        ui.horizontal(|ui|{
            ui.label("毛束外形");
            egui::ComboBox::from_id_salt("bundle-shape")
                .selected_text(model.shape.label()).width(ui.available_width())
                .show_ui(ui,|ui|{
                    for shape in BundleShape::ALL {
                        ui.selectable_value(&mut model.shape,shape,shape.label());
                    }
                });
        });
        let mut levels=model.values();
        for (name,value) in ["刷毛数量","毛束长度","毛束聚拢","刷毛粗细","刷毛刚度"]
            .into_iter().zip(&mut levels) {
            fraction(ui,name,value);
        }
        *model=Bristles::new(model.shape,levels);
        ui.small("这些参数决定笔头接触纸面的形状。可在形状动态里调整倾斜、压感和转动。");
    }
}
fn heading(ui: &mut Ui, b: &mut Brush) {
    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Basic,
        Direction,
        Initial,
        Azimuth,
        Driver(InputSource),
    }
    let old = if b.follow_azimuth {
        Mode::Azimuth
    } else if b.follow_initial {
        Mode::Initial
    } else if b.controls.force_direction {
        Mode::Direction
    } else if b.controls.angle != InputSource::Off {
        Mode::Driver(b.controls.angle)
    } else {
        Mode::Basic
    };
    let mut selected = old;
    let labels = [
        (Mode::Basic, "基础方向"),
        (Mode::Direction, "路径方向"),
        (Mode::Initial, "落笔方向"),
        (Mode::Azimuth, "方位角"),
        (Mode::Driver(InputSource::Pressure), "压力"),
        (Mode::Driver(InputSource::Tilt), "倾角"),
        (Mode::Driver(InputSource::Speed), "速度"),
        (Mode::Driver(InputSource::Fade), "淡出"),
        (Mode::Driver(InputSource::Progress), "笔画进度"),
    ];
    ui.horizontal(|ui| {
        ui.label("角度控制");
        egui::ComboBox::from_id_salt("angle-source")
            .selected_text(
                labels
                    .iter()
                    .find(|(m, _)| *m == old)
                    .map_or("基础方向", |v| v.1),
            )
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                for (mode, label) in labels {
                    ui.selectable_value(&mut selected, mode, label);
                }
            });
    });
    if old != selected {
        b.controls.force_direction = selected == Mode::Direction;
        b.follow_azimuth = selected == Mode::Azimuth;
        b.follow_initial = selected == Mode::Initial;
        b.controls.angle = if let Mode::Driver(source) = selected {
            source
        } else {
            InputSource::Off
        };
    }
    if b.fixed_angle.is_some() {
        ui.small("已固定笔尖角度，请在输入响应中解除固定后查看动态。");
    }
    if matches!(selected, Mode::Driver(_)) {
        slider(
            ui,
            "角度范围",
            &mut b.controls.angle_range,
            -TAU,
            TAU,
            "°",
            false,
        );
    }
}
fn signal(ui: &mut Ui, label: &str, drivers: &mut Vec<Driver>, drag: &mut Option<usize>) {
    let inherit = matches!(label, "大小控制" | "流量控制" | "副笔尖大小");
    let sources = [
        (InputSource::Off, "关闭"),
        (InputSource::Pressure, "压力"),
        (InputSource::Tilt, "倾角"),
        (InputSource::Speed, "速度"),
        (InputSource::Fade, "淡出"),
        (InputSource::Progress, "笔画进度"),
    ];
    ui.push_id(label, |ui| {
        let mut drop = None;
        for i in 0..drivers.len().max(1) {
            let mut driver = drivers.get(i).cloned().unwrap_or_else(|| Driver {
                minimum: match label {
                    "圆度" | "数量控制" | "副笔尖数量" => 0.25,
                    "印章间距" => 0.20,
                    "大小控制" | "不透明度控制" | "副笔尖大小" | "纹理深度控制" => 0.08,
                    "流量控制" => 0.10,
                    _ => 0.,
                },
                ..Driver::default()
            });
            ui.push_id(i, |ui| {
                ui.horizontal(|ui| {
                    if i == 0 {
                        ui.strong(label);
                    } else {
                        ui.label(format!("附加 {i}"));
                    }
                    let text = sources
                        .iter()
                        .find(|(source, _)| *source == driver.source)
                        .map_or("关闭", |v| v.1);
                    let text = if i == 0 && inherit && driver.source == InputSource::Off {
                        "沿用基础"
                    } else {
                        text
                    };
                    egui::ComboBox::from_id_salt("input")
                        .selected_text(text)
                        .width(100.)
                        .show_ui(ui, |ui| {
                            for (source, title) in sources {
                                let caption = if i == 0 && inherit && source == InputSource::Off {
                                    "沿用基础"
                                } else {
                                    title
                                };
                                ui.selectable_value(&mut driver.source, source, caption);
                            }
                        });
                    if driver.source == InputSource::Off
                        && driver.jitter == 0.
                        && ui.small_button("抖动").clicked()
                    {
                        driver.jitter = 0.1;
                    }
                    if i > 0 && icon(ui, Icon::Trash2, "移除此响应", false, 24.).clicked() {
                        drop = Some(i);
                    }
                });
                if driver.source != InputSource::Off {
                    fraction(ui, "最小值", &mut driver.minimum);
                    ui.checkbox(&mut driver.invert, "反向响应");
                    ui.collapsing("编辑曲线", |ui| {
                        curve_graph(ui, &mut driver.curve, drag)
                    });
                }
                if driver.source != InputSource::Off || driver.jitter != 0. {
                    fraction(ui, "抖动", &mut driver.jitter);
                }
            });
            if driver.source == InputSource::Off && driver.jitter == 0.
                && !(i == 0 && inherit && drivers.len() > 1) {
                drop = Some(i);
            } else if let Some(target) = drivers.get_mut(i) {
                *target = driver;
            } else {
                drivers.push(driver);
            }
        }
        if let Some(i) = drop
            && i < drivers.len()
        {
            drivers.remove(i);
        }
        if (inherit || !drivers.is_empty()) && drivers.len() < 3 && ui.button("＋ 叠加输入").clicked() {
            if drivers.is_empty() {
                drivers.push(Driver::default());
            }
            let source = [InputSource::Pressure, InputSource::Tilt, InputSource::Speed]
                .into_iter()
                .find(|s| drivers.iter().all(|d| d.source != *s))
                .unwrap_or(InputSource::Pressure);
            drivers.push(Driver {
                source,
                minimum: 0.2,
                ..Driver::default()
            });
        }
    });
}
fn angle(ui: &mut Ui, label: &str, value: &mut f32) {
    let mut shown = (*value + PI).rem_euclid(TAU) - PI;
    let old = shown;
    slider(ui, label, &mut shown, -PI, PI, "°", false);
    if shown != old {
        *value = shown;
    }
}
fn pressure_flags(ui: &mut Ui, b: &mut Brush) {
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut b.pressure_size, "压感控制大小");
        ui.checkbox(&mut b.pressure_opacity, "压感控制流量");
    });
}
fn response(ui: &mut Ui, b: &Brush) -> bool {
    let c = color(ui);
    let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), 69.), Sense::click());
    if !ui.is_rect_visible(r) { return false; }
    c.field(ui, r);
    let area = r.shrink2(vec2(2.,4.));
    let painter=ui.painter();
    for i in 1..8 {
        let t=i as f32/8.;
        painter.vline(area.left()+area.width()*t,r.y_range(),Stroke::new(0.7,c.edge));
        if i%2==0 {
            painter.hline(r.x_range(),area.top()+area.height()*t,Stroke::new(0.7,c.edge));
        }
    }
    let at=|p:f32|pos2(area.left()+p*area.width(),area.bottom()-b.size_response(p)*area.height());
    let mut fill=egui::Mesh::default();
    let shade=c.accent.gamma_multiply(0.07);
    let mut points=Vec::with_capacity(121);
    for i in 0..=120_u32 {
        let point=at(i as f32/120.);
        points.push(point);
        fill.colored_vertex(point,shade);
        fill.colored_vertex(pos2(point.x,r.bottom()-1.),shade);
        if i>0 {
            let j=i*2;
            fill.add_triangle(j-2,j-1,j);
            fill.add_triangle(j-1,j+1,j);
        }
    }
    painter.add(fill);
    painter.add(Shape::line(points, Stroke::new(2., c.accent)));
    if let Some(cursor)=res.hover_pos() {
        let t=((cursor.x-area.left())/area.width().max(1.)).clamp(0.,1.);
        let p=at(t);
        painter.vline(p.x,area.y_range(),Stroke::new(0.8,c.accent));
        painter.circle_filled(p,3.,c.accent);
        res.on_hover_text(format!(
            "输入压力 {:.1}%   大小响应 {:.1}%\n按静止笔尖计算，忽略随机变化与笔锋。点按编辑基础曲线。",
            t*100.,b.size_response(t)*100.)).clicked()
    } else { res.clicked() }
}
fn fixed(ui: &mut Ui, label: &str, value: &mut Option<f32>, lo: f32, hi: f32, unit: &str) {
    let mut enabled = value.is_some();
    if ui.checkbox(&mut enabled, label).changed() {
        *value = enabled.then_some(match label {
            "固定压力" => 0.75,
            "固定水平倾角" => 35_f32.to_radians(),
            "固定垂直倾角" => 15_f32.to_radians(),
            _ => 0.,
        });
    }
    if let Some(v) = value.as_mut() {
        if label == "固定方向" {
            angle(ui, label, v);
        } else {
            slider(ui, label, v, lo, hi, unit, false);
        }
    }
}
fn curves(ui: &mut Ui, b: &mut Brush, key: &mut usize, drag: &mut Option<usize>) {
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
    if *key == 21 {
        if !b.has_paper_source() {
            ui.small("请在纹理页选用内置纸面或取样纹理。");
            return;
        }
        let mut curve = b.controls.paper_recipe.as_ref().map(|r| r.profile.clone()).unwrap_or_default();
        let before = curve.clone();
        ui.push_id(*key, |ui| curve_graph(ui, &mut curve, drag));
        if curve != before {
            b.controls.paper_recipe.get_or_insert_with(Default::default).profile = curve;
        }
        ui.small("左侧为纸纹暗部，右侧为亮部。曲线只影响纸面覆盖，不修改取样图像。");
        return;
    }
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
        20 => &mut b.controls.head_profile,
        _ => &mut d.velocity_head_depth,
    };
    let prior = curve.clone();
    ui.push_id(*key, |ui| curve_graph(ui, curve, drag));
    if !curve.0.is_empty() && *curve != prior {
        if matches!(*key, 2 | 3 | 4 | 8 | 15 | 18) {
            b.tilt = true;
        }
        if matches!(*key, 14..=16) && b.dilution == 0. {
            b.dilution = 0.5;
        }
        if matches!(*key, 17..=19) && b.head_depth == 0. {
            b.head_depth = 0.5;
        }
        if *key == 0 {
            b.pressure_size = true;
        }
        if *key == 1 {
            b.pressure_opacity = true;
        }
    }
    if *key == 20 {
        ui.small("调整笔尖由浅到深的覆盖程度。透明区域仍然透明，纸纹和原图保持不变。");
        return;
    }
    slider(ui, "满幅速度", &mut b.speed_limit, 0.1, 24., "", false);
    slider(ui, "笔迹跨度", &mut b.profile_span, 0., 24., "", false);
}

fn position_node(curve: &mut Curve, index: usize, [x, y]: [f32; 2]) {
    let lo = if index == 0 {
        0.
    } else {
        curve.0[index - 1][0] + 0.004
    };
    let hi = curve.0.get(index + 1).map_or(1., |p| p[0] - 0.004);
    let x = if lo <= hi {
        x.clamp(lo, hi)
    } else {
        curve.0[index][0]
    };
    curve.0[index] = [x, y.clamp(0., 1.)];
}

fn curve_graph(ui: &mut Ui, curve: &mut Curve, drag: &mut Option<usize>) {
    let c = color(ui);
    let w = ui.available_width().max(100.);
    let (outer, a) = ui.allocate_exact_size(
        vec2(w, (w * 0.43).clamp(135., 208.)),
        Sense::click_and_drag(),
    );
    let id = a.id.with("curve-selected");
    let mut selected = ui
        .data_mut(|data| data.get_temp::<usize>(id))
        .filter(|i| *i < curve.0.len());
    c.field(ui, outer);
    let r = outer.shrink(10.);
    let pos = |[x, y]: [f32; 2]| pos2(r.left() + r.width() * x, r.bottom() - r.height() * y);
    let input = |p: egui::Pos2| {
        [
            ((p.x - r.left()) / r.width()).clamp(0., 1.),
            ((r.bottom() - p.y) / r.height()).clamp(0., 1.),
        ]
    };
    let pressed = a.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_pressed());
    let mut remove = false;
    if let Some(p) = a.interact_pointer_pos() {
        if a.secondary_clicked() {
            selected = curve.0.iter().position(|q| pos(*q).distance(p) < 19.);
            remove = true;
        } else if pressed || a.clicked() && drag.is_none() {
            a.request_focus();
            if curve.0.is_empty() {
                curve.0 = vec![[0., 0.], [1., 1.]];
            }
            selected = curve.0.iter().position(|q| pos(*q).distance(p) < 19.);
            let point = input(p);
            if selected.is_none() && curve.0.len() < 32 {
                let i = curve.0.partition_point(|q| q[0] < point[0]);
                let lo = if i == 0 {
                    0.
                } else {
                    curve.0[i - 1][0] + 0.004
                };
                let hi = curve.0.get(i).map_or(1., |q| q[0] - 0.004);
                if lo <= hi {
                    curve.0.insert(i, point);
                    selected = Some(i);
                }
            }
            *drag = selected;
        }
        if (pressed || a.clicked() || a.dragged())
            && let Some(i) = *drag
            && i < curve.0.len()
        {
            position_node(curve, i, input(p));
        }
    }
    if a.drag_stopped() || a.clicked() || !ui.input(|i| i.pointer.primary_down()) {
        *drag = None;
    }
    if a.has_focus()
        && let Some(i) = selected
    {
        let mut point = curve.0[i];
        ui.input(|input| {
            let step = if input.modifiers.shift { 0.1 } else { 0.01 };
            if input.key_pressed(egui::Key::ArrowLeft) {
                point[0] -= step;
            }
            if input.key_pressed(egui::Key::ArrowRight) {
                point[0] += step;
            }
            if input.key_pressed(egui::Key::ArrowUp) {
                point[1] += step;
            }
            if input.key_pressed(egui::Key::ArrowDown) {
                point[1] -= step;
            }
            remove |=
                input.key_pressed(egui::Key::Delete) || input.key_pressed(egui::Key::Backspace);
        });
        if point != curve.0[i] {
            position_node(curve, i, point);
        }
    }
    for i in 0..=4 {
        let p = pos([i as f32 * 0.25; 2]);
        ui.painter()
            .hline(r.x_range(), p.y, Stroke::new(0.8, c.edge));
        ui.painter()
            .vline(p.x, r.y_range(), Stroke::new(0.8, c.edge));
    }
    ui.painter().add(Shape::line(
        (0..=200)
            .map(|i| {
                let t = i as f32 / 200.;
                pos([t, curve.sample(t)])
            })
            .collect(),
        Stroke::new(2., if curve.0.is_empty() { c.sub } else { c.accent }),
    ));
    for (i, p) in curve.0.iter().enumerate() {
        ui.painter().circle(
            pos(*p),
            5.,
            if selected == Some(i) {
                c.accent
            } else {
                c.sheet
            },
            Stroke::new(1.6, c.accent),
        );
    }
    if let Some(i) = selected {
        let [mut x, mut y] = curve.0[i].map(|v| v * 100.);
        ui.horizontal_wrapped(|ui| {
            ui.label("输入");
            let input = ui.add(
                egui::DragValue::new(&mut x)
                    .range(0.0..=100.0)
                    .speed(0.1)
                    .max_decimals(1)
                    .suffix("%"),
            );
            ui.label("输出");
            let output = ui.add(
                egui::DragValue::new(&mut y)
                    .range(0.0..=100.0)
                    .speed(0.1)
                    .max_decimals(1)
                    .suffix("%"),
            );
            if input.changed() || output.changed() {
                position_node(curve, i, [x * 0.01, y * 0.01]);
            }
            remove |= ui
                .add_enabled_ui(curve.0.len() > 2, |ui| {
                    icon(ui, Icon::Trash2, "删除曲线节点", false, 24.)
                })
                .inner
                .clicked();
        });
        if remove && curve.0.len() > 2 {
            curve.0.remove(i);
            *drag = None;
            selected = None;
        }
    }
    ui.horizontal_wrapped(|ui| {
        let presets: [(&str, &[[f32; 2]]); 7] = [
            ("线性", &[[0., 0.], [1., 1.]][..]),
            ("轻压敏感", &[[0., 0.01], [0.25, 0.68], [1., 1.]]),
            ("重压敏感", &[[0., 0.], [0.63, 0.22], [1., 1.]]),
            ("S 形", &[[0., 0.], [0.29, 0.11], [0.71, 0.89], [1., 1.]]),
            ("反向", &[[0., 1.], [1., 0.]]),
            ("两端渐细", &[[0., 0.], [0.22, 1.], [0.74, 1.], [1., 0.]]),
            ("清除", &[]),
        ];
        for (name, points) in presets {
            if ui.button(name).clicked() {
                curve.0 = points.to_vec();
                *drag = None;
                selected = None;
            }
        }
    });
    ui.data_mut(|data| {
        if let Some(i) = selected {
            data.insert_temp(id, i);
        } else {
            data.remove::<usize>(id);
        }
    });
    ui.small("点按增加节点，拖动或输入百分比调整。方向键微调，按住 Shift 放大步长。");
}

fn paper_recipe(ui: &mut Ui, b: &mut Brush, cat: &mut Catalogue) {
    use mousedraw_ink::{PaperKind as Kind, PaperBlend as Blend};
    let mut recipe = b.controls.paper_recipe.clone().unwrap_or_default();
    let previous = recipe.clone();
    let kinds = [
        (None, if b.texture.is_some() { "取样纹理" } else { "无纸张" }),
        (Some(Kind::Paper), "素描纸"), (Some(Kind::Graphite), "石墨"),
        (Some(Kind::Rock), "粗颗粒"), (Some(Kind::Metal), "细密"),
        (Some(Kind::Fibre), "纤维"), (Some(Kind::TipNoise), "笔尖噪点"),
    ];
    egui::ComboBox::from_id_salt("paper-recipe")
        .width(ui.available_width())
        .selected_text(kinds.iter().find(|(k,_)| *k == recipe.source).unwrap().1)
        .show_ui(ui,|ui| {
            for (kind,label) in kinds { ui.selectable_value(&mut recipe.source, kind, label); }
        });
    let relief = recipe.source == Some(Kind::TipNoise);
    if recipe.source != previous.source && recipe.source.is_some() {
        if b.texture_strength == 0. { b.texture_strength = if relief { 1. } else { 0.66 }; }
        if relief && recipe.noise == 0. { recipe.noise = 0.73; }
    }
    if recipe.source.is_none() && b.texture.is_none() {
        if previous.source.is_some() { b.controls.paper_recipe = None; }
        return;
    }
    if relief {
        fraction(ui,"笔尖噪点",&mut recipe.noise);
    } else {
        ui.checkbox(&mut recipe.per_tip, "纹理随笔尖移动");
    }
    if recipe.attached() {
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut recipe.flip_x, "水平翻转纹理");
            ui.checkbox(&mut recipe.flip_y, "垂直翻转纹理");
        });
        ui.collapsing("笔尖纹理动态", |ui| {
            signal(ui,"纹理深度控制",&mut recipe.depth,&mut cat.curve_drag);
        });
    } else if b.paper.is_none() && !b.controls.closed_fill && !b.has_ribbon() {
        ui.checkbox(&mut recipe.after_stroke, "整笔叠加纸纹")
            .on_hover_text("按整笔的覆盖量应用一次纸纹。纹理压感曲线控制落墨量，反复涂画不会填平纸纹。");
    }
    ui.collapsing("纸面明暗与混合", |ui| {
        let modes = [
            (Blend::Multiply, "正片叠底"), (Blend::Height, "高度"),
            (Blend::Subtract, "减去"), (Blend::Burn, "颜色加深"),
            (Blend::Contrast, "对比增强"), (Blend::Light, "柔光"),
        ];
        egui::ComboBox::from_id_salt("paper-level")
            .width(ui.available_width())
            .selected_text(modes.iter().find(|(m,_)| *m == recipe.mode).unwrap().1)
            .show_ui(ui,|ui| {
                for (mode,label) in modes { ui.selectable_value(&mut recipe.mode,mode,label); }
            });
        slider(ui, "亮度", &mut recipe.brightness, -1., 1., "%", false);
        slider(ui, "对比度", &mut recipe.contrast, -1., 1., "%", false);
        if !relief { fraction(ui, "纸面噪点", &mut recipe.noise); }
        if !relief && (b.paper.is_none() || recipe.attached()) {
            slider(ui, "横向拉伸", &mut recipe.stretch, 0.1, 24., "%", true);
        }
        ui.checkbox(&mut recipe.invert, "反相后混合");
        if ui.button("纸面深浅曲线").clicked() {
            cat.tab = 1;
            cat.curve_key = 21;
        }
    });
    if recipe != previous {
        b.controls.paper_recipe = (recipe != Default::default()).then_some(recipe);
    }
}

fn paper_controls(ui: &mut Ui, b: &mut Brush) {
    use mousedraw_ink::{PaperMapping,PaperMotion};
    let mut motion = b.controls.paper_motion.unwrap_or_default();
    ui.label("铺设方式");
    let fixed = b.controls.closed_fill || b.has_ribbon();
    ui.add_enabled_ui(!fixed,|ui| {
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut motion.mapping,PaperMapping::Fixed,"固定纸面");
            ui.selectable_value(&mut motion.mapping,PaperMapping::Rotate,"随笔画转动");
            ui.selectable_value(&mut motion.mapping,PaperMapping::Warp,"弯曲");
        });
        ui.checkbox(&mut motion.relative,"随笔尖缩放");
        fraction(ui,"起点随机",&mut motion.phase);
        fraction(ui,"纹理位置",&mut motion.offset);
        fraction(ui,"纹理大小",&mut motion.scale);
        fraction(ui,"纹理角度变化",&mut motion.angle);
        let mut surface = b.controls.paper_surface.unwrap_or_default();
        ui.checkbox(&mut surface.invert,"反相纸纹");
        fraction(ui,"纹理柔化",&mut surface.softness);
        fraction(ui,"纹理起伏",&mut surface.structure);
        b.controls.paper_surface = (surface != Default::default()).then_some(surface);
        let mut grade = b.controls.paper_gradation.unwrap_or_default();
        fraction(ui,"倾斜渐变",&mut grade);
        b.controls.paper_gradation = (grade > 0.).then_some(grade);
        if grade > 0. {
            ui.checkbox(&mut b.tilt, "启用笔倾斜以应用渐变");
        }
    });
    if fixed {
        ui.small("闭合涂色和连续图案使用固定纸面，恢复普通笔尖后沿用这些设置。");
    }
    b.controls.paper_motion = (motion != PaperMotion::default()).then_some(motion);
}

fn pigment_settings(ui:&mut Ui,b:&mut Brush) {
    use mousedraw_ink::blend::Blend;
    let mut pigment = b.controls.pigment.unwrap_or_default();
    let title = |mode:Blend| if mode == Blend::Normal { "跟随工具栏" } else { mode.name() };
    ui.strong("颜料混合模式");
    egui::ComboBox::from_id_salt("paint-pigment")
        .selected_text(title(pigment.mode))
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            for &mode in Blend::ALL {
                if mode != Blend::Dissolve {
                    ui.selectable_value(&mut pigment.mode,mode,title(mode));
                }
            }
        });
    if pigment.mode == Blend::Normal && let Some(hint)=pigment.suggestion {
        ui.horizontal_wrapped(|ui| {
            ui.small("导入建议");
            if ui.button(hint.name()).clicked() { pigment.mode=hint; }
        });
    }
    fraction(ui, "混合强度", &mut pigment.strength);
    if b.paint_mode != Default::default() {
        ui.small(format!("工具栏的“{}”优先。切回正常后使用此处的颜料模式。",b.paint_mode.name()));
    } else if pigment.mode != Blend::Normal {
        ui.small("强度只控制颜料与底色的混合，不改变笔迹透明度。");
    }
    b.controls.pigment=pigment.normalized();
}

fn ribbon_switch(ui: &mut Ui, b: &mut Brush) -> bool {
    if !b.tip_at(0).is_some_and(|t| !t.is_generated()) {
        return false;
    }
    let mut enabled = b.has_ribbon();
    if ui.checkbox(&mut enabled, "沿笔迹连续铺开图案").changed() {
        let option = b.controls.ribbon.get_or_insert_with(Default::default);
        option.enabled = enabled;
        // Give an unmodified round trip back to ordinary stamps the same
        // positional format as the original style.
        if !enabled && option.aspect.is_empty() && option.scale == 1.
            && !option.flip_x && !option.flip_y && !option.stable_width
        {
            b.controls.ribbon = None;
        }
    }
    if enabled && let Some(r) = &mut b.controls.ribbon {
        ui.checkbox(&mut r.stable_width, "连续宽度与流量")
            .on_hover_text("保留压感、倾斜放大和圆度控制。忽略单次印章的大小抖动、扁化投影和流量抖动。");
    }
    enabled
}

fn settings(ui: &mut Ui, style: &mut Style, tool: Tool, cat: &mut Catalogue) {
    let b=&mut style.brush;
    let tab = cat.tab.min(SECTIONS.len() - 1);
    if tool == Tool::Smudge && matches!(tab, 0 | 2) {
        fraction(ui, "涂抹强度", &mut b.smudge_strength);
        let mut transfer = b.smudge_flow();
        fraction(ui, "涂抹流量", &mut transfer);
        b.set_smudge_flow(transfer);
        fraction(ui, "涂抹模糊", &mut b.smudge_blur);
        ui.checkbox(&mut b.sample_lower, "采样可见下层");
    }
    if tool == Tool::Smudge && b.controls.neutral_smudge && matches!(tab, 0 | 2 | 8 | 11) {
        ui.small("保留原笔的湿度和色相抖动设置，涂抹时只取笔尖遮罩。");
    }
    match tab {
        0 => {
            ui.horizontal(|ui| {
                let side = (ui.available_width() * 0.32).clamp(76., 106.);
                let w = (ui.available_width() - side - 9.).max(62.);
                ui.spacing_mut().interact_size.y = 36.;
                ui.allocate_ui(vec2(w, 36.), |ui| {
                    if b.tip.is_some() {
                        if ui
                            .add_sized([w, 36.], egui::Button::new("自定图像"))
                            .clicked()
                        {
                            cat.tab = 4;
                        }
                    } else {
                        shape(ui, &mut b.shape);
                    }
                });
                if ui
                    .add_sized([side, 36.], egui::Button::new("自定笔尖"))
                    .clicked()
                {
                    cat.tab = 4;
                }
            });
            let strip = ribbon_switch(ui, b);
            if b.controls.closed_fill && tool != Tool::Smudge
                && ui.button("正在闭合涂色 · 修改画材").clicked() {
                cat.tab = 2;
            }
            let max_size = b.size.max(1200.);
            let min_size = b.size.min(1.);
            slider(ui, "直径", &mut b.size, min_size, max_size, "px", false);
            fraction(ui, "不透明度", &mut b.opacity);
            fraction(ui, "流量", &mut b.flow);
            fraction(ui, "硬度", &mut b.hardness);
            if strip && let Some(r) = &mut b.controls.ribbon {
                slider(ui, "图案长度", &mut r.scale, 0.1, 8., "%", false);
            } else {
                spacing(ui, &mut b.spacing);
            }
            slider(ui, "圆度", &mut b.ratio, 0.01, 1., "%", false);
            if !strip { angle(ui, "角度", &mut b.angle); }
            ui.horizontal_wrapped(|ui| {
                if !strip { ui.checkbox(&mut b.follow_direction, "跟随方向"); }
                ui.add_space((ui.available_width() - 88.).max(0.));
                ui.checkbox(&mut b.tilt, "笔倾角");
            });
            fraction(ui, "混色", &mut b.color_pickup);
            fraction(ui, "防抖", &mut b.stabilization);
            if b.tip.is_none() {shape_details(ui,&mut b.shape,&mut style.paused_bundles[0]);}
            ui.strong("压力");
            pressure_flags(ui, b);
            let graph_clicked = if style.bypass || style.muted != 0 {
                response(ui, &style.effective())
            } else { response(ui, &style.brush) };
            if graph_clicked {
                cat.tab = 1;
                cat.curve_key = 0;
                cat.curve_drag = None;
            }
            let b=&mut style.brush;
            slider(ui, "压感曲线", &mut b.pressure_curve, 0.2, 3., "", false);
            fraction(ui, "最小直径", &mut b.minimum_size);
            ui.strong("随机变化");
            slider(ui, "散布", &mut b.scatter, 0., 4., "%", false);
            ui.add(egui::Slider::new(&mut b.count, 1..=12).text("数量"));
            fraction(ui, "大小抖动", &mut b.size_jitter);
            slider(ui, "角度抖动", &mut b.angle_jitter, 0., PI, "°", false);
            slider(ui, "色相抖动", &mut b.hue_jitter, 0., PI, "°", false);
        }
        1 => curves(ui, b, &mut cat.curve_key, &mut cat.curve_drag),
        2 => {
            ui.checkbox(&mut b.controls.closed_fill, "闭合涂色");
            if b.controls.closed_fill {
                ui.small("沿轮廓实时填色，每笔计算一次流量和不透明度。涂抹仍使用笔尖。");
            }
            ui.horizontal_wrapped(|ui| {
                ui.label("叠加方式");
                ui.selectable_value(&mut b.flat_deposit,false,"逐次叠加");
                ui.selectable_value(&mut b.flat_deposit,true,"限制单笔浓度")
                    .on_hover_text("低流量或开启压感流量时，单笔浓度取每个位置曾达到的最高值。");
            });
            fraction(ui, "湿度", &mut b.wetness);
            if tool == Tool::Brush {
                ui.checkbox(&mut b.controls.contact_wash, "逐印湿色")
                    .on_hover_text("散布后的每个笔印从当前图层取一点底色，保留 62% 的上次颜料。");
            }
            fraction(ui, "混色", &mut b.color_pickup);
            fraction(ui, "稀释", &mut b.dilution);
            fraction(ui, "颜料负载", &mut b.pigment_load);
            ui.add_enabled_ui(tool != Tool::Brush || !b.contact_wash(), |ui| {
                fraction(ui, "拖拽", &mut b.drag);
                fraction(ui, "取色模糊", &mut b.pickup_blur);
            });
            ui.checkbox(&mut b.wet_alpha, "拾取透明度");
            if tool == Tool::Brush && b.controls.contact_wash {
                ui.small("逐印湿色需要湿度大于零。混色、稀释和拾取透明度优先使用原有混色方式。");
            }
            fraction(ui, "颜料耗尽", &mut b.dryout);
            if tool == Tool::Brush { pigment_settings(ui,b); }
            ui.strong("笔尖深浅曲线");
            ui.push_id("material-profile",|ui|curve_graph(ui,&mut b.controls.head_profile,&mut cat.curve_drag));
            if ui.button("笔压、速度和倾角曲线").clicked() {
                cat.tab=1;
                cat.curve_key=0;
                cat.curve_drag=None;
            }
        }
        3 => {
            shape(ui, &mut b.shape);
            if ribbon_switch(ui,b) && let Some(r) = &mut b.controls.ribbon {
                slider(ui, "图案长度", &mut r.scale, 0.1, 8., "%", false);
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut r.flip_x, "左右翻转");
                    ui.checkbox(&mut r.flip_y, "前后翻转");
                });
            }
            if b.tip.is_none() {shape_details(ui,&mut b.shape,&mut style.paused_bundles[0]);}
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
            ui.label("采样方式");
            ui.horizontal_wrapped(|ui| {
                use mousedraw_ink::Sampling;
                let automatic = matches!(b.sampling, Sampling::Legacy | Sampling::LegacyPainter);
                if ui.selectable_label(automatic, "按旧版位深")
                    .on_hover_text("依据原笔刷、当前工程位深和生效参数选择插值方式")
                    .clicked() && !automatic {
                    let key = &cat.choices.active[slot(tool)];
                    b.sampling = if cat.items.iter().find(|item| &item.key==key)
                        .is_some_and(|item| item.preset.brush.sampling.is_legacy_painter()) {
                        Sampling::LegacyPainter
                    } else { Sampling::Legacy };
                }
                ui.selectable_value(&mut b.sampling, Sampling::Classic, "经典分段")
                    .on_hover_text("同一输入段使用终点倾角，压力仍逐点插值");
                ui.selectable_value(&mut b.sampling, Sampling::Native, "专业插值")
                    .on_hover_text("按笔尖位置插值倾角和压力");
            });
            let mut legacy=b.contact!=mousedraw_ink::Contact::Standard;
            if ui.checkbox(&mut legacy,"16 位精细笔印").on_hover_text(
                "按 16 位笔印计算柔边与低流量累积。经典分段保留原有边缘。"
            ).changed() {
                b.contact=if legacy {mousedraw_ink::Contact::Legacy}
                    else {mousedraw_ink::Contact::Standard};
            }
            ui.checkbox(&mut b.tilt, "倾斜投影");
            heading(ui, b);
            random_streams(ui, style, tool, cat.preview.trial.sixteen);
        }
        4 | 10 => {
            if tab == 4 {
                resources(ui, b, cat);
                ui.separator();
            }
            paper_recipe(ui,b,cat);
            fraction(ui, "纹理深度", &mut b.texture_strength);
            if b.has_paper_source() && !b.tip_grain() {
                let mut sheet=b.paper.is_some();
                if ui.checkbox(&mut sheet,"按纸纹限制单笔浓度").changed() {
                    b.paper=sheet.then(mousedraw_ink::Paper::default);
                }
                if let Some(material)=&mut b.paper {
                    fraction(ui,"纸纹深度",&mut material.depth);
                    slider(ui,"纸纹横向拉伸",&mut material.stretch,0.1,24.,"%",true);
                    paper_controls(ui,b);
                }
            }
            fraction(ui, "颗粒", &mut b.grain);
            if !b.controls.paper_recipe.as_ref().is_some_and(|p|
                p.source == Some(mousedraw_ink::PaperKind::TipNoise)) {
                slider(ui,"纹理缩放",&mut b.texture_scale,1. / 512.,256.,"%",true);
                angle(ui, "纹理旋转", &mut b.texture_angle);
            }
            if ui.button("纹理压感曲线").clicked() {
                cat.tab = 1;
                cat.curve_key = 6;
            }
        }
        5 => {
            ui.checkbox(&mut b.pressure_size, "压感控制大小");
            fraction(ui, "最小直径", &mut b.minimum_size);
            slider(ui, "压力指数", &mut b.pressure_curve, 0.2, 3., "", false);
            fraction(ui, "大小抖动", &mut b.size_jitter);
            slider(ui, "角度抖动", &mut b.angle_jitter, 0., PI, "°", false);
            ui.add_enabled_ui(!b.has_ribbon(), |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut b.controls.mirror_jitter[0], "随机水平翻转");
                    ui.checkbox(&mut b.controls.mirror_jitter[1], "随机垂直翻转");
                });
            });
            slider(
                ui,
                "落笔角度抖动",
                &mut b.start_angle_jitter,
                0.,
                PI,
                "°",
                false,
            );
            signal(ui, "大小控制", &mut b.controls.size, &mut cat.curve_drag);
            signal(ui, "圆度", &mut b.controls.roundness, &mut cat.curve_drag);
            signal(ui, "印章间距", &mut b.controls.spacing, &mut cat.curve_drag);
            heading(ui, b);
            ui.checkbox(&mut b.follow_direction, "匹配路径方向");
            slider(ui, "方向跟随", &mut b.rotation, -1., 1., "%", false);
            slider(ui, "倾斜偏移", &mut b.tilt_offset, -1., 1., "%", false);
            ui.checkbox(&mut b.projection, "倾斜投影");
            ui.checkbox(&mut b.tilt, "倾斜影响圆度");
        }
        6 => {
            slider(ui, "散布", &mut b.scatter, 0., 4., "%", false);
            ui.add(egui::Slider::new(&mut b.count, 1..=12).text("每次盖章数量"));
            ui.checkbox(&mut b.scatter_both, "双轴散布");
            signal(ui, "散布控制", &mut b.controls.scatter, &mut cat.curve_drag);
            signal(ui, "数量控制", &mut b.controls.count, &mut cat.curve_drag);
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
            ui.checkbox(&mut b.pressure_opacity, "压感控制流量");
            fraction(ui, "流量", &mut b.flow);
            fraction(ui, "流量抖动", &mut b.flow_jitter);
            ui.checkbox(&mut b.flat_deposit,"限制单笔浓度");
            fraction(ui, "不透明度", &mut b.opacity);
            if tool != Tool::Smudge && !b.controls.closed_fill {
                let mut deposition = b.controls.deposition.unwrap_or_default();
                fraction(ui, "附着阈值", &mut deposition.adhesion);
                if tool == Tool::Brush {
                    fraction(ui, "薄涂", &mut deposition.glaze);
                }
                b.controls.deposition = (deposition != Default::default()).then_some(deposition);
                if deposition.glaze > 0. && tool == Tool::Brush {
                    ui.small("薄涂限制半透明底色反复叠加。调低不透明度可在试笔区查看。");
                }
            }
            signal(ui, "流量控制", &mut b.controls.flow, &mut cat.curve_drag);
            signal(ui, "不透明度控制", &mut b.controls.opacity, &mut cat.curve_drag);
            ui.small("流量逐次累积，同一笔的不透明度取此处经过的最高值。");
            if ui.button("流量压感曲线").clicked() {
                cat.tab = 1;
                cat.curve_key = 1;
            }
        }
        8 => {
            ui.checkbox(&mut b.color_per_tip, "每个笔印重新取色");
            fraction(ui, "前景与背景", &mut b.background_mix);
            signal(
                ui,
                "前后景控制",
                &mut b.controls.background,
                &mut cat.curve_drag,
            );
            slider(ui, "色温", &mut b.temperature, -1., 1., "%", false);
            slider(ui, "纯度", &mut b.purity, -1., 1., "%", false);
            slider(ui, "色相偏移", &mut b.hue_shift, -PI, PI, "°", false);
            slider(ui, "色相抖动", &mut b.hue_jitter, 0., PI, "°", false);
            fraction(ui, "饱和度抖动", &mut b.saturation_jitter);
            fraction(ui, "明度抖动", &mut b.value_jitter);
            ui.strong("颜料随机变化");
            fraction(ui, "颜料饱和度", &mut b.controls.pigment_jitter[0]);
            fraction(ui, "颜料明度", &mut b.controls.pigment_jitter[1]);
            ui.small("颜料和颜色分别取随机值，强度为零时跳过该项。");
            ui.strong("落笔时随机变化");
            slider(ui, "落笔色相", &mut b.start_hue_jitter, 0., PI, "°", false);
            fraction(ui, "落笔饱和度", &mut b.start_saturation_jitter);
            fraction(ui, "落笔明度", &mut b.start_value_jitter);
        }
        9 => {
            if b.dual.is_none() {
                if !ui.button("添加第二笔尖").clicked() {
                    return;
                }
                style.switch(9, true);
            }
            let mut independent = style.brush.dual.as_ref().is_some_and(|d| d.independent.is_some());
            if ui.checkbox(&mut independent, "独立笔距与散布")
                .on_hover_text("关闭后跟随主笔尖。重新开启会恢复上次设置。").changed() {
                style.set_independent(independent);
            }
            if let Some(d) = &mut style.brush.dual {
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
                if d.tip.is_none() {shape_details(ui,&mut d.shape,&mut style.paused_bundles[1]);}
                slider(ui, "缩放", &mut d.scale, 0.01, 8., "%", true);
                slider(ui, "圆度", &mut d.ratio, 0.01, 1., "%", false);
                slider(ui, "角度", &mut d.angle, 0., TAU, "°", false);
                fraction(ui, "强度", &mut d.strength);
                fraction(ui, "硬度", &mut d.hardness);
                slider(ui, "水平偏移", &mut d.offset_x, -4., 4., "%", false);
                slider(ui, "垂直偏移", &mut d.offset_y, -4., 4., "%", false);
                if let Some(second) = &mut d.independent {
                    ui.separator();
                    ui.strong("第二笔尖动态");
                    slider(ui, "笔距", &mut second.spacing, 0.012, 5., "%", true);
                    fraction(ui, "流量", &mut second.flow);
                    ui.add(egui::Slider::new(&mut second.count, 1..=12).text("数量"));
                    slider(ui, "散布", &mut second.scatter, 0., 5., "%", false);
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut second.both, "双轴散布");
                        ui.checkbox(&mut second.press, "压感控制大小");
                        ui.checkbox(&mut second.follow, "随方向旋转");
                    });
                    signal(ui, "副笔尖大小", &mut second.diameter, &mut cat.curve_drag);
                    signal(ui, "副笔尖数量", &mut second.amount, &mut cat.curve_drag);
                    signal(ui, "副笔尖散布", &mut second.spread, &mut cat.curve_drag);
                }
            }
        }
        11 => {
            slider(ui, "喷枪速率", &mut b.airbrush_hz, 0., 240., "Hz", false);
            fraction(ui, "喷枪流量", &mut b.spray_flow);
            fraction(ui, "湿度", &mut b.wetness);
            fraction(ui, "取色", &mut b.color_pickup);
            ui.checkbox(&mut b.wet_alpha, "透明湿混");
            fraction(ui, "颜料耗尽", &mut b.dryout);
            let mut edge = b.controls.wet_edges.unwrap_or_default();
            fraction(ui, "笔触湿边", &mut edge.strength);
            if edge.strength > 0. {
                slider(ui, "湿边宽度", &mut edge.width, 0.01, 0.45, "%", false);
            }
            b.controls.wet_edges = (edge.strength > 0.).then_some(edge);
            fraction(ui, "湿边扩散", &mut b.bleed_spread);
            fraction(ui, "湿边罩染", &mut b.bleed_glaze);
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
        14 => examples(ui, b, cat),
        15 => trial(ui, cat),
        _ => {
            ui.strong("单支笔刷压力范围");
            fraction(ui, "防抖", &mut b.stabilization);
            ui.checkbox(&mut b.adaptive_stabilization, "智能防抖");
            slider(ui, "满幅速度", &mut b.speed_limit, 0.1, 24., "", false);
            slider(ui, "压力响应", &mut b.pressure_curve, 0.2, 3., "", false);
            slider(ui, "起始压力", &mut b.pressure_low, 0., 0.98, "%", false);
            b.pressure_high = b.pressure_high.max((b.pressure_low + 0.01).max(0.02)).min(1.);
            slider(
                ui,
                "满幅压力",
                &mut b.pressure_high,
                (b.pressure_low + 0.01).max(0.02),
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
            slider(ui, "速度平滑", &mut b.speed_damping, 0., 0.995, "%", false);
            ui.add(
                egui::Slider::new(&mut b.fade_steps, 1..=10000)
                    .logarithmic(true)
                    .text("淡出步数"),
            );
            ui.small("手写笔先经过本机校准，再经过本支笔刷的压力范围与平滑。");
            if ui.button("编辑基础响应曲线").clicked() {
                cat.tab = 1;
                cat.curve_key = 0;
                cat.curve_drag = None;
            }
            ui.strong("笔势覆盖");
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
            fixed(ui, "固定方向", &mut b.fixed_angle, -PI, PI, "°");
            if ui.button("笔与触摸…").clicked() {
                cat.pen_open = true;
            }
        }
    }
}

fn random_streams(ui: &mut Ui, style: &mut Style, tool: Tool, sixteen: bool) {
    let mut follow = style.brush.controls.match_sampler_random;
    let mut classic = style.trial_classic_random(tool, sixteen);
    ui.horizontal_wrapped(|ui| {
        if ui.checkbox(&mut follow, "随机序列随采样方式")
            .on_hover_text("经典分段共用随机序列，专业插值分别计算形状、散布和颜色。")
            .changed()
        {
            if follow {
                style.brush.controls.match_sampler_random = true;
                classic = style.trial_classic_random(tool, sixteen);
            } else {
                style.brush.set_classic_random(classic);
            }
        }
        if ui.checkbox(&mut classic, "使用经典版随机序列")
            .on_hover_text("手动切换后，跨画布位深沿用此选择。")
            .changed()
        {
            style.brush.set_classic_random(classic);
        }
    });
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

fn spacing(ui: &mut Ui, spacing: &mut f32) {
    let c = color(ui);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 39.), Sense::hover());
    let (left, right) = (r.left() + 84., r.right() - 77.);
    if right <= left + 20. {
        let mut n = *spacing * 100.;
        if ui
            .put(
                r,
                egui::Slider::new(&mut n, 0.5..=500.)
                    .text("间距")
                    .suffix("%"),
            )
            .changed()
        {
            *spacing = n * 0.01;
        }
        return;
    }
    let y = r.center().y;
    let rail = Rect::from_min_max(pos2(left - 4., r.top()), pos2(right + 4., r.bottom()));
    let res = ui.interact(
        rail,
        ui.make_persistent_id("spacing"),
        Sense::click_and_drag(),
    );
    if (res.is_pointer_button_down_on() || res.dragged() || res.clicked())
        && let Some(p) = res.interact_pointer_pos()
    {
        let t = ((p.x - left) / (right - left)).clamp(0., 1.);
        *spacing = ((5. + 4995. * t).round() * 0.001).clamp(0.005, 5.);
    }
    let x = left + (right - left) * ((*spacing - 0.005) / 4.995).clamp(0., 1.);
    label(ui, cell(r.left(), r.top(), 78., 39.), "间距", 12.5, c.sub);
    ui.painter()
        .hline(left..=right, y, Stroke::new(2.4, c.edge));
    ui.painter().hline(left..=x, y, Stroke::new(2.4, c.accent));
    stroke_diamond(
        ui,
        pos2(x, y),
        8.6,
        c.accent,
        if res.hovered() { c.pink } else { c.mist },
    );
    let mut n = *spacing * 100.;
    if ui
        .put(
            cell(r.right() - 67., y - 11., 67., 22.),
            egui::DragValue::new(&mut n)
                .range(0.5..=500.)
                .speed(0.1)
                .max_decimals(1)
                .suffix("%"),
        )
        .changed()
    {
        *spacing = n * 0.01;
    }
}

fn resources(ui: &mut Ui, b: &mut Brush, cat: &Catalogue) {
    ui.strong("自定笔尖");
    if let Some(tip) = b.tip.as_ref() {
        ui.label(format!(
            "{} × {} px · {}",
            tip.width(),
            tip.height(),
            if tip.rgb().is_some() {
                "保留原色"
            } else {
                "灰度笔尖"
            }
        ));
        if ui.button("改用基础笔尖").clicked() {
            b.tip = None;
            b.sequence = None;
            b.controls.ribbon = None;
        }
    }
    if let Some(tex) = b.texture.as_ref() {
        ui.label(format!("纸张纹理　{} × {} px", tex.width(), tex.height()));
        if ui.button("移除纸张纹理").clicked() {
            b.texture = None;
            if !b.has_paper_source() { b.controls.paper_recipe = None; }
        }
    }
    let mut select = None;
    egui::ComboBox::from_id_salt("choose-tip")
        .width(ui.available_width())
        .selected_text("从本机笔刷库选取…")
        .show_ui(ui, |ui| {
            let mut found = false;
            for item in &cat.items {
                if item.preset.brush.tip.is_none() || cat.choices.hidden.contains(&item.key) {
                    continue;
                }
                found = true;
                ui.horizontal(|ui| {
                    ui.label(
                        cat.choices
                            .names
                            .get(&item.key)
                            .unwrap_or(&item.preset.name),
                    );
                    if ui.button("笔尖").clicked() {
                        select = Some((&item.preset.brush, false));
                        ui.close_menu();
                    }
                    if ui.button("纹理").clicked() {
                        select = Some((&item.preset.brush, true));
                        ui.close_menu();
                    }
                });
            }
            if !found {
                ui.label("请先在笔刷库导入图像笔尖");
            }
        });
    if let Some((source, paper)) = select {
        if paper {
            b.texture = source.tip.clone();
            if let Some(recipe) = &mut b.controls.paper_recipe {
                recipe.source = None;
            }
            b.texture_strength = 1.;
        } else {
            b.tip = source.tip.clone();
            b.sequence = source.sequence.clone();
            if let Some(r) = &mut b.controls.ribbon {
                r.aspect = source.controls.ribbon.as_ref().map(|s|s.aspect.clone()).unwrap_or_default();
            } else if let Some(src) = &source.controls.ribbon {
                b.controls.ribbon = Some(src.clone());
            }
            b.ratio = source.ratio;
        }
    }
    ui.small("更换自定图像后可另存为独立笔刷，原文件保持不变。");
}

fn examples(ui: &mut Ui, b: &mut Brush, cat: &mut Catalogue) {
    ui.small("点选示例替换草稿，可以撤销。");
    for item in cat.items.iter().filter(|it| it.key.starts_with("base-")) {
        let (r, rsp) = ui.allocate_exact_size(vec2(ui.available_width(), 65.), Sense::click());
        if rsp.hovered() {
            ui.painter().rect_filled(r, 4., color(ui).hover);
        }
        let w = (r.width() * 0.60).min(190.);
        let img = cell(r.left() + 3., r.center().y - 21., w, 42.);
        cat.preview.strip(ui, &item.key, &item.preset.brush, img);
        label(
            ui,
            cell(
                img.right() + 6.,
                r.top(),
                r.right() - img.right() - 6.,
                r.height(),
            ),
            &item.preset.name,
            12.5,
            color(ui).text,
        );
        if rsp.clicked() {
            *b = item.preset.brush.clone();
        }
    }
}
fn trial(ui: &mut Ui, cat: &mut Catalogue) {
    let p = &mut cat.preview.trial;
    slider(ui, "移动速度", &mut p.speed, 0.1, 6., "", false);
    slider(
        ui,
        "倾角幅度",
        &mut p.tilt,
        0.,
        80_f32.to_radians(),
        "°",
        false,
    );
    fraction(ui, "鼠标压力", &mut p.pressure);
    slider(ui, "试笔比例", &mut p.scale, 0.05, 2., "%", false);
    if ui.button("恢复试笔设置").clicked() {
        *p = cat.preview.defaults;
    }
    ui.small("移动速度以 px/ms 为单位。直线使用设定压力，渐压由轻到重，点按模拟四种停留时长。");
    ui.small("试笔区接收真实笔压，鼠标和手指使用设定压力。回放会保留上一笔的位置、时间、压力和随机种子。");
}

const SECTION_ICONS: [Icon; 16] = [
    Icon::Brush,
    Icon::Spline,
    Icon::Paintbrush,
    Icon::GalleryHorizontalEnd,
    Icon::GalleryVerticalEnd,
    Icon::SlidersHorizontal,
    Icon::SprayCan,
    Icon::Blend,
    Icon::Palette,
    Icon::CopyPlus,
    Icon::Layers,
    Icon::Droplets,
    Icon::Feather,
    Icon::Activity,
    Icon::Sparkles,
    Icon::PenTool,
];
#[derive(Clone, Copy, PartialEq)]
enum Command {
    None,
    Quit,
    Undo,
    Redo,
    Original,
    OriginalTool(usize),
    OriginalCurve(usize),
    Default,
    Apply,
    Save,
    Copy,
    ConfirmCopy,
    CancelCopy,
    Export,
}

fn section(ui: &mut Ui, id: &str, r: Rect) -> Ui {
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(id)
            .max_rect(r)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(ui.clip_rect().intersect(r));
    child
}
fn header(ui: &mut Ui, r: Rect, cat: &Catalogue, d: &mut Draft) -> Command {
    let c = color(ui);
    let compact = r.width() < 650.;
    let side = if compact { 26. } else { 34. };
    let tool = match d.tool {
        Tool::Brush => "画笔",
        Tool::Eraser => "橡皮擦",
        Tool::Smudge => "涂抹",
    };
    let mut action = Command::None;
    let mut line = section(
        ui,
        "draft-toolbar",
        r.shrink2(vec2(if compact { 5. } else { 15. }, 2.)),
    );
    line.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = if compact { 3. } else { 10. };
        ui.strong(tool);
        let reserve = if compact { 3. * side + 15. } else { 317. };
        let width = (ui.available_width() - reserve).clamp(42., 300.);
        ui.add_sized(
            [width, 34.],
            egui::TextEdit::singleline(&mut d.value.name)
                .char_limit(64)
                .hint_text("笔刷名称"),
        );
        if !compact
            && let Some(item) = cat.items.iter().find(|it| it.key == d.key)
            && let Some(group) = cat
                .choices
                .groups
                .get(&d.key)
                .or(item.preset.group.as_ref())
        {
            ui.add_sized(
                [ui.available_width().min(84.), 24.],
                egui::Label::new(RichText::new(group).size(12.).color(c.sub)).truncate(),
            );
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon(ui, Icon::RotateCcw, "恢复打开时的笔刷", false, side).clicked() {
                action = Command::Original;
            }
            for (redo, pic, tip) in [
                (true, Icon::Redo2, "重做笔刷修改"),
                (false, Icon::Undo2, "撤销笔刷修改"),
            ] {
                if ui
                    .add_enabled_ui(d.can_step(redo), |ui| icon(ui, pic, tip, false, side))
                    .inner
                    .clicked()
                {
                    action = if redo { Command::Redo } else { Command::Undo };
                }
            }
            if !compact {
                let count = (d.value.configured & !d.value.muted).count_ones();
                let mut enabled = !d.value.bypass && count != 0;
                if ui
                    .add_enabled(
                        count > 0,
                        egui::Checkbox::new(&mut enabled, format!("高级动态 · {count}")),
                    )
                    .changed()
                {
                    d.value.bypass = !enabled;
                }
            }
        });
    });
    action
}

fn navigation(ui: &mut Ui, r: Rect, cat: &mut Catalogue, s: &mut Style) {
    let c = color(ui);
    ui.painter().rect_filled(r, 0., c.mist);
    let mut list = section(ui, "studio-tabs", r.shrink2(vec2(7., 9.)));
    ScrollArea::vertical()
        .id_salt("studio-sections")
        .show(&mut list, |ui| {
            ui.spacing_mut().item_spacing.y = 1.;
            for (i, name) in SECTIONS.iter().enumerate() {
                if i == 5 || i == 14 {
                    let (space, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 11.), Sense::hover());
                    ui.painter().hline(
                        space.shrink(4.).x_range(),
                        space.center().y,
                        Stroke::new(1., c.edge),
                    );
                }
                let (row, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 35.), Sense::hover());
                let advanced = ADVANCED.contains(&i);
                let mut button = row;
                if advanced {
                    button.max.x -= 27.;
                }
                let rsp = ui.interact(
                    button,
                    ui.make_persistent_id(("studio-page", i)),
                    Sense::click(),
                );
                if rsp.clicked() {
                    cat.tab = i;
                    cat.curve_drag = None;
                    cat.preview.expanded = false;
                }
                let selected = cat.tab == i;
                if selected || rsp.hovered() {
                    ui.painter()
                        .rect_filled(row, 4., if selected { c.sheet } else { c.hover });
                }
                let ink = if selected { c.accent } else { c.sub };
                glyph(
                    ui,
                    cell(row.left() + 8., row.top(), 18., 35.),
                    SECTION_ICONS[i],
                    15.,
                    ink,
                );
                label(
                    ui,
                    cell(row.left() + 33., row.top(), button.width() - 32., 35.),
                    name,
                    12.75,
                    ink,
                );
                if advanced {
                    let at = cell(button.right(), row.top(), 27., 35.);
                    let active = s.active(i);
                    if ui
                        .interact(
                            at,
                            ui.make_persistent_id(("studio-switch", i)),
                            Sense::click(),
                        )
                        .on_hover_text(format!("切换{name}"))
                        .clicked()
                    {
                        s.switch(i, !active);
                    }
                    let active = s.active(i);
                    ui.painter().circle(
                        at.center(),
                        4.7,
                        if active {
                            c.accent
                        } else {
                            Color32::TRANSPARENT
                        },
                        Stroke::new(1., if active { c.accent } else { c.grip }),
                    );
                }
            }
        });
}

fn panel_heading(ui: &mut Ui, cat: &Catalogue, s: &mut Style, tool: Tool) {
    let tab = cat.tab;
    ui.horizontal(|ui| {
        ui.strong(SECTIONS[tab]);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ADVANCED.contains(&tab) {
                let mut enabled = s.active(tab);
                if ui.checkbox(&mut enabled, "启用").changed() {
                    s.switch(tab, enabled);
                }
            } else if tab == 0
                && let Some(item) = cat
                    .items
                    .iter()
                    .find(|it| it.key == cat.choices.active[slot(tool)])
                && let Some(group) = &item.preset.group
            {
                ui.colored_label(color(ui).accent, group);
            }
        });
    });
}
fn settings_panel(ui: &mut Ui, cat: &mut Catalogue, d: &mut Draft, action: &mut Command) {
    let old = d.value.brush.clone();
    let tab = cat.tab;
    ui.spacing_mut().item_spacing.y = 9.5;
    ui.spacing_mut().interact_size.y = 27.;
    if tab == 2 && let Some(tools) = d.original_tools(cat) {
        ui.strong("载入 PRBR 原始工具参数");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            let width = ((ui.available_width() - 11.) / 3.).max(60.);
            let (height, separator) = if width < 102. { (62., "\n") } else { (46., " · ") };
            for (i, name) in ["画笔", "橡皮擦", "涂抹"].into_iter().enumerate() {
                let t = tools[i];
                let small = format!("{:.0} px{separator}{:.0}%", t.size, t.opacity * 100.);
                let mut button = egui::Button::new(RichText::new(format!("{name}\n{small}")).size(12.));
                if i == slot(d.tool) {
                    button = button.fill(ui.visuals().selection.bg_fill);
                }
                let hint = t.flow.map_or_else(|| "保留当前流量".to_owned(), |f| format!("流量 {:.3}%", f * 100.));
                if ui.add_sized([width, height], button).on_hover_text(hint).clicked() {
                    *action = Command::OriginalTool(i);
                }
            }
        });
        ui.small("载入直径、不透明度和流量。保留当前工具，保存后生效。");
    }
    settings(ui, &mut d.value, d.tool, cat);
    if tab == 1 && let Some(curve) = d.material_curve(cat, cat.curve_key) {
        ui.small("这条原始曲线在导入时未启用。载入只替换当前曲线。");
        if ui.button(format!("载入原始曲线 · {} 点", curve.0.len())).clicked() {
            *action = Command::OriginalCurve(cat.curve_key);
        }
    }
    if tab == 4
        && ui
            .add_enabled(!cat.exporting(), egui::Button::new("导出当前笔刷"))
            .clicked()
    {
        *action = Command::Export;
    }
    if old != d.value.brush {
        if tab == 14 {
            d.value = Style::new(d.value.name.clone(), d.value.brush.clone());
        } else {
            d.value.update(&old, tab);
        }
    }
}

fn content(
    ui: &mut Ui,
    r: Rect,
    cat: &mut Catalogue,
    d: &mut Draft,
    finger: bool,
    action: &mut Command,
) {
    let c = color(ui);
    let expanded = cat.preview.expanded;
    let compact = r.width() < 824.;
    let mut right = r;
    if compact && !expanded {
        let mut col = section(ui, "compact-studio", r.shrink2(vec2(9., 5.)));
        col.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("settings-category")
                .selected_text(SECTIONS[cat.tab])
                .width((ui.available_width() * 0.5).clamp(120., 192.))
                .show_ui(ui, |ui| {
                    for (i, name) in SECTIONS.iter().enumerate() {
                        if ui.selectable_value(&mut cat.tab, i, *name).clicked() {
                            cat.curve_drag = None;
                        }
                    }
                });
            if ui.button("展开试笔").clicked() {
                cat.preview.expanded = true;
            }
        });
        ScrollArea::vertical()
            .id_salt(("compact-settings", cat.tab))
            .show(&mut col, |ui| {
                panel_heading(ui, cat, &mut d.value, d.tool);
                settings_panel(ui, cat, d, action);
                ui.separator();
                cat.preview.panel(
                    ui,
                    &d.value.effective(),
                    &d.original.effective(),
                    d.tool,
                    finger,
                );
            });
        return;
    }
    if !expanded {
        let a = r.left() + 157.;
        let z = a + (r.width() - 157.) / 2.35;
        let list = Rect::from_min_max(r.min, pos2(a, r.bottom()));
        let inspector = Rect::from_min_max(pos2(a, r.top()), pos2(z, r.bottom()));
        right.min.x = z;
        navigation(ui, list, cat, &mut d.value);
        for x in [a, z] {
            ui.painter().vline(x, r.y_range(), Stroke::new(1., c.edge));
        }
        let h = 50_f32.min(inspector.height() * 0.23);
        ui.painter().hline(
            inspector.x_range(),
            inspector.top() + h,
            Stroke::new(1., c.edge),
        );
        let mut title = section(
            ui,
            "parameter-heading",
            cell(
                a + 17.,
                inspector.top() + (h - 20.) * 0.5,
                inspector.width() - 34.,
                24.,
            ),
        );
        panel_heading(&mut title, cat, &mut d.value, d.tool);
        let mut body = section(
            ui,
            "parameter-list",
            cell(
                a + 17.,
                inspector.top() + h + 14.,
                inspector.width() - 34.,
                inspector.height() - h - 18.,
            ),
        );
        ScrollArea::vertical()
            .id_salt(("brush-controls", cat.tab))
            .show(&mut body, |ui| {
                settings_panel(ui, cat, d, action);
            });
    }
    let mut view = section(ui, "preview", right.shrink2(vec2(16., 9.)));
    view.spacing_mut().item_spacing = vec2(7., 9.);
    ScrollArea::vertical()
        .id_salt(("studio-preview", expanded))
        .show(&mut view, |ui| {
            cat.preview.panel(
                ui,
                &d.value.effective(),
                &d.original.effective(),
                d.tool,
                finger,
            );
        });
}

fn footer(ui: &mut Ui, r: Rect, d: &mut Draft, cat: &Catalogue) -> Command {
    let mut action = Command::None;
    let c = color(ui);
    let compact = r.width() < 680.;
    let mut bar = section(
        ui,
        "studio-actions",
        r.shrink2(vec2(if compact { 5. } else { 16. }, 4.)),
    );
    let valid = !d.value.name.trim().is_empty() && !d.saving;
    if let Some(name) = &mut d.copy_name {
        bar.horizontal_centered(|ui| {
            if !compact {
                ui.strong("本机笔刷副本");
            }
            ui.add_sized(
                [(ui.available_width() - 139.).clamp(36., 340.), 32.],
                egui::TextEdit::singleline(name)
                    .char_limit(64)
                    .hint_text("副本名称"),
            );
            if ui
                .add_enabled(!d.saving, egui::Button::new("取消"))
                .clicked()
            {
                action = Command::CancelCopy;
            }
            if ui
                .add_enabled(
                    !name.trim().is_empty() && !d.saving,
                    egui::Button::new(if d.saving { "写入中…" } else { "保存" }),
                )
                .clicked()
            {
                action = Command::ConfirmCopy;
            }
            if !compact {
                ui.add(
                    egui::Label::new(RichText::new(&cat.status).color(c.sub).size(11.)).truncate(),
                );
            }
        });
        return action;
    }
    let copy = d.needs_copy(cat);
    if compact {
        bar.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(4., 4.);
            ui.spacing_mut().interact_size.y = 24.;
            if ui.button("恢复默认").clicked() {
                action = Command::Default;
            }
            if ui.button("取消").clicked() {
                action = Command::Quit;
            }
            if ui
                .add_enabled(valid, egui::Button::new("临时应用"))
                .clicked()
            {
                action = Command::Apply;
            }
            if ui
                .add_enabled(valid, egui::Button::new("另存副本"))
                .clicked()
            {
                action = Command::Copy;
            }
            if !copy
                && ui
                    .add_enabled(valid, egui::Button::new("保存修改"))
                    .clicked()
            {
                action = Command::Save;
            }
        });
    } else {
        let y = r.center().y - 20.;
        let left = r.left() + 16.;
        let mut x = r.right() - 16.;
        if c.action(
            &bar,
            cell(left, y, 105., 40.),
            "恢复默认",
            Icon::RotateCcw,
            true,
        ) {
            action = Command::Default;
        }
        let save = if copy { "另存笔刷" } else { "保存修改" };
        x -= 104.;
        let primary = cell(x, y, 104., 40.);
        let res = bar.interact(
            primary,
            bar.make_persistent_id("save"),
            if valid {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        let red = if !valid {
            c.grip
        } else if res.hovered() {
            Color32::from_rgb(194, 36, 57)
        } else {
            Color32::from_rgb(163, 24, 43)
        };
        bar.painter().rect_filled(primary, 4., red);
        glyph(
            &bar,
            cell(x + 13., y, 17., 40.),
            Icon::Save,
            15.,
            Color32::WHITE,
        );
        label(&bar, cell(x + 36., y, 65., 40.), save, 13., Color32::WHITE);
        if valid && res.clicked() {
            action = if copy { Command::Copy } else { Command::Save };
        }
        x -= 112.;
        if c.action(
            &bar,
            cell(x, y, 104., 40.),
            "导出笔刷",
            Icon::Download,
            valid && !cat.exporting(),
        ) {
            action = Command::Export;
        }
        if !copy {
            x -= 112.;
            if c.action(&bar, cell(x, y, 104., 40.), "另存副本", Icon::Copy, valid) {
                action = Command::Copy;
            }
        }
        x -= 90.;
        let apply = cell(x, y, 82., 40.);
        let rsp = bar.interact(
            apply,
            bar.make_persistent_id("apply"),
            if valid {
                Sense::click()
            } else {
                Sense::hover()
            },
        );
        bar.painter().rect(
            apply,
            4.,
            if rsp.hovered() { c.hover } else { c.field },
            Stroke::new(1., c.edge),
            egui::StrokeKind::Inside,
        );
        center(
            &bar,
            apply,
            "临时应用",
            12.5,
            if valid { c.text } else { c.sub },
        );
        if valid
            && rsp
                .on_hover_text("仅用于当前工具，切换笔刷后还原")
                .clicked()
        {
            action = Command::Apply;
        }
        if copy {
            label(
                &bar,
                cell(left + 120., y, x - left - 132., 40.),
                "图像已更换，请另存笔刷",
                11.5,
                c.sub,
            );
        }
    }
    action
}
fn command(ctx: &egui::Context, d: &Draft, cat: &Catalogue) -> Command {
    let typing = ctx.wants_keyboard_input();
    ctx.input(|i| {
        if i.key_pressed(egui::Key::Escape) {
            return if d.copy_name.is_some() {
                Command::CancelCopy
            } else {
                Command::Quit
            };
        }
        if !(i.modifiers.command || i.modifiers.ctrl) || d.saving {
            return Command::None;
        }
        if i.key_pressed(egui::Key::Enter) {
            return if d.copy_name.is_some() {
                Command::ConfirmCopy
            } else if d.needs_copy(cat) {
                Command::Copy
            } else {
                Command::Save
            };
        }
        if typing || d.copy_name.is_some() {
            return Command::None;
        }
        let z = i.key_pressed(egui::Key::Z);
        if i.key_pressed(egui::Key::Y) || z && i.modifiers.shift {
            Command::Redo
        } else if z {
            Command::Undo
        } else {
            Command::None
        }
    })
}
fn draw(ui: &mut Ui, cat: &mut Catalogue, d: &mut Draft, finger: bool, area: Rect) -> Command {
    let c = color(ui);
    let size = (area.size() - Vec2::splat(if area.width() < 650. { 8. } else { 26. }))
        .min(vec2(1110., 754.))
        .max(vec2(236., 202.));
    let r = Rect::from_center_size(area.center(), size);
    ui.set_min_size(area.size());
    ui.interact(area, ui.make_persistent_id("backdrop"), Sense::click());
    ui.painter()
        .rect_filled(area, 0., Color32::from_black_alpha(127));
    ui.painter().rect(
        r,
        7.,
        if ui.visuals().dark_mode {
            Color32::from_rgb(34, 34, 37)
        } else {
            c.sheet
        },
        Stroke::new(1., c.edge),
        egui::StrokeKind::Inside,
    );
    ui.painter().hline(
        (r.left() + 5.)..=(r.left() + r.width() * 0.24),
        r.top() + 1.5,
        Stroke::new(2.5, Color32::from_rgb(177, 31, 51)),
    );
    let tight = r.height() < 470.;
    let title_h = if tight { 32. } else { 57. };
    let top_h = if tight { 38. } else { 57. };
    let foot_h = if r.width() < 680. {
        65.
    } else if tight {
        48.
    } else {
        62.
    };
    let title = cell(r.left(), r.top(), r.width(), title_h);
    let bar = cell(r.left(), title.bottom(), r.width(), top_h);
    let foot = cell(r.left(), r.bottom() - foot_h, r.width(), foot_h);
    let main = Rect::from_min_max(bar.left_bottom(), foot.right_top());
    for y in [bar.top(), bar.bottom(), foot.top()] {
        ui.painter().hline(r.x_range(), y, Stroke::new(1., c.edge));
    }
    let at = pos2(title.left() + 30., title.center().y);
    stroke_diamond(ui, at - vec2(4., 0.), 8., c.grip, c.grip);
    stroke_diamond(ui, at, 8., c.accent, c.accent);
    label(
        ui,
        cell(r.left() + 51., r.top(), 84., title_h),
        "笔刷设置",
        17.,
        c.text,
    );
    if r.width() > 392. {
        label(
            ui,
            cell(r.left() + 137., r.top(), 112., title_h),
            "B R U S H   S T U D I O",
            10.,
            c.sub,
        );
    }
    if r.width() > 490. {
        ui.painter().hline(
            (r.left() + 246.)..=(r.right() - 87.),
            title.center().y,
            Stroke::new(1., c.edge),
        );
    }
    let mut event = command(ui.ctx(), d, cat);
    if c.icon(
        ui,
        cell(title.right() - 54., title.center().y - 16., 36., 32.),
        "取消并关闭笔刷设置",
        Icon::X,
        17.,
        false,
    )
    .clicked()
    {
        event = Command::Quit;
    }
    let mut body = section(ui, "studio-body", Rect::from_min_max(bar.min, main.max));
    if d.copy_name.is_some() || d.saving {
        body.disable();
    }
    let h = header(&mut body, bar, cat, d);
    if h != Command::None {
        event = h;
    }
    content(&mut body, main, cat, d, finger, &mut event);
    let f = footer(ui, foot, d, cat);
    if f != Command::None {
        event = f;
    }
    event
}

impl Desk {
    pub(super) fn studio_window(&mut self, ctx: &egui::Context) {
        let cat = &mut self.catalogue;
        cat.preview.set_wake(&self.wake);
        let sixteen = self.editor.doc().depth == Depth::Sixteen;
        if !cat.studio {
            cat.preview.trial.sixteen = sixteen;
            if cat.draft.take().is_some() {
                cat.preview.close_session();
                cat.tab = 0;
                cat.curve_drag = None;
                cat.name = cat.title[slot(self.tool)].clone();
            }
            return;
        }
        let index = slot(self.tool);
        let mut d = match cat.draft.take() {
            Some(s) if s.valid(self.tool, cat) => s,
            _ => {
                cat.tab = cat.tab.min(SECTIONS.len() - 1);
                cat.preview.start(self.color, self.background, sixteen);
                cat.begin_draft(self.tool, &self.brushes[index])
            }
        };
        let before = d.value.clone();
        let area = ctx.screen_rect();
        let event = egui::Area::new("brush-studio".into())
            .fixed_pos(area.min)
            .movable(false)
            .order(egui::Order::Middle)
            .show(ctx, |ui| draw(ui, cat, &mut d, self.finger_paint, area))
            .inner;
        let mut close = false;
        let group = if before.name != d.value.name {
            Group::Name
        } else if event != Command::None {
            Group::Single
        } else {
            ctx.input(|i| i.pointer.press_origin())
                .map_or(Group::Single, |p| Group::Pointer(cat.tab, p))
        };
        match event {
            Command::Original => d.value = d.original.clone(),
            Command::OriginalTool(index) => d.load_tool(cat, index),
            Command::OriginalCurve(key) => {
                cat.curve_drag = None;
                d.load_material_curve(cat, key);
            }
            Command::Default => {
                if let Some(stock) = d.original_preset(cat) {
                    d.value = stock;
                }
            }
            _ => {}
        }
        d.record(before, group, self.now);
        match event {
            Command::Undo | Command::Redo => d.step(event == Command::Redo),
            Command::Quit => close = true,
            Command::Apply | Command::Save => {
                if let Some(value) = cat.apply_draft(&d, event == Command::Apply) {
                    self.brushes[index] = value;
                    self.message = if event == Command::Apply {
                        "已临时应用笔刷".into()
                    } else {
                        "已保存笔刷修改".into()
                    };
                    close = true;
                } else {
                    self.message = "请输入笔刷名称，或等待本机笔刷载入完成".into();
                }
            }
            Command::Copy => {
                cat.preview.cancel();
                cat.status.clear();
                d.copy_name = Some(format!(
                    "{} 副本",
                    d.value.name.trim().chars().take(61).collect::<String>()
                ));
            }
            Command::CancelCopy => {
                if !d.saving {
                    d.copy_name = None;
                }
            }
            Command::ConfirmCopy => cat.save_copy(&mut d),
            Command::Export => cat.export_draft(&d, &mut self.requests),
            _ => {}
        }
        if close {
            cat.preview.close_session();
            cat.studio = false;
            cat.name = cat.title[index].clone();
            cat.curve_drag = None;
            cat.tab = 0;
        } else {
            cat.draft = Some(d);
        }
    }
}

#[cfg(test)]
impl Desk {
    pub(crate) fn ink_material_example(&mut self, tab:usize) {
        use mousedraw_ink::{Paper,PaperMapping,PaperMotion,Ribbon,Texture};
        let b = &mut self.brushes[slot(self.tool)];
        b.size=68.;
        b.opacity=0.79;
        b.flow=0.65;
        let small = Texture::new(16,16,(0..256).map(|i|((i*1301+4093)%65536)as u16).collect()).unwrap();
        if tab==2 {
            b.controls.closed_fill=true;
        } else if tab==7 {
            b.controls.deposition=Some(mousedraw_ink::Deposition{adhesion:0.26,glaze:0.68});
        } else if tab==10 {
            b.texture=Some(small);
            b.texture_strength=0.72;
            b.paper=Some(Paper::default());
            b.controls.paper_motion=Some(PaperMotion{mapping:PaperMapping::Warp,relative:true,
                phase:0.13,offset:0.27,angle:0.06,scale:0.11});
            b.controls.paper_surface=Some(mousedraw_ink::PaperSurface{softness:0.22,structure:0.41,invert:true});
            b.controls.paper_gradation=Some(0.61);
            b.tilt=true;
        } else {
            b.tip=Some(small);
            b.controls.ribbon=Some(Ribbon{scale:1.27,flip_x:true,..Default::default()});
        }
        self.catalogue.studio=true;
        self.catalogue.tab=tab;
    }

    pub(crate) fn bundle_example(&mut self, profile: bool) {
        let b = &mut self.brushes[slot(self.tool)];
        b.tip = None;
        b.shape = Program::Bundle(Bristles::new(
            BundleShape::FlatAngle, [0.76,0.8,0.34,0.48,0.71],
        )).shape();
        b.controls.head_profile = Curve(vec![[0.,0.],[0.31,0.15],[0.63,0.82],[1.,1.]]);
        self.catalogue.studio = true;
        self.catalogue.tab = if profile { 1 } else { 3 };
        self.catalogue.curve_key = 20;
    }
}

#[cfg(test)]
mod bundle_checks {
    use super::*;

    #[test]
    fn active_and_paused_bundle_parameters_survive_undo_and_reopening_for_both_heads() {
        let mut cat=Catalogue::new(std::path::Path::new(""));
        let initial=cat.restore(Tool::Brush).unwrap();
        let mut draft=cat.begin_draft(Tool::Brush,&initial);
        let models=[
            Bristles::new(BundleShape::RoundCurve,[0.37,0.5,0.8,0.15,0.92]),
            Bristles::new(BundleShape::FlatFan,[0.56,0.8,0.1,0.55,0.35]),
        ];
        draft.value.switch(9,true);
        draft.value.brush.controls.head_profile=Curve(vec![[0.,0.],[0.3,0.45],[1.,1.]]);
        draft.value.brush.shape=TipShape::Procedural{
            kind:Program::Bundle(models[0]),flip_x:true,flip_y:false,
        };
        draft.value.brush.dual.as_mut().unwrap().shape=Program::Bundle(models[1]).shape();
        let active=draft.value.effective().normalized();
        let toggle=|v:&mut Style,on| {
            for (i,tip) in [&mut v.brush.shape,&mut v.brush.dual.as_mut().unwrap().shape]
                .into_iter().enumerate() {
                assert!(same_shape(*tip,Program::Bristle.shape()));
                let TipShape::Procedural{kind,..}=tip else {panic!()};
                toggle_bundle(kind,&mut v.paused_bundles[i],on);
            }
        };
        let before=draft.value.clone();
        toggle(&mut draft.value,false);
        draft.record(before,Group::Single,1.);
        assert_eq!(draft.value.paused_bundles,models.map(Some));
        draft.step(false);
        assert_eq!(draft.value.effective().normalized(),active);
        draft.step(true);
        let linked=cat.apply_draft(&draft,false).unwrap();
        let data=serde_json::to_vec(&cat.choices).unwrap();
        cat.choices=serde_json::from_slice(&data).unwrap();
        let mut reopened=cat.begin_draft(Tool::Brush,&linked);
        toggle(&mut reopened.value,true);
        assert_eq!(reopened.value.effective().normalized(),active);
        assert!(reopened.value.paused_bundles.iter().all(Option::is_none));
        let saved=cat.apply_draft(&reopened,false).unwrap();
        assert_eq!(saved,active);
        assert_eq!(cat.restore(Tool::Brush).unwrap(),active);
    }
}
