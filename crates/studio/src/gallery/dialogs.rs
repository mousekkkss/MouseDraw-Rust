use super::*;
use cards::{bytes, date};
use skin::{btn, icon, label};

pub(super) enum Dialog {
    Item(Arc<Card>),
    Stack(String),
    Name {
        title: &'static str,
        edit: String,
        action: Name,
        focus: bool,
    },
    Info(Arc<Card>),
    Move(Items),
    Sort,
    Confirm {
        title: String,
        question: String,
        job: Job,
        items: Items,
    },
    Bin,
    Projects,
    Versions(Arc<Card>),
    Organization {
        options: Vec<organization::Incoming>,
        index: usize,
    },
}
pub(super) enum Name {
    Folder,
    File(Arc<Card>),
    Stack(String),
    Group(Vec<String>, String),
}
fn menu_row(ui: &mut Ui, symbol: Icon, name: &str) -> bool {
    let c = color(ui);
    let (r, res) = ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::click());
    if res.hovered() {
        ui.painter().rect_filled(r, 3., c.hover);
    }
    glyph(
        ui,
        cell(r.left() + 10., r.center().y - 9., 18., 18.),
        symbol,
        16.,
        c.sub,
    );
    label(
        ui,
        cell(r.left() + 38., r.top(), r.width() - 45., r.height()),
        Align2::LEFT_CENTER,
        14.,
        c.text,
        name,
    );
    res.clicked()
}
fn heading(ui: &mut Ui, title: &str) -> bool {
    let c = color(ui);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 38.), Sense::hover());
    label(
        ui,
        cell(r.left() + 8., r.top(), r.width() - 53., 38.),
        Align2::LEFT_CENTER,
        17.,
        c.text,
        title,
    );
    let close = icon(
        ui,
        cell(r.right() - 35., r.top() + 2., 32., 32.),
        "关闭",
        Icon::X,
        false,
    );
    ui.separator();
    close
}
fn name_dialog(title: &'static str, edit: String, action: Name) -> Dialog {
    Dialog::Name {
        title,
        edit,
        action,
        focus: true,
    }
}

impl Gallery {
    pub(super) fn versions_dialog(&mut self, card: Option<Arc<Card>>) {
        self.history_issue.clear();
        self.versions.clear();
        self.work.tasks.history = None;
        self.work.history = None;
        self.dialog = Some(
            if let Some(card) = card
                && card.kind == Kind::Project
                && model::extension(&card.path) == "mds"
            {
                self.work.history = Some(card.clone());
                Dialog::Versions(card)
            } else {
                Dialog::Projects
            },
        );
    }
    pub(super) fn folder_dialog(&mut self) {
        self.dialog = Some(name_dialog("新建文件夹", "新建文件夹".into(), Name::Folder));
    }
    pub(super) fn stack_dialog(&mut self, paths: Vec<String>, target: String) {
        let title = format!("作品集 {}", self.state.layout.stacks.len() + 1);
        self.dialog = Some(name_dialog("新建堆叠", title, Name::Group(paths, target)));
    }
    pub(super) fn menu(&mut self, item: Arc<Card>) {
        if item.kind == Kind::Stack {
            self.stack_menu(item.key.clone());
        } else {
            self.dialog = Some(Dialog::Item(item));
        }
    }
    pub(super) fn stack_menu(&mut self, id: String) {
        self.dialog = Some(Dialog::Stack(id));
    }
    pub(super) fn ask_trash(&mut self, items: Items) {
        if items.is_empty() {
            return;
        }
        let what = if items.len() == 1 {
            format!(
                "「{}」{}",
                items[0].title,
                if items[0].kind == Kind::Folder {
                    "及其内容"
                } else {
                    ""
                }
            )
        } else {
            format!("所选 {} 个工程", items.len())
        };
        self.dialog = Some(Dialog::Confirm {
            title: "移到回收站".into(),
            question: format!("将{what}移到回收站？之后可以从这里还原。"),
            job: Job::Trash,
            items,
        });
    }
    fn release(&mut self, id: &str, keys: &[String]) {
        self.update().layout.release(id, keys);
        if self.state.layout.stack(id).is_none() {
            self.query.inside.clear();
        }
        self.reset();
    }
    pub(super) fn batch_bar(&mut self, ui: &Ui, r: Rect) {
        let tiny = r.width() < 566.;
        let selected = self.choose.keys.len();
        let count = if tiny { 36. } else { 79. };
        let tools = (if self.query.organized() { 7 } else { 6 }) as f32;
        let width = ((r.width() - count) / tools).clamp(23., 100.);
        let mut x = r.left();
        let mut action = |name: &str, icon: Icon, space: bool| {
            if space {
                label(
                    ui,
                    cell(x, r.top(), count, r.height()),
                    Align2::CENTER_CENTER,
                    12.,
                    color(ui).sub,
                    &if tiny {
                        format!("{selected}")
                    } else {
                        format!("已选 {selected}")
                    },
                );
                x += count;
            }
            let rect = cell(x, r.center().y - 16., width - 2., 32.);
            x += width;
            btn(
                ui,
                rect,
                name,
                icon,
                if width > name.chars().count() as f32 * 13. + 24. {
                    name
                } else {
                    ""
                },
                false,
                false,
            )
            .clicked()
        };
        if action("完成", Icon::X, false) {
            self.choose.keys.clear();
            self.choose.multi = false;
        }
        let all = self.choose.keys.len() == self.page.eligible;
        if action(if all { "取消全选" } else { "全选" }, Icon::Check, false) {
            if all {
                self.choose.keys.clear();
            } else {
                self.select_all();
            }
        }
        let organized = self.query.organized();
        if organized {
            if self.query.inside.is_empty() {
                if action("堆叠", Icon::Layers, true) {
                    let items = self.picked();
                    if items.len() >= 2 {
                        self.stack_dialog(
                            items.iter().skip(1).map(|c| c.key.clone()).collect(),
                            items[0].key.clone(),
                        );
                    } else {
                        self.notice("请至少选择两个工程");
                    }
                }
            } else if action("移出堆叠", Icon::FolderMinus, true) && selected > 0 {
                let keys = self.choose.keys.iter().cloned().collect::<Vec<_>>();
                self.release(&self.query.inside.clone(), &keys);
            }
        }
        if action("移动到", Icon::FolderInput, !organized) && selected > 0 {
            self.dialog = Some(Dialog::Move(self.picked()));
        }
        if action("复制", Icon::Copy, false) && selected > 0 {
            self.work.operation = Some((Job::Copy, self.picked()));
        }
        if action("导出原件", Icon::Download, false) && selected > 0 {
            self.export = Some((self.picked(), true));
        }
        if action("移到回收站", Icon::Trash2, false) && selected > 0 {
            self.ask_trash(self.picked());
        }
    }
    fn item_menu(&mut self, ui: &mut Ui, c: &Arc<Card>) -> bool {
        let mut done = heading(ui, &c.title);
        if c.previewable() && menu_row(ui, Icon::Scan, "快速预览") {
            self.preview = Some(input::Look::default());
            done = true;
        }
        if matches!(c.kind, Kind::Study(_)) {
            if menu_row(ui, Icon::PanelTopOpen, "打开练习图") {
                self.open_card(c.clone());
                done = true;
            }
            return done;
        }
        if c.kind != Kind::Folder && menu_row(ui, Icon::FolderOpen, "打开所在文件夹") {
            self.folder(model::parent(&c.path).into());
            done = true;
        }
        if c.kind == Kind::Project
            && model::extension(&c.path) == "mds"
            && menu_row(ui, Icon::History, "历史版本…")
        {
            self.versions_dialog(Some(c.clone()));
            done = true;
        }
        if !self.query.inside.is_empty() && menu_row(ui, Icon::FolderMinus, "移出堆叠") {
            self.release(&self.query.inside.clone(), std::slice::from_ref(&c.key));
            done = true;
        }
        if menu_row(
            ui,
            Icon::Star,
            if self.state.stars.contains(&c.key) {
                "取消收藏"
            } else {
                "收藏"
            },
        ) {
            self.star(c);
            done = true;
        }
        if menu_row(ui, Icon::Pencil, "重命名") {
            self.dialog = Some(name_dialog(
                "重命名",
                c.title.clone(),
                Name::File(c.clone()),
            ));
            done = true;
        }
        if menu_row(ui, Icon::FolderInput, "移动到…") {
            self.dialog = Some(Dialog::Move(vec![c.clone()]));
            done = true;
        }
        if c.kind != Kind::Folder {
            if menu_row(ui, Icon::Copy, "创建副本") {
                self.work.operation = Some((Job::Copy, vec![c.clone()]));
                done = true;
            }
            if menu_row(ui, Icon::Download, "导出原文件") {
                self.export = Some((vec![c.clone()], false));
                done = true;
            }
        }
        if menu_row(ui, Icon::Info, "详细信息") {
            self.dialog = Some(Dialog::Info(c.clone()));
            done = true;
        }
        ui.separator();
        if menu_row(ui, Icon::Trash2, "移到回收站") {
            self.ask_trash(vec![c.clone()]);
            done = true;
        }
        done
    }

    fn look(&mut self, ui: &mut Ui, size: Vec2) {
        let Some(card) = self.current() else {
            self.preview = None;
            return;
        };
        let c = color(ui);
        let w = size.x;
        let h = size.y;
        ui.set_width(w);
        let (r, _) = ui.allocate_exact_size(size, Sense::hover());
        let controls = cell(r.left(), r.bottom() - 50., w, 50.);
        let surface = cell(r.left(), r.top() + 48., w, (h - 98.).max(1.));
        self.gesture.area = surface;
        label(
            ui,
            cell(r.left() + 8., r.top(), w - 139., 48.),
            Align2::LEFT_CENTER,
            16.,
            c.text,
            &card.title,
        );
        if btn(
            ui,
            cell(r.right() - 127., r.top() + 5., 84., 36.),
            "打开预览工程",
            Icon::PanelTopOpen,
            "打开",
            true,
            false,
        )
        .clicked()
        {
            self.open_card(card);
            return;
        }
        if icon(
            ui,
            cell(r.right() - 41., r.top() + 5., 36., 36.),
            "关闭预览",
            Icon::X,
            false,
        ) {
            self.preview = None;
            return;
        }
        let mut pose = self.preview.take().unwrap_or_default();
        let thumb = self.cache.get(ui, &card, 1920);
        let base = thumb.as_ref().map(|t| cards::fitted(surface, &t.texture));
        if let Some(base) = base {
            pose.fit(surface, base.size());
        }
        let response = ui.interact(
            surface,
            ui.id().with("preview-surface"),
            Sense::click_and_drag(),
        );
        let cursor = response
            .interact_pointer_pos()
            .or_else(|| response.hover_pos())
            .unwrap_or(surface.center());
        if response.hovered() {
            let delta = ui.input_mut(|i| {
                let y = i.raw_scroll_delta.y.clamp(-180., 180.);
                i.raw_scroll_delta = Vec2::ZERO;
                i.smooth_scroll_delta = Vec2::ZERO;
                y
            });
            if delta != 0. {
                pose.adjust(surface, cursor, (delta * 0.002).exp(), Vec2::ZERO);
            }
        }
        if crate::widgets::double(&response) {
            if pose.zoom > 1. {
                pose = input::Look::default();
            } else {
                pose.adjust(surface, cursor, 2., Vec2::ZERO);
            }
        }
        ui.painter()
            .rect_filled(surface, 2., C::from_rgb(25, 25, 27));
        let old = ui.clip_rect();
        ui.set_clip_rect(old.intersect(surface));
        if let (Some(t), Some(base)) = (&thumb, base) {
            let area = Rect::from_center_size(base.center() + pose.shift, base.size() * pose.zoom);
            cards::image(ui, area, t, false, 1.);
        }
        if let Some(reason) = self.cache.failure(&card, 1920) {
            let height = surface.height().min(52.);
            let y = if thumb.is_some() {
                surface.bottom() - height
            } else {
                surface.center().y - height * 0.5
            };
            let row = cell(surface.left(), y, surface.width(), height);
            ui.painter().rect_filled(row, 0., C::from_black_alpha(168));
            let button = cell(row.right() - 81., row.center().y - 16., 73., 32.);
            let message = if thumb.is_some() {
                format!("正在显示封面　{reason}")
            } else {
                reason.to_owned()
            };
            label(
                ui,
                cell(row.left() + 8., row.top(), row.width() - 96., height),
                Align2::CENTER_CENTER,
                14.,
                C::LIGHT_GRAY,
                &message,
            );
            if card.previewable() && skin::text_button(ui, button, "重新读取预览", "重试", true)
            {
                self.refresh();
            }
        } else if thumb.is_none() {
            label(
                ui,
                surface,
                Align2::CENTER_CENTER,
                14.,
                C::LIGHT_GRAY,
                "正在读取预览…",
            );
        }
        ui.set_clip_rect(old);
        let y = controls.center().y;
        let side = if w < 380. { 30. } else { 36. };
        let x = controls.left() + 1.;
        let item = |x: f32| cell(x, y - side / 2., side, side);
        let previous = icon(ui, item(x), "上一幅", Icon::ChevronLeft, false);
        label(
            ui,
            cell(x + side, y - 14., 70., 28.),
            Align2::CENTER_CENTER,
            13.,
            c.text,
            &format!("{} / {}", self.choose.focus + 1, self.page.items.len()),
        );
        let next = icon(
            ui,
            item(x + side + 70.),
            "下一幅",
            Icon::ChevronRight,
            false,
        );
        let x = x + side * 2. + 76.;
        if icon(ui, item(x), "缩小预览", Icon::Minus, false) {
            pose.adjust(surface, surface.center(), 0.8, Vec2::ZERO);
        }
        if skin::text_button(
            ui,
            cell(x + side, y - 16., 61., 32.),
            "复位",
            &format!("{:.0}%", pose.zoom * 100.),
            false,
        ) {
            pose = input::Look::default();
        }
        if icon(ui, item(x + side + 61.), "放大预览", Icon::Plus, false) {
            pose.adjust(surface, surface.center(), 1.25, Vec2::ZERO);
        }
        if w > x - r.left() + side * 3. + 63.
            && icon(
                ui,
                item(x + side * 2. + 61.),
                "适合窗口",
                Icon::Maximize,
                false,
            )
        {
            pose = input::Look::default();
        }
        if let Some(t) = thumb
            && w > 548.
        {
            let [width, height] = t.texture.size();
            label(
                ui,
                cell(r.right() - 190., y - 13., 181., 26.),
                Align2::RIGHT_CENTER,
                12.,
                c.sub,
                &format!("预览　{width} × {height}"),
            );
        }
        if let Some(base) = base {
            pose.fit(surface, base.size());
        }
        self.preview = Some(pose);
        if previous {
            self.preview_step(-1);
        } else if next {
            self.preview_step(1);
        }
    }
    pub(super) fn dialogs(&mut self, ctx: &Context, desk: &mut Desk) {
        let size = ctx.screen_rect().size();
        if self.work.busy() {
            egui::Modal::new("gallery-working".into()).show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    if let Some(p) = &self.work.progress {
                        ui.label(p.status());
                    } else if self.work.tasks.study.is_some() || self.work.study.is_some() {
                        ui.label("正在打开练习图…");
                    } else {
                        ui.label("正在整理工程…");
                    }
                    if ui.button("取消").clicked() {
                        self.cancel_job();
                    }
                });
            });
        } else if self.preview.is_some() {
            egui::Modal::new("gallery-look".into()).show(ctx, |ui| {
                self.look(ui, vec2((size.x - 48.).max(200.), (size.y - 54.).max(175.)));
            });
        } else if let Some(mut dialog) = self.dialog.take() {
            let mut close = false;
            let wide = matches!(
                &dialog,
                Dialog::Move(_)
                    | Dialog::Versions(_)
                    | Dialog::Projects
                    | Dialog::Bin
                    | Dialog::Info(_)
            );
            let response = egui::Modal::new("gallery-action".into()).show(ctx, |ui| {
                ui.set_width((size.x - 48.).clamp(185., if wide { 482. } else { 334. }));
                ui.spacing_mut().item_spacing.y = 4.;
                egui::ScrollArea::vertical()
                    .id_salt("gallery-modal-body")
                    .max_height((size.y - 55.).max(140.))
                    .show(ui, |ui| {
                        close = self.dialog_contents(ui, &mut dialog, desk);
                    });
            });
            if !close && self.dialog.is_none() && !response.should_close() {
                self.dialog = Some(dialog);
            }
        }
    }
    fn dialog_contents(&mut self, ui: &mut Ui, dialog: &mut Dialog, desk: &mut Desk) -> bool {
        let mut done;
        match dialog {
            Dialog::Item(card) => done = self.item_menu(ui, card),
            Dialog::Stack(id) => {
                let Some(stack) = self.state.layout.stack(id) else {
                    return true;
                };
                let title = stack.title.clone();
                done = heading(ui, &title);
                if self.query.inside.is_empty() && menu_row(ui, Icon::Layers, "展开堆叠") {
                    self.query.inside = id.clone();
                    self.reset();
                    done = true;
                }
                if menu_row(ui, Icon::Pencil, "重命名堆叠") {
                    self.dialog = Some(name_dialog("重命名堆叠", title, Name::Stack(id.clone())));
                    done = true;
                }
                if menu_row(ui, Icon::FolderMinus, "解散堆叠") {
                    self.release(id, &[]);
                    done = true;
                }
            }
            Dialog::Info(card) => {
                done = heading(ui, "详细信息");
                ui.label(&card.title);
                ui.label(format!("位置　/{}", card.path));
                ui.label(format!("类型　{}", card.label()));
                if card.bytes > 0 {
                    ui.label(format!("大小　{}", bytes(card.bytes)));
                }
                ui.label(format!("修改时间　{} UTC", date(card.time)));
                if let Some(t) = self.cache.get(ui, card, 320) {
                    let d = t.info;
                    ui.label(format!("尺寸　{} × {} px", d.width, d.height));
                    if d.dpi > 0. {
                        ui.label(format!("分辨率　{} DPI", d.dpi));
                    }
                    if d.layers > 0 {
                        ui.label(format!("图层　{}", d.layers));
                    }
                }
                ui.add_space(7.);
            }
            Dialog::Name {
                title,
                edit,
                action,
                focus,
            } => {
                done = heading(ui, title);
                ui.label(match action {
                    Name::Group(..) | Name::Stack(_) => "仅在本机整理，不改变工程文件的位置。",
                    Name::Folder => "新文件夹将保存在当前目录。",
                    Name::File(_) => "保留原文件类型，同名时停止操作。",
                });
                let field = ui.add(
                    egui::TextEdit::singleline(edit)
                        .char_limit(150)
                        .desired_width(ui.available_width()),
                );
                if std::mem::take(focus) {
                    field.request_focus();
                }
                let confirm = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                ui.add_space(8.);
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() {
                        done = true;
                    }
                    if (ui
                        .add_enabled(!edit.trim().is_empty(), egui::Button::new("确定"))
                        .clicked()
                        || confirm)
                        && !edit.trim().is_empty()
                    {
                        let mut name = edit.trim().to_owned();
                        match action {
                            Name::Folder => {
                                self.work.operation = Some((
                                    Job::Folder {
                                        parent: self.query.folder.clone(),
                                        name,
                                    },
                                    vec![],
                                ));
                                self.switch(Mode::Folder);
                            }
                            Name::File(card) => {
                                let suffix = model::extension(&card.path);
                                if card.kind != Kind::Folder && model::extension(&name) != suffix {
                                    name.push('.');
                                    name.push_str(&suffix);
                                }
                                self.work.operation = Some((Job::Rename(name), vec![card.clone()]));
                            }
                            Name::Group(paths, target) => {
                                self.move_cards(paths, target, Place::Stack, &name)
                            }
                            Name::Stack(id) => {
                                if let Err(e) = self.update().layout.rename(id, &name) {
                                    self.notice(e);
                                }
                                self.filter();
                            }
                        }
                        done = true;
                    }
                });
            }
            Dialog::Sort => {
                done = heading(ui, "排序方式");
                for (sort, name) in [
                    (Sort::Manual, "自定义顺序"),
                    (Sort::Time, "修改时间"),
                    (Sort::Name, "名称"),
                    (Sort::Size, "大小"),
                    (Sort::Kind, "类型"),
                ] {
                    if sort == Sort::Manual && !self.query.organized() {
                        continue;
                    }
                    let active = sort == self.state.sort;
                    let arrow = if !active || sort == Sort::Manual {
                        ""
                    } else if self.state.asc {
                        " ↑"
                    } else {
                        " ↓"
                    };
                    if menu_row(
                        ui,
                        if active {
                            Icon::Check
                        } else {
                            Icon::ArrowDownWideNarrow
                        },
                        &format!("{name}{arrow}"),
                    ) {
                        self.sort(sort);
                        done = true;
                    }
                }
                ui.separator();
                if desk.android && menu_row(ui, Icon::History, "从旧版恢复工程副本…") {
                    desk.browse_legacy_android();
                    done=true;
                }
                if menu_row(ui, Icon::Upload, "导入旧版整理记录…") {
                    self.work.choose_organization = true;
                    desk.requests.push(Request::Open);
                    done = true;
                }
            }
            Dialog::Organization { options, index } => {
                done = heading(ui, "导入旧版整理记录");
                if options.is_empty() {
                    return true;
                }
                if options.len() > 1 {
                    egui::ComboBox::from_id_salt("library-import-owner")
                        .selected_text(&options[*index].name)
                        .show_ui(ui, |ui| {
                            for (i, record) in options.iter().enumerate() {
                                ui.selectable_value(index, i, &record.name);
                            }
                        });
                }
                ui.label(options[*index].description());
                ui.label("将替换当前库的堆叠和排序，以及导出文件中包含的收藏、最近记录和视图。不会移动工程原件。");
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() {
                        done = true;
                    }
                    if ui.button("应用整理记录").clicked() {
                        self.apply_layout(options.remove(*index));
                        done = true;
                    }
                });
            }
            Dialog::Confirm {
                title,
                question,
                job,
                items,
            } => {
                done = heading(ui, title);
                ui.label(question.as_str());
                ui.add_space(11.);
                ui.horizontal(|ui| {
                    if ui.button("取消").clicked() {
                        done = true;
                    }
                    if ui.button(title.as_str()).clicked() {
                        self.work.operation = Some((job.clone(), items.clone()));
                        done = true;
                    }
                });
            }
            Dialog::Move(items) => {
                done = heading(ui, "移动到");
                egui::ScrollArea::vertical().max_height(335.).show_rows(
                    ui,
                    34.,
                    self.folders.len() + 1,
                    |ui, range| {
                        for i in range {
                            let path = if i == 0 {
                                ""
                            } else {
                                self.folders[i - 1].path.as_str()
                            };
                            let title = if path.is_empty() { "根目录" } else { path };
                            if menu_row(ui, Icon::Folder, title) {
                                self.dialog = Some(Dialog::Confirm {
                                    title: "移动".into(),
                                    question: format!(
                                        "将 {} 项移至「{title}」？重名文件将自动编号。",
                                        items.len()
                                    ),
                                    items: items.clone(),
                                    job: Job::Move(path.to_owned()),
                                });
                                done = true;
                            }
                        }
                    },
                );
            }
            Dialog::Bin => {
                done = heading(ui, "回收站");
                let bank = self.bank.clone();
                if bank.bin.is_empty() {
                    ui.label("回收站是空的");
                }
                egui::ScrollArea::vertical().max_height(370.).show_rows(
                    ui,
                    49.,
                    bank.bin.len(),
                    |ui, range| {
                        for i in range {
                            let c = bank.bin[i].clone();
                            let (r, _) = ui.allocate_exact_size(
                                vec2(ui.available_width(), 49.),
                                Sense::hover(),
                            );
                            let tone = color(ui);
                            label(
                                ui,
                                cell(r.left(), r.top(), r.width() - 80., 25.),
                                Align2::LEFT_CENTER,
                                14.,
                                tone.text,
                                &c.path,
                            );
                            label(
                                ui,
                                cell(r.left(), r.top() + 23., r.width() - 80., 20.),
                                Align2::LEFT_CENTER,
                                12.,
                                tone.sub,
                                &date(c.time),
                            );
                            if btn(
                                ui,
                                cell(r.right() - 73., r.center().y - 16., 73., 32.),
                                &format!("还原{i}"),
                                Icon::Undo2,
                                "还原",
                                false,
                                false,
                            )
                            .clicked()
                            {
                                self.work.operation = Some((Job::Restore, vec![c]));
                                done = true;
                            }
                        }
                    },
                );
            }
            Dialog::Projects => {
                done = heading(ui, "历史版本");
                if self.projects.is_empty() {
                    ui.label("保存在工程库中的 MDS 文件会显示在这里。");
                }
                egui::ScrollArea::vertical().max_height(340.).show_rows(
                    ui,
                    34.,
                    self.projects.len(),
                    |ui, range| {
                        for i in range {
                            let entry = self.projects[i].clone();
                            if menu_row(ui, Icon::History, &entry.path) {
                                self.versions_dialog(Some(entry));
                                done = true;
                            }
                        }
                    },
                );
            }
            Dialog::Versions(card) => {
                done = heading(ui, "历史版本");
                if menu_row(ui, Icon::ArrowLeft, "返回工程列表") {
                    self.versions_dialog(None);
                    return true;
                }
                ui.label(&card.title);
                if self.work.tasks.history.is_some() || self.work.history.is_some() {
                    ui.spinner();
                } else if !self.history_issue.is_empty() {
                    ui.label(&self.history_issue);
                } else if self.versions.is_empty() {
                    ui.label("没有可用的 MDS 2 历史版本");
                }
                egui::ScrollArea::vertical().max_height(320.).show_rows(
                    ui,
                    34.,
                    self.versions.len(),
                    |ui, range| {
                        for i in range {
                            let row = self.versions[i];
                            if menu_row(
                                ui,
                                Icon::History,
                                &format!(
                                    "第 {} 版　{}　打开副本",
                                    row.generation,
                                    date(row.unix_ms)
                                ),
                            ) {
                                desk.open_gallery_version(
                                    self.root.join(&card.path),
                                    row.generation,
                                );
                                done = true;
                            }
                        }
                    },
                );
            }
        }
        done
    }
}
