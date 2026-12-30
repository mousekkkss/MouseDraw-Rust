//! The session owns both stamps. A failed write never advances either one.
//! The short recovery chain and the user-visible project have different files.
use super::*;
use std::{fs, time::Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SaveKind {
    As,
    Copy,
    Legacy,
}
#[derive(Clone)]
pub enum Destination {
    Library,
    Named(PathBuf, SaveKind),
    Compact(usize),
}
struct Commit {
    path: PathBuf,
    saved: Option<mds::Saved>,
}
struct WriteJob {
    kind: Destination,
    revision: u64,
    task: Ticket<Commit>,
}
enum LogJob {
    Write(Ticket<mds::Stamp>),
    Clean(Ticket<()>),
    Compact(Ticket<mds::Stamp>),
}
pub struct Writes {
    pub embedded:bool,
    pub log_path: PathBuf,
    log_base: Option<mds::Stamp>,
    log: Option<LogJob>,
    log_retry: f64,
    floor: Option<(u64, u64)>,
    tidy_after: f64,
    log_warning: Option<String>,
    last_seen: Option<u64>,
    first: f64,
    last: f64,
    queued: std::collections::VecDeque<Destination>,
    active: Option<WriteJob>,
    pub failed: Option<String>,
    pub summary: String,
    pub discard: bool,
    pub generation_count: u64,
}
impl Writes {
    pub fn new(log_path: PathBuf) -> Self {
        Self {
            log_path,
            log_base: None,
            log: None,
            log_retry: 0.,
            floor: None,
            tidy_after: 0.,
            log_warning: None,
            last_seen: None,
            first: 0.,
            last: 0.,
            queued: Default::default(),
            active: None,
            failed: None,
            summary: String::new(),
            discard: false,
            embedded:false,
            generation_count: 0,
        }
    }
    pub fn request(&mut self, kind: Destination) {
        if self.embedded&&matches!(kind,Destination::Library){return;}
        if matches!(kind, Destination::Library)
            && self
                .queued
                .iter()
                .any(|v| matches!(v, Destination::Library))
        {
            return;
        }
        self.failed = None;
        self.queued.push_back(kind);
    }
    pub fn writing(&self) -> bool {
        self.active.is_some() || !self.queued.is_empty()
    }
    pub fn busy(&self) -> bool {
        self.writing() || self.log.is_some() || (self.discard && self.log_base.is_some())
    }
    pub fn next_wake(&self, now: f64, delay: u32) -> f64 {
        if self.embedded{return (delay as f64*0.001).clamp(0.25,2.);}
        if self.last_seen.is_none() {
            0.01
        } else if self.failed.is_some() {
            1.
        } else {
            (self.last + delay as f64 * 0.001).min(self.first + 9.) - now
        }
    }
    pub fn warning(&self) -> Option<&str> {
        self.failed.as_deref().or(self.log_warning.as_deref())
    }
    fn poll_log(&mut self, now: f64) {
        let result = match self.log.as_mut() {
            Some(LogJob::Write(ticket) | LogJob::Compact(ticket)) => {
                ticket.try_take().map(|r| r.map(Some))
            }
            Some(LogJob::Clean(ticket)) => ticket.try_take().map(|r| r.map(|()| None)),
            _ => None,
        };
        if let Some(result) = result {
            let job = self.log.take();
            let cleanup = matches!(job, Some(LogJob::Clean(_)));
            let compact = matches!(job, Some(LogJob::Compact(_)));
            match result {
                Ok(stamp) => {
                    if self.floor.is_none() || compact || cleanup {
                        self.floor = stamp.as_ref().map(|s| (s.generation, s.len()));
                    }
                    self.log_base = stamp;
                    self.log_warning = None;
                    self.log_retry = 0.;
                }
                Err(_) if compact => self.tidy_after = now + 120.,
                Err(e) => {
                    if cleanup && self.discard {
                        self.log_base = None;
                    }
                    self.log_warning = Some(format!("本地恢复记录  {e}"));
                    self.log_retry = now + 5.;
                }
            }
        }
    }
    /// Automatic compaction applies only to the private recovery journal.
    /// Real document history is pruned only by explicit user choice.
    fn maintain(&mut self, pool: &Scheduler, editor: &Editor, now: f64, controlled: bool) {
        let Some(base) = self.log_base.as_ref() else {
            return;
        };
        let pause = controlled
            || self.writing()
            || self.discard
            || !editor.committed_unsaved()
            || base.revision != editor.revision();
        if let Some(LogJob::Compact(t)) = &self.log
            && pause
        {
            // Retain the ticket. Cancellation may race the final durable
            // commit, in which case its new stamp is still authoritative.
            t.cancel();
        }
        let Some((count, bytes)) = self.floor else {
            return;
        };
        if pause || self.log.is_some() || now < self.tidy_after || now - self.last < 5. {
            return;
        }
        let added = base.generation.saturating_sub(count);
        if added < 256
            && (added < 64 || base.len().saturating_sub(bytes) < (8 << 20).max(bytes / 4))
        {
            return;
        }
        let base = base.clone();
        let path = self.log_path.clone();
        let reservation=(48usize<<20).max(base.directory_reservation()).max(mds::log_reservation(editor.doc(),Some(&base)));
        match pool.submit(Priority::Idle, reservation, move |ctx| {
            Ok(mds::compact(path, &base, 3, ctx)?.stamp)
        }) {
            Ok(task) => self.log = Some(LogJob::Compact(task)),
            Err(_) => self.tidy_after = now + 60.,
        }
    }
    fn update_log(
        &mut self,
        editor: &Editor,
        title: &str,
        pool: &Scheduler,
        now: f64,
    ) -> Result<(), String> {
        if self.log.is_some() || now < self.log_retry || !self.log_path.is_absolute() {
            return Ok(());
        }
        let path = self.log_path.clone();
        let base = self.log_base.clone();
        if self.discard || !editor.committed_unsaved() {
            if let Some(expected) = base {
                let reservation=expected.directory_reservation().max(256<<10);
                let t = pool.submit(Priority::Save, reservation, move |ctx| {
                    ctx.checkpoint()?;
                    // This name is a session-created recovery file. Never
                    // remove an imported document or a replaced journal.
                    if !path.try_exists().map_err(|e| e.to_string())? {
                        return Ok(());
                    }
                    if mds::stamp(&path)? != expected {
                        return Err("恢复文件已被修改，已保留".into());
                    }
                    fs::remove_file(path).map_err(|e| e.to_string())
                })?;
                self.log = Some(LogJob::Clean(t));
            }
            return Ok(());
        }
        if base
            .as_ref()
            .is_some_and(|s| s.revision == editor.revision())
        {
            return Ok(());
        }
        let (revision, mut doc) = editor.snapshot();
        let label = serde_json::to_string(&safe_name(title)).map_err(|e| e.to_string())?;
        doc.metadata
            .insert("mousedraw.recovery.title".into(), label.into());
        let reservation=mds::log_reservation(&doc,base.as_ref());
        let task = pool.submit(Priority::Save, reservation, move |ctx| {
            fs::create_dir_all(path.parent().ok_or("恢复位置无效")?).map_err(|e| e.to_string())?;
            let saved = mds::checkpoint_log(&path, &doc, base.as_ref(), revision, ctx)?;
            Ok(saved.stamp)
        })?;
        self.log = Some(LogJob::Write(task));
        Ok(())
    }
}
// A name collision chooses a sibling without overwriting the original. The
// codec's create-only commit still protects the result against a late race.
fn available(dir: &Path, title: &str) -> Result<PathBuf, String> {
    if !dir.is_absolute() {
        return Err("尚未选择工程目录".into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let title = safe_name(title);
    for n in 1..=10000 {
        let path = dir.join(if n == 1 {
            format!("{title}.mds")
        } else {
            format!("{title} {n}.mds")
        });
        if !path.try_exists().map_err(|e| e.to_string())? {
            return Ok(path);
        }
    }
    Err("重名工程过多，请换一个名称".into())
}
#[derive(Default)]
struct Feedback {
    #[cfg(feature="diagnostics")]
    automatic:bool,
    #[cfg(feature="diagnostics")]
    schedule_error:bool,
    alert: Option<String>,
    share: Option<PathBuf>,
    launch: Option<Duration>,
    changed: bool,
}
impl Project {
    fn schedule(
        &mut self,
        editor: &Editor,
        pool: &Scheduler,
        dest: Destination,
    ) -> Result<WriteJob, String> {
        let (revision, doc) = editor.snapshot();
        let base = self.base.clone();
        let path = self.path.clone();
        let dir = self.directory.clone();
        let title = self.title.clone();
        let kind = dest.clone();
        let reservation=if matches!(&dest,Destination::Named(_,SaveKind::Legacy)){
            mousedraw_legacy::write_reservation(&doc).min(pool.stats().memory_limit)
        }else{16<<20};
        let task = pool.submit(Priority::Save, reservation, move |ctx| {
            ctx.checkpoint()?;
            let (target, previous) = match dest {
                Destination::Library => {
                    if let Some(p) = path {
                        (p, base)
                    } else {
                        (available(&dir, &title)?, None)
                    }
                }
                Destination::Named(p, SaveKind::Legacy) => {
                    mousedraw_legacy::write_with_limit(&p, &doc, &[], reservation,ctx)?;
                    return Ok(Commit {
                        path: p,
                        saved: None,
                    });
                }
                Destination::Named(p, _) => {
                    if !p.is_absolute() {
                        return Err("请选择绝对文件路径".into());
                    }
                    (p, None)
                }
                Destination::Compact(keep) => {
                    let p = path.ok_or("请先保存工程")?;
                    let saved =
                        mds::compact(&p, base.as_ref().ok_or("当前工程缺少版本信息")?, keep, ctx)?;
                    return Ok(Commit {
                        path: p,
                        saved: Some(saved),
                    });
                }
            };
            let saved = mds::save(&target, &doc, previous.as_ref(), revision, ctx)?;
            Ok(Commit {
                path: target,
                saved: Some(saved),
            })
        })?;
        Ok(WriteJob {
            kind,
            revision,
            task,
        })
    }
    fn accept(
        &mut self,
        editor: &mut Editor,
        feedback: &mut Feedback,
        job: WriteJob,
        result: Result<Commit, String>,
    ) {
        let done = match result {
            Ok(v) => v,
            Err(e) => {
                let message = format!("{}  保存失败  {e}", self.title);
                self.io.failed = Some(message.clone());
                feedback.alert = Some(message);
                return;
            }
        };
        let copy = matches!(
            job.kind,
            Destination::Named(_, SaveKind::Legacy | SaveKind::Copy)
        );
        if let Some(saved) = &done.saved {
            let s = &saved.stats;
            self.io.summary = format!(
                "写入 {:.1} KiB　编码 {} 块　复用 {} 块　去重 {} 块",
                s.written_bytes as f64 / 1024.,
                s.encoded_blocks,
                s.reused_blocks,
                s.deduplicated_blocks
            );
        }
        if copy {
            feedback.alert = Some(format!("已保存本机副本  {}", name(&done.path)));
            feedback.share = Some(done.path);
        } else if let Some(saved) = done.saved {
            self.io.failed = None;
            self.io.generation_count = saved.stamp.generation;
            self.base = Some(saved.stamp);
            self.title = name(&done.path);
            if let Some(dir) = done.path.parent() {
                self.directory = dir.to_owned();
            }
            self.path = Some(done.path);
            if let Destination::Compact(_) = job.kind {
                feedback.alert = Some("已整理历史版本".into());
            } else {
                // Never assign the current revision to an older save completion.
                editor.saved_revision(job.revision);
                if !editor.committed_unsaved() {
                    self.io.last_seen = None;
                }
            }
            feedback.changed = true;
        }
    }
    fn process(
        &mut self,
        editor: &mut Editor,
        pool: &Scheduler,
        now: f64,
        delay: u32,
        enabled: bool,
        controlled: bool,
    ) -> Feedback {
        let mut out = Feedback::default();
        if let Some(job) = &mut self.io.active
            && let Some(result) = job.task.try_take()
        {
            let job = self.io.active.take().unwrap();
            self.accept(editor, &mut out, job, result);
        }
        self.io.maintain(pool, editor, now, controlled);
        self.io.poll_log(now);
        if self.io.discard {
            self.io.queued.clear();
            if self.io.active.is_none() {
                editor.saved_revision(editor.revision());
            }
        }
        let start = Instant::now();
        if enabled && let Err(e) = self.io.update_log(editor, &self.title, pool, now) {
            self.io.log_retry = now + 5.;
            self.io.log_warning = Some(e);
        }
        let dirty = editor.committed_unsaved() && !self.io.discard;
        if !dirty {
            self.io.last_seen = None;
        } else if self.io.last_seen != Some(editor.revision()) {
            if self.io.last_seen.is_none() {
                self.io.first = now;
            }
            self.io.last = now;
            self.io.last_seen = Some(editor.revision());
        }
        if self.io.active.is_none() && !self.io.discard {
            let due = dirty
                && !self.io.embedded
                && enabled
                && self.io.failed.is_none()
                && (now - self.io.first >= 9.
                    || !controlled && now - self.io.last >= delay as f64 / 1000.);
            let request = if !controlled {
                self.io.queued.pop_front()
            } else {
                None
            };
            #[cfg(feature="diagnostics")]
            {out.automatic=request.is_none();}
            if let Some(kind) = request.or_else(|| due.then_some(Destination::Library)) {
                match self.schedule(editor, pool, kind) {
                    Ok(job) => {
                        self.io.active = Some(job);
                        self.io.first = now;
                    }
                    Err(e) => {
                        #[cfg(feature="diagnostics")]
                        {out.schedule_error=true;}
                        self.io.failed = Some(e.clone());
                        out.alert = Some(e);
                    }
                }
                out.launch = Some(start.elapsed());
            }
        }
        out
    }
}
impl Desk {
    pub(super) fn tick_writes(&mut self, pool: &Scheduler) {
        let enabled = self.data.is_absolute();
        let controlled = self.editor.drawing() || self.paint.busy() || self.input.contact.is_some();
        let p = &mut self.projects;
        let feedback = p.current.process(
            &mut self.editor,
            pool,
            self.now,
            p.delay_ms,
            enabled,
            controlled,
        );
        if let Some(s) = feedback.alert {
            self.message = s;
        }
        if let Some(path) = feedback.share
            && self.android
        {
            self.requests.push(Request::Share(path));
        }
        if let Some(elapsed) = feedback.launch {
            p.stats.record(elapsed);
            #[cfg(feature="diagnostics")]
            self.paint.diagnostics.save(elapsed,feedback.automatic,feedback.schedule_error);
        }
        if feedback.changed {
            if let Some(path) = &p.current.path {
                self.gallery.recent(path.clone());
            }
            p.latest = p.current.io.summary.clone();
            if p.history_open {
                p.history_open = false;
            }
        }
        for tab in &mut p.tabs {
            if let Some(m) = tab.process(pool, self.now, p.delay_ms, enabled) {
                if m.changed {
                    self.gallery.refresh();
                }
                if let Some(s) = m.alert {
                    self.message = s;
                }
                if let Some(path) = m.share
                    && self.android
                {
                    self.requests.push(Request::Share(path));
                }
                if let Some(elapsed) = m.launch {
                    p.stats.record(elapsed);
                    #[cfg(feature="diagnostics")]
                    self.paint.diagnostics.save(elapsed,m.automatic,m.schedule_error);
                }
            }
        }
    }
}
impl Tab {
    fn process(
        &mut self,
        pool: &Scheduler,
        now: f64,
        delay: u32,
        enabled: bool,
    ) -> Option<Feedback> {
        let editor = self.body.editor_mut()?;
        Some(self.file.process(editor, pool, now, delay, enabled, false))
    }
}
