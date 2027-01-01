//! Tab identities follow the actual project lifetime. A second view contains
//! only a camera and a display cache. All painting still goes to Desk::editor.
use super::{Closing, Desk, Request, View, sleep::Body};
use crate::{
    Phase, Pointer, Source,
    dock::chrome::{Chrome, glyph},
};
use egui::{Align2, Color32, Context, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};
use lucide_icons::Icon;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    time::Duration,
};

mod bar;
mod close;
mod pane;
mod preview;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum Axis {
    #[default]
    Columns,
    Rows,
}
#[derive(Clone, Copy)]
struct Split {
    key: u64,
    axis: Axis,
    portion: f32,
    second_active: bool,
    sync: bool,
    // Only two views of the same document need an additional camera.
    // A different project's canonical view lives on its parked tab.
    twin: Option<View>,
}
#[derive(Default)]
struct Contacts {
    points: BTreeMap<u64, Pos2>,
    moved: f32,
    multiple: bool,
}
#[derive(Default)]
pub struct Tabs {
    order: Vec<u64>,
    active: Option<u64>,
    scroll: bool,
    split: Option<Split>,
    preview: preview::Display,
    close: Option<close::Batch>,
    contacts: Contacts,
    swap: bool,
    wake: Option<u64>,
    drag_from: Option<u64>,
    outside: Option<Rect>,
}
impl Tabs {
    pub fn release_textures(&mut self) {
        self.preview = Default::default();
        self.contacts = Default::default();
        self.drag_from = None;
        self.outside = None;
        self.swap = false;
    }
    pub fn visible_key(&self) -> Option<u64> {
        self.split.map(|layout| layout.key)
    }
    pub fn adjacent(&self, current: u64, reverse: bool) -> Option<u64> {
        let n = self.order.len();
        if n < 2 {
            return None;
        }
        let pos = self.order.iter().position(|id| *id == current)?;
        let step = if reverse { n - 1 } else { 1 };
        self.order.get((pos + step) % n).copied()
    }
    fn sync_order(&mut self, current: u64, parked: impl Iterator<Item = u64>) {
        let previous = self.active;
        let all: Vec<_> = parked.chain([current]).collect();
        let mut added: BTreeSet<u64> = all.iter().copied().collect();
        self.order.retain(|key| added.remove(key));
        for id in all {
            if added.remove(&id) {
                self.order.push(id);
            }
        }
        if previous != Some(current) {
            self.scroll = true;
            self.drag_from = None;
            self.active = Some(current);
            self.contacts = Default::default();
            self.outside = None;
            self.swap = false;
        }
        if self.drag_from.is_some_and(|id| !self.order.contains(&id)) {
            self.drag_from = None;
        }
    }
    fn reorder(&mut self, id: u64, target: u64) {
        if id == target {
            return;
        }
        let Some(from) = self.order.iter().position(|k| *k == id) else {
            return;
        };
        let Some(to) = self.order.iter().position(|k| *k == target) else {
            return;
        };
        let value = self.order.remove(from);
        self.order.insert(to, value);
    }
}

impl Desk {
    pub fn tabs_supports(code: u16) -> bool {
        (15..=21).contains(&code)
    }
    fn tab_interaction_locked(&self) -> bool {
        let p = &self.projects;
        self.close
            || self.lan.open
            || self.paint.busy()
            || self.input.contact.is_some()
            || self.editor.drawing()
            || p.modal()
            || p.closing.is_some()
            || p.opening.is_some()
            || p.ready.is_some()
            || p.picking.is_some()
            || p.activate.is_some()
            || p.tabs_ui.close.is_some()
    }
    fn reconcile_tabs(&mut self) {
        let p = &mut self.projects;
        // A transient blank editor is installed while the previous project
        // closes. It must not become an entry or replace either visible view.
        if p.blank && p.activate.is_some() {
            return;
        }
        let current = p.current.key;
        let ui = &mut p.tabs_ui;
        let previous = ui.active;
        // All opens and removals pass through the active project. Neither
        // bookkeeping nor a second lookup table is needed on a normal frame.
        if previous == Some(current) && ui.order.len() == p.tabs.len() + 1 {
            return;
        }
        ui.sync_order(current, p.tabs.iter().map(|t| t.file.key));
        let Some(mut split) = ui.split else {
            return;
        };
        if split.twin.is_some() {
            if current != split.key {
                split.key = current;
                split.twin = Some(View::new(self.editor.doc().dimensions()));
                ui.release_textures();
            }
        } else if split.key == current || !ui.order.contains(&split.key) {
            let last = previous.filter(|&k| k != current && ui.order.contains(&k));
            let next = last.or_else(|| ui.adjacent(current, true));
            if split.key == current {
                split.second_active = !split.second_active;
            }
            ui.release_textures();
            if let Some(next) = next {
                split.key = next;
            } else {
                ui.split = None;
                return;
            }
        }
        ui.split = Some(split);
    }
    fn leave_split(&mut self) {
        let p = &mut self.projects;
        let ui = &mut p.tabs_ui;
        ui.release_textures();
        ui.split = None;
        if let Some(id) = ui.wake.take()
            && p.activate != Some(id)
            && let Some(tab) = p.tabs.iter_mut().find(|t| t.file.key == id)
        {
            tab.cancel_hydrate();
        }
    }
    fn pair_project(&mut self, key: u64, axis: Axis) {
        if key != self.projects.current.key && !self.projects.tabs.iter().any(|t| t.file.key == key)
        {
            return;
        }
        let previous = self.projects.tabs_ui.split;
        if let Some(mut split) = previous
            && split.key == key
        {
            split.axis = axis;
            self.projects.tabs_ui.split = Some(split);
            self.context.request_repaint();
            return;
        }
        self.leave_split();
        let twin = (key == self.projects.current.key).then_some(self.view);
        self.projects.tabs_ui.split = Some(Split {
            key,
            axis,
            twin,
            sync: previous.is_some_and(|s| s.sync && s.twin.is_none() && twin.is_none()),
            portion: previous.map_or(0.5, |s| s.portion),
            second_active: previous.is_some_and(|s| s.second_active),
        });
        self.context.request_repaint();
    }
    pub fn tabs_command(&mut self, code: u16) -> bool {
        if !Self::tabs_supports(code) {
            return false;
        }
        if self.tab_interaction_locked() {
            self.message = "请先完成当前笔画、工程切换或确认操作".into();
            return true;
        }
        self.reconcile_tabs();
        let active = self.projects.current.key;
        let tabs = &mut self.projects.tabs_ui;
        match code {
            15 | 16 => {
                let selected = tabs
                    .order
                    .iter()
                    .copied()
                    .filter(|id| code == 16 || *id != active)
                    .collect();
                self.close_projects(selected);
            }
            17 | 18 => {
                let axis = if code == 17 {
                    Axis::Columns
                } else {
                    Axis::Rows
                };
                let key = tabs
                    .visible_key()
                    .filter(|k| *k != active)
                    .or_else(|| tabs.adjacent(active, true))
                    .unwrap_or(active);
                self.pair_project(key, axis);
            }
            19 => self.leave_split(),
            20 => {
                let axis = tabs.split.map_or(Axis::Columns, |s| s.axis);
                self.pair_project(active, axis);
            }
            21 => {
                if let Some(s) = &mut tabs.split {
                    s.sync = !s.sync;
                    self.message = if s.sync {
                        "已同步缩放、位置和旋转"
                    } else {
                        "两个视图可独立调整"
                    }
                    .into();
                } else {
                    self.message = "请先并排显示两个画布或创建新视图".into();
                }
            }
            _ => return false,
        }
        self.context.request_repaint();
        true
    }
    pub fn tick_tabs(&mut self) {
        self.reconcile_tabs();
        self.tick_tab_closures();
        if self.projects.blank
            && self.gallery.open
            && self.projects.tabs.is_empty()
            && self.projects.tabs_ui.split.is_some()
        {
            self.leave_split();
        }
        let state = &mut self.projects.tabs_ui;
        if state.swap {
            state.swap = false;
            if let Some(s) = &mut state.split
                && let Some(v) = s.twin.as_mut()
                && !self.paint.busy()
                && self.input.contact.is_none()
                && !self.editor.drawing()
            {
                std::mem::swap(&mut self.view, v);
                s.second_active = !s.second_active;
                state.contacts = Default::default();
            }
        }
        let Some(id) = state.visible_key() else {
            return;
        };
        if self.gallery.open || self.focus {
            if let Some(key) = state.wake.take()
                && self.projects.activate != Some(key)
                && let Some(tab) = self
                    .projects
                    .tabs
                    .iter_mut()
                    .find(|tab| tab.file.key == key)
            {
                tab.cancel_hydrate();
            }
            if state.outside.is_some() {
                state.release_textures();
            }
            return;
        }
        state.preview.poll(&self.context);
        if self.projects.activate.is_some() || self.projects.leaving.is_some() {
            return;
        }
        if let Some(old) = state.wake.filter(|key| *key != id) {
            if let Some(t) = self.projects.tabs.iter_mut().find(|t| t.file.key == old) {
                t.cancel_hydrate();
            }
            state.wake = None;
        }
        if id == self.projects.current.key {
            return;
        }
        let Some(tab) = self.projects.tabs.iter_mut().find(|t| t.file.key == id) else {
            return;
        };
        tab.force = false;
        if tab.resident() && !tab.busy() {
            state.wake = None;
            return;
        }
        let budget = self.resources.limits.bytes();
        match self
            .resources
            .queue()
            .and_then(|pool| tab.hydrate(&pool, budget, &self.projects.journal_cache))
        {
            Ok(true) => state.wake = None,
            Ok(false) => state.wake = Some(id),
            Err(err) => {
                self.message = format!("无法唤醒并排工程，原件已保留。{err}");
                self.leave_split();
            }
        }
    }
}
