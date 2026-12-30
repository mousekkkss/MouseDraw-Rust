use super::*;
use crate::dock::chrome::glyph;
use egui::{Key, Modifiers, ScrollArea, TextEdit};

const CATEGORIES: [(Scope, &str, Icon); 5] = [
    (Scope::All, "全部素材", Icon::LayoutGrid),
    (Scope::Star, "我的收藏", Icon::Star),
    (Scope::Recent, "最近使用", Icon::History),
    (Scope::Local, "自建素材", Icon::ImagePlus),
    (Scope::Surface, "可置入图像", Icon::Layers),
];
const SORTS: [(Sort, &str); 7] = [
    (Sort::Featured, "推荐顺序"),
    (Sort::Title, "素材名称"),
    (Sort::Type, "素材类别"),
    (Sort::Added, "添加时间"),
    (Sort::Used, "使用时间"),
    (Sort::Frequency, "使用频率"),
    (Sort::Pixels, "图像面积"),
];
fn kind_icon(kind: Kind) -> Icon {
    match kind {
        Kind::Image => Icon::Image,
        Kind::Tip => Icon::PenTool,
        Kind::Texture => Icon::Wallpaper,
        Kind::Pattern => Icon::Grid2X2,
        Kind::Paper => Icon::Square,
        Kind::Frame => Icon::LayoutGrid,
        Kind::Brush => Icon::Brush,
    }
}
fn section(parent: &mut Ui, key: &'static str, rect: Rect) -> Ui {
    let mut child = parent.new_child(
        UiBuilder::new()
            .id_salt(key)
            .max_rect(rect)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(rect.intersect(parent.clip_rect()));
    child
}
pub(super) fn primary(ui: &mut Ui, text: &str, width: f32) -> egui::Response {
    ui.add_sized(
        [width, 35.],
        egui::Button::new(RichText::new(text).strong().color(C::WHITE))
            .fill(C::from_rgb(157, 23, 39))
            .corner_radius(7.),
    )
}
impl Shelf {
    pub(super) fn count_scopes(&mut self) {
        let mut counts: Vec<(Scope, usize)> =
            CATEGORIES.into_iter().map(|(s, _, _)| (s, 0)).collect();
        counts.push((Scope::Hidden, 0));
        counts.push((Scope::Trash, 0));
        counts.push((Scope::Unfiled, 0));
        counts.extend(Kind::ALL.into_iter().map(|k| (Scope::Kind(k), 0)));
        let mut folders: BTreeMap<&str, usize> = BTreeMap::new();
        for card in &self.cards {
            for (s, n) in &mut counts {
                *n += usize::from(s.includes(card));
            }
            if !card.hidden && !card.deleted && !card.folder.is_empty() {
                *folders.entry(&card.folder).or_default() += 1;
            }
        }
        let mut accumulated: BTreeMap<String, usize> = BTreeMap::new();
        for (id, count) in folders {
            if let Ok(path) = self.book.chain(id) {
                for f in path {
                    *accumulated.entry(f.id.clone()).or_default() += count;
                }
            }
        }
        counts.extend(
            accumulated
                .into_iter()
                .map(|(id, n)| (Scope::Folder(id), n)),
        );
        self.results.tally = counts;
    }
    fn scope_label(&self) -> String {
        match &self.query.scope {
            Scope::Folder(id) => self
                .book
                .chain(id)
                .unwrap_or_default()
                .into_iter()
                .map(|f| f.name.clone())
                .collect::<Vec<_>>()
                .join(" / "),
            Scope::Kind(k) => k.name().into(),
            Scope::Hidden => "隐藏的素材".into(),
            Scope::Trash => "回收站".into(),
            Scope::Unfiled => "未分组".into(),
            scope => CATEGORIES
                .into_iter()
                .find(|(v, _, _)| v == scope)
                .map_or("全部素材", |(_, s, _)| s)
                .into(),
        }
    }
    fn navigation_row(&mut self, ui: &mut Ui, s: Scope, symbol: Icon, title: &str, depth: usize) {
        let c = color(ui);
        let selected = self.query.scope == s;
        let width = ui.available_width().max(60.);
        let count = self
            .results
            .tally
            .iter()
            .find(|(v, _)| v == &s)
            .map_or(0, |(_, n)| *n);
        let (r, resp) = ui.allocate_exact_size(
            vec2(width, if self.touch { 39. } else { 34. }),
            Sense::click(),
        );
        self.dragging.zone(r.intersect(ui.clip_rect()), &s, title);
        if selected || resp.hovered() {
            ui.painter()
                .rect_filled(r, 6., if selected { c.pink } else { c.hover });
        }
        let fill = if selected { c.accent } else { c.text };
        let x = r.left() + 17. + 10. * depth.min(4) as f32;
        let center = r.center().y;
        glyph(
            ui,
            Rect::from_center_size(pos2(x, center), Vec2::splat(24.)),
            symbol,
            16.,
            fill,
        );
        let cut = Rect::from_min_max(r.min, pos2(r.right() - 38., r.bottom()));
        ui.painter()
            .with_clip_rect(cut.intersect(ui.clip_rect()))
            .text(
                pos2(x + 16., center),
                Align2::LEFT_CENTER,
                title,
                FontId::proportional(13.),
                fill,
            );
        ui.painter().text(
            pos2(r.right() - 8., center),
            Align2::RIGHT_CENTER,
            count,
            FontId::proportional(11.5),
            c.sub,
        );
        if resp.clicked() {
            self.scope(s.clone());
        }
        if let Scope::Folder(ref key) = s {
            resp.context_menu(|ui| {
                if ui.button("编辑文件夹").clicked() {
                    if let Some(f) = self.book.folders.iter().find(|f| f.id == *key) {
                        self.form = Some(Form::Folder {
                            id: Some(key.clone()),
                            name: f.name.clone(),
                            parent: f.parent.clone(),
                        });
                    }
                    ui.close_menu();
                }
                if ui.button("新建子文件夹").clicked() {
                    self.form = Some(Form::Folder {
                        id: None,
                        name: String::new(),
                        parent: key.clone(),
                    });
                    ui.close_menu();
                }
                if ui.button("解散文件夹").clicked() {
                    self.form = Some(Form::RemoveFolder(key.clone()));
                    ui.close_menu();
                }
            });
        }
    }
    fn tree(&mut self, ui: &mut Ui, parent: &str, depth: usize) {
        if depth >= 12 {
            return;
        }
        let folders: Vec<_> = self
            .book
            .folders
            .iter()
            .filter(|f| f.parent == parent)
            .cloned()
            .collect();
        for f in folders {
            let symbol = if self.query.scope == Scope::Folder(f.id.clone()) {
                Icon::FolderOpen
            } else {
                Icon::Folder
            };
            self.navigation_row(ui, Scope::Folder(f.id.clone()), symbol, &f.name, depth);
            self.tree(ui, &f.id, depth + 1);
        }
    }
    fn navigation(&mut self, ui: &mut Ui) {
        let c = color(ui);
        ui.spacing_mut().item_spacing.y = 2.;
        ScrollArea::vertical()
            .id_salt("material-navigation")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (scope, title, symbol) in CATEGORIES {
                    self.navigation_row(ui, scope, symbol, title, 0);
                }
                ui.add_space(9.);
                ui.separator();
                egui::CollapsingHeader::new(RichText::new("素材类型").color(c.sub).strong())
                    .default_open(true)
                    .show(ui, |ui| {
                        for kind in [
                            Kind::Brush,
                            Kind::Tip,
                            Kind::Texture,
                            Kind::Pattern,
                            Kind::Paper,
                            Kind::Image,
                        ] {
                            self.navigation_row(
                                ui,
                                Scope::Kind(kind),
                                kind_icon(kind),
                                kind.name(),
                                0,
                            );
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.strong("我的文件夹");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon(ui, Icon::FolderPlus, "新建文件夹", false, 31.).clicked() {
                            let parent = if let Scope::Folder(v) = &self.query.scope {
                                v.clone()
                            } else {
                                String::new()
                            };
                            self.form = Some(Form::Folder {
                                id: None,
                                parent,
                                name: String::new(),
                            });
                        }
                    });
                });
                self.tree(ui, "", 0);
                self.navigation_row(ui, Scope::Unfiled, Icon::Folder, "未分组", 0);
                self.navigation_row(ui, Scope::Hidden, Icon::EyeOff, "隐藏的素材", 0);
                self.navigation_row(ui, Scope::Trash, Icon::Trash2, "回收站", 0);
                ui.separator();
                ui.horizontal(|ui| {
                    ui.colored_label(C::from_rgb(94, 163, 123), "●");
                    ui.small("本机素材库");
                    if icon(ui, Icon::RefreshCw, "刷新目录", false, 30.).clicked() {
                        self.target(Action::Reload);
                    }
                });
                if ui.button("导出分类簿").clicked() {
                    self.target(Action::Export(Export::Book));
                }
                if ui.button("导入笔刷…").clicked() {
                    self.target(Action::ImportBrush);
                }
            });
    }
    fn search(&mut self, ui: &mut Ui, width: f32) {
        let response = ui.add_sized(
            [width, 34.],
            TextEdit::singleline(&mut self.query.text)
                .hint_text("搜索名称、标签或编号")
                .char_limit(160)
                .margin(egui::Margin::symmetric(10, 8)),
        );
        if self.search_focus {
            response.request_focus();
            self.search_focus = false;
        }
        if response.changed() {
            self.checked.clear();
            self.changed = true;
            self.scroll_to = true;
            self.prefs.selected.clear();
        }
        if !self.query.text.is_empty() && icon(ui, Icon::X, "清空搜索", false, 26.).clicked() {
            self.query.text.clear();
            self.changed = true;
        }
    }
    fn header(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let narrow = width < 720.;
        let very_small = width < 450.;
        let side = if very_small { 30. } else { 35. };
        ui.spacing_mut().item_spacing.x = if very_small { 2. } else { 5. };
        ui.horizontal_centered(|ui| {
            if icon(ui, Icon::PanelLeft, "素材分类", self.side, side).clicked() {
                self.side = !self.side;
                if width < 825. && self.side {
                    self.detail = false;
                }
            }
            if !narrow {
                ui.add_sized(
                    [(width * 0.15 - 55.).clamp(72., 165.), 28.],
                    egui::Label::new(RichText::new("素材库").size(18.).strong()),
                );
            }
            let search = (ui.available_width()
                - if very_small {
                    151.
                } else if narrow {
                    205.
                } else {
                    410.
                })
            .clamp(74., 410.);
            self.search(ui, search);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon(ui, Icon::X, "关闭素材库", false, side + 4.).clicked() {
                    self.open = false;
                }
                if icon(ui, Icon::PanelRight, "素材详情", self.detail, side).clicked() {
                    self.detail = !self.detail;
                    if width < 825. && self.detail {
                        self.side = false;
                    }
                }
                let import = if narrow {
                    icon(ui, Icon::Upload, "导入素材", false, side)
                } else {
                    primary(ui, "导入素材", 90.)
                };
                if import.on_hover_text("导入图片、素材、旧版素材包（MDASSETS 或 ZIP）").clicked() {
                    self.target(Action::Browse(Next::Image));
                }
                let add = if narrow {
                    icon(ui, Icon::ImagePlus, "登记画布素材", false, side)
                } else {
                    ui.add_sized([88., 35.], egui::Button::new("登记素材"))
                };
                if add.clicked() {
                    self.form = Some(Form::Capture);
                }
                if !very_small
                    && icon(ui, Icon::Pin, "固定素材面板", self.prefs.palette, side).clicked()
                {
                    self.prefs.palette = !self.prefs.palette;
                    self.dirty = true;
                    if self.prefs.palette {
                        self.open = false;
                    }
                }
            });
        });
    }
    fn options_bar(&mut self, ui: &mut Ui) {
        let width = ui.available_width();
        let compact = width < 476.;
        let title = self.scope_label();
        ui.horizontal(|ui| {
            if width > 550. {
                ui.add_sized(
                    [(width - 460.).clamp(75., 250.), 30.],
                    egui::Label::new(RichText::new(&title).strong()).truncate(),
                )
                .on_hover_text(title);
            }
            if ui.selectable_label(self.many, "多选").clicked() {
                self.many = !self.many;
                if !self.many {
                    self.checked.clear();
                }
            }
            if self.many && width > 390. && ui.button("全选").clicked() {
                self.select_all();
            }
            egui::ComboBox::from_id_salt("material-sort")
                .width(85.)
                .selected_text(
                    SORTS
                        .iter()
                        .find(|(v, _)| *v == self.query.sort)
                        .map_or("排序", |(_, t)| *t),
                )
                .show_ui(ui, |ui| {
                    for (v, t) in SORTS {
                        if ui.selectable_value(&mut self.query.sort, v, t).changed() {
                            self.changed = true;
                            self.dirty = true;
                        }
                    }
                });
            if icon(
                ui,
                if self.query.reverse {
                    Icon::ArrowUp
                } else {
                    Icon::ArrowDown
                },
                "反向排序",
                self.query.reverse,
                29.,
            )
            .clicked()
            {
                self.query.reverse = !self.query.reverse;
                self.changed = true;
                self.dirty = true;
            }
            let modes = [
                (Mode::Small, Icon::LayoutGrid, "小缩略图"),
                (Mode::Grid, Icon::Grid2X2, "中缩略图"),
                (Mode::Large, Icon::Square, "大缩略图"),
                (Mode::List, Icon::List, "详细列表"),
            ];
            if !compact {
                for (mode, symbol, title) in modes {
                    if icon(ui, symbol, title, self.prefs.mode == mode, 30.).clicked() {
                        self.prefs.mode = mode;
                        self.dirty = true;
                        self.scroll_to = true;
                    }
                }
            }
            ui.menu_button("显示", |ui| {
                for (mode, _, title) in modes {
                    if ui
                        .selectable_value(&mut self.prefs.mode, mode, title)
                        .changed()
                    {
                        self.dirty = true;
                        self.scroll_to = true;
                    }
                }
                ui.separator();
                for (style, name) in [
                    (Surface::Checks, "透明网格"),
                    (Surface::Light, "浅色"),
                    (Surface::Gray, "中灰"),
                    (Surface::Dark, "深灰"),
                ] {
                    if ui
                        .selectable_value(&mut self.prefs.surface, style, name)
                        .changed()
                    {
                        self.dirty = true;
                    }
                }
                if ui.button("刷新目录").clicked() {
                    self.target(Action::Reload);
                    ui.close_menu();
                }
                if ui.button("清空使用记录").clicked() {
                    self.book.usage.clear();
                    for c in &mut self.cards {
                        c.used = 0;
                        c.count = 0;
                    }
                    self.dirty = true;
                    self.changed = true;
                    ui.close_menu();
                }
            });
        });
        if self.results.tags.is_empty() {
            return;
        }
        ui.horizontal(|ui| {
            if icon(ui, Icon::Tags, "显示全部标签", self.all_tags, 29.).clicked() {
                self.all_tags = !self.all_tags;
            }
            let mut toggled = None;
            ScrollArea::horizontal()
                .id_salt("material-tags")
                .max_width(ui.available_width())
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(self.query.tags.is_empty(), "全部")
                            .clicked()
                        {
                            self.query.tags.clear();
                            self.changed = true;
                        }
                        let limit = if self.all_tags { 300 } else { 24 };
                        for (name, n) in self.results.tags.iter().take(limit) {
                            if ui
                                .selectable_label(
                                    self.query.tags.contains(name),
                                    format!("{name}  {n}"),
                                )
                                .clicked()
                            {
                                toggled = Some(name.clone());
                            }
                        }
                    });
                });
            if let Some(tag) = toggled {
                self.toggle_tag(tag);
            }
        });
    }
    pub(super) fn toggle_tag(&mut self, tag: String) {
        if self.query.tags.contains(&tag) {
            self.query.tags.retain(|q| q != &tag);
        } else {
            self.query.tags.push(tag);
        }
        self.changed = true;
    }
    fn select_all(&mut self) {
        self.many = true;
        self.checked = self
            .results
            .list
            .iter()
            .map(|i| self.cards[*i].id().to_owned())
            .collect();
    }
    fn shortcuts(&mut self, ctx: &Context, cols: usize) {
        if self.form.is_some() {
            return;
        }
        if !self.loupe && ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            self.search_focus = true;
            return;
        }
        if ctx.wants_keyboard_input() {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::A)) {
            self.select_all();
            return;
        }
        if self.results.list.is_empty() {
            return;
        }
        if !self.loupe && self.query.scope != Scope::Trash
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete))
        {
            self.trash_action();
            return;
        }
        let count = self.results.list.len();
        let delta = ctx.input(|i| {
            [
                (Key::ArrowLeft, -1),
                (Key::ArrowRight, 1),
                (Key::ArrowUp, -(cols as i64)),
                (Key::ArrowDown, cols as i64),
                (Key::PageDown, cols as i64 * 3),
                (Key::PageUp, -(cols as i64) * 3),
                (Key::Home, -(count as i64)),
                (Key::End, count as i64),
            ]
            .into_iter()
            .find(|(key, _)| i.key_pressed(*key))
            .map(|(_, n)| n)
        });
        if let Some(step) = delta {
            self.advance(step);
        }
        if ctx.input(|i| i.key_pressed(Key::Space)) {
            self.loupe = !self.loupe;
        }
        if self.query.scope == Scope::Trash { return; }
        if ctx.input(|i| i.key_pressed(Key::F2)) {
            self.edit_selected();
        }
        if ctx.input(|i| i.key_pressed(Key::F)) {
            self.star();
        }
        if ctx.input(|i| i.key_pressed(Key::Enter)) {
            self.activate_default();
        }
    }
    pub(super) fn advance(&mut self, step: i64) {
        if self.results.list.is_empty() {
            return;
        }
        let n = self
            .results
            .list
            .iter()
            .position(|&i| self.cards[i].id() == self.prefs.selected)
            .unwrap_or(0);
        let next = (n as i64 + step).clamp(0, self.results.list.len() as i64 - 1) as usize;
        self.choose(self.cards[self.results.list[next]].id().into());
        self.scroll_to = true;
    }
    fn footer(&mut self, ui: &mut Ui) {
        let c = color(ui);
        ui.horizontal_centered(|ui| {
            if self.task.is_some() {
                ui.spinner();
                ui.label(&self.busy_label);
                if !self.purging && ui.button("取消").clicked() {
                    self.stop_work();
                }
                return;
            }
            if self.many {
                ui.strong(format!("已选 {} 项", self.checked.len()));
                if ui.button("全选").clicked() {
                    self.select_all();
                }
                self.trash_buttons(ui);
                if self.query.scope != Scope::Trash && ui.available_width() > 141. && ui.button("整理").clicked() {
                    self.edit_selected();
                }
                if ui.available_width() > 134. && ui.button("备份").clicked() {
                    self.target(Action::Export(Export::Collection));
                }
                if self.query.scope != Scope::Trash && ui.available_width() > 150. && ui.button("分层置入").clicked() {
                    self.apply_selected(false);
                }
                if ui.button("完成").clicked() {
                    self.many = false;
                    self.checked.clear();
                }
            } else {
                ui.small(format!("{} 项", self.results.list.len()));
                let available = ui.available_width();
                if available > 335. {
                    ui.add_sized(
                        [available - 285., 32.],
                        egui::Label::new(
                            RichText::new(&self.message)
                                .color(if self.error { c.accent } else { c.sub })
                                .size(12.),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&self.message);
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if self.query.scope == Scope::Trash {
                        self.trash_buttons(ui);
                        return;
                    }
                    if primary(ui, "使用素材", 90.).clicked() {
                        self.activate_default();
                    }
                    self.trash_buttons(ui);
                    if ui.available_width() > 82. && ui.button("查看原图").clicked() {
                        self.loupe = true;
                    }
                });
            }
        });
    }
    pub(super) fn browser(&mut self, ctx: &Context) {
        let screen = ctx.screen_rect().size();
        let width = (screen.x - if screen.x > 800. { 44. } else { 8. }).clamp(260., 1640.);
        let height = (screen.y - if screen.y > 580. { 42. } else { 8. }).max(240.);
        // Preserve manual choices until the device crosses a size class.
        if self.previous_width == 0. || (self.previous_width >= 1110.) != (width >= 1110.) {
            self.side = width >= 1110.;
        }
        if self.previous_width == 0. || (self.previous_width >= 925.) != (width >= 925.) {
            self.detail = width >= 925.;
        }
        self.previous_width = width;
        let c = crate::dock::chrome::Chrome::new(ctx.style().visuals.dark_mode);
        egui::Modal::new("material-browser".into())
            .frame(
                egui::Frame::new()
                    .corner_radius(13.)
                    .fill(c.sheet)
                    .stroke(Stroke::new(1., c.edge))
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ctx, |ui| {
                let size = vec2(width, height);
                ui.set_min_size(size);
                ui.set_max_size(size);
                let r = Rect::from_min_size(ui.min_rect().min, size);
                let top = r.top() + if width < 510. { 49. } else { 61. };
                let bottom = r.bottom() - 44.;
                let body = Rect::from_min_max(pos2(r.left(), top), pos2(r.right(), bottom));
                let mut head = section(
                    ui,
                    "head",
                    Rect::from_min_max(r.min, pos2(r.right(), top)).shrink2(vec2(10., 2.)),
                );
                self.header(&mut head);
                if width < 825. && self.side && self.detail {
                    self.side = false;
                }
                let nav_width = if self.side {
                    (width * 0.155).clamp(178., 236.)
                } else {
                    0.
                };
                let info_width = if self.detail {
                    (width * 0.22).clamp(290., 334.)
                } else {
                    0.
                };
                let overlay = width - nav_width - info_width < 310.;
                let mid = if overlay {
                    body
                } else {
                    Rect::from_min_max(
                        body.min + vec2(nav_width, 0.),
                        body.max - vec2(info_width, 0.),
                    )
                };
                ui.painter().rect_filled(mid, 0., c.mist);
                ui.painter()
                    .hline(r.x_range(), top, Stroke::new(1., c.edge));
                ui.painter()
                    .hline(r.x_range(), bottom, Stroke::new(1., c.edge));
                let inset = mid.shrink2(vec2(11., 7.));
                let controls = if self.results.tags.is_empty() {
                    38.
                } else {
                    72.
                };
                let bar = Rect::from_min_size(inset.min, vec2(inset.width(), controls));
                let grid = Rect::from_min_max(inset.min + vec2(0., controls), inset.max);
                if !(overlay && (self.side || self.detail)) {
                    self.options_bar(&mut section(ui, "options", bar));
                    self.grid(&mut section(ui, "grid", grid), false);
                    let (columns, _, _) = self.grid_size(grid.width());
                    self.shortcuts(ctx, columns);
                }
                if self.side && nav_width > 0. {
                    let area = if overlay {
                        body
                    } else {
                        Rect::from_min_size(body.min, vec2(nav_width, body.height()))
                    };
                    ui.painter().rect_filled(area, 0., c.sheet);
                    ui.painter()
                        .vline(area.right(), area.y_range(), Stroke::new(1., c.edge));
                    self.navigation(&mut section(ui, "nav", area.shrink(8.)));
                }
                if self.detail && info_width > 0. {
                    let area = if overlay {
                        body
                    } else {
                        Rect::from_min_max(pos2(body.right() - info_width, body.top()), body.max)
                    };
                    ui.painter().rect_filled(area, 0., c.sheet);
                    ui.painter()
                        .vline(area.left(), area.y_range(), Stroke::new(1., c.edge));
                    self.inspector(&mut section(ui, "inspector", area.shrink(10.)));
                }
                let status =
                    Rect::from_min_max(pos2(r.left() + 12., bottom), r.max - vec2(12., 0.));
                self.footer(&mut section(ui, "footer", status));
            });
    }
    pub(super) fn quick_palette(&mut self, ctx: &Context) {
        let mut visible = true;
        egui::Window::new("素材")
            .id(Id::new("material-palette"))
            .open(&mut visible)
            .default_size([310., 408.])
            .min_width(205.)
            .resizable(true)
            .show(ctx, |ui| {
                self.compact_palette(ui);
            });
        if !visible {
            self.prefs.palette = false;
            self.dirty = true;
        }
    }

    pub(crate) fn docked(&mut self,ui:&mut Ui,r:Rect){
        let mut shelf=section(ui,"library-tab",r.shrink2(vec2(6.,4.)));
        shelf.spacing_mut().item_spacing=vec2(2.,3.);
        if self.open||self.dragging.live(){
            if self.open&&shelf.button("返回停靠面板").clicked(){self.open=false;}
            if self.dragging.live(){shelf.label("拖到画布放置素材");}
            return;
        }
        egui::ScrollArea::vertical().id_salt("library-actions").auto_shrink([false,false]).show(&mut shelf,|ui|{
            self.compact_palette(ui);
        });
    }
    fn compact_palette(&mut self,ui:&mut Ui){
                ui.horizontal(|ui| {
                    let width = (ui.available_width() - 104.).max(90.);
                    self.search(ui, width);
                    if icon(ui, Icon::Maximize2, "打开素材库", false, 30.).clicked() {
                        self.open = true;
                    }
                    if icon(ui, Icon::Upload, "导入素材", false, 30.).clicked() {
                        self.target(Action::Browse(Next::Image));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    let side=((ui.available_width()+2.)/CATEGORIES.len()as f32-2.).clamp(21.,30.);
                    for (scope, title, icon_id) in CATEGORIES {
                        if icon(ui, icon_id, title, self.query.scope == scope, side).clicked() {
                            self.scope(scope);
                        }
                    }
                });
                if self.selected().is_some() {
                    ui.horizontal(|ui| {
                        if ui.button("使用").clicked() {
                            self.activate_default();
                        }
                        if ui.button("参考").clicked() {
                            self.target(Action::Pin);
                        }
                        if ui.button("原图").clicked() {
                            self.loupe = true;
                        }
                    });
                }
                self.grid(ui, true);
    }
}
