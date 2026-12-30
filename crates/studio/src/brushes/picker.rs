use super::*;
use crate::{
    dock::chrome::{cell, glyph, label, section},
    widgets::{color, icon},
};
use egui::{Align2, FontId, Rect, ScrollArea, Stroke, StrokeKind};
use lucide_icons::Icon;
mod binding;
pub(super) use binding::{Binding, inherit_tool_metadata};

struct ShelfMode<'a> {
    android: bool,
    side_pin: Option<bool>,
    flash: &'a mut bool,
}

// Keep only a widget ID in transient UI memory. All text comes from the
// selected local preset, never from preferences or the previous tool.
fn notice_group(text: &str) -> &'static str {
    if text.starts_with("已跳过 ") { "同一文件的其他条目" }
    else if text.contains("曲线") { "曲线" }
    else if text.contains("纹理") || text.contains("纸纹") { "纸纹" }
    else if text.contains("笔尖") { "笔尖" }
    else if text.contains("湿混色") { "混色" }
    else { "导入说明" }
}

fn notice_button(ui: &mut Ui, summary: &str, open: bool, android: bool) -> egui::Response {
    let title = if open { "‹  返回笔刷".to_owned() }
        else if summary.is_empty() { "手选本机笔尖或纸纹  ›".to_owned() }
        else { format!("兼容说明  ›   {summary}") };
    let text = RichText::new(title).size(12.).color(color(ui).accent);
    ui.add_sized(
        [ui.available_width(), if android { 36. } else { 28. }],
        egui::Button::new(text).truncate(),
    )
}

fn safe_name(title: &str, ext: &str) -> String {
    let stem: String = title
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | ' '))
        .take(64)
        .collect();
    let stem = stem.trim();
    format!(
        "{}.{}",
        if stem.is_empty() { "MouseDraw" } else { stem },
        ext
    )
}
impl Catalogue {
    fn notices(&self, i: usize) -> &[String] {
        self.items.iter().find(|p| p.key == self.choices.active[i])
            .map_or(&[], |p| p.preset.warnings.as_slice())
    }

    // choose() also mirrors the old selection's notices into the shared
    // status label. Keep actual progress/errors but never show that mirror
    // as a warning for a different tool.
    fn job_status(&self) -> &str {
        if self.status.is_empty() { return ""; }
        let (prefix, detail) = self.status.split_once("   ")
            .filter(|(label, _)| label.starts_with("已载入 ") && label.ends_with(" 支笔刷"))
            .unwrap_or(("", &self.status));
        if detail.is_empty() || self.items.iter().any(|p| {
            let notes = &p.preset.warnings;
            notes.first().is_some_and(|first| detail.starts_with(first.as_str()))
                && notes.iter().map(String::as_str).eq(detail.split(" · "))
        }) { prefix } else { &self.status }
    }

    fn notice_list(&mut self, ui: &mut Ui, i: usize, area: Rect, key: egui::Id, brush: &Brush) {
        let mut panel = section(ui, "brush-compatibility", area);
        ScrollArea::vertical().id_salt(key).auto_shrink([false, false]).show(&mut panel, |ui| {
            ui.add(egui::Label::new(RichText::new(&self.title[i]).strong()).wrap());
            let status = self.job_status();
            if !status.is_empty() {
                ui.add(egui::Label::new(status).wrap());
            }
            if !self.notices(i).is_empty() {
                ui.small("以下说明来自导入时的检查。");
            }
            // Native backup records can contain user-authored strings.
            // Bound layout work just as the importer bounds normal notices.
            let notes = self.notices(i);
            for msg in notes.iter().take(20) {
                let mut note = msg.chars().take(480).collect::<String>();
                if note.len() < msg.len() { note.push('…'); }
                ui.separator();
                ui.colored_label(color(ui).accent, notice_group(&note));
                ui.add(egui::Label::new(note).wrap());
            }
            if notes.len() > 20 { ui.small("仅显示前 20 条说明。"); }
            self.bind_resources(ui, i, brush);
        });
    }

    pub(super) fn export_draft(&mut self, draft: &feel::Draft, out: &mut Vec<Request>) {
        if !self.exporting() {
            let title=draft.value.name.trim();
            let name = safe_name(title, "mdbrush");
            self.save_next = Some(Job::Export(
                PathBuf::new(),
                Box::new(self.copy_as(title, draft.value.effective().normalized(), &draft.key, draft.tool)),
            ));
            out.push(Request::SaveAs { name });
        }
    }
    pub(super) fn export(&mut self, tool: Tool, brush: &Brush, raw: bool, out: &mut Vec<Request>) {
        if self.exporting() {
            return;
        }
        let i = slot(tool);
        let preset = self.copy_as(&self.title[i], brush.clone(), &self.choices.active[i], tool);
        let dest = PathBuf::new();
        let name = if raw
            && let Some(path) = self
                .items
                .iter()
                .find(|p| p.key == self.choices.active[i])
                .and_then(|p| p.original.clone())
        {
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("mdbrush");
            let name = safe_name(&preset.name, ext);
            self.save_next = Some(Job::Copy(path, dest, self.choices.active[i].clone()));
            name
        } else {
            let name = safe_name(&preset.name, "mdbrush");
            self.save_next = Some(Job::Export(dest, Box::new(preset)));
            name
        };
        out.push(Request::SaveAs { name });
    }
    fn categories(&self) -> Vec<String> {
        let mut groups = vec!["最近".into(), "收藏".into(), "全部".into(), "已导入".into()];
        let mut found = BTreeSet::new();
        for p in &self.items {
            if let Some(group) = self.choices.groups.get(&p.key).or(p.preset.group.as_ref())
                && found.insert(group.clone())
            {
                groups.push(group.clone());
            }
        }
        groups.push("已隐藏".into());
        groups
    }
    fn filtered(&self, tool: Tool, categories: &[String]) -> Vec<usize> {
        let recent = &self.choices.recent[slot(tool)];
        let needle = self.query.trim().to_lowercase();
        let mut indices = Vec::new();
        let category = self.category.min(categories.len() - 1);
        for (i, p) in self.items.iter().enumerate() {
            let visible = match category {
                0 => recent.contains(&p.key),
                1 => self.choices.stars.contains(&p.key),
                2 => true,
                3 => p.original.is_some(),
                _ if category == categories.len() - 1 => true,
                _ => {
                    self.choices.groups.get(&p.key).or(p.preset.group.as_ref())
                        == Some(&categories[category])
                }
            };
            let hidden = self.choices.hidden.contains(&p.key);
            if visible
                && hidden == (category == categories.len() - 1)
                && (needle.is_empty()
                    || self
                        .choices
                        .names
                        .get(&p.key)
                        .unwrap_or(&p.preset.name)
                        .to_lowercase()
                        .contains(&needle))
            {
                indices.push(i);
            }
        }
        if category == 0 {
            indices.sort_by_key(|i| recent.iter().position(|key| *key == self.items[*i].key));
        }
        indices
    }
    fn list(
        &mut self,
        ui: &mut Ui,
        tool: Tool,
        brush: &Brush,
        items: &[usize],
    ) -> Option<(String, bool)> {
        let i = slot(tool);
        let c = color(ui);
        let mut selected = None;
        if items.is_empty() {
            ui.add_space(22.);
            ui.centered_and_justified(|ui| ui.colored_label(c.sub, "这里还没有笔刷"));
            return None;
        }
        ui.spacing_mut().item_spacing.y = 4.;
        ScrollArea::vertical()
            .id_salt(("brush-items", self.category))
            .auto_shrink([false, false])
            .show_rows(ui, 75., items.len(), |ui, range| {
                for row in range {
                    let p = &self.items[items[row]];
                    let id = &p.key;
                    let title = self.choices.names.get(id).unwrap_or(&p.preset.name);
                    let active = self.choices.active[i] == *id;
                    let fav = self.choices.stars.contains(id);
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 75.), Sense::hover());
                    let mut target = r;
                    target.max.x -= 28.;
                    let res =
                        ui.interact(target, ui.make_persistent_id(("brush", id)), Sense::click());
                    if active || res.hovered() {
                        ui.painter().rect(
                            r,
                            10.,
                            if active { c.pink } else { c.hover },
                            Stroke::new(1., c.edge),
                            StrokeKind::Inside,
                        );
                    }
                    let preview = Rect::from_center_size(
                        r.center() - vec2(4., 10.),
                        vec2((r.width() - 34.).clamp(25., 190.), 42.),
                    );
                    let source = if active {
                        brush.clone()
                    } else if let Some(custom) = self.choices.tuning[i].get(id) {
                        custom.clone().with_resources_from(&p.preset.brush)
                    } else {
                        p.preset.for_tool(tool)
                    };
                    self.preview.strip(ui, id, &source, preview);
                    label(
                        ui,
                        cell(r.left() + 10., r.bottom() - 25., r.width() - 48., 22.),
                        title,
                        12.6,
                        if active { c.accent } else { c.text },
                    );
                    let star = cell(r.right() - 28., r.bottom() - 30., 26., 27.);
                    let button =
                        ui.interact(star, ui.make_persistent_id(("star", id)), Sense::click());
                    glyph(
                        ui,
                        star,
                        Icon::Star,
                        15.,
                        if fav { c.accent } else { c.sub },
                    );
                    if button
                        .on_hover_text(if fav { "移除收藏" } else { "收藏" })
                        .clicked()
                        && !self.choices.stars.remove(id)
                    {
                        self.choices.stars.insert(id.clone());
                    }
                    if res.clicked() {
                        selected = Some((id.clone(), crate::widgets::double(&res)));
                    }
                    res.context_menu(|ui| {
                        if ui.button("笔刷设置").clicked() {
                            selected = Some((id.clone(), true));
                            ui.close_menu();
                        }
                        let hidden = self.choices.hidden.contains(id);
                        if ui
                            .button(if hidden {
                                "恢复显示"
                            } else {
                                "隐藏笔刷"
                            })
                            .clicked()
                        {
                            if !self.choices.hidden.remove(id) {
                                self.choices.hidden.insert(id.clone());
                            }
                            ui.close_menu();
                        }
                        ui.separator();
                        ui.add(
                            egui::TextEdit::singleline(&mut self.group_name)
                                .hint_text("分组名称")
                                .char_limit(64),
                        );
                        if ui.button("移入分组").clicked() && !self.group_name.trim().is_empty()
                        {
                            self.choices
                                .groups
                                .insert(id.clone(), self.group_name.trim().to_string());
                            ui.close_menu();
                        }
                    });
                }
            });
        selected
    }
    fn shelf(
        &mut self,
        ui: &mut Ui,
        tool: &mut Tool,
        brushes: &mut [Brush; 3],
        out: &mut Vec<Request>,
        mode: ShelfMode<'_>,
    ) -> bool {
        let ShelfMode { android, side_pin, flash } = mode;
        let mut close = false;
        let c = color(ui);
        let mut i = slot(*tool);
        ui.horizontal(|ui| {
            for (t, s, n) in [
                (Tool::Brush, Icon::Brush, "画笔"),
                (Tool::Smudge, Icon::Fingerprint, "涂抹"),
                (Tool::Eraser, Icon::Eraser, "橡皮"),
            ] {
                if icon(ui, s, n, *tool == t, 34.).clicked() {
                    *tool = t;
                    i = slot(t);
                    self.name = self.title[i].clone();
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let direct = !self.search
                    && ui.available_width() >= if side_pin.is_some() { 119. } else { 156. };
                ui.menu_button("＋", |ui| {
                    if !direct {
                        ui.checkbox(flash, "画笔实时预览");
                        ui.separator();
                    }
                    if ui.button("导入笔刷或笔尖").clicked() {
                        self.import_next = true;
                        out.push(Request::Open);
                        ui.close_menu();
                    }
                    if ui.button("从本机备份迁移…").clicked() {
                        self.migration_next = true;
                        out.push(Request::Open);
                        ui.close_menu();
                    }
                    if !android && ui.button("从本机目录迁移…").clicked() {
                        self.migration_next = true;
                        out.push(Request::PickDirectory {
                            title: "选择旧版笔刷库或备份目录".into(),
                        });
                        ui.close_menu();
                    }
                });
                if icon(ui, Icon::Search, "搜索", self.search, 28.).clicked() {
                    self.search = !self.search;
                    if !self.search {
                        self.query.clear();
                    }
                }
                if side_pin.is_none() && icon(ui, Icon::Pin, "固定笔刷库", self.pinned, 28.).clicked() {
                    self.pinned = !self.pinned;
                }
                if direct && icon(ui, Icon::Eye, "画笔实时预览", *flash, 28.).clicked() {
                    *flash = !*flash;
                }
            });
        });
        if self.search {
            ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("搜索笔刷")
                    .desired_width(f32::INFINITY),
            );
        }
        ui.separator();
        let width = ui.available_width().max(216.);
        let state = ui.make_persistent_id("brush-compatibility-open");
        let key = state.with((i, &self.choices.active[i]));
        let has_notes = !self.notices(i).is_empty() || self.can_bind(i);
        let expanded = ui.data_mut(|data| {
            let current = data.get_temp::<egui::Id>(state);
            if current.is_some() && (!has_notes || current != Some(key)) {
                data.remove::<egui::Id>(state);
                return false;
            }
            current.is_some()
        });
        let extra = if has_notes { if android { 40. } else { 32. } }
            else if !self.job_status().is_empty() { 26. } else { 0. };
        let height = (ui.available_height() - 56. - extra).max(if has_notes { 72. } else { 96. });
        let (r, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        if expanded {
            self.notice_list(ui, i, r, key, &brushes[i]);
        } else {
        let cats = self.categories();
        let left = Rect::from_min_size(r.min, vec2(78., height));
        ui.painter().rect_filled(left, 3., c.mist);
        let mut list = section(ui, "groups", left);
        ScrollArea::vertical().show(&mut list, |ui| {
            for (index, name) in cats.iter().enumerate() {
                let (r, res) = ui.allocate_exact_size(vec2(76., 44.), Sense::click());
                let active = index == self.category;
                if active || res.hovered() {
                    ui.painter().rect_filled(
                        r.shrink(2.),
                        7.,
                        if active { c.sheet } else { c.hover },
                    );
                }
                ui.painter()
                    .with_clip_rect(ui.clip_rect().intersect(r))
                    .text(
                        r.center(),
                        Align2::CENTER_CENTER,
                        name,
                        FontId::proportional(12.5),
                        if active { c.accent } else { c.sub },
                    );
                if res.clicked() {
                    self.category = index;
                }
            }
        });
        let mut list = section(
            ui,
            "brush-list",
            Rect::from_min_max(r.min + vec2(84., 0.), r.max),
        );
        let filtered = self.filtered(*tool, &cats);
        if let Some((key, studio)) = self.list(&mut list, *tool, &brushes[i], &filtered) {
            self.remember(*tool, &brushes[i]);
            if let Some(b) = self.choose(&key, *tool) {
                brushes[i] = b;
            }
            self.studio = studio;
            close = !side_pin.unwrap_or(self.pinned) && !studio;
        }
        }
        ui.separator();
        ui.horizontal(|ui| {
            if icon(ui, Icon::SlidersHorizontal, "笔刷设置", self.studio, 29.).clicked() {
                self.name = self.title[i].clone();
                self.studio = true;
            }
            let name = ui.add_sized(
                [ui.available_width() - 88., 30.],
                egui::Button::new(&self.title[i]).truncate().frame(false),
            );
            if name.clicked() {
                self.name = self.title[i].clone();
                self.studio = true;
            }
            if icon(ui, Icon::Upload, "导入", false, 28.).clicked() {
                self.import_next = true;
                out.push(Request::Open);
            }
            let save = icon(ui, Icon::Download, "导出（右键可选原文件）", false, 28.);
            if save.clicked() {
                self.export(*tool, &brushes[i], false, out);
            }
            save.context_menu(|ui| {
                if ui.button("导出带修改的笔刷").clicked() {
                    self.export(*tool, &brushes[i], false, out);
                    ui.close_menu();
                }
                if self
                    .items
                    .iter()
                    .any(|v| v.key == self.choices.active[i] && v.original.is_some())
                    && ui.button("导出原始笔刷文件").clicked()
                {
                    self.export(*tool, &brushes[i], true, out);
                    ui.close_menu();
                }
            });
        });
        let notes = self.notices(i);
        let status = self.job_status();
        if !notes.is_empty() || self.can_bind(i) {
            let summary = if let Some(first) = notes.first() {
                let hint = if status.is_empty() { first.as_str() } else { status };
                format!("{} 项  {}", notes.len(), hint.chars().take(64).collect::<String>())
            } else {
                String::new()
            };
            if notice_button(ui, &summary, expanded, android).clicked() {
                ui.data_mut(|data| {
                    if expanded {
                        data.remove::<egui::Id>(state);
                    } else {
                        data.insert_temp(state, state.with((i, &self.choices.active[i])));
                    }
                });
                ui.ctx().request_repaint();
            }
        } else if !status.is_empty() {
            ui.add(
                egui::Label::new(RichText::new(status).size(11.).color(c.accent)).truncate(),
            )
            .on_hover_text(status);
        }
        close
    }
}
impl Desk {
    pub(crate) fn brush_palette(&mut self, ui: &mut Ui, pinned: bool) {
        if self.brush_shelf(ui, Some(pinned)) {
            self.brush_open = false;
        }
    }
    pub(crate) fn brush_shelf(&mut self, ui: &mut Ui, side_pin: Option<bool>) -> bool {
        let old = self.tool;
        let close = self.catalogue.shelf(
            ui, &mut self.tool, &mut self.brushes, &mut self.requests,
            ShelfMode { android: self.android, side_pin,
                flash: &mut self.shell.options.brush_flash },
        );
        if old != self.tool || close {
            self.selection_tool_reset();
            self.input.clear_tools();
        }
        close
    }
    pub(crate) fn brush_windows(&mut self, ctx: &egui::Context) {
        let area = ctx.screen_rect();
        if self.brush_open && !self.catalogue.studio && !self.side_docked()
            && !self.sketch_brush_window(ctx)
        {
            let mut open = true;
            let mut close = false;
            let w = (area.width() - 32.).clamp(218., 344.);
            let h = (area.height() - 134.).clamp(180., 672.);
            let pos = pos2(
                (area.right() - w - 26.).max(0.),
                (area.top() + 68.).min(area.height() * 0.12),
            );
            egui::Window::new("笔刷库")
                .default_pos(pos)
                .default_size(vec2(w, h))
                .min_size(vec2(222., 208.))
                .open(&mut open)
                .collapsible(false)
                .show(ctx, |ui| {
                    ui.set_min_size(ui.available_size().min(vec2(w, h)));
                    close = self.brush_shelf(ui, None);
                });
            self.brush_open = open && !close;
        }
        self.studio_window(ctx);
        self.catalogue.review_backup(ctx);
        if self.catalogue.pen_open {
            let mut open = true;
            egui::Window::new("笔与触摸")
                .default_width(358.)
                .open(&mut open)
                .vscroll(true)
                .max_height((area.height() - 72.).max(160.))
                .show(ctx, |ui| {
                    self.outline_setting(ui);
                    editor::pen(
                        ui,
                        &mut self.controls,
                        &mut self.prediction,
                        &mut self.finger_paint,
                        self.input.last_pressure,
                    );
                });
            self.catalogue.pen_open = open;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compatibility_is_local_to_the_selected_tool_and_keeps_job_feedback() {
        let mut cat = Catalogue::new(Path::new(""));
        let item = cat.items.iter_mut().find(|x| x.key == "base-4").unwrap();
        item.preset.warnings = vec![
            "来源内置笔尖由本机形状参数近似".into(),
            "已跳过 1 项，首项原因是缺少自定笔尖".into(),
        ];
        let brush = cat.choose("base-4", Tool::Brush).unwrap();
        assert_eq!(cat.notices(slot(Tool::Brush)).len(), 2);
        assert!(cat.notices(slot(Tool::Smudge)).is_empty());
        assert_eq!(cat.job_status(), "");
        assert_eq!(notice_group(&cat.notices(slot(Tool::Brush))[0]), "笔尖");
        assert_eq!(notice_group(&cat.notices(slot(Tool::Brush))[1]), "同一文件的其他条目");
        cat.status = format!("已载入 2 支笔刷   {}", cat.status);
        assert_eq!(cat.job_status(), "已载入 2 支笔刷");
        cat.status = "笔刷队列繁忙，请稍后再试".into();
        assert_eq!(cat.job_status(), cat.status.as_str());
        assert_eq!(cat.notices(slot(Tool::Brush)).len(), 2);
        assert!(cat.copy_as("副本", brush, "base-4", Tool::Brush).warnings.is_empty());
        cat.choose("base-1", Tool::Brush).unwrap();
        assert!(cat.notices(slot(Tool::Brush)).is_empty());
    }

    #[test]
    fn small_screen_notice_control_opens_and_closes_by_tap_without_hover() {
        let ctx = egui::Context::default();
        let mut expanded = false;
        let mut button = Rect::NOTHING;
        let mut frame = |pressed: Option<bool>| {
            let mut input = egui::RawInput {
                screen_rect: Some(cell(0., 0., 238., 272.)),
                ..Default::default()
            };
            if let Some(pressed) = pressed {
                let pos = button.center();
                input.events.push(egui::Event::PointerMoved(pos));
                input.events.push(egui::Event::PointerButton {
                    pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::default(),
                });
                if !pressed { input.events.push(egui::Event::PointerGone); }
            }
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let res = notice_button(ui, "2 项  来源内置笔尖由本机形状参数近似", expanded, true);
                    assert!(res.rect.height() >= 35. && res.rect.width() <= 238.);
                    button = res.rect;
                    if res.clicked() { expanded = !expanded; }
                });
            });
            expanded
        };
        assert!(!frame(None));
        assert!(!frame(Some(true)));
        assert!(frame(Some(false)));
        assert!(frame(None));
        assert!(frame(Some(true)));
        assert!(!frame(Some(false)));
    }

    #[test]
    fn local_roundtrip_restores_independent_tool_settings() {
        let dir = tempfile::tempdir().unwrap();
        let mut cat = Catalogue::new(Path::new(""));
        let a = cat.choose("base-4", Tool::Brush).unwrap();
        let mut b = cat.choose("base-4", Tool::Smudge).unwrap();
        b.size = 223.;
        b.stabilization = 0.61;
        cat.remember(Tool::Smudge, &b);
        assert_eq!(cat.restore(Tool::Brush), Some(a));
        assert_eq!(cat.restore(Tool::Smudge), Some(b.clone()));
        let bytes = encode(raw_preset("合成测试", b.clone())).unwrap();
        let p = unpack(dir.path(), "test.mdbrush", &bytes, true).unwrap();
        assert_eq!(p[0].preset.brush, b);
        let again = unpack(dir.path(), "duplicate.mdbrush", &bytes, true).unwrap();
        assert_eq!(p[0].key, again[0].key);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    #[test]
    fn copies_and_both_exports_keep_smudge_pull_separate_from_paint() {
        let mut cat = Catalogue::new(Path::new(""));
        let dir=tempfile::tempdir().unwrap();
        let item=cat.items.iter_mut().find(|v|v.key=="base-4").unwrap();
        item.preset.brush.drag=0.;
        item.preset.smudge_drag=Some(0.5);
        let mut paint=cat.choose("base-4",Tool::Brush).unwrap();
        let mut drag=cat.choose("base-4",Tool::Smudge).unwrap();
        assert_eq!((paint.drag,drag.drag),(0.,0.5));
        paint.drag=0.15;
        drag.drag=0.83;
        drag.smudge_strength=0.71;
        drag.set_smudge_flow(0.43);
        drag.smudge_blur=0.26;
        drag.sample_lower=true;
        cat.remember(Tool::Brush,&paint);
        cat.remember(Tool::Smudge,&drag);
        for (tool,brush) in [(Tool::Brush,&paint),(Tool::Smudge,&drag)]{
            let draft=cat.begin_draft(tool,brush);
            for editing in [true,false] {
                let mut out=Vec::new();
                if editing {cat.export_draft(&draft,&mut out);}
                else{cat.export(tool,brush,false,&mut out);}
                assert!(matches!(out.as_slice(),[Request::SaveAs{..}]));
                let Some(Job::Export(_,chosen))=cat.save_next.take() else{panic!("missing copy")};
                let bytes=encode(*chosen).unwrap();
                let restored=unpack(dir.path(),"copy.mdbrush",&bytes,false).unwrap();
                let preset=&restored[0].preset;
                let other=preset.for_tool(Tool::Smudge);
                assert_eq!(preset.for_tool(Tool::Brush).drag,0.15);
                assert_eq!((other.drag,other.smudge_strength,other.smudge_blur,other.sample_lower),
                    (0.83,0.71,0.26,true));
                assert_eq!(other.smudge_flow(),0.43);
            }
        }
        cat.items.iter_mut().find(|v|v.key=="base-4").unwrap().preset.smudge_drag=None;
        let p=cat.copy_as("独立副本",drag,"base-4",Tool::Smudge);
        assert_eq!((p.brush.drag,p.smudge_drag),(0.15,Some(0.83)));
    }
    #[test]
    fn serializing_shared_frames_stops_on_the_first_byte_over_the_limit() {
        use mousedraw_ink::{Texture,TipSequence};
        let tip = Texture::colored(24,11,vec![[12345,23546,60131,63819];24*11]).unwrap();
        let brush = Brush {
            sequence: Some(TipSequence { tips: vec![tip.clone();24], ..Default::default() }),
            tip: Some(tip),
            ..Brush::default()
        };
        let preset = raw_preset("测试",brush);
        let expected = serde_json::to_vec(&LocalBrush {format:CUSTOM.into(),preset:preset.clone()}).unwrap();
        for limit in [0,1,16384,expected.len()-1] {
            assert!(encode_with_limit(preset.clone(),limit).unwrap_err().contains("过大"));
        }
        assert_eq!(encode_with_limit(preset,expected.len()).unwrap(),expected);
    }
    #[test]
    fn cached_original_is_verified_before_reuse_load_and_raw_export() {
        let dir = tempfile::tempdir().unwrap();
        let bytes = encode(raw_preset("A",Brush::default())).unwrap();
        let replaced = encode(raw_preset("B",Brush::default())).unwrap();
        assert_eq!(bytes.len(),replaced.len());
        let item = unpack(dir.path(),"a.mdbrush",&bytes,true).unwrap().remove(0);
        let path = item.original.unwrap();
        let filename = path.file_name().unwrap().to_str().unwrap();
        assert_eq!(original_bytes(&path,&item.key).unwrap(),bytes);
        fs::write(&path,&replaced).unwrap();
        assert!(unpack(dir.path(),filename,&replaced,false).is_err());
        assert!(unpack(dir.path(),"a.mdbrush",&bytes,true).is_err());
        assert_eq!(fs::read(&path).unwrap(),replaced);
        assert!(original_bytes(&path,&item.key).is_err());
        fs::write(&path,&replaced[..3]).unwrap();
        assert!(unpack(dir.path(),"duplicate.mdbrush",&bytes,true).is_err());
        assert_eq!(fs::read(&path).unwrap(),replaced[..3]);
        // A named source in the library should be exported from that
        // exact file, even when the cache has no digest-named duplicate.
        let name = "named.mdbrush";
        let named = dir.path().join(name);
        fs::write(&named,&bytes).unwrap();
        let loaded = unpack(dir.path(),name,&bytes,false).unwrap().remove(0);
        assert_eq!(loaded.original.as_ref(),Some(&named));
        assert_eq!(original_bytes(&named,&loaded.key).unwrap(),bytes);
    }
    #[test]
    fn custom_names_do_not_become_paths() {
        assert_eq!(safe_name("../a:/\\中!", "prbr"), "a中.prbr");
    }
}
