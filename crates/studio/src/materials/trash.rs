use super::*;

impl Shelf {
    pub(super) fn trash_selection(&self) -> Vec<String> {
        if self.many && self.checked.is_empty() {
            return Vec::new();
        }
        self.selected_ids()
    }

    pub(super) fn trash_action(&mut self) {
        let ids = self.trash_selection();
        if ids.is_empty() || self.task.is_some() || self.purging {
            return;
        }
        if self.query.scope == Scope::Trash {
            if let Err(error) = self.move_trash(&ids, false) {
                self.fail(error);
            }
        } else {
            self.error = false;
            self.form = Some(Form::Delete(ids));
        }
    }

    pub(super) fn move_trash(&mut self, ids: &[String], delete: bool) -> Result<()> {
        if self.task.is_some() || self.purging || ids.is_empty() || ids.iter().any(|id| {
            self.results.by_id.get(id).is_none_or(|&i| self.cards[i].deleted == delete)
        }) {
            return Err("素材列表已变化，请重新选择".into());
        }
        if delete {
            let remove: BTreeSet<_> = ids.iter().collect();
            self.prefs.refs.retain(|r| !remove.contains(&r.id));
            self.current_ref = self.current_ref.min(self.prefs.refs.len().saturating_sub(1));
            self.pick = false;
            self.cancel_gesture();
        }
        self.mark(ids, |m| m.deleted = delete);
        self.checked.clear();
        self.many = false;
        self.loupe = false;
        self.dragging.cancel();
        self.notice(if delete {
            format!("已移入回收站 · {} 项", ids.len())
        } else {
            format!("已恢复到原分类 · {} 项", ids.len())
        });
        Ok(())
    }

    pub(super) fn can_purge(&self) -> bool {
        !self.many && self.task.is_none() && self.query.scope == Scope::Trash
            && self.selected().is_some_and(|i| {
                let item = &self.cards[i];
                item.deleted && item.origin == Origin::Local
            })
    }

    pub(super) fn confirm_purge(&mut self) {
        if self.can_purge() {
            self.error = false;
            self.form = Some(Form::Purge(self.prefs.selected.clone()));
        }
    }

    pub(super) fn prepare_purge(&mut self, id: &str) -> Result<()> {
        if !self.can_purge() || self.prefs.selected != id {
            return Err("请在回收站重新选择一项本机素材".into());
        }
        if self.busy() {
            return Err("正在保存回收站，请稍后再试".into());
        }
        let card = self.cards[self.selected().ok_or("未选择素材")?].clone();
        self.target(Action::Purge(Box::new(card)));
        Ok(())
    }

    pub(super) fn purged(&mut self, id: &str) {
        self.book.marks.remove(id);
        self.book.usage.remove(id);
        self.prefs.refs.retain(|r| r.id != id);
        self.cards.retain(|c| c.id() != id);
        self.checked.remove(id);
        self.reindex();
        self.reset_graphics();
        self.rebuild();
        self.dirty = true;
        self.notice("已永久删除本机素材副本");
    }

    pub(super) fn trash_buttons(&mut self, ui: &mut Ui) {
        let trash = self.query.scope == Scope::Trash;
        let enabled = self.task.is_none() && !self.purging
            && if self.many { !self.checked.is_empty() } else { self.selected().is_some() };
        let text = if trash { "恢复" } else { "删除" };
        let button = egui::Button::new(text).min_size(vec2(50., 32.));
        if ui.add_enabled(enabled, button)
            .on_hover_text(if trash { "恢复至原分类" } else { "移到回收站  Delete" }).clicked()
        {
            self.trash_action();
        }
        if self.can_purge() && ui.add_sized([82., 32.], egui::Button::new("永久删除")).clicked() {
            self.confirm_purge();
        }
    }
}
