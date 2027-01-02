use super::*;
use crate::{
    dock::chrome::{center, label},
    widgets::{color, icon, stroke_diamond},
};
use egui::{
    Align, Align2, Color32 as C, DragValue, FontId, Frame, Margin, Rect, RichText, Sense, Stroke,
    StrokeKind, TextEdit, pos2, vec2,
};
use lucide_icons::Icon;
use mousedraw_canvas::{Depth, MAX_SIDE, rgba16};
const SIZES: &[(&str, u32, u32, u32)] = &[
    ("横屏 CG", 1920, 1080, 144),
    ("平板 16∶10", 2560, 1600, 144),
    ("平板 4∶3", 2048, 1536, 144),
    ("正方形", 2048, 2048, 300),
    ("标准竖幅", 832, 1216, 72),
    ("标准横幅", 1216, 832, 72),
    ("4K 超清", 3840, 2160, 144),
    ("A4 印刷", 2480, 3508, 300),
    ("6K 绘画", 5760, 3240, 144),
    ("宽屏 16∶10", 6400, 4000, 144),
    ("8K 超清", 7680, 4320, 144),
    ("16K 正方形", 16384, 16384, 300),
];
type Preset = (String, u32, u32, u32);
pub struct New {
    pub title: String,
    pub folder: String,
    width: u32,
    height: u32,
    dpi: u32,
    depth: Depth,
    ratio: Option<f32>,
    paper: Option<[u8; 3]>,
    pending: Option<(String, Option<usize>)>,
    focus: bool,
}
impl Default for New {
    fn default() -> Self {
        Self {
            title: "未命名工程".into(),
            folder: String::new(),
            width: 1920,
            height: 1080,
            dpi: 144,
            depth: Depth::Eight,
            ratio: None,
            paper: Some([255; 3]),
            pending: None,
            focus: true,
        }
    }
}
impl New {
    fn choose(&mut self, w: u32, h: u32, dpi: u32) {
        self.width = w;
        self.height = h;
        self.dpi = dpi;
        if self.ratio.is_some() {
            self.ratio = Some(w as f32 / h as f32);
        }
    }
    fn folder(&self, root: &Path) -> Option<PathBuf> {
        let dir = Path::new(self.folder.trim());
        let mut path = root.to_owned();
        for part in dir.components() {
            let std::path::Component::Normal(component) = part else {
                return None;
            };
            if safe_name(component.to_str()?) != component.to_str()? {
                return None;
            }
            path.push(component);
        }
        Some(path)
    }
    fn presets(&mut self, ui: &mut Ui, list: &mut Vec<Preset>, compact: bool) {
        let c = color(ui);
        ui.horizontal(|ui| {
            let (b, _) = ui.allocate_exact_size(vec2(10., 18.), Sense::hover());
            stroke_diamond(ui, b.center(), 4., c.accent, c.accent);
            ui.strong("常用尺寸");
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if ui.button("＋ 添加").clicked() {
                    self.pending = Some((String::new(), None));
                }
            });
        });
        if let Some((mut name, idx)) = self.pending.take() {
            let mut keep = true;
            ui.horizontal(|ui| {
                ui.add(
                    TextEdit::singleline(&mut name)
                        .desired_width((ui.available_width() - 94.).max(62.))
                        .char_limit(40)
                        .hint_text("尺寸名称"),
                );
                let key = name.trim().to_lowercase();
                let unique = !key.is_empty()
                    && !SIZES.iter().any(|p| p.0.to_lowercase() == key)
                    && !list
                        .iter()
                        .enumerate()
                        .any(|(i, p)| Some(i) != idx && p.0.to_lowercase() == key);
                if ui.add_enabled(unique, egui::Button::new("保存")).clicked() {
                    if let Some(i) = idx {
                        if let Some(p) = list.get_mut(i) {
                            p.0 = name.trim().into();
                        }
                    } else {
                        list.insert(0, (name.trim().into(), self.width, self.height, self.dpi));
                    }
                    keep = false;
                }
                if icon(ui, Icon::X, "取消", false, 23.).clicked() {
                    keep = false;
                }
            });
            if keep {
                self.pending = Some((name, idx));
            }
        }
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt("size-list")
            .max_height(if compact { 146. } else { 333. })
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.;
                for (i, (name, w, h, dpi)) in list
                    .iter()
                    .map(|v| (v.0.as_str(), v.1, v.2, v.3))
                    .chain(SIZES.iter().copied())
                    .enumerate()
                {
                    let custom = i < list.len();
                    let chosen = (self.width, self.height, self.dpi) == (w, h, dpi);
                    let (r, response) = ui.allocate_exact_size(
                        vec2(ui.available_width(), if custom { 50. } else { 42. }),
                        Sense::click(),
                    );
                    if chosen || response.hovered() {
                        ui.painter()
                            .rect_filled(r, 0., if chosen { c.pink } else { c.hover });
                    }
                    if chosen {
                        ui.painter()
                            .vline(r.left(), r.y_range(), Stroke::new(2., c.accent));
                    }
                    let ink = if chosen { c.accent } else { c.text };
                    let ratio = (w as f32 / h as f32).clamp(0.3, 3.);
                    let box_size = vec2(19. * ratio.min(1.), 19. / ratio.max(1.));
                    ui.painter().rect_stroke(
                        Rect::from_center_size(pos2(r.left() + 20., r.center().y), box_size),
                        1.,
                        Stroke::new(1., ink),
                        StrokeKind::Inside,
                    );
                    let x = r.left() + 41.;
                    let y = r.center().y;
                    let desc = format!("{w} × {h}");
                    let bounds = Rect::from_min_max(
                        pos2(x, y - 19.),
                        pos2(r.right() - if custom { 31. } else { 75. }, y + 19.),
                    );
                    ui.painter()
                        .with_clip_rect(bounds.intersect(ui.clip_rect()))
                        .text(
                            pos2(x, y - if custom { 9. } else { 0. }),
                            Align2::LEFT_CENTER,
                            name,
                            FontId::proportional(13.),
                            ink,
                        );
                    if custom {
                        ui.painter().text(
                            pos2(x, y + 10.),
                            Align2::LEFT_CENTER,
                            format!("{desc} · {dpi} DPI"),
                            FontId::proportional(11.),
                            c.sub,
                        );
                        let mr = Rect::from_center_size(pos2(r.right() - 16., y), vec2(28., 30.));
                        let mut sub = ui
                            .new_child(egui::UiBuilder::new().id_salt(("preset", i)).max_rect(mr));
                        sub.menu_button("⋯", |ui| {
                            if ui.button("重命名").clicked() {
                                self.pending = Some((name.into(), Some(i)));
                                ui.close_menu();
                            }
                            if ui.button("删除").clicked() {
                                remove = Some(i);
                                ui.close_menu();
                            }
                        });
                    } else {
                        ui.painter().text(
                            pos2(r.right() - 8., y),
                            Align2::RIGHT_CENTER,
                            desc,
                            FontId::proportional(11.),
                            c.sub,
                        );
                    }
                    if response.clicked() {
                        self.choose(w, h, dpi);
                    }
                }
            });
        if let Some(i) = remove {
            list.remove(i);
            self.pending = None;
        }
    }
    fn fields(&mut self, ui: &mut Ui) {
        let c = color(ui);
        ui.spacing_mut().item_spacing.y = 7.;
        ui.label(RichText::new("工程名称").color(c.sub).size(12.));
        ui.horizontal(|ui| {
            let title = ui.add_sized(
                [(ui.available_width() - 41.).max(80.), 34.],
                TextEdit::singleline(&mut self.title)
                    .id(egui::Id::new("new-project-title"))
                    .char_limit(80),
            );
            if self.focus {
                title.request_focus();
                self.focus = false;
            }
            crate::ime::reveal_row(ui, &title);
            ui.strong(".mds");
        });
        ui.add_space(4.);
        ui.label(RichText::new("保存位置").color(c.sub).size(12.));
        let folder = ui.add_sized(
            [ui.available_width(), 33.],
            TextEdit::singleline(&mut self.folder)
                .id(egui::Id::new("new-project-folder"))
                .hint_text("绘画工程 /    可填写子文件夹"),
        );
        crate::ime::reveal_row(ui, &folder);
        ui.add_space(5.);
        let w = ((ui.available_width() - 82.) * 0.5).max(63.);
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(vec2(w, 57.), egui::Layout::top_down(Align::Min), |ui| {
                ui.label(RichText::new("宽度 · px").color(c.sub).size(12.));
                if ui
                    .add_sized(
                        [w, 33.],
                        DragValue::new(&mut self.width).range(1..=MAX_SIDE),
                    )
                    .changed()
                    && let Some(k) = self.ratio
                {
                    self.height = (self.width as f32 / k).round().clamp(1., MAX_SIDE as f32) as u32;
                }
            });
            if icon(ui, Icon::ArrowLeftRight, "交换宽高", false, 29.).clicked() {
                self.choose(self.height, self.width, self.dpi);
            }
            ui.allocate_ui_with_layout(vec2(w, 57.), egui::Layout::top_down(Align::Min), |ui| {
                ui.label(RichText::new("高度 · px").color(c.sub).size(12.));
                if ui
                    .add_sized(
                        [w, 33.],
                        DragValue::new(&mut self.height).range(1..=MAX_SIDE),
                    )
                    .changed()
                    && let Some(k) = self.ratio
                {
                    self.width = (self.height as f32 * k).round().clamp(1., MAX_SIDE as f32) as u32;
                }
            });
            if icon(
                ui,
                if self.ratio.is_some() {
                    Icon::Link2
                } else {
                    Icon::Unlink2
                },
                "锁定宽高比",
                self.ratio.is_some(),
                29.,
            )
            .clicked()
            {
                self.ratio = self
                    .ratio
                    .is_none()
                    .then_some(self.width as f32 / self.height as f32);
            }
        });
        ui.add_space(4.);
        ui.columns(2, |cols| {
            cols[0].label(RichText::new("分辨率 · DPI").color(c.sub).size(12.));
            let width = cols[0].available_width();
            cols[0].add_sized([width, 33.], DragValue::new(&mut self.dpi).range(1..=2400));
            cols[1].label(RichText::new("颜色模式").color(c.sub).size(12.));
            let text = if self.depth == Depth::Eight {
                "RGB / 8 位"
            } else {
                "RGB / 16 位"
            };
            cols[1].spacing_mut().interact_size.y = 33.;
            egui::ComboBox::from_id_salt("bit-depth")
                .selected_text(text)
                .width(cols[1].available_width())
                .show_ui(&mut cols[1], |ui| {
                    ui.selectable_value(&mut self.depth, Depth::Eight, "RGB / 8 位");
                    ui.selectable_value(&mut self.depth, Depth::Sixteen, "RGB / 16 位");
                });
        });
        ui.add_space(4.);
        ui.label(RichText::new("画布背景").color(c.sub).size(12.));
        ui.horizontal_wrapped(|ui| {
            for (paper, title) in [
                (Some([255; 3]), "白色"),
                (Some([246, 237, 219]), "暖白"),
                (Some([140; 3]), "中灰"),
                (Some([34, 35, 39]), "深色"),
                (None, "透明"),
            ] {
                let (r, res) = ui.allocate_exact_size(vec2(34., 34.), Sense::click());
                if let Some([r0, g0, b0]) = paper {
                    ui.painter()
                        .rect_filled(r.shrink(2.), 3., C::from_rgb(r0, g0, b0));
                } else {
                    for y in 0..4 {
                        for x in 0..4 {
                            ui.painter().rect_filled(
                                Rect::from_min_size(
                                    r.min + vec2(2. + 7.5 * x as f32, 2. + 7.5 * y as f32),
                                    vec2(7.5, 7.5),
                                ),
                                0.,
                                C::from_gray(if (x + y) % 2 == 0 { 167 } else { 224 }),
                            );
                        }
                    }
                }
                if self.paper == paper {
                    ui.painter()
                        .rect_stroke(r, 4., Stroke::new(1., c.accent), StrokeKind::Inside);
                    crate::dock::chrome::glyph(
                        ui,
                        r,
                        Icon::Check,
                        16.,
                        if paper.is_some_and(|v| v[0] < 180) {
                            C::WHITE
                        } else {
                            C::from_rgb(150, 22, 38)
                        },
                    );
                }
                if res.on_hover_text(title).clicked() {
                    self.paper = paper;
                }
            }
            let mut custom = self.paper.unwrap_or([255; 3]);
            if ui.color_edit_button_srgb(&mut custom).changed() {
                self.paper = Some(custom);
            }
        });
    }
    fn build(&self) -> Result<Opened, String> {
        let mut doc = Document::new(self.width, self.height, self.depth)?;
        doc.dpi = self.dpi as f32;
        doc.paper = self.paper.map(|[r, g, b]| rgba16([r, g, b, 255]));
        Ok(Opened {
            doc,
            title: safe_name(&self.title),
            origin: None,
            base: None,
            warnings: vec![],
        })
    }
}
impl Desk {
    pub(super) fn new_window(&mut self, ctx: &egui::Context) {
        let Some(mut new) = self.projects.new_dialog.take() else {
            return;
        };
        // On tablets a preset can be used without opening the keyboard.
        if self.android {
            new.focus = false;
        }
        let mut close = false;
        let mut ok = false;
        let rect = ctx.screen_rect();
        let width = (rect.width() - 30.).clamp(216., 706.);
        let compact = width < 601.;
        let sheet = if ctx.style().visuals.dark_mode {
            C::from_rgb(43, 43, 46)
        } else {
            C::from_rgb(248, 247, 245)
        };
        egui::Modal::new("new-project".into())
            .frame(
                Frame::new()
                    .fill(sheet)
                    .corner_radius(7.)
                    .inner_margin(Margin::ZERO),
            )
            .show(ctx, |ui| {
                let c = color(ui);
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 0.;
                let (hdr, _) = ui.allocate_exact_size(vec2(width, 58.), Sense::hover());
                ui.painter().hline(
                    hdr.left()..=hdr.left() + width * 0.24,
                    hdr.top() + 1.5,
                    Stroke::new(3., C::from_rgb(172, 28, 48)),
                );
                stroke_diamond(
                    ui,
                    pos2(hdr.left() + 31., hdr.center().y),
                    8.,
                    c.accent,
                    C::from_rgb(160, 26, 44),
                );
                label(ui, hdr.translate(vec2(51., 0.)), "新建工程", 17., c.text);
                if width > 310. {
                    label(
                        ui,
                        hdr.translate(vec2(137., 0.)),
                        "N E W   P R O J E C T",
                        9.5,
                        c.sub,
                    );
                }
                let x =
                    Rect::from_center_size(pos2(hdr.right() - 29., hdr.center().y), vec2(31., 32.));
                if ui
                    .interact(x, ui.id().with("cancel"), Sense::click())
                    .clicked()
                {
                    close = true;
                }
                crate::dock::chrome::glyph(ui, x, Icon::X, 15., c.sub);
                ui.painter()
                    .hline(hdr.x_range(), hdr.bottom(), Stroke::new(1., c.edge));
                egui::ScrollArea::vertical()
                    .id_salt("new-form")
                    .max_height((rect.height() - 154.).max(84.))
                    .show(ui, |ui| {
                        Frame::new()
                            .inner_margin(Margin::symmetric(if compact { 12 } else { 23 }, 19))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing = vec2(7., 6.);
                                if compact {
                                    ui.set_width(width - 25.);
                                    ui.collapsing("常用尺寸", |ui| {
                                        new.presets(ui, &mut self.projects.presets, true)
                                    });
                                    new.fields(ui);
                                } else {
                                    let available = ui.available_width();
                                    let left = (available * 0.39).floor();
                                    ui.horizontal_top(|ui| {
                                        ui.allocate_ui_with_layout(
                                            vec2(left, 374.),
                                            egui::Layout::top_down(Align::Min),
                                            |ui| {
                                                ui.set_width(left);
                                                new.presets(ui, &mut self.projects.presets, false);
                                            },
                                        );
                                        let (rule, _) =
                                            ui.allocate_exact_size(vec2(3., 374.), Sense::hover());
                                        ui.painter().vline(
                                            rule.center().x,
                                            rule.y_range(),
                                            Stroke::new(1., c.edge),
                                        );
                                        ui.add_space(10.);
                                        ui.vertical(|ui| {
                                            ui.set_width((available - left - 42.).max(270.));
                                            new.fields(ui);
                                        });
                                    });
                                }
                            });
                    });
                let (foot, _) = ui.allocate_exact_size(vec2(width, 62.), Sense::hover());
                ui.painter()
                    .hline(foot.x_range(), foot.top(), Stroke::new(1., c.edge));
                let can_create = !new.title.trim().is_empty()
                    && new.folder(&self.projects.root).is_some()
                    && self.projects.ready.is_none()
                    && self.projects.opening.is_none();
                let commit = Rect::from_center_size(
                    pos2(foot.right() - 75., foot.center().y),
                    vec2(104., 35.),
                );
                let cancel = commit.translate(vec2(-84., 0.)).shrink2(vec2(26., 0.));
                let action = ui.interact(commit, ui.id().with("create"), Sense::click());
                ui.painter().rect_filled(
                    commit,
                    4.,
                    if !can_create {
                        c.hover
                    } else if action.hovered() {
                        C::from_rgb(194, 38, 54)
                    } else {
                        C::from_rgb(162, 22, 41)
                    },
                );
                center(ui, commit, "创建工程", 13., C::WHITE);
                center(ui, cancel, "取消", 13., c.sub);
                close |= ui
                    .interact(cancel, ui.id().with("back"), Sense::click())
                    .clicked();
                let size = new.width as f64
                    * new.height as f64
                    * if new.depth == Depth::Sixteen { 8. } else { 4. }
                    / 1048576.;
                if width >= 360. {
                    label(
                        ui,
                        foot.translate(vec2(22., 0.)),
                        &format!("单层像素 {size:.1} MiB"),
                        12.,
                        c.sub,
                    );
                }
                ok = can_create
                    && (action.clicked()
                        || new.pending.is_none() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            });
        if close {
            self.dismiss_editor();
            return;
        }
        if ok && !self.keep_canvas_draft() {
            match new.build() {
                Ok(opened) => {
                    self.dismiss_editor();
                    let dir = new.folder(&self.projects.root).unwrap();
                    self.finish_ink();
                    self.install_project(opened);
                    self.projects.current.directory = dir;
                    return;
                }
                Err(e) => self.message = e,
            }
        }
        self.projects.new_dialog = Some(new);
    }
}
