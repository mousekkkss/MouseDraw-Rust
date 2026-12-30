use super::browser::primary;
use super::*;
use egui::{ComboBox, ScrollArea, Slider};

fn control(ui: &mut Ui, label: &str, value: &mut f32, min: f32, max: f32, suffix: &str) {
    ui.horizontal(|ui| {
        ui.add_sized([52., 23.], egui::Label::new(label));
        ui.spacing_mut().slider_width = (ui.available_width() - 74.).max(52.);
        ui.add(Slider::new(value, min..=max).suffix(suffix));
    });
}
fn same_size(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add_sized(
        [(ui.available_width() * 0.48).max(85.), 31.],
        egui::Button::new(label),
    )
}
fn main_action(ui: &mut Ui, label: &str) -> egui::Response {
    let width = ui.available_width();
    primary(ui, label, width)
}
fn repeats(ui: &mut Ui, repeat: &mut Repeat) -> bool {
    let before = *repeat;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 3.;
        for (value, name) in [
            (Repeat::None, "单张"),
            (Repeat::Tile, "平铺"),
            (Repeat::Mirror, "镜像"),
            (Repeat::Rotate, "交替旋转"),
        ] {
            ui.selectable_value(repeat, value, name);
        }
    });
    before != *repeat
}
impl Shelf {
    fn color_row(&mut self, ui: &mut Ui, index: usize) {
        let Some(image) = self.cache.show(ui.ctx(), &self.cards[index], 960) else {
            return;
        };
        let width = ((ui.available_width() - 30.) / 12.).clamp(13., 31.);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(2., 2.);
            for [r, g, b] in image.palette {
                let (box_rect, response) = ui.allocate_exact_size(vec2(width, 23.), Sense::click());
                ui.painter().rect(
                    box_rect,
                    4.,
                    C::from_rgb(r, g, b),
                    Stroke::new(0.5, color(ui).edge),
                    StrokeKind::Inside,
                );
                if response
                    .on_hover_text(format!("#{r:02X}{g:02X}{b:02X}"))
                    .clicked()
                {
                    self.target(Action::Pick([r, g, b]));
                }
            }
        });
    }
    fn preview_controls(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            if icon(ui, Icon::Maximize2, "放大查看原图", false, 29.).clicked() {
                self.loupe = true;
            }
            if icon(ui, Icon::ZoomOut, "缩小", false, 29.).clicked() {
                self.zoom.factor = (self.zoom.factor / 1.25).max(0.04);
            }
            if ui
                .small_button(format!("{:.0}%", self.zoom.factor * 100.))
                .on_hover_text("适应窗口")
                .clicked()
            {
                self.zoom.recenter();
            }
            if icon(ui, Icon::ZoomIn, "放大", false, 29.).clicked() {
                self.zoom.factor = (self.zoom.factor * 1.25).min(64.);
            }
            if icon(ui, Icon::RotateCw, "向右旋转", false, 29.).clicked() {
                self.zoom.rotation += std::f32::consts::FRAC_PI_2;
            }
            if icon(
                ui,
                Icon::FlipHorizontal2,
                "水平翻转",
                self.zoom.flipped,
                29.,
            )
            .clicked()
            {
                self.zoom.flipped = !self.zoom.flipped;
            }
            if icon(ui, Icon::Pipette, "从预览取色", self.pick, 29.).clicked() {
                self.pick = !self.pick;
            }
        });
    }
    pub(super) fn inspector(&mut self, ui: &mut Ui) {
        let Some(index) = self.selected() else {
            ui.vertical_centered(|ui| {
                ui.label("选择素材后在这里查看原图与属性");
            });
            return;
        };
        let brush = self.cards[index].origin == Origin::Brush;
        let height = if brush {
            103.
        } else {
            (ui.available_height() * 0.31).clamp(122., 285.)
        };
        ScrollArea::vertical()
            .id_salt("material-info")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let c = color(ui);
                ui.spacing_mut().item_spacing.y = 6.;
                ui.horizontal(|ui| {
                    let item = &self.cards[index];
                    let label = RichText::new(&item.title).size(15.).strong();
                    ui.add_sized(
                        [(ui.available_width() - 73.).max(70.), 30.],
                        egui::Label::new(label).truncate(),
                    )
                    .on_hover_text(&item.title);
                    if item.deleted { return; }
                    if icon(ui, Icon::Star, "加入收藏  F", item.favorite, 28.).clicked() {
                        self.star();
                    }
                    if icon(ui, Icon::PenTool, "修改名称和标签  F2", false, 28.).clicked() {
                        self.edit_selected();
                    }
                });
                let (stage, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                self.image_stage(ui, stage, index, Target::Panel);
                self.preview_controls(ui);
                if self.cards[index].deleted {
                    ui.separator();
                    ui.label("已移到回收站");
                    ui.small(if self.cards[index].origin == Origin::Local {
                        "恢复后可继续使用。永久删除会移除素材库副本。"
                    } else {
                        "只从素材库移除。内置资源和笔刷库中的原件会保留。"
                    });
                    ui.horizontal_wrapped(|ui| self.trash_buttons(ui));
                    return;
                }
                if !brush {
                    let meta = &self.cards[index].meta;
                    ui.horizontal(|ui| {
                        ui.small(format!("{} × {} px", meta.width, meta.height));
                        if meta.bytes > 0 {
                            ui.small(format!("{:.1} KiB", meta.bytes as f64 / 1024.));
                        }
                        ui.small(if self.cards[index].origin == Origin::Stock {
                            "本机内置"
                        } else {
                            "自建"
                        });
                    });
                    if let Some(warning) = self.cache.failure(&self.cards[index], 960) {
                        ui.colored_label(c.accent, warning);
                    }
                    self.color_row(ui, index);
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if !brush {
                        ui.selectable_value(&mut self.card_tab, 0, "置入");
                    }
                    ui.selectable_value(&mut self.card_tab, 1, "笔刷");
                    ui.selectable_value(&mut self.card_tab, 2, "属性");
                    if !brush && icon(ui, Icon::Pin, "悬浮参考图", false, 29.).clicked() {
                        self.target(Action::Pin);
                    }
                });
                if self.task.is_some() {
                    ui.disable();
                }
                if !brush&&main_action(ui,"选用此图案").clicked(){
                    self.target(Action::Pattern(Box::new(self.cards[index].clone())));
                }
                if self.card_tab == 2 {
                    self.info(ui, index);
                } else if brush {
                    self.preset(ui, index);
                } else if self.card_tab == 1 {
                    self.texture(ui, index);
                } else {
                    self.placement(ui);
                }
            });
    }
    fn info(&mut self, ui: &mut Ui, index: usize) {
        let card = &self.cards[index];
        let m = &card.meta;
        let name = self
            .book
            .chain(&card.folder)
            .unwrap_or_default()
            .iter()
            .map(|v| v.name.as_str())
            .collect::<Vec<_>>()
            .join(" / ");
        let usage = format!("{} 次", card.count);
        let size = if card.origin == Origin::Brush {
            self.cache.ready_size(card, 960)
                .map(|[w, h]| format!("{w} × {h}"))
                .unwrap_or_default()
        } else if m.preview_width > 0 {
            format!("{} × {}", m.preview_width, m.preview_height)
        } else {
            String::new()
        };
        egui::Grid::new("material-properties")
            .num_columns(2)
            .spacing(vec2(9., 7.))
            .max_col_width((ui.available_width() - 70.).max(110.))
            .show(ui, |ui| {
                for (label, text) in [
                    ("原名", m.original.as_str()),
                    ("分类", card.kind.name()),
                    ("文件夹", if name.is_empty() { "未分组" } else { &name }),
                    ("格式", &m.format),
                    ("来源", &m.set),
                    ("预览图", size.as_str()),
                    ("使用", &usage),
                    ("编号", &m.id),
                    ("SHA-256", &m.sha256),
                ] {
                    if text.is_empty() {
                        continue;
                    }
                    ui.small(label);
                    ui.add(egui::Label::new(text).truncate())
                        .on_hover_text(text);
                    ui.end_row();
                }
            });
        if m.geometry.is_some() {
            ui.small("保留原有版式描述，按图像置入");
        }
        let hidden = card.hidden;
        let brush = card.origin == Origin::Brush;
        let keywords = card.keywords.clone();
        ui.horizontal_wrapped(|ui| {
            for tag in keywords {
                if ui
                    .selectable_label(self.query.tags.contains(&tag), &tag)
                    .clicked()
                {
                    self.toggle_tag(tag);
                }
            }
        });
        ui.horizontal(|ui| {
            if same_size(ui, "编辑与移动").clicked() {
                self.edit_selected();
            }
            if ui
                .button(if hidden {
                    "恢复显示"
                } else {
                    "隐藏素材"
                })
                .clicked()
            {
                self.hide_selected();
            }
        });
        if self.book.marks.contains_key(self.cards[index].id()) && ui.button("重置属性…").clicked()
        {
            self.reset_selected();
        }
        if !brush {
            ui.horizontal(|ui| {
                if same_size(ui, "原图 PNG").clicked() {
                    self.target(Action::Export(Export::Png));
                }
                if ui.button("导出素材").clicked() {
                    self.target(Action::Export(Export::Material));
                }
            });
            if ui.button("作为独立工程打开").clicked() {
                self.apply_selected(true);
            }
        }
    }
    fn preset(&mut self, ui: &mut Ui, index: usize) {
        let card = &self.cards[index];
        let Some((_, brush)) = self.sources.items.get(card.id()) else {
            ui.small("正在读取本机笔刷");
            return;
        };
        let has_tip = brush.tip.is_some() || brush.sequence.is_some();
        let has_paper = brush.texture.is_some();
        let has_dual = brush.dual.is_some();
        let name = card.title.clone();
        ui.label(format!(
            "笔径 {:.1} px    间距 {:.1}%",
            brush.size,
            brush.spacing * 100.
        ));
        ui.small(format!(
            "不透明度 {:.0}%    流量 {:.0}%",
            brush.opacity * 100.,
            brush.flow * 100.
        ));
        if let Some(seq) = &brush.sequence {
            ui.small(format!("序列笔尖 · {} 张", seq.tips.len()));
        }
        if main_action(ui, "使用此笔刷").clicked() {
            self.apply_selected(false);
        }
        ui.label("预览由本机绘画引擎试画。使用后可在笔刷设置中继续调整。");
        if (has_tip || has_paper || has_dual) && ui.button("选择内嵌贴图…").clicked() {
            self.target(Action::Inspect);
        }
        if has_tip && ui.button("将笔尖登记为素材").clicked() {
            self.title = format!("{name} · 笔尖");
            self.target(Action::Extract(false));
        }
        if has_paper && ui.button("将纸纹登记为素材").clicked() {
            self.title = format!("{name} · 纸纹");
            self.target(Action::Extract(true));
        }
        if ui.button("导入本机笔刷…").clicked() {
            self.target(Action::ImportBrush);
        }
    }
    fn texture(&mut self, ui: &mut Ui, index: usize) {
        ui.strong("取样通道");
        ui.horizontal_wrapped(|ui| {
            for (tone, name) in [
                (Tone::Auto, "自动"),
                (Tone::Alpha, "透明度"),
                (Tone::Dark, "深色"),
                (Tone::Light, "浅色"),
                (Tone::Color, "保留颜色"),
            ] {
                ui.selectable_value(&mut self.tone, tone, name);
            }
        });
        ui.checkbox(&mut self.invert, "反相取样");
        control(ui, "笔径", &mut self.nib_size, 1., 1024., " px");
        control(ui, "间距", &mut self.spacing, 0.01, 2., "×");
        if main_action(ui, "应用为当前笔尖").clicked() {
            self.target(Action::Texture {
                paper: false,
                card: Box::new(self.cards[index].clone()),
            });
        }
        ui.separator();
        control(ui, "纹理比例", &mut self.paper_scale, 0.01, 8., "×");
        control(ui, "纹理强度", &mut self.paper_strength, 0., 1., "");
        if ui
            .add_sized(
                [ui.available_width(), 34.],
                egui::Button::new("应用为当前笔刷纸纹"),
            )
            .clicked()
        {
            self.target(Action::Texture {
                paper: true,
                card: Box::new(self.cards[index].clone()),
            });
        }
        ui.small("更改只作用于当前工具。要长期保留，请另存为笔刷。");
    }
    fn placement(&mut self, ui: &mut Ui) {
        let count = if self.many {
            self.checked.len().max(1)
        } else {
            1
        };
        let label = if count > 1 {
            format!("分层置入 · {count} 项")
        } else {
            "置入为新图层".into()
        };
        if main_action(ui, &label).clicked() {
            self.apply_selected(false);
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("独立工程").clicked() {
                self.apply_selected(true);
            }
            if ui.button("参考图").clicked() {
                self.target(Action::Pin);
            }
            if ui.button("复位").clicked() {
                self.options = Placement::default();
                self.zoom = Zoom::default();
            }
        });
        let out = &mut self.options;
        if count > 1 {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut out.arrange, Arrange::Grid, "自动网格");
                ui.selectable_value(&mut out.arrange, Arrange::Stack, "居中叠放");
            });
            if out.arrange == Arrange::Grid {
                ui.add(
                    Slider::new(&mut out.columns, 0..=count.min(64) as u32).text("列数 · 0 自动"),
                );
            }
            control(ui, "留白", &mut out.margin, 0., 0.42, "");
        }
        ui.checkbox(&mut out.embed, "保留内嵌原图")
            .on_hover_text("可在登记素材中重新取回未缩放的 PNG");
        if !self.has_selection {
            out.selection = false;
        }
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled(
                self.has_selection,
                egui::Checkbox::new(&mut out.selection, "按选区"),
            );
            ui.add_enabled(count == 1, egui::Checkbox::new(&mut out.clip, "剪贴到下层"));
        });
        ui.horizontal_wrapped(|ui| {
            for (value, text) in [
                (Fit::Auto, "自动"),
                (Fit::Actual, "原大"),
                (Fit::Contain, "适应"),
                (Fit::Cover, "填满"),
                (Fit::Stretch, "拉伸"),
            ] {
                ui.selectable_value(&mut out.fit, value, text);
            }
        });
        if repeats(ui, &mut out.repeat) {
            self.zoom.repeat = out.repeat;
            self.zoom.factor = if out.repeat == Repeat::None { 1. } else { 0.45 };
        }
        if out.repeat != Repeat::None {
            ui.horizontal_wrapped(|ui| {
                ui.checkbox(&mut out.axes[0], "横向");
                ui.checkbox(&mut out.axes[1], "纵向");
                ui.checkbox(&mut out.origin, "左上对齐");
            });
        }
        control(ui, "缩放", &mut out.scale, 0.01, 8., "×");
        control(ui, "旋转", &mut out.angle, -180., 180., "°");
        control(ui, "不透明度", &mut out.opacity, 0., 1., "");
        ui.horizontal_wrapped(|ui| {
            ui.label("偏移");
            ui.add(
                egui::DragValue::new(&mut out.offset[0])
                    .prefix("X ")
                    .range(-65536.0..=65536.0),
            );
            ui.add(
                egui::DragValue::new(&mut out.offset[1])
                    .prefix("Y ")
                    .range(-65536.0..=65536.0),
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut out.mirror[0], "水平翻转");
            ui.checkbox(&mut out.mirror[1], "垂直翻转");
            ui.checkbox(&mut out.smooth, "平滑");
        });
        ui.horizontal(|ui| {
            ui.label("混合");
            ComboBox::from_id_salt("material-blend")
                .selected_text(out.blend.name())
                .show_ui(ui, |ui| {
                    for &mode in Blend::ALL {
                        ui.selectable_value(&mut out.blend, mode, mode.name());
                    }
                });
            let [r, g, b] = self.tint;
            ui.colored_label(C::from_rgb(r, g, b), "●");
        });
        ui.horizontal_wrapped(|ui| {
            for (value, text) in [
                (Tint::Original, "原色"),
                (Tint::Solid, "前景色"),
                (Tint::Multiply, "叠色"),
                (Tint::Luma, "亮度着色"),
            ] {
                ui.selectable_value(&mut out.tint, value, text);
            }
        });
        ui.small("预览窗口的缩放和旋转仅用于查看。置入尺寸、角度以这里的设置为准。");
    }
    pub(super) fn loupe_ui(&mut self, ctx: &Context) {
        let Some(index) = self.selected() else {
            self.loupe = false;
            return;
        };
        let size = (ctx.screen_rect().size() - Vec2::splat(16.)).max(vec2(240., 220.));
        let c = crate::dock::chrome::Chrome::new(ctx.style().visuals.dark_mode);
        egui::Modal::new("material-loupe".into())
            .frame(
                egui::Frame::new()
                    .fill(c.sheet)
                    .corner_radius(10.)
                    .inner_margin(6),
            )
            .show(ctx, |ui| {
                let width = size.x - 12.;
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.add_sized(
                        [(width - 170.).max(50.), 32.],
                        egui::Label::new(RichText::new(&self.cards[index].title).strong())
                            .truncate(),
                    );
                    if icon(ui, Icon::ChevronLeft, "上一项", false, 32.).clicked() {
                        self.advance(-1);
                    }
                    if icon(ui, Icon::ChevronRight, "下一项", false, 32.).clicked() {
                        self.advance(1);
                    }
                    if icon(ui, Icon::Star, "收藏", self.cards[index].favorite, 32.).clicked() {
                        self.star();
                    }
                    if icon(ui, Icon::X, "关闭原图", false, 33.).clicked() {
                        self.loupe = false;
                    }
                });
                let (area, _) = ui.allocate_exact_size(
                    vec2(
                        width,
                        (size.y - if width < 630. { 154. } else { 118. }).max(65.),
                    ),
                    Sense::hover(),
                );
                self.image_stage(ui, area, index, Target::Loupe);
                ui.horizontal_wrapped(|ui| {
                    if repeats(ui, &mut self.zoom.repeat) {
                        self.zoom.factor = if self.zoom.repeat == Repeat::None {
                            1.
                        } else {
                            0.45
                        };
                    }
                    if self.zoom.repeat != Repeat::None {
                        ui.checkbox(&mut self.zoom.guide, "边界");
                    }
                    let card = &self.cards[index];
                    let source = if card.origin == Origin::Brush {
                        self.cache.ready_size(card, 2560)
                            .map(|[w, h]| vec2(w as f32, h as f32))
                    } else {
                        Some(viewport::raw(card))
                    };
                    if ui.add_enabled(source.is_some(), egui::Button::new("1 : 1")).clicked()
                        && let Some(source) = source
                    {
                        let base = (area.width() / source.x).min(area.height() / source.y);
                        self.zoom.recenter();
                        self.zoom.factor = (1. / (base * ctx.pixels_per_point())).clamp(0.04, 64.);
                    }
                    if ui.button("设为参考图").clicked() {
                        self.target(Action::Pin);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    self.preview_controls(ui);
                    let card = &self.cards[index];
                    if let Some(v) = self.cache.show(ui.ctx(), card, 2560) {
                        let [w, h] = v.pixels.size;
                        let scale = if self.cache.detail_ready(card) {
                            "原始像素".to_owned()
                        } else {
                            format!("预览 {w} × {h}")
                        };
                        if card.origin == Origin::Brush {
                            ui.small(format!("笔刷预览 {w} × {h}"));
                        } else {
                            ui.small(format!(
                                "原图 {} × {}    {scale}",
                                card.meta.width, card.meta.height
                            ));
                        }
                    }
                });
            });
    }
}
