//! Rendering never waits for a storage operation. Park a history entry only after
//! a successful write. Unsuccessful and stale restores leave the editor intact.
use crate::{View, desk::Desk};
use mousedraw_canvas::{Document, Editor, HistoryId};
use mousedraw_workset::{FrozenDocument, Load, Priority, Scheduler, Spool, Ticket};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

mod park;
mod early;
mod transfer;
pub(crate) use park::Notice as ParkNotice;

const MIB: usize = 1 << 20;
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    pub ram: u32,
    pub vram: u32,
    pub steps: u32,
    pub scratch: u32,
    pub path: String,
    pub accelerated: bool,
}
impl Budget {
    pub fn default_for(android: bool) -> Self {
        Self {
            ram: if android { 512 } else { 1536 },
            vram: if android { 96 } else { 256 },
            steps: 128,
            scratch: if android { 1024 } else { 4096 },
            path: String::new(),
            accelerated: true,
        }
    }
    pub fn validated(mut self, android: bool) -> Self {
        self.ram = self.ram.clamp(128, 32768);
        self.vram = self.vram.clamp(16, 4096);
        self.steps = self.steps.clamp(1, 2048);
        self.scratch = self.scratch.min(262144);
        if android || !Path::new(&self.path).is_absolute() {
            self.path.clear();
        }
        self
    }
    pub(crate) fn root(&self, data: &Path) -> Result<PathBuf, String> {
        let dir = if self.path.is_empty() {
            data
        } else {
            Path::new(&self.path)
        };
        if !dir.is_absolute() {
            return Err("未设置可用的本机暂存目录".into());
        }
        Ok(dir.join("MouseDraw-Scratch"))
    }
    pub fn bytes(&self) -> usize {
        self.ram as usize * MIB
    }
}
struct Spill {
    id: HistoryId,
    root: PathBuf,
    task: Ticket<(Spool, FrozenDocument)>,
    expedited: bool,
    early: bool,
    before_read: Option<Repeat>,
}
struct Retrieve {
    id: HistoryId,
    redo: bool,
    origin: u64,
    task: Ticket<Document>,
}
// The next queued key during a constrained history run. Never retain a
// document, a decoded plane or a scheduler reservation while waiting.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Repeat {
    id: HistoryId,
    redo: bool,
    origin: u64,
}
impl Repeat {
    fn current(self, editor: &Editor) -> bool {
        self.origin == editor.revision() && !editor.drawing()
            && editor.waiting_for(self.redo) == Some(self.id)
    }
}
#[derive(Default)]
pub struct ColdHistory {
    pub(crate) older: HashMap<HistoryId, FrozenDocument>,
    // One background job can own several batches of expired scratch pages.
    releasing: Option<mpsc::Sender<Vec<FrozenDocument>>>,
    saving: Option<Spill>,
    trim_after_io: bool,
    pending: Option<std::sync::Arc<park::Pending>>,
    // At most one unclaimed proof. Retire its scratch files off the UI.
    withdrawn: Option<park::Ready>,
    reading: Option<Retrieve>,
    repeat: Option<Repeat>,
    retry_at: f64,
    repetitions: usize,
}
impl ColdHistory {
    /// Use the same conservative charge as thaw_with_limit, including
    /// shared RGBA buffers, masks and A16 selection. Run on the storage
    /// worker so initiating a spill never scans the canvas on the UI.
    pub(crate) fn check_restore(doc: &Document, limit: usize) -> Result<(), String> {
        if limit < MIB || !Spool::fits_history(doc, limit - MIB) {
            return Err("恢复所需空间超过工作内存上限，已保留内存原件".into());
        }
        Ok(())
    }

    pub fn pause(&mut self) {
        self.reading = None;
        self.repeat = None;
        self.interrupt_preparation();
        self.take_spill();
        self.trim_after_io = false;
        self.repetitions = 0;
    }
    pub fn accept(&mut self, editor: &mut Editor, id: HistoryId, archive: FrozenDocument) {
        if editor.park(id) {
            self.older.insert(id, archive);
        }
    }
    pub fn busy(&self) -> bool {
        self.pending_step() || self.saving.is_some()
    }
    /// A spill by itself cannot change the visible revision.
    pub(crate) fn pending_step(&self) -> bool {
        self.reading.is_some() || self.repeat.is_some()
    }
    fn take_expired(&mut self, editor: &Editor) -> Vec<FrozenDocument> {
        let mut expired = Vec::new();
        let mut stale = self.older.len();
        if stale == 0 {
            return expired;
        }
        // Each history ID appears once across undo and redo. A pen worker
        // may have parked an extra ID before its receipt reaches this map.
        // Count actual matches so unchanged polls need no temporary storage.
        let mut parked = 0;
        for id in editor.parked() {
            parked += 1;
            if self.older.contains_key(&id) {
                stale -= 1;
                if stale == 0 {
                    return expired;
                }
            }
        }
        // Reserve both buffers before moving any archive. Under pressure
        // leave the directory intact and retry at the next idle poll.
        #[cfg(test)]
        let (parked, stale) = tests::prune::reservation(parked, stale);
        let mut active = HashSet::new();
        if active.try_reserve(parked).is_err() || expired.try_reserve_exact(stale).is_err() {
            return expired;
        }
        active.extend(editor.parked());
        for (_, archive) in self.older.extract_if(|id, _| !active.contains(id)) {
            expired.push(archive);
        }
        expired
    }
    fn prune(&mut self, editor: &Editor, pool: &Scheduler) {
        let mut expired = self.take_expired(editor);
        if let Some(ready) = &self.withdrawn
            && expired.try_reserve(1).is_ok()
        {
            expired.extend(ready.get().cloned());
            self.withdrawn = None;
        }
        if expired.is_empty() {
            return;
        }
        // Gaps between strokes can be shorter than the pool's cooldown.
        // Share one slot until the worker drops its receiver. A send that
        // races with completion returns the batch for the next job.
        let expired = if let Some(worker) = &self.releasing {
            match worker.send(expired) {
                Ok(()) => return,
                Err(closed) => closed.0,
            }
        } else {
            expired
        };
        let (sender, pending) = mpsc::channel();
        if let Ok(task) = pool.submit(Priority::Background, 1, move |_| {
            // Release queued archives here. Their last references may
            // close and remove scratch files.
            drop(expired);
            drop(pending);
            Ok(())
        }) {
            self.releasing = Some(sender);
            task.detach();
        }
    }
}
pub struct Resources {
    pub limits: Budget,
    pub(crate) adaptive: adaptive::Adaptive,
    device: Option<device::Device>,
    pub pool: Result<Scheduler, String>,
    pub spool: Option<(PathBuf, Spool)>,
    pub cold: ColdHistory,
    standby: standby::Standby,
    pub settings: bool,
    draft: Option<Budget>,
    pub frame_ms: f32,
    pub gpu: Option<mousedraw_composite_gpu::Stats>,
    transfer: bool,
    gpu_critical: bool,
    pub trim_gpu: bool,
    pub pressure_until: f64,
    pub warning: String,
}
impl Resources {
    pub fn new(android: bool) -> Self {
        let limits = Budget::default_for(android);
        let n = std::thread::available_parallelism().map_or(2, usize::from);
        let pool = if android {
            // A compact tablet often allows only one ordinary task. Do
            // not reserve up to three thread stacks just to open a sheet.
            Scheduler::on_demand(n.saturating_sub(1).clamp(1, 3), 48, limits.bytes())
        } else {
            Scheduler::new(n.saturating_sub(1).clamp(1, 6), 48, limits.bytes())
        };
        Self {
            pool,
            limits,
            adaptive: Default::default(),
            device: None,
            spool: None,
            cold: Default::default(),
            standby: Default::default(),
            settings: false,
            draft: None,
            frame_ms: 0.,
            trim_gpu: false,
            gpu: None,
            transfer: false,
            gpu_critical: false,
            pressure_until: 0.,
            warning: String::new(),
        }
    }
    pub(crate) fn trim_history_buffers(&mut self) {
        if let Some((_, disk)) = &self.spool { disk.release_buffers(); }
        // The first spill may still be constructing its spool. Also cover
        // an already submitted read whose worker has not borrowed a codec
        // yet. Retire once at receipt, not on every low-memory frame.
        self.cold.trim_after_io = self.cold.saving.is_some() || self.cold.reading.is_some();
    }

    // Count traffic against the active atlas. Never infer GPU utilization
    // from device names or include the time spent waiting on the display.
    pub(crate) fn observe_projection(&mut self, stats: Option<mousedraw_composite_gpu::Stats>) {
        // An empty stack or a clipped-out view may schedule no callback at
        // all. Retire the previous atlas on that first idle frame under
        // pressure, even if layout considered the GPU path successful.
        self.trim_gpu |= stats.is_none() && self.gpu.is_some() && self.adaptive.limited();
        self.gpu = stats;
        self.transfer = stats.is_some_and(|s| {
            let threshold = (s.atlas_bytes / 8).clamp(1 << 20, 8 << 20);
            s.upload_bytes.saturating_add(u64::from(s.uploaded_lut_bytes)) >= threshold
        });
    }
    pub fn configure(&mut self, limits: Budget) {
        if let Ok(pool) = &self.pool {
            pool.set_memory_limit(limits.bytes());
        }
        if self.limits.path != limits.path {
            self.spool = None;
        }
        if let Some((_, spool)) = &self.spool {
            spool.set_limit(u64::from(limits.scratch) << 20);
        }
        if limits.scratch == 0 || limits.ram < self.limits.ram {
            // An earlier snapshot may no longer fit the restore budget.
            self.cold.interrupt_preparation();
            self.cold.take_spill();
        }
        self.trim_gpu |= self.limits.vram > limits.vram || !limits.accelerated;
        self.limits = limits;
        self.cold.retry_at = 0.;
        self.warning.clear();
    }
    pub fn queue(&self) -> Result<Scheduler, String> {
        self.pool.clone()
    }
    pub fn active_budget(&self, low: bool) -> u64 {
        let ceiling = self.device.map_or(self.limits.vram, |d| d.atlas_mib.min(self.limits.vram));
        let mib = if low {
            ceiling.min(24)
        } else if self.adaptive.limited() {
            ceiling.min(48)
        } else {
            ceiling
        };
        u64::from(mib) << 20
    }
    fn begin_spill(&mut self, editor: &Editor, data: &Path, keep: usize) -> Result<(), String> {
        let root = self.limits.root(data)?;
        let Some((id, snapshot)) = editor.cold_snapshot(keep) else {
            return Ok(());
        };
        self.submit_spill(root, keep, id, snapshot, false)
    }
    fn submit_spill(&mut self, root: PathBuf, keep: usize, id: HistoryId,
        snapshot: mousedraw_canvas::history::ColdSnapshot, early: bool) -> Result<(), String>
    {
        let limit = u64::from(self.limits.scratch) << 20;
        let spool = self
            .spool
            .as_ref()
            .filter(|(p, _)| *p == root)
            .map(|(_, s)| s.clone());
        let path = root.clone();
        // A keep-zero spill has already crossed the immediate pressure
        // threshold. Admit it as a save from the start. Otherwise a queue
        // full of paused previews can refuse it before promotion, or a
        // worker can pick it up with the slower background checkpoints.
        let priority = match keep {
            0 => Priority::Save,
            1..=3 => Priority::Background,
            _ => Priority::Idle,
        };
        let restore_limit = self.limits.bytes();
        self.cold.older.try_reserve(1).map_err(|_| "工作内存不足，已保留历史原件")?;
        // Probe a bounded number of immutable identities. No directory
        // comparison, pixel reads or layer copying on the input thread.
        let prior = self.cold.older.values().take(8)
            .find(|old| old.matches_directory(&snapshot))
            .or_else(|| self.cold.older.values().next()).cloned();
        // An idle save can become urgent during the very next contact.
        let ready = park::Ready::default();
        // During the second pen the first background writer can lose
        // its entire address window before reaching the first pixel.
        // Reserve one untouched page inside the existing 2 MiB job budget.
        // A miss always falls through to ordinary worker allocation.
        let first = if spool.is_none() && prior.is_none()
            && self.device.is_some_and(|device| device.history_mib <= 20)
        {
            mousedraw_workset::FirstCapture::reserve(&snapshot)
        } else { None };
        let pending = park::Pending::new(id, ready.clone());
        let task = self.queue()?.submit(priority, 2 * MIB, move |ctx| {
            if restore_limit < MIB {
                return Err("恢复所需空间超过工作内存上限，已保留内存原件".into());
            }
            let disk = match spool {
                Some(s) => s,
                None => match first {
                    Some(page) => page.open(path, limit)?,
                    None => Spool::new(path, limit)?,
                },
            };
            let frozen = disk.freeze_snapshot(snapshot, prior.as_ref(), restore_limit - MIB, ctx)?;
            let _ = ready.set(frozen.clone());
            #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
            if early { early::trace("verified", id); }
            Ok((disk, frozen))
        })?;
        self.cold.pending = Some(pending);
        self.cold.saving = Some(Spill { id, root, task, expedited: keep == 0, early, before_read: None });
        Ok(())
    }
}

impl Desk {
    pub fn low_memory(&self) -> bool {
        self.memory.is_some_and(|(_, _, low)| low) || self.resources.pressure_until > self.now
    }
    // Advisory pressure only constrains replaceable data. It cannot lower
    // the undo limit, invalidate a running save or refuse an explicit edit.
    pub(crate) fn limit_previews(&self) -> bool {
        self.low_memory() || self.resources.adaptive.limited() || self.resources.compact()
    }
    pub(crate) fn composition_budget(&self) -> u64 {
        if self.gpu_enabled && self.resources.limits.accelerated {
            self.resources.active_budget(self.low_memory())
        } else {
            0
        }
    }
    pub fn after_history(&mut self) {
        let size = self.editor.doc().dimensions();
        if self.view.size != egui::vec2(size[0] as f32, size[1] as f32) {
            self.view = View::new(size);
            self.projection = Default::default();
        }
    }
    pub fn step_history(&mut self, redo: bool) {
        if self.gradient_history(redo){return;}
        if self.scale_history(redo){return;}
        if self.geometry_history(redo){return;}
        if self.paths_history(redo){return;}
        if self.selection_history(redo){return;}
        // An undo arriving before a terminal reply targets the newest
        // pending stroke. If even its full replay failed, it has already
        // been cancelled. Do not also undo an older local or shared edit.
        let target = self.paint.pending_contact_id();
        self.finish_ink();
        if !redo && target == Some(self.paint.last_refused_id) {
            return;
        }
        if self.shared_history(redo) {
            return;
        }
        let cold = &mut self.resources.cold;
        if let Some(next) = cold.repeat.or_else(|| cold.reading.as_ref().map(|r| Repeat {
            id: r.id, origin: r.origin, redo: r.redo,
        }))
        {
            let current = next.current(&self.editor);
            if current && next.redo == redo {
                cold.repetitions = (cold.repetitions + 1).min(64);
            } else {
                cold.reading = None;
                cold.repeat = None;
                cold.repetitions = 0;
                self.message.clear();
                // An intentional reversal keeps the current image. A
                // changed branch cannot satisfy an earlier save request.
                self.finish_history_saves(current);
            }
            // A key on a new branch still belongs to the new branch.
            if current { return; }
        }
        let Some(id) = self.editor.waiting_for(redo) else {
            if if redo {
                self.editor.redo()
            } else {
                self.editor.undo()
            } {
                self.after_history();
            } else {
                self.resources.cold.repetitions = 0;
            }
            return;
        };
        if !self.precede_wide_read(Repeat { id, redo, origin: self.editor.revision() }) {
            self.start_retrieve(id, redo, false);
        }
    }
    fn start_retrieve(&mut self, id: HistoryId, redo: bool, repeated: bool) {
        let schedule = || -> Result<Retrieve, String> {
            let archive = self
                .resources
                .cold
                .archive(id)
                .ok_or("找不到本次撤销的本地暂存数据")?
                .history_read(self.editor.doc());
            let bytes = archive.restore_bytes().saturating_add(MIB);
            let cap = self.resources.limits.bytes();
            if bytes > cap {
                return Err("撤销所需工作内存超出设置，请调高内存上限后重试".into());
            }
            if bytes > transfer::read_limit(cap, self.memory) {
                return Err("系统可用内存过低，暂时无法恢复较早的历史记录".into());
            }
            let spool = self.resources.spool.as_ref()
                .filter(|_| self.resources.limits.scratch != 0 && !self.low_memory())
                .map(|(_, disk)| disk.clone());
            let task =
                self.resources
                    .queue()?
                    .submit(Priority::Interactive, bytes, move |ctx| {
                        match spool {
                            Some(disk) => disk.restore_history(archive, ctx, cap),
                            None => archive.thaw_with_limit(ctx, cap),
                        }
                    })?;
            Ok(Retrieve {
                id,
                redo,
                task,
                origin: self.editor.revision(),
            })
        };
        match schedule() {
            Ok(work) => {
                self.resources.cold.reading = Some(work);
                self.message = "正在读取本地历史记录…".into();
                self.context.request_repaint();
            }
            Err(e) if repeated && Scheduler::queue_full(&e) => {
                // The spill did not reserve a read slot. Keep the key until
                // the interactive slot opens, without starting another spill.
                self.resources.cold.repeat = Some(Repeat { id, redo, origin: self.editor.revision() });
                self.message = "正在等待读取本地历史记录…".into();
            }
            Err(e) => {
                self.resources.cold.repetitions = 0;
                self.message = e;
                self.finish_history_saves(false);
            }
        }
    }
    fn poll_retrieve(&mut self, hot: usize) -> Option<Repeat> {
        let req = self.resources.cold.reading.as_mut()?;
        if req.origin != self.editor.revision()
            || self.editor.drawing()
            || self.editor.waiting_for(req.redo) != Some(req.id)
        {
            self.resources.cold.reading = None;
            self.resources.cold.repetitions = 0;
            self.message = "已保留新的编辑操作".into();
            self.finish_history_saves(false);
            return None;
        }
        let result = req.task.try_take()?;
        let req = self.resources.cold.reading.take().unwrap();
        match result.and_then(|doc| self.editor.resume_history(req.redo, req.id, doc)) {
            Ok(true) => {
                self.after_history();
                self.message.clear();
                while self.resources.cold.repetitions > 0 && self.resources.cold.reading.is_none() {
                    self.resources.cold.repetitions -= 1;
                    if self.resources.compact() && self.resources.limits.scratch != 0
                        && self.editor.history_bytes() > hot
                        && let Some(id) = self.editor.waiting_for(req.redo)
                    {
                        return Some(Repeat { id, redo: req.redo, origin: self.editor.revision() });
                    }
                    self.step_history(req.redo);
                }
            }
            Ok(false) => {
                self.resources.cold.repetitions = 0;
                self.message.clear();
                self.finish_history_saves(false);
            }
            Err(e) => {
                self.resources.cold.repetitions = 0;
                self.message = format!("无法恢复历史记录  {e}");
                self.finish_history_saves(false);
            }
        }
        None
    }
    // A valid OS estimate can be far below the installed-memory tier.
    // Never treat an unknown zero or a blocked cold read as permission to
    // park the newest step. Pressure only changes when a verified write
    // may start. Hard byte and step limits stay with the user.
    fn prefer_pressure_spill(&self) -> bool {
        self.resources.limits.scratch != 0 && self.memory.is_some_and(|(free, total, low)| {
            !low && (1..192).contains(&free) && free < total / 2
        })
    }

    fn hot_history_target(&self) -> usize {
        self.resources.hot_history(
            self.history_tools.hot_limit(self.android),
            self.low_memory() || self.prefer_pressure_spill(),
        )
    }

    pub fn poll_resources(&mut self) {
        let low = self.low_memory();
        let drawing = self.input.contact.is_some() || self.paint.busy() || self.editor.drawing();
        let limited = self.resources.adaptive.limited();
        let load = self.resource_load(low, self.paint.backlog());
        // A severe sample can arrive after the advisory threshold was
        // crossed. Explicit OS alarms already trim when delivered.
        let critical = load.critical_memory();
        self.resources.trim_gpu |= !low && critical && !self.resources.gpu_critical;
        self.resources.gpu_critical = critical;
        if !low && !limited && self.resources.adaptive.limited() {
            mousedraw_canvas::trim_layer_caches();
            // A live projection revalidates each atlas against its own new
            // budget. Let it retain exact outputs or replace its sources.
            // No callback this frame is handled by observe_projection.
            let active = self.gpu_enabled && self.resources.limits.accelerated
                && self.resources.gpu.is_some();
            self.resources.trim_gpu |= !active && self.resources.limits.vram > 48
                && self.resources.device.is_none_or(|d| d.atlas_mib > 48);
        }
        self.projection.background.set_limit(if low { 0 } else if self.resources.compact() {
            1
        } else if self.resources.adaptive.limited() { 2 } else { 4 });
        self.paint.opening_budget(self.memory);
        self.paint.set_workload(
            self.resources.adaptive.urgent(),
            self.resources.adaptive.single_worker(load),
            self.resources.compact() || load.critical_memory(),
        );
        let Ok(pool) = self.resources.queue() else {
            return;
        };
        let interactive = drawing || self.timing.interacting();
        pool.set_drawing(interactive);
        pool.adapt(load);
        let hot = self.hot_history_target();
        let active_spill = self.resources.compact() || self.prefer_pressure_spill();
        let pending_step = self.resources.cold.pending_step();
        let next = self.poll_retrieve(hot).filter(|step| !self.precede_wide_read(*step));
        self.poll_standby(&pool, interactive, low);
        self.poll_early_spill(&pool, hot, next.is_none());
        let r = &mut self.resources;
        let limit = r.limits.bytes();
        // Protect active painting. The historical byte count estimates changed
        // planes; shared current pixels and other process allocations are separate.
        if r.limits.scratch == 0 {
            self.editor.set_resident_history_limit(hot, limit, r.limits.steps as usize);
        } else {
            self.editor.set_spillable_history_limit(limit, r.limits.steps as usize);
        }
        if let Some(req) = &mut r.cold.saving
            // A successful result can be delivered at any point. Keep both
            // receipt and ticket until the owner publishes the actual entry.
            && !(req.early && self.editor.preparing(req.id))
            && let Some(result) = req.task.try_take()
        {
            // Keep the receipt live through park(), so a refused pen
            // allocation cannot race the release of the verified plane.
            let _parking = r.cold.pending.clone();
            let req = r.cold.take_spill().unwrap();
            match result {
                Ok((spool, snapshot)) => {
                    if r.limits.root(&self.data).as_ref().ok() == Some(&req.root) {
                        spool.set_limit(u64::from(r.limits.scratch) << 20);
                        r.spool = Some((req.root, spool));
                    }
                    if req.before_read.is_none_or(|step| step.can_park(r, &self.editor, &snapshot, self.memory))
                        && self.editor.park(req.id)
                    {
                        r.cold.older.insert(req.id, snapshot);
                        #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
                        if req.early { early::trace("park", req.id); }
                    }
                    if !req.early { r.warning.clear(); }
                }
                Err(_) if req.early => {
                    // Let the regular post-commit policy try the resident
                    // entry. Only its own failure should trigger backoff.
                    #[cfg(all(test, feature = "heap-trace", target_os = "linux"))]
                    early::trace("failed", req.id);
                }
                Err(e) => {
                    r.warning = e;
                    r.cold.retry_at = self.now + 20.;
                }
            }
        }
        if r.cold.trim_after_io && r.cold.saving.is_none() && r.cold.reading.is_none() {
            if let Some((_, disk)) = &r.spool { disk.release_buffers(); }
            r.cold.trim_after_io = false;
        }
        if let Some((_, disk)) = &r.spool {
            let expired = disk.expire_history(low || r.limits.scratch == 0 || drawing);
            if !expired.is_empty()
                && let Ok(ticket) = pool.submit(Priority::Background, 1, move |_| {
                    drop(expired);
                    Ok(())
                })
            {
                ticket.detach();
            }
        }
        if !interactive {
            r.cold.prune(&self.editor, &pool);
        }
        let resident = self.editor.history_bytes();
        // A train of contacts may never leave an 80 ms scheduling gap.
        // Normally keep the newest step in memory. During the next live
        // contact, the immutable step preceding it is also safe to park
        // when a single change can occupy a large part of free memory.
        // Keep the redo direction untouched. Never evict until the exact
        // version has passed the usual disk write and read-back checks.
        let advance = drawing && resident > hot && active_spill && !self.editor.can_redo()
            && self.memory.is_some_and(|(free, total, os_low)| {
                // A single contact may consume a quarter of the history
                // budget even with abundant physical RAM. Waiting until
                // the third contact can then discard old, parked steps
                // before the outstanding write is acknowledged.
                // On the smallest devices the 12 MiB hot target already
                // covers 1/16 of 192 MiB. During a trim don't raise the
                // spill threshold to 16–24 MiB based on the last free
                // memory sample while the next contact is growing.
                let trimmed_small = low && (1..=512).contains(&total) && free <= 384;
                let threshold = if trimmed_small { free.min(192) } else { free };
                // Three 16-bit planes plus a visible prefix can exhaust
                // a small process even above half free. For an admitted
                // wide writer, apply a second ceiling to the *previous*
                // committed step. This is independent of free RAM and
                // never lifts the emergency gate on a cold read.
                let wide = resident >= 96 * MIB && self.paint.wide_compact_writer(&self.editor, total);
                resident >= limit / 4 || wide || (!os_low && free != 0 && (free < total / 2 || trimmed_small)
                    && resident >= threshold as usize * (MIB / 16))
            });
        // When a trim overlaps a large edit, waiting for the next pen
        // means the first spill competes with that pen's allocations.
        // Use the intervening gap, including after an undo or redo. The
        // resident copy stays authoritative until the normal read-back.
        // A still-active OS low flag can gate reads, so do not park the
        // latest step on this extra path while that gate is closed.
        // A series of undo/redo reads can outlast the 15 s trim window.
        // While memory is still tight, avoid holding the previous full
        // plane across the next read. Advisory data alone never starts
        // this policy for the first, still resident edit.
        let between = !drawing && active_spill && resident > hot
            && self.memory.is_some_and(|(free, total, os_low)| {
                if os_low || free == 0 { return false; }
                // On sub-GiB systems even "most of RAM free" can mean
                // less than the live image + both sides of a large undo.
                // Do not turn this into an unsolicited first-step spill.
                let small = (1..=512).contains(&total) && free <= 384;
                if free >= total / 2 && !small { return false; }
                let bytes = (free as usize).saturating_mul(MIB);
                if free <= 384 && resident >= bytes / 12
                    && (low || (small || r.adaptive.limited()) && self.editor.parked().next().is_some())
                {
                    return true;
                }
                // A large restore may need the current image, an older
                // resident and the next full destination at once. Check
                // both ends of the timeline without decoding or walking
                // the documents. Keep a normal first undo hot when no
                // adjacent step requires reading back from the spool.
                let large = bytes / 7;
                resident >= large && [false, true].into_iter().any(|redo| {
                    self.editor.waiting_for(redo)
                        .and_then(|id| r.cold.archive(id))
                        .is_some_and(|archive| archive.restore_bytes() >= large)
                })
            });
        let urgent = advance || between || resident > limit / 2
            || (low || active_spill) && resident > hot.saturating_mul(2);
        if (!interactive || urgent)
            && resident > hot
            && r.limits.scratch > 0
            && !r.cold.busy()
            && (next.is_none() || between)
            && self.now >= r.cold.retry_at
            && let Err(e) = r.begin_spill(&self.editor, &self.data,
                if advance || between { 0 } else if low || urgent { 1 } else { 4 })
        {
            r.cold.retry_at = self.now + if Scheduler::queue_full(&e) { 0.25 } else { 20. };
            r.warning = e;
        }
        if (drawing || between) && let Some(notice) = r.cold.notice() {
            self.paint.pending_park = Some(notice);
        }
        self.paint.resume_after_spill(&mut self.editor);
        if urgent && let Some(spill) = r.cold.saving.as_mut()
            && !spill.expedited
        {
            spill.task.promote_pending_save();
            spill.expedited = true;
        }
        // Only a fresh repeat can admit a spill above. A waiting repeat
        // counts as busy, so completion cannot put a second write ahead
        // of it. A refused write, changed policy or full disk releases
        // the read immediately with the original still resident.
        if let Some(step) = next.or_else(|| r.cold.repeat.take()) {
            if drawing || !step.current(&self.editor) {
                r.cold.repetitions = 0;
                self.message = "已保留新的编辑操作".into();
                self.finish_history_saves(false);
            } else if r.limits.scratch != 0 && r.cold.saving.as_ref()
                .is_some_and(|write| between || write.before_read == Some(step))
            {
                r.cold.repeat = Some(step);
                self.message = "正在暂存上一条历史记录…".into();
            } else {
                self.start_retrieve(step.id, step.redo, true);
            }
        }
        // A successful read can immediately enqueue another key. Release
        // the requested destinations only at the end of the whole run.
        if pending_step && !self.resources.cold.pending_step() {
            self.finish_history_saves(true);
        }
    }
    pub fn resource_wake(&self, ctx: &egui::Context) {
        self.resources.standby.wake(ctx, self.now);
        if let Some(remaining) = self.paint.recovery_wake() {
            ctx.request_repaint_after(remaining);
        }
        if let Some((_, disk)) = &self.resources.spool
            && let Some(delay) = disk.history_expiry().into_iter().chain(disk.buffer_expiry()).min()
        {
            ctx.request_repaint_after(delay.max(Duration::from_millis(50)));
        }
        if self.resources.cold.needs_watchdog(&self.editor) {
            // The scheduler publishes the ticket, then wakes the host.
            // Poll quickly on a host without callbacks. Otherwise keep
            // a watchdog for suspended views and dropped notifications.
            let reading = self.resources.cold.pending_step();
            let delay = match (self.wake.active(), reading) {
                (true, true) => 96,
                (true, false) => 320,
                (false, true) => 8,
                (false, false) => 65,
            };
            ctx.request_repaint_after(Duration::from_millis(delay));
        }
    }
}
mod adaptive;
mod device;
mod panel;
mod standby;
#[cfg(test)]
mod tests;
