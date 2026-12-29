use super::*;
use mousedraw_brushio::migration::Migration;

pub(super) fn merge(dir: &Path, input: Migration) -> Result<(Vec<Item>, Choices)> {
    let mut items = Vec::with_capacity(input.presets.len());
    for p in input.presets {
        let original = encode(p)?;
        let mut decoded = unpack(dir, "local.mdbrush", &original, true)?;
        items.append(&mut decoded);
    }
    let key = |i: &usize| items.get(*i).map(|p| p.key.clone());
    let mut choices = Choices {
        stars: input.favorites.iter().filter_map(key).collect(),
        ..Default::default()
    };
    for i in 0..3 {
        choices.active[i] = input.selected[i].as_ref().and_then(key).unwrap_or_default();
        choices.recent[i] = input.recent[i].iter().filter_map(key).take(24).collect();
        choices.tuning[i] = input.tuning[i]
            .iter()
            .filter_map(|(id, b)| Some((key(id)?, b.style_only())))
            .collect();
    }
    Ok((items, choices))
}
impl Catalogue {
    pub(crate) fn migrate(&mut self, path: PathBuf) {
        self.migration_next = false;
        self.post(Job::Migration(path));
    }
    pub(super) fn merge_choices(
        &mut self,
        items: Vec<Item>,
        mut choices: Choices,
        tools: &mut [Brush; 3],
    ) {
        let before = self.items.len();
        for item in items {
            if self.items.iter().all(|p| p.key != item.key) {
                self.items.push(item);
            }
        }
        self.choices.stars.append(&mut choices.stars);
        for tool in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
            let i = slot(tool);
            self.remember(tool, &tools[i]);
            self.choices.tuning[i].append(&mut choices.tuning[i]);
            let recent = &mut self.choices.recent[i];
            for id in choices.recent[i].iter().rev() {
                recent.retain(|k| k != id);
                recent.push_front(id.clone());
            }
            recent.truncate(24);
            if !choices.active[i].is_empty() {
                self.choices.active[i] = choices.active[i].clone();
                if let Some(b) = self.restore(tool) {
                    tools[i] = b;
                }
            }
        }
        self.category = 3;
        self.status = format!("迁移完成，新增 {} 支本机笔刷", self.items.len() - before);
    }
    pub(super) fn review_backup(&mut self, ctx: &egui::Context) {
        let Some(data) = &self.migration else {
            return;
        };
        let mut accept = false;
        let mut cancel = false;
        egui::Window::new("从旧版迁移笔刷")
            .collapsible(false)
            .default_width(382.)
            .show(ctx, |ui| {
                ui.label(format!(
                    "已识别 {} 支笔刷，{} 项收藏。",
                    data.presets.len(),
                    data.favorites.len()
                ));
                ui.label("仅将副本写入本机笔刷库，并恢复找到的工具选择和参数。原文件保持不变。");
                egui::ScrollArea::vertical()
                    .max_height(252.)
                    .show(ui, |ui| {
                        for w in data.warnings.iter().take(80) {
                            ui.colored_label(crate::widgets::color(ui).accent, w);
                        }
                        for p in data.presets.iter().take(384) {
                            ui.label(&p.name);
                        }
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    cancel = ui.button("取消").clicked();
                    accept = ui
                        .add_enabled(!data.presets.is_empty(), egui::Button::new("迁移到本机"))
                        .clicked();
                });
            });
        if cancel {
            self.migration = None;
        }
        if accept && let Some(input) = self.migration.take() {
            self.post(Job::Merge(input));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn repeated_import_preserves_preset_geometry_and_local_random_choice() {
        use mousedraw_ink::Sampling;
        let dir = tempfile::tempdir().unwrap();
        let mut preset = mousedraw_brushio::import("synthetic.json",
            br#"{"name":"test-ink","tip":"round","flow":0.25}"#)
            .unwrap().remove(0);
        assert_eq!(preset.brush.sampling, Sampling::Legacy);
        preset.brush.classic_random = false;
        let bytes = encode(preset.clone()).unwrap();
        let first = unpack(dir.path(), "one.mdbrush", &bytes, true).unwrap().remove(0);
        let repeated = unpack(dir.path(), "two.mdbrush", &bytes, true).unwrap().remove(0);
        assert_eq!(first.key, repeated.key);
        assert_eq!(first.preset.brush, preset.brush);
        assert_eq!(repeated.preset.brush, first.preset.brush);
        assert_eq!(encode(repeated.preset).unwrap(), bytes);
        let mut legacy = serde_json::to_value(LocalBrush { format: CUSTOM.to_owned(), preset }).unwrap();
        legacy["preset"]["brush"].as_object_mut().unwrap().remove("sampling");
        let old: LocalBrush = serde_json::from_value(legacy).unwrap();
        assert_eq!(old.preset.brush.sampling, Sampling::Native);
        assert!(!old.preset.brush.classic_random);
    }

    #[test]
    fn restore_backup_without_overwriting_other_tools() {
        let dir = tempfile::tempdir().unwrap();
        let mut migration = Migration::default();
        migration.presets.push(raw_preset("合成", Brush::default()));
        migration.favorites.push(0);
        migration.selected[2] = Some(0);
        migration.tuning[2].insert(
            0,
            Brush {
                size: 166.,
                ..Brush::default()
            },
        );
        let (items, choices) = merge(dir.path(), migration).unwrap();
        let mut cat = Catalogue::new(Path::new(""));
        let mut brushes = [Tool::Brush, Tool::Eraser, Tool::Smudge].map(Brush::studio_default);
        cat.merge_choices(items, choices, &mut brushes);
        assert_eq!(cat.choices.stars.len(), 1);
        assert_eq!(brushes[2].size, 166.);
        assert_eq!(brushes[1], Brush::studio_default(Tool::Eraser));
    }
}
