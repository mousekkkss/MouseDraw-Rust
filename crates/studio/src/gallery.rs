//! Workbench gallery. All I/O, project decoding, first-pass indexing and
//! filtering run on the common workset. The UI owns only immutable results.
mod cache;
mod cards;
mod dialogs;
mod input;
mod organization;
mod skin;
#[cfg(test)]
mod tests;

use crate::{
    Phase, Pointer, Request, Source,
    desk::Desk,
    dock::chrome::{cell, glyph},
    widgets::color,
};
use egui::{
    Align2, Color32 as C, Context, FontId, Key, Modifiers, Pos2, Rect, Sense, Shape, Stroke,
    StrokeKind, Ui, Vec2, pos2, vec2,
};
use lucide_icons::Icon;
use mousedraw_canvas::Document;
use mousedraw_gallery::{
    self as model, Bank, Card, Job, Kind, Mode, Page, Place, Query, Sort, State, View,
};
use mousedraw_workset::{Priority, Scheduler, Ticket};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

type Items = Vec<Arc<Card>>;
type Loaded = Option<Result<(State, Option<String>), String>>;
struct Scan {
    bank: Arc<Bank>,
    folders: Items,
    projects: Items,
    state: Loaded,
    initial_mode: Mode,
}
impl Scan {
    fn new(bank: Bank, state: Loaded, ctx: &mousedraw_workset::Context) -> Result<Self, String> {
        let mut folders = vec![];
        let mut projects = vec![];
        let mut initial_mode = if bank.entries.is_empty() {
            Mode::Samples
        } else {
            Mode::Folder
        };
        for (i, row) in bank.entries.values().enumerate() {
            if i % 512 == 0 {
                ctx.checkpoint()?;
            }
            match row.kind {
                Kind::Folder => folders.push(row.clone()),
                Kind::Project => {
                    initial_mode = Mode::Projects;
                    if row
                        .path
                        .rsplit_once('.')
                        .is_some_and(|(_, suffix)| suffix.eq_ignore_ascii_case("mds"))
                    {
                        projects.push(row.clone());
                    }
                }
                _ => {}
            }
        }
        projects.sort_by_key(|row| std::cmp::Reverse(row.time));
        Ok(Self {
            bank: Arc::new(bank),
            folders,
            projects,
            state,
            initial_mode,
        })
    }
}
type Export = (Items, bool);
type Operation = (Job, Items);
struct Completed {
    count: usize,
    error: Option<String>,
    state: Option<Arc<State>>,
}
struct Progress {
    label: &'static str,
    total: usize,
    done: Arc<AtomicUsize>,
}
impl Progress {
    fn new(label: &'static str, total: usize) -> Self {
        Self {
            label,
            total: total.max(1),
            done: Arc::default(),
        }
    }
    fn status(&self) -> String {
        let done = self.done.load(Ordering::Relaxed).min(self.total);
        format!("{}　{} / {}", self.label, done, self.total)
    }
}
struct Filtered {
    page: Arc<Page>,
    current: Option<(String, Option<usize>)>,
    anchor: Option<(String, Option<usize>)>,
}
impl Filtered {
    fn new(page: Page, current: Option<String>, anchor: Option<String>) -> Self {
        let find = |key: String| {
            let index = page.items.iter().position(|c| c.key == key);
            (key, index)
        };
        let current = current.map(find);
        let anchor = anchor.map(find);
        Self {
            page: Arc::new(page),
            current,
            anchor,
        }
    }
}
enum Resume {
    File(PathBuf),
    Study(Document, String),
}
#[derive(Default)]
struct Jobs {
    scan: Option<Ticket<Scan>>,
    filter: Option<Ticket<Filtered>>,
    save: Option<Ticket<()>>,
    study: Option<Ticket<Document>>,
    operation: Option<Ticket<Completed>>,
    exporting: Option<Ticket<()>>,
    history: Option<Ticket<Vec<mousedraw_mds::Version>>>,
    organization: Option<Ticket<Vec<organization::Incoming>>>,
}

#[derive(Default)]
struct Work {
    tasks: Jobs,
    progress: Option<Progress>,
    recent: Vec<PathBuf>,
    load: bool,
    read_only: bool,
    refresh: bool,
    filter: bool,
    filter_due: Option<Instant>,
    reveal_active: bool,
    rescan_due: Option<Instant>,
    dirty: bool,
    save_due: Option<Instant>,
    operation: Option<Operation>,
    pick: Option<Export>,
    save_as: Option<(PathBuf, Export)>,
    study: Option<u8>,
    history: Option<Arc<Card>>,
    choose_organization: bool,
    organization: Option<PathBuf>,
}
impl Work {
    fn busy(&self) -> bool {
        self.tasks.operation.is_some()
            || self.tasks.exporting.is_some()
            || self.tasks.study.is_some()
            || self.operation.is_some()
            || self.save_as.is_some()
            || self.study.is_some()
            || self.organization.is_some()
            || self.tasks.organization.is_some()
    }
}

#[derive(Default)]
struct Selection {
    focus: usize,
    anchor: Option<usize>,
    multi: bool,
    keys: BTreeSet<String>,
    reveal: bool,
}

pub struct Gallery {
    pub open: bool,
    root: PathBuf,
    bank: Arc<Bank>,
    folders: Items,
    projects: Items,
    page: Arc<Page>,
    state: Arc<State>,
    query: Query,
    work: Work,
    ready: bool,
    initial: bool,
    was_open: bool,
    choose: Selection,
    search_focus: bool,
    cache: cache::Cache,
    gesture: input::Gestures,
    dialog: Option<dialogs::Dialog>,
    preview: Option<input::Look>,
    launch: Option<Arc<Card>>,
    export: Option<Export>,
    pending_share: Option<PathBuf>,
    message: String,
    status_at: Option<Instant>,
    scroll: f32,
    metrics: Option<model::Metrics>,
    wheel: Option<Instant>,
    study_title: String,
    transitioning: Option<(i32, Instant)>,
    versions: Vec<mousedraw_mds::Version>,
    history_issue: String,
}
impl Default for Gallery {
    fn default() -> Self {
        Self {
            open: true,
            root: PathBuf::new(),
            bank: Arc::default(),
            folders: vec![],
            projects: vec![],
            page: Arc::default(),
            state: Arc::default(),
            query: Query::default(),
            work: Work::default(),
            ready: false,
            initial: true,
            was_open: false,
            choose: Selection::default(),
            search_focus: false,
            cache: cache::Cache::default(),
            gesture: input::Gestures::default(),
            dialog: None,
            preview: None,
            launch: None,
            export: None,
            pending_share: None,
            message: String::new(),
            status_at: None,
            scroll: 0.,
            metrics: None,
            wheel: None,
            study_title: String::new(),
            transitioning: None,
            versions: vec![],
            history_issue: String::new(),
        }
    }
}
impl Gallery {
    pub(crate) fn pause_covers(&mut self) {
        self.cache.pause();
    }
    fn finish_covers(&mut self, pool: &Scheduler, ctx: &Context, opening: bool) {
        // The gallery can stay on screen for several more frames. A
        // failed or cancelled open will resume normal requests next frame.
        if opening || self.launch.is_some()
            || self.work.study.is_some() || self.work.tasks.study.is_some()
        {
            self.pause_covers();
        } else {
            self.cache.submit(pool, &self.root, ctx);
        }
    }
    pub fn release_textures(&mut self) {
        self.cache = cache::Cache::default();
    }
    pub fn recent(&mut self, path: PathBuf) {
        self.work.recent.retain(|p| p != &path);
        self.work.recent.push(path);
        self.refresh();
    }
    pub fn refresh(&mut self) {
        self.cache.clear_failures();
        self.work.load |= self.work.read_only;
        self.work.refresh = true;
    }
    pub fn choosing_organization(&self) -> bool {
        self.work.choose_organization
    }
    pub fn organization_path(&mut self, path: Option<PathBuf>) -> bool {
        if !std::mem::take(&mut self.work.choose_organization) {
            return false;
        }
        self.work.organization = path;
        true
    }
    pub fn export_path(&mut self, path: Option<PathBuf>) -> bool {
        let Some(choice) = self.work.pick.take() else {
            return false;
        };
        if let Some(dest) = path {
            self.work.save_as = Some((dest, choice));
        }
        true
    }
    pub fn modal(&self) -> bool {
        self.dialog.is_some() || self.preview.is_some() || self.work.busy()
    }
    pub fn busy(&self) -> bool {
        self.root.is_absolute()
            && (self.work.busy() || self.work.tasks.save.is_some() || self.work.dirty)
    }
    fn notice(&mut self, text: impl Into<String>) {
        self.message = text.into();
        self.status_at = Some(Instant::now());
    }
    fn changed(&mut self) {
        if !self.work.read_only && !self.work.load {
            self.work.dirty = true;
            self.work.save_due = Some(Instant::now() + Duration::from_millis(140));
        }
    }
    fn update(&mut self) -> &mut State {
        self.changed();
        Arc::make_mut(&mut self.state)
    }
    fn filter(&mut self) {
        self.work.filter = true;
        self.work.filter_due = None;
        self.work.tasks.filter = None;
    }
    fn reset(&mut self) {
        // A fresh query cannot act on stale rows while its task is pending.
        self.page = Arc::new(Page {
            counts: self.page.counts,
            ..Default::default()
        });
        self.choose = Selection::default();
        self.work.reveal_active = false;
        self.scroll = 0.;
        self.preview = None;
        self.transitioning = None;
        self.gesture.clear_press();
        self.filter();
    }
    fn search_changed(&mut self) {
        self.query.inside.clear();
        self.reset();
        if !self.query.search.is_empty() && self.bank.entries.len() > 4096 {
            self.work.filter_due = Some(Instant::now() + Duration::from_millis(65));
        }
    }
    fn page_ready(&mut self, filtered: Filtered) {
        let locate = |i: usize, prepared: &Option<(String, Option<usize>)>| {
            let previous = self.page.items.get(i)?;
            if let Some((key, position)) = prepared
                && key == &previous.key
            {
                return *position;
            }
            // Only needed if the focus moved while the worker was sorting.
            filtered
                .page
                .items
                .iter()
                .position(|row| row.key == previous.key)
        };
        let current = locate(self.choose.focus, &filtered.current);
        let anchor = self.choose.anchor.and_then(|i| locate(i, &filtered.anchor));
        if current.is_none() {
            self.preview = None;
        }
        self.choose.focus = current.unwrap_or_else(|| {
            self.choose
                .focus
                .min(filtered.page.items.len().saturating_sub(1))
        });
        self.choose.anchor = anchor;
        self.choose.reveal |= std::mem::take(&mut self.work.reveal_active);
        self.gesture.abort_drag();
        self.transitioning = None;
        self.page = filtered.page;
    }
    fn switch(&mut self, mode: Mode) {
        self.initial = false;
        let folder = if mode == Mode::Folder {
            self.query.folder.clone()
        } else {
            String::new()
        };
        self.query = Query {
            mode,
            folder,
            ..Default::default()
        };
        self.reset();
    }
    fn folder(&mut self, path: String) {
        self.query.folder = path;
        self.switch(Mode::Folder);
    }
    fn view(&mut self, v: View) {
        self.update().view = v;
        if v == View::Gallery {
            self.choose.multi = false;
            self.choose.keys.clear();
        }
        self.choose.reveal = true;
        self.metrics = None;
        self.gesture.clear_press();
    }
    fn sort(&mut self, by: Sort) {
        if !self.query.inside.is_empty() {
            return;
        }
        let organized = self.query.organized();
        let state = self.update();
        state.asc = if state.sort == by {
            !state.asc
        } else {
            matches!(by, Sort::Name | Sort::Kind)
        };
        state.sort = by;
        if organized {
            state.layout.manual = by == Sort::Manual;
        }
        self.work.reveal_active = true;
        self.filter();
    }
    fn current(&self) -> Option<Arc<Card>> {
        self.page.items.get(self.choose.focus).cloned()
    }
    fn picked(&self) -> Items {
        self.page
            .items
            .iter()
            .filter(|c| self.choose.keys.contains(&c.key))
            .cloned()
            .collect()
    }
    fn star(&mut self, card: &Card) {
        if card.virtual_row() {
            return;
        }
        let state = self.update();
        if !state.stars.remove(&card.key) {
            state.stars.insert(card.key.clone());
        } else if self.query.mode == Mode::Star && self.query.search.is_empty() {
            self.choose.keys.remove(&card.key);
        }
        self.filter();
    }
    fn select(&mut self, index: usize) {
        self.choose.focus = index.min(self.page.items.len().saturating_sub(1));
        self.choose.reveal = true;
    }
    fn step(&mut self, delta: i32) {
        let n = self.page.items.len() as i32;
        if n <= 1 {
            return;
        }
        let index = (self.choose.focus as i32 + delta).rem_euclid(n);
        self.transitioning = Some((delta, Instant::now()));
        self.select(index as usize);
    }
    #[cfg(feature = "open-probe")]
    pub(crate) fn probe_ready(&self) -> bool {
        self.ready && !self.work.busy() && self.current().is_some_and(|c| !c.virtual_row())
    }
    fn open_card(&mut self, card: Arc<Card>) {
        #[cfg(feature = "open-probe")]
        crate::open_probe::event("activate");
        if self.work.busy() {
            return;
        }
        self.preview = None;
        self.dialog = None;
        match card.kind {
            Kind::Stack => {
                self.query.inside = card.key.clone();
                self.reset();
            }
            Kind::Folder => self.folder(card.path.clone()),
            Kind::Study(i) => {
                self.study_title = card.title.clone();
                self.work.study = Some(i);
            }
            _ => {
                self.pause_covers();
                self.launch = Some(card);
            }
        }
    }
    fn enter_root(&mut self, root: PathBuf) {
        let work = Work {
            load: true,
            refresh: true,
            recent: std::mem::take(&mut self.work.recent),
            tasks: Jobs {
                save: self.work.tasks.save.take(),
                ..Default::default()
            },
            ..Default::default()
        };
        *self = Self {
            open: self.open,
            root,
            work,
            ..Default::default()
        };
    }
    fn save_layout(&mut self, pool: &Scheduler, desk: &Desk, flush: bool) {
        if let Some(result) = self.work.tasks.save.as_mut().and_then(Ticket::try_take) {
            self.work.tasks.save = None;
            if let Err(e) = result {
                self.notice(e);
            }
        }
        if !self.work.dirty || self.work.tasks.save.is_some() {
            return;
        }
        if !flush
            && let Some(delay) = self
                .work
                .save_due
                .and_then(|t| t.checked_duration_since(Instant::now()))
        {
            desk.context.request_repaint_after(delay);
            return;
        }
        let (root, data, state) = (self.root.clone(), desk.data.clone(), self.state.clone());
        let size = pool.stats().memory_limit.min(16 << 20);
        match pool.submit(Priority::Save, size, move |ctx| {
            #[cfg(feature = "open-probe")]
            crate::open_probe::event("layout_started");
            let result = state.store(&data, &root, ctx);
            #[cfg(feature = "open-probe")]
            crate::open_probe::event("layout_stored");
            result
        }) {
            Ok(ticket) => {
                self.work.tasks.save = Some(ticket);
                self.work.dirty = false;
            }
            Err(_) => desk
                .context
                .request_repaint_after(Duration::from_millis(75)),
        }
    }
    fn bank_ready(&mut self, scan: Scan) {
        let Scan {
            bank,
            state,
            folders,
            projects,
            initial_mode,
        } = scan;
        self.ready = true;
        self.work.load = false;
        self.folders = folders;
        self.projects = projects;
        match state {
            Some(Ok((state, note))) => {
                self.work.read_only = false;
                self.state = Arc::new(state);
                if let Some(message) = note {
                    self.notice(message);
                }
            }
            Some(Err(e)) => {
                self.work.read_only = true;
                self.notice(format!("无法写入工程库布局，{e}"));
            }
            None => {}
        }
        if self.initial {
            self.query.mode = initial_mode;
            self.initial = false;
        }
        if !self.query.folder.is_empty() && !bank.entries.contains_key(&self.query.folder) {
            self.query.folder.clear();
        }
        self.choose.keys.retain(|k| bank.entries.contains_key(k));
        self.bank = bank;
        self.filter();
    }
    fn index(&mut self, pool: &Scheduler, desk: &Desk) {
        let mem = pool.stats().memory_limit;
        if let Some(result) = self.work.tasks.scan.as_mut().and_then(Ticket::try_take) {
            self.work.tasks.scan = None;
            match result {
                Ok(scan) => self.bank_ready(scan),
                Err(e) => {
                    self.notice(e);
                    if !self.ready {
                        self.ready = true;
                        self.query.mode = Mode::Samples;
                        self.filter();
                    }
                }
            }
        }
        if self.ready && !self.work.recent.is_empty() && !self.work.load && !self.work.busy() {
            for path in std::mem::take(&mut self.work.recent) {
                if let Ok(rel) = path.strip_prefix(&self.root) {
                    let path = rel.to_string_lossy().replace('\\', "/");
                    self.update().recent(&path);
                    self.filter();
                }
            }
        }
        if let Some(result) = self.work.tasks.filter.as_mut().and_then(Ticket::try_take) {
            self.work.tasks.filter = None;
            match result {
                Ok(page) => self.page_ready(page),
                Err(e) => self.notice(e),
            }
        }
        let now = Instant::now();
        let retry = now + Duration::from_millis(80);
        if self.open
            && self.work.refresh
            && self.work.tasks.scan.is_none()
            && !self.work.busy()
            && self.work.rescan_due.is_none_or(|t| t <= now)
        {
            let (root, data, load) = (self.root.clone(), desk.data.clone(), self.work.load);
            let create = root == data.join("Projects");
            let job = pool.submit(Priority::Background, mem.min(64 << 20), move |ctx| {
                if create && data.is_absolute() {
                    std::fs::create_dir_all(&data)
                        .map_err(|e| format!("无法创建应用存储目录，{e}"))?;
                }
                let bank = model::scan(&root, create, ctx)?;
                let state = load.then(|| State::recover(&data, &root, ctx));
                Scan::new(bank, state, ctx)
            });
            match job {
                Ok(ticket) => {
                    self.work.tasks.scan = Some(ticket);
                    self.work.refresh = false;
                    self.work.rescan_due = None;
                }
                Err(_) => self.work.rescan_due = Some(retry),
            }
        }
        if self.open
            && self.ready
            && self.work.filter
            && self.work.tasks.filter.is_none()
            && self.work.filter_due.is_none_or(|t| t <= now)
        {
            let (bank, state, query) = (self.bank.clone(), self.state.clone(), self.query.clone());
            let focus = self.current().map(|c| c.key.clone());
            let anchor = self
                .choose
                .anchor
                .and_then(|i| self.page.items.get(i))
                .map(|c| c.key.clone());
            let job = pool.submit(Priority::Background, mem.min(24 << 20), move |ctx| {
                let page = model::select(&bank, &state, &query, ctx)?;
                Ok(Filtered::new(page, focus, anchor))
            });
            match job {
                Ok(ticket) => {
                    self.work.tasks.filter = Some(ticket);
                    self.work.filter = false;
                    self.work.filter_due = None;
                }
                Err(_) => self.work.filter_due = Some(retry),
            }
        }
    }
    fn pump(&mut self, pool: &Scheduler, desk: &mut Desk) -> Option<Resume> {
        let mem = pool.stats().memory_limit;
        if let Some(result) = self
            .work
            .tasks
            .organization
            .as_mut()
            .and_then(Ticket::try_take)
        {
            self.work.tasks.organization = None;
            match result {
                Ok(options) => {
                    self.dialog = Some(dialogs::Dialog::Organization { options, index: 0 })
                }
                Err(e) => self.notice(e),
            }
        }
        if let Some(path) = self.work.organization.take() {
            let cap = mem.min(64 << 20);
            match pool.submit(Priority::Background, cap, move |ctx| {
                organization::read(path, cap, ctx)
            }) {
                Ok(task) => self.work.tasks.organization = Some(task),
                Err(e) => self.notice(e),
            }
        }
        if let Some(result) = self
            .work
            .tasks
            .operation
            .as_mut()
            .and_then(Ticket::try_take)
        {
            self.work.tasks.operation = None;
            self.work.progress = None;
            match result {
                Err(e) => self.notice(e),
                Ok(outcome) => {
                    if let Some(state) = outcome.state {
                        self.state = state;
                        self.changed();
                    }
                    self.choose.keys.clear();
                    self.choose.multi = false;
                    if self.state.layout.stack(&self.query.inside).is_none() {
                        self.query.inside.clear();
                    }
                    let n = outcome.count;
                    self.notice(match outcome.error {
                        Some(e) if n > 0 => format!("已完成 {n} 项，{e}"),
                        Some(e) => e,
                        None => format!("已完成 {n} 项"),
                    });
                }
            }
            self.refresh();
        }
        if let Some(result) = self
            .work
            .tasks
            .exporting
            .as_mut()
            .and_then(Ticket::try_take)
        {
            self.work.tasks.exporting = None;
            self.work.progress = None;
            if let Some(path) = self.pending_share.take()
                && result.is_ok()
            {
                desk.requests.push(Request::Share(path));
            }
            self.notice(result.err().unwrap_or_else(|| "已导出原件".into()));
        }
        if let Some(result) = self.work.tasks.history.as_mut().and_then(Ticket::try_take) {
            self.work.tasks.history = None;
            match result {
                Ok(rows) => self.versions = rows,
                Err(e) => self.history_issue = e,
            }
        }
        if let Some(result) = self.work.tasks.study.as_mut().and_then(Ticket::try_take) {
            self.work.tasks.study = None;
            match result {
                Ok(doc) => return Some(Resume::Study(doc, self.study_title.clone())),
                Err(e) => self.notice(e),
            }
        }
        if !self.open && self.work.operation.is_none() && self.work.save_as.is_none() {
            self.work.study = None;
            self.work.history = None;
            self.launch = None;
            return None;
        }
        if let Some((op, items)) = self.work.operation.take() {
            let root = self.root.clone();
            let mut state = self.state.clone();
            let label = match &op {
                Job::Copy => "复制",
                Job::Trash => "移到回收站",
                Job::Restore => "还原",
                Job::Move(_) => "移动",
                Job::Rename(_) => "重命名",
                Job::Folder { .. } => "新建文件夹",
            };
            let progress = Progress::new(label, items.len());
            let done = progress.done.clone();
            let open = std::iter::once(&desk.projects.current)
                .chain(desk.projects.tabs.iter().map(|t| &t.file))
                .flat_map(|file| file.path.iter().chain(file.source.iter()))
                .cloned()
                .collect::<Vec<_>>();
            match pool.submit(Priority::Background, mem.min(64 << 20), move |ctx| {
                let out = model::apply_with_progress(&root, &items, op, &open, ctx, |n| {
                    done.store(n, Ordering::Relaxed)
                })?;
                // Also reflect the successful prefix of a stopped batch. A
                // later cancellation must not discard these durable changes.
                let changed = out.done.iter().any(|c| c.from.is_some());
                if changed {
                    Arc::make_mut(&mut state).remap_batch(&out.done);
                }
                Ok(Completed {
                    count: out.done.len(),
                    error: out.error,
                    state: changed.then_some(state),
                })
            }) {
                Ok(t) => {
                    self.work.progress = Some(progress);
                    self.work.tasks.operation = Some(t);
                }
                Err(e) => self.notice(e),
            }
        }
        if let Some((path, (items, zip))) = self.work.save_as.take() {
            let root = self.root.clone();
            let share = desk.android;
            let target = path.clone();
            let progress = Progress::new("导出原件", items.len());
            let done = progress.done.clone();
            match pool.submit(Priority::Background, mem.min(48 << 20), move |ctx| {
                model::export_with_progress(&root, &items, &target, zip, ctx, |n| {
                    done.store(n, Ordering::Relaxed)
                })
            }) {
                Ok(t) => {
                    self.work.progress = Some(progress);
                    self.work.tasks.exporting = Some(t);
                    if share {
                        self.pending_share = Some(path);
                    }
                }
                Err(e) => self.notice(e),
            }
        }
        if let Some(card) = self.work.history.take() {
            self.versions.clear();
            let root = self.root.clone();
            let budget = mem.min(48 << 20);
            match pool.submit(Priority::Background, budget, move |ctx| {
                model::history(&root, &card, budget, ctx)
            }) {
                Ok(ticket) => self.work.tasks.history = Some(ticket),
                Err(e) => self.history_issue = e,
            }
        }
        if let Some(index) = self.work.study.take() {
            let cap = mem.min(48 << 20);
            match pool.submit(Priority::Interactive, cap, move |ctx| {
                model::study_document(index, cap, ctx)
            }) {
                Ok(t) => self.work.tasks.study = Some(t),
                Err(e) => self.notice(e),
            }
        }
        self.launch
            .take()
            .map(|c| Resume::File(self.root.join(&c.path)))
    }
}

impl Desk {
    pub fn show_gallery(&mut self) {
        if !self.can_leave_fill() || !self.selection_finish() || !self.actions_finish()
            || self.keep_canvas_draft() { return; }
        self.finish_ink();
        if self.guard_refused_stroke() { return; }
        self.interrupt();
        self.flush_projects();
        self.focus = false;
        self.brush_open = false;
        self.history_open = false;
        if self.gallery.query.mode == Mode::Samples
            && self.gallery.bank.entries.is_empty()
            && self.gallery.query.search.is_empty()
        {
            self.gallery.initial = true;
        }
        self.gallery.open = true;
        self.gallery.refresh();
        self.context.request_repaint();
    }
    pub fn tick_gallery(&mut self) {
        if !self.data.is_absolute() {
            return;
        }
        let mut g = std::mem::take(&mut self.gallery);
        let Ok(pool) = self.resources.queue() else {
            g.work = Work::default();
            g.notice("后台工作池不可用，工程库操作已停止");
            self.gallery = g;
            return;
        };
        let switched = self.projects.root != g.root;
        g.save_layout(&pool, self, switched || !g.open);
        let resume = g.pump(&pool, self);
        if switched && !g.work.busy() && !g.work.dirty {
            g.enter_root(self.projects.root.clone());
        }
        if !g.open && g.was_open {
            g.release_textures();
            g.gesture = Default::default();
            g.preview = None;
            g.dialog = None;
        }
        g.was_open = g.open;
        g.index(&pool, self);
        g.save_layout(&pool, self, !g.open);
        self.gallery = g;
        match resume {
            Some(Resume::File(path)) => {
                if self.materials.accepts(&path) {
                    self.material_opened(path);
                } else {
                    self.open_gallery_file(path);
                }
            }
            Some(Resume::Study(doc, title)) => {
                self.open_generated(doc, title);
                self.gallery.open = false;
            }
            None => {}
        }
    }
    pub fn gallery_ui(&mut self, ctx: &Context) {
        let mut g = std::mem::take(&mut self.gallery);
        g.cache.begin(ctx, self.android, self.limit_previews());
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| g.ui(ui, self));
        g.dialogs(ctx, self);
        if let Some((items, zip)) = g.export.take()
            && let Some(first) = items.first()
        {
            let name = if zip {
                "MouseDraw - 工程原件.zip".to_owned()
            } else {
                model::leaf(&first.path).into()
            };
            g.work.pick = Some((items, zip));
            self.requests.push(Request::SaveAs { name });
        }
        if let Some(t) = g.work.save_due
            && g.work.dirty
            && g.work.tasks.save.is_none()
        {
            ctx.request_repaint_after(t.saturating_duration_since(Instant::now()));
        }
        if g.work.filter && g.ready {
            ctx.request_repaint_after(g.work.filter_due.map_or(Duration::ZERO, |due| {
                due.saturating_duration_since(Instant::now())
            }));
        }
        if g.work.refresh && !g.work.busy() && g.work.tasks.scan.is_none() {
            ctx.request_repaint_after(g.work.rescan_due.map_or(Duration::ZERO, |due| {
                due.saturating_duration_since(Instant::now())
            }));
        }
        if g.launch.is_some()
            || g.work.operation.is_some()
            || g.work.study.is_some()
            || g.work.history.is_some()
        {
            ctx.request_repaint();
        }
        if let Ok(pool) = self.resources.queue() {
            g.finish_covers(&pool, ctx, self.projects.awaiting_open());
        }
        self.gallery = g;
    }
}
