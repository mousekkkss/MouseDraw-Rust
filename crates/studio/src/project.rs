//! Workbench document lifetime. Editors are only mutated by the render loop.
//! A worker receives an immutable snapshot and cannot clear a later revision.
mod background;
mod guard;
mod load;
mod panel;
mod save;
mod sleep;
mod smart;
mod tabs;
#[cfg(test)]
mod tests;
use crate::{Request, View, desk::Desk, resources::ColdHistory};
use load::{Opened, ReadMode, RestorePoint};
use mousedraw_canvas::{Document, Editor};
use mousedraw_mds as mds;
use mousedraw_workset::{Priority, Scheduler, Ticket};
use save::{Destination, SaveKind};
use sleep::Tab;
use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
fn name(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("未命名工程")
        .to_owned()
}
fn safe_name(s: &str) -> String {
    let mut title: String = s
        .trim()
        .chars()
        .filter(|c| !c.is_control() && !r#"<>:"/\|?*"#.contains(*c))
        .take(80)
        .collect();
    title = title.trim_matches([' ', '.']).to_owned();
    let prefix = title.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(prefix.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (prefix.len() == 4
            && (prefix.starts_with("COM") || prefix.starts_with("LPT"))
            && prefix.ends_with(|c: char| c.is_ascii_digit()));
    if title.is_empty() {
        "未命名工程".into()
    } else if device {
        format!("_{title}")
    } else {
        title
    }
}
pub struct Project {
    pub key: u64,
    pub(crate) layer_view:bool,
    pub title: String,
    pub path: Option<PathBuf>,
    pub base: Option<mds::Stamp>,
    pub directory: PathBuf,
    pub source: Option<PathBuf>,
    pub warning: Vec<String>,
    pub io: save::Writes,
}
impl Project {
    fn blank(root: &Path, store: &Path) -> Self {
        let key = next_id();
        let serial = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let path = store.join(format!("{serial:x}-{:x}-{key:x}.mds", std::process::id()));
        Self {
            key,
            layer_view:false,
            title: "未命名工程".into(),
            path: None,
            base: None,
            directory: root.to_owned(),
            source: None,
            warning: vec![],
            io: save::Writes::new(path),
        }
    }
    pub fn status(&self, dirty: bool) -> &str {
        if self.io.failed.is_some() {
            "保存失败"
        } else if self.io.writing() {
            "正在保存…"
        } else if dirty {
            "未保存"
        } else if self.base.is_some() {
            "已保存"
        } else {
            "新建画布"
        }
    }
}
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Closing {
    Tab,
    All,
}

pub struct SavePicker {
    key: u64,
    // Leave a rejected picker in flight until its own reply arrives,
    // so a late path can never be attributed to a newer request.
    kind: Option<SaveKind>,
    after_history: bool,
}

pub struct Projects {
    pub presets: Vec<(String, u32, u32, u32)>,
    pub current: Project,
    pub tabs: Vec<Tab>,
    pub tabs_ui: tabs::Tabs,
    pub root: PathBuf,
    pub store: PathBuf,
    journal_cache: mds::JournalCache,
    write_watch: background::WriteWatch,
    evicting: Option<Ticket<()>>,
    // Only affects background admission order. Never rearrange the UI tabs.
    next_write: usize,
    pub delay_ms: u32,
    pub dormant_after: u32,
    pub new_dialog: Option<panel::New>,
    pub manage: bool,
    pub restore_open: bool,
    pub report_open: bool,
    pub preferences_open: bool,
    pub select_root: bool,
    pub keep: usize,
    pub confirm_compact: bool,
    pub archiving: Option<(PathBuf, Ticket<()>)>,
    pub history_open: bool,
    pub recovery: Vec<RestorePoint>,
    pub versions: Vec<mds::Version>,
    pub stats: crate::timing::Distribution,
    pub latest: String,
    rescan: Option<Ticket<Vec<RestorePoint>>>,
    recovering_scanned: bool,
    listing: Option<(u64, Ticket<Vec<mds::Version>>)>,
    opening: Option<Ticket<Opened>>,
    android_staged: Option<PathBuf>,
    ready: Option<Opened>,
    pub launch: Option<ReadMode>,
    pub picking: Option<SavePicker>,
    pub closing: Option<Closing>,
    pub leaving: Option<Closing>,
    // A rejected final stroke has no revision to trigger the dirty prompt.
    // Never turn its acknowledgement into a save, discard or close decision.
    refused_on_leave: bool,
    activate: Option<u64>,
    blank: bool,
}
impl Projects {
    pub fn new(data: &Path) -> Self {
        let root = data.join("Projects");
        let store = data.join("Recovery");
        Self {
            presets: Vec::new(),
            current: Project::blank(&root, &store),
            root,
            store,
            journal_cache: Default::default(),
            write_watch: Default::default(),
            evicting: None,
            next_write: 0,
            tabs: Vec::new(),
            tabs_ui: Default::default(),
            delay_ms: 650,
            dormant_after: 90,
            select_root: false,
            keep: 20,
            confirm_compact: false,
            archiving: None,
            new_dialog: None,
            manage: false,
            restore_open: false,
            report_open: false,
            preferences_open: false,
            history_open: false,
            recovery: Vec::new(),
            versions: Vec::new(),
            stats: Default::default(),
            latest: String::new(),
            rescan: None,
            recovering_scanned: false,
            listing: None,
            opening: None,
            android_staged: None,
            ready: None,
            launch: None,
            picking: None,
            closing: None,
            leaving: None,
            refused_on_leave: false,
            activate: None,
            blank: true,
        }
    }
    fn any_dirty(&self, editor: &Editor) -> bool {
        editor.unsaved() || self.tabs.iter().any(Tab::dirty)
    }
    fn io_pending(&self) -> bool {
        self.current.io.busy() || self.tabs.iter().any(|t| t.file.io.busy())
    }
    pub(crate) fn awaiting_open(&self) -> bool {
        self.opening.is_some() || self.ready.is_some() || self.activate.is_some()
    }
    // Returning to the gallery submits a save. An older cover can still
    // be on screen until the resulting revision reaches the library.
    pub(crate) fn gallery_progress(&self) -> Option<&'static str> {
        let reading = self.awaiting_open();
        let mut writing = false;
        for file in std::iter::once(&self.current).chain(self.tabs.iter().map(|t| &t.file)) {
            if file.io.failed.is_some() && !file.io.writing() {
                return Some("保存失败，请返回工作台查看");
            }
            writing |= file.io.writing();
        }
        match (reading, writing) {
            (true, true) => Some("正在打开和保存工程，请勿退出"),
            (false, true) => Some("正在保存工程，请勿退出"),
            (true, false) => Some("正在打开工程…"),
            (false, false) => None,
        }
    }
    fn contains(&self, path: &Path) -> Option<u64> {
        std::iter::once(&self.current)
            .chain(self.tabs.iter().map(|t| &t.file))
            .find(|p| p.path.as_deref() == Some(path))
            .map(|p| p.key)
    }
    pub fn modal(&self) -> bool {
        self.new_dialog.is_some() || self.leaving.is_some()
    }
    pub fn reset_timing(&mut self) {
        self.stats = Default::default();
    }
}
impl Desk {
    pub(crate) fn open_generated(&mut self, doc: Document, title: String) {
        self.install_project(Opened {
            doc,
            title,
            origin: None,
            base: None,
            warnings: vec![],
        });
    }
    pub(crate) fn project_editor(&mut self, key: u64) -> Option<&mut Editor> {
        if self.projects.current.key == key {
            return Some(&mut self.editor);
        }
        self.projects
            .tabs
            .iter_mut()
            .find(|t| t.file.key == key)?
            .body
            .editor_mut()
    }
    pub(crate) fn keep_current(&mut self) {
        self.projects.blank = false;
    }
    pub fn new_project_dialog(&mut self) {
        if !self.can_leave_fill()||!self.selection_finish(){return;}
        if self.keep_canvas_draft() { return; }
        self.projects.new_dialog = Some(panel::New::default());
    }
    pub(crate) fn browse_legacy_android(&mut self) {
        if self.android && self.projects.opening.is_none() && self.projects.ready.is_none() {
            self.requests.push(Request::RestoreAndroid);
        }
    }
    pub(crate) fn import_android_copy(&mut self, path:PathBuf) {
        if !self.android {return;}
        // An asynchronous legacy result never consumes a separate picker's intent.
        self.read_android_stage(path, ReadMode::Import, true);
    }
    fn read_android_stage(&mut self, path: PathBuf, mode: ReadMode, legacy: bool) {
        // Retried delivery of the same message must not release a reader's file.
        if self.projects.android_staged.as_ref()==Some(&path){return;}
        if !path.is_absolute() || legacy && path.extension().and_then(|x|x.to_str())!=Some("mds") {
            self.message="工程副本路径无效".into();
        } else if self.projects.opening.is_some() || self.projects.ready.is_some(){
            self.message="请等待当前工程打开，再重新选择导入文件".into();
        } else {
            self.read_project(path.clone(), mode);
            if self.projects.opening.is_some(){
                self.projects.android_staged=Some(path);
                return;
            }
        }
        // Rejection before submission has no worker to acknowledge completion.
        self.requests.push(Request::ReleaseAndroidCopy(path));
    }
    pub fn file_picker(&mut self, repair: bool) {
        self.projects.launch = Some(if repair {
            ReadMode::Repair
        } else {
            ReadMode::Import
        });
        self.requests.push(Request::Open);
    }
    pub fn file_opened(&mut self, path: PathBuf) {
        if self.android && self.projects.android_staged.as_ref() == Some(&path) {
            return;
        }
        if std::mem::take(&mut self.projects.select_root) {
            if path.is_absolute() && !self.android {
                self.projects.root = path.clone();
                self.gallery.refresh();
                if self.projects.current.path.is_none() && !self.projects.current.io.busy() {
                    self.projects.current.directory = path;
                }
                self.message = "已切换工程目录，已保存的工程仍在原位置".into();
            }
            return;
        }
        // Only the explicit independent project picker transfers custody of an
        // ordinary Android copy. Linked/placed content, gallery files and LAN
        // transfers retain their own lifetimes.
        match self.projects.launch.take() {
            Some(mode @ (ReadMode::Import | ReadMode::Repair)) if self.android => {
                self.read_android_stage(path, mode, false);
            }
            mode => self.read_project(path, mode.unwrap_or(ReadMode::Import)),
        }
    }
    pub fn open_gallery_file(&mut self, path: PathBuf) {
        self.read_project(path, ReadMode::Library);
    }
    pub fn open_gallery_version(&mut self, path: PathBuf, generation: u64) {
        self.read_project(path, ReadMode::Version(generation));
    }
    pub fn project_copy(&mut self, legacy: bool, change_path: bool) {
        if !self.can_leave_fill()||!self.selection_finish(){return;}
        if self.keep_canvas_draft() { return; }
        let change_path=change_path&&!self.interchange.smart_child(self.projects.current.key);
        if self.projects.picking.is_some() {
            return;
        }
        let kind = if legacy {
            SaveKind::Legacy
        } else if change_path && !self.android {
            SaveKind::As
        } else {
            SaveKind::Copy
        };
        self.projects.picking = Some(SavePicker {
            key: self.projects.current.key,
            kind: Some(kind),
            after_history: self.resources.cold.pending_step(),
        });
        let suffix = if legacy {
            " - 兼容版"
        } else if change_path {
            ""
        } else {
            " - 副本"
        };
        self.requests.push(Request::SaveAs {
            name: format!("{}{suffix}.mds", safe_name(&self.projects.current.title)),
        });
    }
    pub fn project_destination(&mut self, path: Option<PathBuf>) {
        let (Some(picker), Some(path)) = (self.projects.picking.take(), path) else {
            return;
        };
        if self.projects.current.key != picker.key {
            self.message = "工程已切换，请重新选择另存位置".into();
            return;
        }
        let Some(kind) = picker.kind else {
            self.message = Self::HISTORY_SAVE_REFUSED.into();
            return;
        };
        if self.projects.contains(&path).is_some()
            || self.projects.current.source.as_ref() == Some(&path)
        {
            self.message = "请为副本选择新的文件名，已打开的工程和导入原件不能覆盖".into();
            return;
        }
        self.projects.current.io.request_at_cursor(
            Destination::Named(path, kind), self.resources.cold.pending_step());
        self.context.request_repaint();
    }
    const HISTORY_SAVE_REFUSED: &str = "撤销或重做未完成，随后的保存请求已取消。请确认画面后重新保存或重新选择另存位置";

    pub(crate) fn finish_history_saves(&mut self, applied: bool) {
        let mut rejected = self.projects.current.io.finish_history(applied);
        if let Some(picker) = &mut self.projects.picking
            && std::mem::take(&mut picker.after_history) && !applied
        {
            picker.kind = None;
            rejected = true;
        }
        if rejected {
            if !self.message.is_empty() { self.message.push('。'); }
            self.message.push_str(Self::HISTORY_SAVE_REFUSED);
        }
    }
    pub fn save_project(&mut self) {
        if self.ai_guard(None){return;}
        if !self.can_leave_fill()||!self.selection_finish(){return;}
        if self.keep_canvas_draft() { return; }
        self.history_on_save();
        if self.smart_save(){return;}
        self.projects.current.io.request_at_cursor(
            Destination::Library, self.resources.cold.pending_step());
        self.context.request_repaint();
    }
    pub fn prompt_close(&mut self, all: bool) {
        if self.projects.leaving.is_some() || self.close { return; }
        if self.ai_guard(Some(all)){return;}
        if !self.can_leave_fill()||!self.selection_finish()||!self.actions_finish(){return;}
        if self.keep_canvas_draft() { return; }
        self.finish_ink();
        if self.guard_refused_stroke() { return; }
        if all {
            if self.close_embedded_first(){return;}
        }else{
            if let Some(key)=self.interchange.smart_descendant(self.projects.current.key){
                self.choose_tab(key);
                self.message="请先完成内部原稿编辑，再关闭原工程".into();
                return;
            }
            if self.smart_back(){return;}
        }
        if self
            .lan
            .confirm_before_close(self.projects.current.key, all)
        {
            self.submit_lan();
            self.context.request_repaint();
            return;
        }
        let kind = if all { Closing::All } else { Closing::Tab };
        if self.editor.unsaved() || (all && self.projects.any_dirty(&self.editor)) {
            self.projects.closing = Some(kind);
            self.close = true;
        } else {
            self.projects.leaving = Some(kind);
            self.poll_close();
        }
    }
    fn poll_close(&mut self) {
        let Some(mode) = self.projects.leaving else {
            return;
        };
        let pending = if mode == Closing::All {
            self.projects.io_pending()
        } else {
            self.projects.current.io.busy()
        };
        // The close command flushed the contact that existed at that time.
        // Do not abandon a newer one, including a stroke whose final packet
        // has not yet been acknowledged by the raster thread.
        if self.input.contact.is_some() || self.keep_canvas_draft() {
            self.cancel_close();
            return;
        }
        if pending || self.paint.busy() || self.editor.drawing() || self.filters.busy() || self.edits.busy() || self.interchange.busy() || self.typography.busy() || self.paths.busy()||self.aids.busy()||self.retouch.busy()||self.history_tools.busy()||self.scaling.busy()||self.patterns.busy()||self.gradient.busy()||self.styles.busy()||self.bucket.busy()||self.measures.busy()||self.actions.busy(){
            self.context
                .request_repaint_after(Duration::from_millis(32));
            return;
        }
        let dirty = (self.editor.unsaved() && !self.projects.current.io.discarding(&self.editor))
            || (mode == Closing::All && self.projects.tabs.iter().any(Tab::needs_save));
        if dirty {
            self.cancel_close();
            self.projects.closing = Some(mode);
            self.close = true;
            return;
        }
        // A failed document save takes precedence over background work. Stop
        // leaving as soon as we can report it, even on a cold library load.
        if mode == Closing::All
            && (self.materials.busy()
                || self.gallery.busy()
                || self.catalogue.busy()
                || self.shortcuts.busy()
                || self.paths.saving()
                || self.actions.saving()
                || self.dock.colors_busy())
        {
            self.context
                .request_repaint_after(Duration::from_millis(32));
            return;
        }
        self.projects.leaving = None;
        if mode == Closing::All {
            self.requests.push(Request::Exit);
        } else {
            self.remove_active();
        }
    }
    pub fn cancel_close(&mut self) {
        self.projects.current.io.discard = None;
        for tab in &mut self.projects.tabs {
            tab.file.io.discard = None;
        }
        self.close = false;
        self.projects.refused_on_leave = false;
        self.projects.closing = None;
        self.projects.leaving = None;
    }
    pub fn flush_projects(&mut self) {
        self.selection_finish();
        if !self.data.is_absolute() {
            return;
        }
        if self.editor.committed_unsaved() && !self.projects.current.io.discarding(&self.editor) {
            self.projects.current.io.request(Destination::Library);
        }
        for tab in &mut self.projects.tabs {
            if tab.needs_save() {
                tab.file.io.request(Destination::Library);
            }
        }
        self.tick_projects();
    }
    pub fn tick_projects(&mut self) {
        // A close or activation requested while the worker was still
        // running must not consume a clean editor on the final refusal.
        if self.paint.refused_contact
            && (self.close || self.projects.leaving.is_some() || self.projects.awaiting_open())
        {
            self.guard_refused_stroke();
        }
        let Ok(pool) = self.resources.queue() else {
            return;
        };
        self.poll_loads(&pool);
        self.tick_writes(&pool);
        self.tick_hibernation(&pool);
        self.poll_close();
    }
    pub fn project_wake(&self, ctx: &egui::Context) {
        let p = &self.projects;
        if let Some(wait)=p.journal_cache.remaining(){
            ctx.request_repaint_after(wait.max(Duration::from_millis(50)));
        }
        if p.ready.is_some()
            || p.activate.is_some()
            || p.listing.is_some()
            || p.rescan.is_some()
            || p.archiving.is_some()
            || p.tabs.iter().any(Tab::busy)
        {
            // A ready result, an unsubmitted activation or a dirty
            // project can still require action on the next UI tick.
            // Only stretch the watchdog when we have a worker wake.
            let awaiting = p.activate.is_none_or(|id| {
                p.tabs.iter().any(|t| t.file.key == id && t.hydrating())
            });
            let waiting = self.wake.active() && awaiting && p.ready.is_none()
                && p.opening.is_none() && !p.io_pending() && !p.any_dirty(&self.editor);
            let millis = match (waiting, p.activate.is_some()) {
                (true, true) => 96,
                (true, false) => 250,
                (false, _) => 32,
            };
            ctx.request_repaint_after(Duration::from_millis(millis));
        } else if p.opening.is_some() || p.io_pending() {
            // The pool wakes the native loop after publishing a read or
            // write. Keep a fallback for discarded jobs, and poll quickly
            // if a save still needs admission or a loaded tab needs action.
            let quiet = self.wake.active()
                && (self.low_memory() || self.resources.compact() || self.thermal.unwrap_or(0) >= 3)
                && (!p.io_pending() || p.has_active_save());
            ctx.request_repaint_after(Duration::from_millis(if quiet { 250 } else { 32 }));
        } else if self.data.is_absolute()
            && (self.editor.committed_unsaved() || p.tabs.iter().any(Tab::dirty))
        {
            // A live stroke alone has no saveable revision. Input and the
            // raster lane already wake the desk, including on the final seal.
            // Only the foreground writer is deferred by a contact.
            let dt = std::iter::once((&p.current, self.editor.committed_unsaved(), self.save_controlled()))
                .chain(p.tabs.iter().map(|t| (&t.file, t.dirty(), false)))
                .filter(|(_, dirty, _)| *dirty)
                .map(|(f, _, controlled)| f.io.next_wake(self.now, p.delay_ms, controlled))
                .fold(2_f64, f64::min);
            ctx.request_repaint_after(Duration::from_secs_f64(dt.clamp(0.025, 2.)));
        } else if p.dormant_after > 0 && self.resources.limits.scratch != 0
            && p.tabs.iter().any(|t| {
                (self.thermal.unwrap_or(0) < 5 || self.low_memory() || t.force)
                    && t.unpinned(p.tabs_ui.visible_key(), &self.lan, &self.interchange)
            })
        {
            ctx.request_repaint_after(Duration::from_secs((self.idle_tab_delay() as u64).clamp(1, 30)));
        }
    }
    fn reset_for_project(&mut self) {
        self.shell.last_selection = None;
        self.shell.hot = None;
        self.dock.clear_layer_state();
        self.paint.sharing = self.lan.sharing(self.projects.current.key);
        self.input = Default::default();
        self.projection = Default::default();
        self.dock.release_textures();
        self.resources.trim_gpu = true;
        self.projects.history_open = false;
        self.projects.listing = None;
        self.projects.versions.clear();
        self.projects.report_open = !self.projects.current.warning.is_empty();
        self.projects.latest.clear();
        self.context.request_repaint();
    }
}
