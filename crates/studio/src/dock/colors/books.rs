use super::exchange::Format;
use super::library::{Book, Chip, Kind, MAX_SET};
use super::*;

enum Edit {
    Add(Book),
    Rename(usize, String),
    Remove(usize),
    Chip {
        book: usize,
        at: usize,
        destination: usize,
        value: Chip,
        path: String,
    },
}
#[derive(Default)]
pub(super) struct Editor {
    edit: Option<Edit>,
    pub manage: bool,
}
impl Editor {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
    pub fn editing(&self) -> bool {
        self.edit.is_some()
    }
}

impl Colors {
    pub(super) fn activate_book(&mut self, index: Option<usize>, custom: bool) {
        if index != self.library.data.active && !self.library.loading {
            self.library.mutable().active = index;
        }
        self.books.reset();
        self.panel.manage = false;
        self.custom_only = custom;
    }
    pub(super) fn active_title(&self) -> &str {
        self.library.current().map_or(
            if self.custom_only {
                "自定义色板"
            } else {
                "本机色板"
            },
            |b| b.name.as_str(),
        )
    }
    pub(super) fn add_current(&mut self, desk: &mut Desk, custom: &mut Vec<Rgb>) {
        if self.books.editing() {
            desk.message = "请先保存或取消色板编辑".into();
            return;
        }
        let value = self.get(desk);
        if self.library.current().is_some() {
            if let Err(e) = self.library.mutable().push(value, false) {
                desk.message = e.clone();
                self.transfer.status = e;
            }
        } else {
            if !custom.contains(&value) && custom.len() >= 512 {
                desk.message = "自定义色板已满，请新建命名色板".into();
                return;
            }
            custom.retain(|c| *c != value);
            custom.insert(0, value);
        }
    }
    pub(super) fn write_current(&mut self, desk: &mut Desk, index: usize) {
        let value = self.get(desk);
        if let Some(chip) = self.library.colors().and_then(|v| v.get_mut(index)) {
            chip.rgb = value;
            chip.native = None;
            chip.transparent = false;
        }
    }
    pub(super) fn choose_chip(&self, desk: &mut Desk, rgb: Rgb, transparent: bool) {
        self.set(desk, rgb);
        if transparent && !self.background && !desk.editor.doc().edit_mask {
            desk.select_tool(mousedraw_canvas::Tool::Brush);
            desk.shell.transparent = true;
        }
    }

    pub(super) fn new_book(&mut self, name: &str, values: &[Rgb], desk: &mut Desk) {
        let mut unique = std::collections::HashSet::new();
        let values: Vec<_> = values
            .iter()
            .copied()
            .filter(|c| unique.insert(*c))
            .collect();
        if values.len() > MAX_SET {
            desk.message = "不同颜色超过 2048 个，请降低网格密度".into();
            return;
        }
        self.books.edit = Some(Edit::Add(Book::plain(name, &values)));
        self.page(375);
    }

    pub(super) fn desktop_books(&mut self, ui: &mut Ui, desk: &mut Desk, choice: egui::Response) {
        popup(ui, "all-palettes", &choice, |ui| {
            if command(ui, "本机色板", true) {
                self.activate_book(None, false);
            }
            if command(ui, "自定义色板", true) {
                self.activate_book(None, true);
            }
            if !self.library.data.sets.is_empty() {
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height(240.)
                    .id_salt("named-desktop")
                    .show(ui, |ui| {
                        for i in 0..self.library.data.sets.len() {
                            let book = &self.library.data.sets[i];
                            if command(ui, &book.name, true) {
                                self.activate_book(Some(i), false);
                            }
                        }
                    });
            }
            ui.separator();
            if command(ui, "管理、导入与导出…", true) {
                self.page(375);
                desk.shell.foreground = Some(!self.background);
                desk.shell.palette = true;
            }
        });
    }

    pub(super) fn book_tools(&mut self, ui: &mut Ui, desk: &mut Desk, custom: &mut Vec<Rgb>) {
        if let Some(problem) = &self.library.read_error {
            ui.colored_label(ui.visuals().warn_fg_color, problem.as_str());
        }
        if let Some(mut edit) = self.books.edit.take() {
            if !self.transfer.status.is_empty() {
                ui.small(&self.transfer.status);
            }
            if !self.edit_book(&mut edit, ui) {
                self.books.edit = Some(edit);
            }
            return;
        }
        let count = self
            .library
            .current()
            .map_or(custom.len(), |b| b.colors.len());
        let active = self.library.data.active;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 30.;
            egui::ComboBox::from_id_salt("local-book")
                .width((ui.available_width() - 143.).clamp(100., 275.))
                .selected_text(format!("{} · {count}", self.active_title()))
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(active.is_none() && !self.custom_only, "本机色板")
                        .clicked()
                    {
                        self.activate_book(None, false);
                    }
                    if ui
                        .selectable_label(active.is_none() && self.custom_only, "自定义色板")
                        .clicked()
                    {
                        self.activate_book(None, true);
                    }
                    for i in 0..self.library.data.sets.len() {
                        let item = &self.library.data.sets[i];
                        if ui
                            .selectable_label(
                                active == Some(i),
                                format!("{} · {}", item.name, item.colors.len()),
                            )
                            .clicked()
                        {
                            self.activate_book(Some(i), false);
                        }
                    }
                });
            if ui.button("＋ 当前色").clicked() {
                self.add_current(desk, custom);
            }
            if ui.selectable_label(self.books.manage, "管理").clicked() {
                self.books.manage = !self.books.manage;
            }
        });
        if self.library.loading {
            ui.label("正在读取本机色板…");
            return;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().interact_size.y = 28.;
            if ui.button("新建").clicked() {
                self.new_book("新色板", &[], desk);
            }
            if ui
                .add_enabled(!self.busy(), egui::Button::new("导入"))
                .clicked()
            {
                self.request_import(desk);
            }
            egui::ComboBox::from_id_salt("color-format")
                .width(96.)
                .selected_text(self.transfer.format.label())
                .show_ui(ui, |ui| {
                    for format in Format::ALL {
                        ui.selectable_value(&mut self.transfer.format, format, format.label())
                            .on_hover_text(format.detail());
                    }
                });
            let export = ui
                .add_enabled(!self.busy() && count > 0, egui::Button::new("导出"))
                .on_hover_text(self.transfer.format.detail());
            if export.clicked() {
                self.request_export(desk, custom);
            }
        });
        if self.books.manage {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().interact_size.y = 28.;
                if ui.button("复制为新色板").clicked() {
                    let mut copy = self
                        .library
                        .current()
                        .cloned()
                        .unwrap_or_else(|| Book::plain("自定义色板", custom));
                    copy.name = format!("{} 副本", copy.name.chars().take(90).collect::<String>());
                    self.books.edit = Some(Edit::Add(copy));
                }
                if let Some(i) = self.library.data.active {
                    if ui.button("重命名").clicked() {
                        self.books.edit =
                            Some(Edit::Rename(i, self.library.data.sets[i].name.clone()));
                    }
                    if ui.button("删除这本").clicked() {
                        self.books.edit = Some(Edit::Remove(i));
                    }
                    let mut auto = self.library.data.automatic;
                    if ui.checkbox(&mut auto, "自动加入取色").changed() {
                        self.library.mutable().automatic = auto;
                    }
                }
            });
            ui.small(format!(
                "{} / 48 本 · {} / 8192 色 · 点按色块编辑",
                self.library.data.sets.len(),
                self.library.data.total()
            ));
        }
        if !self.transfer.status.is_empty() {
            ui.small(&self.transfer.status);
        }
    }

    fn edit_book(&mut self, edit: &mut Edit, ui: &mut Ui) -> bool {
        let mut accept = false;
        let mut cancel = false;
        let mut remove = None;
        ui.separator();
        match edit {
            Edit::Add(book) => {
                ui.label(format!("新色板 · {} 色", book.colors.len()));
                ui.add(
                    egui::TextEdit::singleline(&mut book.name)
                        .char_limit(96)
                        .hint_text("色板名称"),
                );
            }
            Edit::Rename(_, title) => {
                ui.add(
                    egui::TextEdit::singleline(title)
                        .char_limit(96)
                        .hint_text("色板名称"),
                );
            }
            Edit::Remove(i) => {
                let Some(book) = self.library.data.sets.get(*i) else {
                    return true;
                };
                ui.label(format!(
                    "删除「{}」和其中的 {} 个颜色？",
                    book.name,
                    book.colors.len()
                ));
            }
            Edit::Chip {
                book,
                at,
                destination,
                value,
                path,
            } => {
                let Some(source) = self.library.data.sets.get(*book) else {
                    return true;
                };
                if *at >= source.colors.len() {
                    return true;
                }
                let n = source.colors.len();
                ui.horizontal_wrapped(|ui| {
                    let (chip, _) = ui.allocate_exact_size(vec2(26., 26.), Sense::hover());
                    ui.painter().rect_filled(chip, 4., color(value.rgb));
                    ui.label(hex(value.rgb));
                    for kind in [Kind::Normal, Kind::Spot, Kind::Global] {
                        ui.selectable_value(&mut value.kind, kind, kind.name());
                    }
                });
                ui.add(
                    egui::TextEdit::singleline(&mut value.name)
                        .char_limit(96)
                        .hint_text("颜色名称"),
                );
                ui.add(
                    egui::TextEdit::singleline(path)
                        .char_limit(284)
                        .hint_text("分组路径，如 风景 / 远山"),
                );
                ui.horizontal_wrapped(|ui| {
                    ui.checkbox(&mut value.transparent, "透明索引");
                    if ui
                        .add_enabled(*destination > 0, egui::Button::new("前移"))
                        .clicked()
                    {
                        *destination -= 1;
                    }
                    if ui
                        .add_enabled(*destination + 1 < n, egui::Button::new("后移"))
                        .clicked()
                    {
                        *destination += 1;
                    }
                    ui.label(format!("{} / {n}", *destination + 1));
                    if ui.button("移除").clicked() {
                        remove = Some(*at);
                    }
                });
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(if matches!(edit, Edit::Remove(_)) {
                    "确认删除"
                } else {
                    "保存"
                })
                .clicked()
            {
                accept = true;
            }
            if ui.button("取消").clicked() {
                cancel = true;
            }
        });
        ui.separator();
        if cancel {
            return true;
        }
        if let Some(i) = remove {
            if let Some(list) = self.library.colors() {
                list.remove(i);
            }
            return true;
        }
        if !accept {
            return false;
        }
        let result: library::Result<()> = match edit {
            Edit::Add(book) => self.library.append(book.clone()),
            Edit::Rename(i, title) => {
                let name = title.trim().to_owned();
                if name.is_empty()
                    || name.chars().any(char::is_control)
                    || self
                        .library
                        .data
                        .sets
                        .iter()
                        .enumerate()
                        .any(|(n, b)| n != *i && b.name == name)
                {
                    Err("色板名称为空、无效或与已有名称重复".into())
                } else {
                    self.library.mutable().sets[*i].name = name;
                    Ok(())
                }
            }
            Edit::Remove(i) => {
                let data = self.library.mutable();
                data.sets.remove(*i);
                data.active = if data.sets.is_empty() {
                    None
                } else {
                    Some((*i).min(data.sets.len() - 1))
                };
                Ok(())
            }
            Edit::Chip {
                book,
                at,
                destination,
                value,
                path,
            } => {
                if *path != value.groups.join(" / ") {
                    value.groups = path
                        .split(" / ")
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .map(str::to_owned)
                        .collect();
                }
                value.validate().map(|()| {
                    let chips = &mut self.library.mutable().sets[*book].colors;
                    chips.remove(*at);
                    chips.insert(*destination, value.clone());
                })
            }
        };
        match result {
            Ok(()) => {
                self.transfer.status.clear();
                true
            }
            Err(e) => {
                self.transfer.status = e;
                false
            }
        }
    }
    pub(super) fn edit_chip(&mut self, i: usize) {
        if let Some(book) = self.library.data.active
            && let Some(value) = self.library.data.sets[book].colors.get(i)
        {
            self.books.edit = Some(Edit::Chip {
                book,
                at: i,
                destination: i,
                value: value.clone(),
                path: value.groups.join(" / "),
            });
        }
    }
    pub(super) fn auto_color(&mut self, color: Rgb) {
        if self.books.editing() {
            return;
        }
        if self.library.data.automatic
            && let Some(set) = self.library.current()
            && !set.colors.iter().any(|c| c.rgb == color)
        {
            if let Err(e) = self.library.mutable().push(color, true) {
                self.transfer.status = e;
            }
        }
    }
}
