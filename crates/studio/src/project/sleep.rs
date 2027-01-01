//! Inactive projects keep independent undo stacks and views. Refuse to
//! evict any active data until a verified archive is available.
use super::*;
use mousedraw_canvas::{HistoryId, Suspended, history::ColdSnapshot};
use mousedraw_workset::{FrozenDocument, Spool, VerifiedThaw};
use std::mem;
#[cfg(test)]
mod thermal;
#[cfg(test)]
mod wait;
#[cfg(test)]
mod snapshots;
#[cfg(test)]
mod timers;

pub(super) enum Body {
    Live(Box<Editor>),
    OnDisk(Box<Suspended>, FrozenDocument),
    Moving,
}
impl Body {
    pub(super) fn editor_mut(&mut self) -> Option<&mut Editor> {
        match self {
            Body::Live(e) => Some(e),
            _ => None,
        }
    }
}
enum Source<Versions> {
    Active(u64, Document),
    History(Versions),
}

fn source(editor: &Editor, snapshot: fn(&Editor) -> Option<(u64, Document)>)
    -> Result<Source<impl ExactSizeIterator<Item = (HistoryId, ColdSnapshot)> + use<>>, String>
{
    if let Some(versions) = editor.hibernation_snapshots() {
        return Ok(Source::History(versions));
    }
    let (revision, doc) = snapshot(editor).ok_or("休眠工作内存不足，已保留画稿")?;
    Ok(Source::Active(revision, doc))
}

enum SavedVersions {
    Active(u64, FrozenDocument),
    History(Vec<(HistoryId, FrozenDocument)>),
}
struct Freeze {
    root: PathBuf,
    task: Ticket<(Spool, SavedVersions)>,
    idle: bool,
}
pub struct Tab {
    pub file: Project,
    pub(super) body: Body,
    pub view: View,
    cold: ColdHistory,
    pub parked_at: f64,
    pending: Option<Freeze>,
    reading: Option<Ticket<VerifiedThaw>>,
    retry: f64,
    pub force: bool,
}
impl Tab {
    pub(super) fn background(file: Project, editor: Editor, now: f64) -> Self {
        Self {
            file,
            view: View::new(editor.doc().dimensions()),
            body: Body::Live(Box::new(editor)),
            cold: Default::default(),
            parked_at: now,
            pending: None,
            reading: None,
            retry: 0.,
            force: false,
        }
    }
    pub fn dirty(&self) -> bool {
        matches!(&self.body,Body::Live(e) if e.unsaved())
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.reading.is_some()
    }
    pub(super) fn hydrating(&self) -> bool {
        self.reading.is_some()
    }
    pub fn resident(&self) -> bool {
        matches!(self.body, Body::Live(_))
    }
    // A pinned project needs a real state transition (e.g. leaving the
    // split view) before the clock can make it eligible for hibernation.
    pub(super) fn unpinned(
        &self,
        paired: Option<u64>,
        lan: &crate::lan::Lan,
        interchange: &crate::interchange::Interchange,
    ) -> bool {
        self.resident() && paired != Some(self.file.key)
            && !lan.sharing(self.file.key) && !interchange.smart_tab(self.file.key)
    }
    pub fn bytes(&self) -> usize {
        match &self.body {
            Body::Live(e) => e
                .doc()
                .stored_tiles()
                .saturating_mul(mousedraw_canvas::tiles::BYTES)
                .saturating_add(e.history_bytes()),
            Body::OnDisk(_, archive) => archive.disk_bytes() as usize,
            _ => 0,
        }
    }
    pub fn discard(&mut self) {
        if let Some(e) = self.body.editor_mut() {
            self.file.io.confirm_discard(e);
        }
    }
    pub(super) fn needs_save(&self) -> bool {
        matches!(&self.body, Body::Live(e) if e.unsaved() && !self.file.io.discarding(e))
    }
    pub(super) fn cancel_hydrate(&mut self) {
        self.reading = None;
    }
    pub(super) fn hydrate(
        &mut self, pool: &Scheduler, budget: usize, cache: &mds::JournalCache,
    ) -> Result<bool, String> {
        self.pending = None;
        match &self.body {
            Body::Live(_) => return Ok(true),
            Body::Moving => return Ok(false),
            Body::OnDisk(_, archive) => {
                if self.reading.is_none() {
                    let bytes = archive.restore_bytes().saturating_add(1 << 20);
                    if bytes > budget {
                        return Err("此工程超过工作内存上限，请先在性能设置中调高上限".into());
                    }
                    let archive = archive.clone();
                    self.reading = Some(pool.submit(Priority::Interactive, bytes, move |ctx| {
                        archive.thaw_verified(ctx, budget)
                    })?);
                }
            }
        }
        if let Some(ticket) = self.reading.as_mut()
            && let Some(result) = ticket.try_take()
        {
            self.reading = None;
            let thaw = result?;
            if let Body::OnDisk(shell, _) = mem::replace(&mut self.body, Body::Moving) {
                // This exact tab still owns its suspended editor. Only
                // reconnect proven immutable planes, before handing any
                // editable owner to the caller. A missing or shared index
                // is a cache miss and cannot block resuming the editor.
                #[cfg(feature = "save-trace")]
                let start = std::time::Instant::now();
                let _main = self.file.base.as_mut().map_or(0, |stamp| stamp.rebind(&thaw));
                let _journal = self.file.io.rebind_after_wake(cache, &thaw);
                #[cfg(feature = "save-trace")]
                eprintln!("wake_rebind planes={_main} journal={_journal} us={}", start.elapsed().as_micros());
                self.body = Body::Live(Box::new(shell.resume(thaw.into_document())));
                return Ok(true);
            }
        }
        Ok(false)
    }
    fn freeze(
        &mut self,
        pool: &Scheduler,
        root: PathBuf,
        disk: Option<Spool>,
        limit: u64,
        urgent: bool,
    ) -> Result<(), String> {
        let Some(editor) = self.body.editor_mut() else {
            return Ok(());
        };
        let pending = source(editor, Editor::try_snapshot)?;
        let path = root.clone();
        let restore_limit = pool.stats().memory_limit;
        let prior = self.cold.older.values().next().cloned();
        let task = pool.submit(
            if urgent {
                Priority::Background
            } else {
                Priority::Idle
            },
            2 << 20,
            move |ctx| {
                let spool = match disk {
                    Some(v) => v,
                    None => Spool::new(path, limit)?,
                };
                let budget = restore_limit.saturating_sub(1 << 20);
                let saved = match pending {
                    Source::History(versions) => {
                        let docs = versions.map(|(key, snapshot)| {
                            let doc = snapshot.try_into_document()
                                .ok_or("暂存工作内存不足，已保留原有历史记录")?;
                            ColdHistory::check_restore(&doc, restore_limit)?;
                            Ok((key, doc))
                        });
                        SavedVersions::History(spool.freeze_owned_run(docs, prior.as_ref(), budget, ctx)?)
                    }
                    Source::Active(revision, doc) => {
                        ColdHistory::check_restore(&doc, restore_limit)?;
                        let snap = spool.freeze_owned_history(doc, prior.as_ref(), budget, ctx)?;
                        SavedVersions::Active(revision, snap)
                    }
                };
                Ok((spool, saved))
            },
        )?;
        self.pending = Some(Freeze { root, task, idle: !urgent });
        Ok(())
    }
    fn accept(&mut self, restore_limit: usize) -> Result<Option<(PathBuf, Spool)>, String> {
        let Some(job) = &mut self.pending else {
            return Ok(None);
        };
        let Some(result) = job.task.try_take() else {
            return Ok(None);
        };
        let job = self.pending.take().unwrap();
        let (spool, saved) = result?;
        let fits = |s: &FrozenDocument| s.restore_bytes().saturating_add(1 << 20) <= restore_limit;
        let budget_ok = match &saved {
            SavedVersions::Active(_, s) => fits(s),
            SavedVersions::History(rows) => rows.iter().all(|(_, s)| fits(s)),
        };
        if !budget_ok {
            return Err("工作内存上限已改变，暂不休眠此工程".into());
        }
        match saved {
            SavedVersions::History(rows) => {
                if let Some(editor) = self.body.editor_mut() {
                    // park() drops the resident copy. Reserve the whole batch
                    // before releasing even the first still-matching entry.
                    self.cold.older.try_reserve(rows.len())
                        .map_err(|_| "休眠工作内存不足，已保留原有历史记录")?;
                    for (id, snapshot) in rows {
                        self.cold.accept(editor, id, snapshot);
                    }
                }
            }
            SavedVersions::Active(revision, snapshot) => {
                if self.body.editor_mut().is_some_and(|e| {
                    e.revision() == revision && e.suspendable() && !e.unsaved()
                })
                    && let Body::Live(editor) = mem::replace(&mut self.body, Body::Moving)
                {
                    self.body = match editor.suspend() {
                        Ok(state) => Body::OnDisk(Box::new(state), snapshot),
                        Err(e) => Body::Live(Box::new(e)),
                    };
                    self.force = false;
                }
            }
        }
        Ok(Some((job.root, spool)))
    }
}

impl Desk {
    pub(super) fn idle_tab_delay(&self) -> u32 {
        let seconds = self.projects.dormant_after;
        if self.resources.compact() && self.resources.adaptive.limited() {
            seconds.min(15)
        } else {
            seconds
        }
    }

    pub fn choose_tab(&mut self, key: u64) {
        if !self.can_leave_fill()||!self.selection_finish()||!self.actions_finish(){return;}
        if key == self.projects.current.key {
            self.gallery.open = false;
            if let Some(path) = &self.projects.current.path {
                self.gallery.recent(path.clone());
            }
            self.projects.activate = None;
            return;
        }
        if self.keep_canvas_draft() { return; }
        if !self.projects.tabs.iter().any(|t| t.file.key == key) {
            return;
        }
        if self.guard_refused_stroke() { return; }
        for t in &mut self.projects.tabs {
            if t.file.key != key {
                t.reading = None;
            }
        }
        self.projects.activate = Some(key);
        self.context.request_repaint();
    }
    pub fn next_project(&mut self, reverse: bool) {
        if let Some(key) = self
            .projects
            .tabs_ui
            .adjacent(self.projects.current.key, reverse)
        {
            self.choose_tab(key);
            return;
        }
        if let Some(tab) = if reverse {
            self.projects.tabs.last()
        } else {
            self.projects.tabs.first()
        } {
            self.choose_tab(tab.file.key);
        }
    }
    pub(super) fn activate_editor(
        &mut self,
        file: Project,
        editor: Editor,
        bank: ColdHistory,
        view: Option<View>,
    ) {
        self.submit_lan();
        if self.resources.cold.pending_step() { self.finish_history_saves(false); }
        self.resources.cold.pause();
        let view = view.unwrap_or_else(|| View::new(editor.doc().dimensions()));
        let previous = mem::replace(&mut self.projects.current, file);
        self.gallery.open = false;
        if let Some(path) = &self.projects.current.path {
            self.gallery.recent(path.clone());
        }
        let old = mem::replace(&mut self.editor, editor);
        let cold = mem::replace(&mut self.resources.cold, bank);
        let old_view = mem::replace(&mut self.view, view);
        if !(self.projects.blank
            && old.revision() == 0
            && !old.unsaved()
            && !previous.io.busy()
            && previous.path.is_none())
        {
            self.projects.tabs.push(Tab {
                file: previous,
                body: Body::Live(Box::new(old)),
                view: old_view,
                cold,
                parked_at: self.now,
                pending: None,
                reading: None,
                retry: 0.,
                force: false,
            });
        }
        self.projects.blank = false;
        self.projects.activate = None;
        self.reset_for_project();
    }
    pub(super) fn remove_active(&mut self) {
        if self.lan.sharing(self.projects.current.key) {
            self.end_sharing();
        }
        let file = Project::blank(&self.projects.root, &self.projects.store);
        let doc = Document::new(1920, 1080, mousedraw_canvas::Depth::Sixteen).unwrap();
        let view = View::new(doc.dimensions());
        let old = mem::replace(&mut self.resources.cold, ColdHistory::default());
        let editor = mem::replace(&mut self.editor, Editor::new(doc));
        if let Ok(pool) = self.resources.queue()
            && let Ok(t) = pool.submit(Priority::Background, 1, move |_| {
                drop((old, editor));
                Ok(())
            })
        {
            t.detach();
        }
        self.view = view;
        self.projects.current = file;
        self.projects.blank = true;
        self.reset_for_project();
        if let Some(last) = self.projects.tabs.last() {
            self.choose_tab(last.file.key);
        } else {
            self.show_gallery();
        }
    }
    pub(super) fn tick_hibernation(&mut self, pool: &Scheduler) {
        let low = self.low_memory();
        let idle_seconds = self.idle_tab_delay();
        let idle_paused = self.thermal.unwrap_or(0) >= 5;
        let busy = self.save_controlled() || self.close;
        if !busy && let Some(id) = self.projects.activate && self.keep_canvas_draft() {
            self.projects.activate = None;
            if self.projects.tabs_ui.visible_key() != Some(id)
                && let Some(tab) = self.projects.tabs.iter_mut().find(|t| t.file.key == id)
            {
                tab.reading = None;
            }
        }
        if !busy && let Some(id) = self.projects.activate && self.can_leave_fill()&&self.selection_finish(){
            let Some(i) = self.projects.tabs.iter().position(|t| t.file.key == id) else {
                self.projects.activate = None;
                return;
            };
            match self.projects.tabs[i].hydrate(pool, self.resources.limits.bytes(), &self.projects.journal_cache) {
                Ok(true) => {
                    let tab = self.projects.tabs.remove(i);
                    if let Body::Live(editor) = tab.body {
                        self.activate_editor(tab.file, *editor, tab.cold, Some(tab.view));
                        self.message.clear();
                    }
                }
                Ok(false) => {
                    self.message = "正在唤醒休眠工程…".into();
                }
                Err(e) => {
                    self.message = e;
                    self.projects.activate = None;
                }
            }
            return;
        }
        let r = &mut self.resources;
        let p = &mut self.projects;
        for tab in &mut p.tabs {
            if tab.pending.is_some() {
                if r.limits.scratch == 0 {
                    tab.pending = None;
                    tab.force = false;
                    continue;
                }
                match tab.accept(r.limits.bytes()) {
                    Ok(Some((root, spool))) => {
                        if r.limits.root(&self.data).ok().as_ref() == Some(&root) {
                            spool.set_limit(u64::from(r.limits.scratch) << 20);
                            r.spool = Some((root, spool));
                        }
                    }
                    Err(e) => {
                        tab.force = false;
                        tab.retry = self.now + 60.;
                        r.warning = e.clone();
                        self.message = e;
                    }
                    _ => {}
                }
                // At critical temperatures the scheduler suspends Idle
                // indefinitely. Do not hold a stale document snapshot there
                // or let it block an explicit / low-memory request. Only the
                // verified result in accept() can replace the live editor.
                if (idle_paused || low || tab.force)
                    && tab.pending.as_ref().is_some_and(|job| job.idle)
                {
                    tab.pending = None;
                    continue;
                }
                return;
            }
        }
        if busy
            || !self.data.is_absolute()
            || r.limits.scratch == 0
            || r.cold.busy()
            || p.leaving.is_some()
        {
            return;
        }
        let paired = p.tabs_ui.visible_key();
        let Some(tab) = p.tabs.iter_mut().find(|t| {
            t.unpinned(paired, &self.lan, &self.interchange)
                && !t.dirty()
                && !t.file.io.busy()
                && !t.busy()
                && self.now >= t.retry
                && (t.force
                    || low
                    || !idle_paused && idle_seconds > 0
                        && self.now - t.parked_at >= idle_seconds as f64)
        }) else {
            return;
        };
        let Ok(root) = r.limits.root(&self.data) else {
            return;
        };
        let spool = r
            .spool
            .as_ref()
            .filter(|(d, _)| *d == root)
            .map(|(_, d)| d.clone());
        if let Err(e) = tab.freeze(
            pool,
            root,
            spool,
            u64::from(r.limits.scratch) << 20,
            low || tab.force,
        ) {
            tab.retry = self.now + 15.;
            self.message = e;
        }
    }
}
