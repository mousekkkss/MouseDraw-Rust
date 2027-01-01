//! The session owns both stamps. A failed write never advances either one.
//! The short recovery chain and the user-visible project have different files.
use super::*;
use std::{fs, time::Instant};
use std::sync::{Arc, atomic::AtomicBool};
#[cfg(test)]
mod admission;
#[cfg(test)]
mod memory;

const SNAPSHOT_MEMORY: &str = "工作内存不足，无法创建保存快照，原文件未更改";
const RETRY_SECONDS: f64 = 5.;
const FORCE_AFTER: f64 = 9.;

fn snapshot(editor: &Editor) -> Option<(u64, Document)> {
    #[cfg(test)]
    if memory::refuse_snapshot() { return None; }
    editor.try_snapshot()
}

// The scheduler limits running work, but snapshots retained by queued saves
// already pin the source pages. Admit a bounded number of inactive snapshots
// before cloning documents. Never throttle accepting or retiring a result.
struct Admission {
    slots: usize,
    pause_tidy: bool,
}
impl Admission {
    fn unrestricted(pause_tidy: bool) -> Self {
        Self { slots: usize::MAX, pause_tidy }
    }
    fn background(tabs: &[Tab], constrained: bool, android: bool) -> Self {
        let limit: usize = if constrained { 1 } else if android { 2 } else { 4 };
        let outstanding = tabs.iter().map(|t| t.file.io.snapshots()).sum();
        Self { slots: limit.saturating_sub(outstanding), pause_tidy: constrained }
    }
}
impl Projects {
    pub(super) fn has_active_save(&self) -> bool {
        self.current.io.snapshots() != 0 || self.tabs.iter().any(|t| t.file.io.snapshots() != 0)
    }
}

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
impl Destination {
    fn is_copy(&self) -> bool {
        matches!(self, Self::Named(_, SaveKind::Copy | SaveKind::Legacy))
    }
}
#[derive(Clone, Copy)]
enum Retry {
    Allocation,
    Directory { revision: u64, bytes: usize },
    Copy(u64),
}
struct Commit {
    path: PathBuf,
    compatibility: Option<&'static str>,
    saved: Option<mds::Saved>,
}
struct WriteJob {
    kind: Destination,
    revision: u64,
    // The exact reservation survives a queue reissue, too. The memory
    // ceiling may already have changed by the time we poll the ticket.
    bytes: usize,
    // An already reissued save no longer has an admission marker.
    automatic: bool,
    task: Ticket<Commit>,
    compact_retry: Option<usize>,
    // The memory ceiling can shrink while this snapshot is still queued.
    // A marker is only needed on the first attempt. A completed I/O error,
    // even a very early one, must never be mistaken for a cancelled job.
    admission: Option<Start>,
}
struct Start {
    entered: Arc<AtomicBool>,
}
#[derive(Clone, Copy)]
enum JournalRefusal {
    Allocation,
    Directory,
}

// Never identify a cancelled or refused write by searching a user-visible
// warning. Only one journal ticket can be live. Reuse its entry marker
// after polling the previous result instead of allocating one per stroke.
#[derive(Default)]
struct JournalAdmission {
    entered: Option<Arc<AtomicBool>>,
    bytes: usize,
    revision: u64,
    refusal: Option<JournalRefusal>,
    spent: Option<u64>,
}

impl JournalAdmission {
    fn start(&mut self, revision: u64, bytes: usize) -> Arc<AtomicBool> {
        self.bytes = bytes;
        self.revision = revision;
        let entered = self.entered.get_or_insert_with(|| Arc::new(AtomicBool::new(false)));
        entered.store(false, Ordering::Release);
        entered.clone()
    }

    fn rejected(&mut self, error: &str) {
        self.refusal = if self.entered.as_ref().is_some_and(|s| !s.load(Ordering::Acquire))
            || mds::save_allocation_refused(error)
        {
            Some(JournalRefusal::Allocation)
        } else if mds::save_needs_more_memory(error) {
            Some(JournalRefusal::Directory)
        } else {
            None
        };
    }

    fn retry_once(&mut self, revision: u64, pool: &Scheduler) -> bool {
        if self.spent == Some(revision) { return false; }
        match self.refusal {
            None => return false,
            Some(JournalRefusal::Directory) if self.revision == revision
                && pool.stats().memory_limit <= self.bytes => return false,
            _ => {}
        }
        self.spent = Some(revision);
        self.refusal = None;
        true
    }
}
struct Reissue {
    kind: Destination,
    revision: u64,
    automatic: bool,
}
enum LogJob {
    Write(Ticket<mds::Saved>),
    Clean(Ticket<Option<usize>>),
    Resume(Ticket<Option<mds::Stamp>>),
    Compact(Ticket<mds::Stamp>,Option<usize>),
}
// An older generation may be much larger than the current one. Retry a
// verified budget failure once through the scheduler; never allocate into
// another task's reservation or retry a changed or unreadable source.
fn compact_room(initial:usize,ceiling:usize,retry:Option<usize>)->(usize,Option<usize>){
    if let Some(bytes)=retry{return (bytes.min(ceiling),None);}
    let first=initial.min(ceiling);
    let larger=if ceiling>=256<<20 {ceiling-(32<<20)} else {ceiling};
    (first,(first<larger).then_some(larger))
}
pub struct Writes {
    pub embedded:bool,
    // A child may wait for its recovery file to retire before closing.
    // This applies to one exact revision, never to later edits in the tab.
    pub(super) retire_child:Option<u64>,
    pub log_path: PathBuf,
    log_base: Option<mds::Stamp>,
    log: Option<LogJob>,
    waiting_log: bool,
    log_retry: f64,
    journal_admission: JournalAdmission,
    // Only a hint, never used as a commit stamp. The cached file may
    // expire or be displaced by another document at any time.
    parked: Option<usize>,
    #[cfg(test)]
    pub(crate) journal_written:u64,
    #[cfg(test)]
    pub(crate) journal_resumes:u64,
    floor: Option<(u64, u64)>,
    tidy_after: f64,
    log_retry_room:Option<usize>,
    compact_retry_room:Option<usize>,
    log_warning: Option<String>,
    last_seen: Option<u64>,
    first: f64,
    last: f64,
    queued: std::collections::VecDeque<Destination>,
    // Only requests made behind a pending Undo/Redo belong to this suffix.
    // Keep the FIFO itself as the sole owner of the selected paths.
    after_history: usize,
    report_history_refusal: bool,
    active: Option<WriteJob>,
    reissue: Option<Reissue>,
    // This permits a fresh automatic library capture. Never hold a
    // snapshot or a user-chosen path for the retry.
    auto_retry: Option<f64>,
    retry: Option<Retry>,
    pub failed: Option<String>,
    pub summary: String,
    // A close decision never marks pixels saved or applies to a future revision.
    pub(super) discard: Option<u64>,
    pub generation_count: u64,
}
impl Writes {
    // The recovery file has its own block offsets, validation stamp
    // and lease. Never lend it a main file's cache, even when both
    // snapshots represent the very same editor revision.
    pub(super) fn rebind_after_wake(
        &mut self, cache: &mds::JournalCache, thaw: &mousedraw_workset::VerifiedThaw,
    ) -> usize {
        if self.log.is_some() { return 0; }
        if let Some(stamp) = self.log_base.as_mut() {
            stamp.rebind(thaw)
        } else if self.parked.is_some() {
            cache.try_rebind(&self.log_path, thaw)
        } else {
            0
        }
    }

    fn snapshots(&self) -> usize {
        usize::from(self.active.as_ref().is_some_and(|job| !job.task.is_finished()))
            + usize::from(matches!(&self.log, Some(LogJob::Write(task)) if !task.is_finished()))
    }
    pub fn new(log_path: PathBuf) -> Self {
        Self {
            log_path,
            log_base: None,
            log: None,
            waiting_log: false,
            log_retry: 0.,
            journal_admission: JournalAdmission::default(),
            parked: None,
            #[cfg(test)]
            journal_written:0,
            #[cfg(test)]
            journal_resumes:0,
            floor: None,
            tidy_after: 0.,
            log_retry_room:None,
            compact_retry_room:None,
            log_warning: None,
            last_seen: None,
            first: 0.,
            last: 0.,
            queued: Default::default(),
            after_history: 0,
            report_history_refusal: false,
            active: None,
            reissue: None,
            auto_retry: None,
            retry: None,
            failed: None,
            summary: String::new(),
            discard: None,
            embedded:false,
            retire_child:None,
            generation_count: 0,
        }
    }
    pub fn request(&mut self, kind: Destination) {
        self.request_at_cursor(kind, false);
    }
    fn available_requests(&self) -> usize {
        self.queued.len() - self.after_history
    }
    pub(super) fn request_at_cursor(&mut self, kind: Destination, pending: bool) {
        if self.embedded&&matches!(kind,Destination::Library){return;}
        if !pending && matches!(kind, Destination::Library)
            && self.reissue.as_ref().is_some_and(|r| matches!(r.kind, Destination::Library))
        {
            // A new explicit request is for the current revision and takes
            // the place of the unstarted implicit save.
            self.reissue = None;
        }
        let ready = self.available_requests();
        let group = if pending { ready..self.queued.len() } else { 0..ready };
        if matches!(kind, Destination::Library)
            && self.queued.range(group).any(|v| matches!(v, Destination::Library))
        {
            return;
        }
        // A separate copy cannot resolve a conflict on the main file.
        if !kind.is_copy() || matches!(self.retry, Some(Retry::Copy(_))) {
            self.clear_failure();
        }
        if pending {
            self.queued.push_back(kind);
            self.after_history += 1;
        } else {
            // A pause has to checkpoint the visible image even without a
            // future frame. It cannot fulfil a later user's destination.
            self.queued.insert(ready, kind);
        }
    }
    pub(super) fn finish_history(&mut self, applied: bool) -> bool {
        let held = std::mem::take(&mut self.after_history);
        if applied || held == 0 { return false; }
        self.queued.truncate(self.queued.len() - held);
        // An older copy may still deliver its own success message.
        self.report_history_refusal = self.writing();
        true
    }
    // An untitled project's first library save must not take the name
    // selected for a later Save As. Compare leaf names conservatively:
    // aliased directories need no filesystem access on the input thread.
    fn reserved_names(&self) -> Result<Vec<String>, String> {
        let mut names = Vec::new();
        for dest in &self.queued {
            let Destination::Named(path, _) = dest else { continue; };
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else { continue; };
            let name = name.split(':').next().unwrap_or_default().trim_end_matches([' ', '.']);
            let mut leaf = String::new();
            names.try_reserve(1).map_err(|_| SNAPSHOT_MEMORY)?;
            leaf.try_reserve_exact(name.len()).map_err(|_| SNAPSHOT_MEMORY)?;
            leaf.push_str(name);
            names.push(leaf);
        }
        Ok(names)
    }
    fn clear_failure(&mut self) {
        self.failed = None;
        self.auto_retry = None;
        self.retry = None;
    }
    fn reject(&mut self, now: f64, message: String, retry: Option<Retry>) {
        if matches!(retry, Some(Retry::Copy(_))) && self.failed.is_some()
            && !matches!(self.retry, Some(Retry::Copy(_)))
        {
            // The copy still has its own alert. Keep the original library
            // failure and its retry policy, including a hard stop.
            return;
        }
        self.failed = Some(message);
        self.auto_retry = retry.map(|_| now + RETRY_SECONDS);
        self.retry = retry;
    }
    fn library_ready(&self, now: f64, revision: u64, established: bool, pool: &Scheduler) -> bool {
        if self.failed.is_none() {
            return true;
        }
        if !self.auto_retry.is_some_and(|at| now >= at) {
            return false;
        }
        match self.retry {
            Some(Retry::Allocation) => true,
            Some(Retry::Directory { revision: attempted, bytes }) => {
                attempted != revision || pool.stats().memory_limit > bytes
            }
            // Only an existing stamped original can be saved without a
            // further edit. For a new canvas don't invent a destination
            // just because a one-off copy failed.
            Some(Retry::Copy(attempted)) => established || attempted != revision,
            None => false,
        }
    }
    pub(super) fn confirm_discard(&mut self, editor: &Editor) {
        if !editor.drawing() {
            self.discard = Some(editor.revision());
            self.queued.clear();
            self.after_history = 0;
            self.report_history_refusal = false;
            self.reissue = None;
        }
    }
    pub(super) fn discarding(&self, editor: &Editor) -> bool {
        self.discard == Some(editor.revision()) && !editor.drawing()
    }
    pub fn writing(&self) -> bool {
        self.active.is_some() || self.reissue.is_some() || !self.queued.is_empty()
    }
    pub fn busy(&self) -> bool {
        self.writing() || self.log.is_some() || self.waiting_log
            || ((self.discard.is_some()||self.retire_child.is_some()) && (self.log_base.is_some()||self.parked.is_some()))
    }
    /// The document clock is frozen while the host is paused. Once all
    /// writers have settled, give a refused private checkpoint one last
    /// admission on the next pulse. No requests for a library or copy.
    pub(super) fn paused_work(&mut self, editor: Option<&Editor>, pool: &Scheduler) -> (bool, bool) {
        let main = self.active.as_ref().is_some_and(|job| job.task.observe_save_progress());
        let recovery = match &self.log {
            Some(LogJob::Write(task)) => task.observe_save_progress(),
            Some(LogJob::Resume(task)) => task.observe_save_progress(),
            Some(LogJob::Clean(task)) => task.observe_save_progress(),
            Some(LogJob::Compact(..)) | None => false,
        };
        // No amount of write polling advances a foreground undo. Its
        // protected requests resume on the next normal history poll.
        let pending = self.active.is_some() || self.reissue.is_some()
            || self.available_requests() != 0 || self.log.is_some() || self.waiting_log;
        if !pending && self.log_retry > 0. && self.discard.is_none() && self.retire_child.is_none()
            && let Some(editor) = editor
            && editor.committed_unsaved() && !editor.drawing()
            && self.log_base.as_ref().is_none_or(|s| s.revision != editor.revision())
            && self.journal_admission.retry_once(editor.revision(), pool)
        {
            self.log_retry = 0.;
            return (true, false);
        }
        (pending, main || recovery)
    }
    pub(super) fn child_retirement_error(&self)->Option<&str>{
        if self.log.is_none()&&(self.log_base.is_some()||self.parked.is_some()){
            self.log_warning.as_deref()
        }else{None}
    }
    pub(super) fn next_wake(&self, now: f64, delay: u32, controlled: bool) -> f64 {
        let wait = if self.embedded {
            (delay as f64 * 0.001).clamp(0.25, 2.)
        } else if self.last_seen.is_none() {
            0.01
        } else if self.failed.is_some() {
            1.
        } else if controlled {
            // A contact defers only the quiet-period save. Releasing or
            // cancelling it wakes the desk, which checks both deadlines.
            self.first + FORCE_AFTER - now
        } else {
            (self.last + delay as f64 * 0.001).min(self.first + FORCE_AFTER) - now
        };
        // A failed recovery capture can be retried during a contact even
        // before the full project is due. Never rely on a quiet-period
        // poll to service that independent deadline.
        [Some(self.log_retry), self.auto_retry].into_iter().flatten()
            .filter(|at| *at > now)
            .fold(wait, |dt, at| dt.min(at - now))
    }
    pub fn warning(&self) -> Option<&str> {
        self.failed.as_deref().or(self.log_warning.as_deref())
    }
    fn poll_log(&mut self, now: f64) {
        let result = match self.log.as_mut() {
            Some(LogJob::Write(ticket))=>ticket.try_take().map(|r|r.map(|s|{
                #[cfg(test)]
                {self.journal_written+=s.stats.written_bytes;}
                (Some(s.stamp),None)
            })),
            Some(LogJob::Compact(ticket,_)) => {
                ticket.try_take().map(|r| r.map(|s|(Some(s),None)))
            }
            Some(LogJob::Clean(ticket)) => ticket.try_take().map(|r| r.map(|hint| (None,hint))),
            Some(LogJob::Resume(ticket))=>ticket.try_take().map(|r| r.map(|s|(s,None))),
            _ => None,
        };
        if let Some(result) = result {
            let job = self.log.take();
            let cleanup = matches!(job, Some(LogJob::Clean(_)));
            let compact = matches!(job, Some(LogJob::Compact(..)));
            match result {
                Ok((stamp,hint)) => {
                    self.log_retry_room=None;
                    #[cfg(test)]
                    if matches!(job,Some(LogJob::Resume(_)))&&stamp.is_some(){self.journal_resumes+=1;}
                    self.parked=hint;
                    if self.floor.is_none() || compact || cleanup {
                        self.floor = stamp.as_ref().map(|s| (s.generation, s.len()));
                    }
                    self.log_base = stamp;
                    self.log_warning = None;
                    self.log_retry = 0.;
                    self.journal_admission.refusal = None;
                    self.journal_admission.spent = None;
                }
                Err(e) if compact => {
                    self.tidy_after=now+120.;
                    if let Some(LogJob::Compact(_,Some(bytes)))=job
                        && mds::compact_needs_more_memory(&e){
                        self.log_retry_room=Some(bytes);
                        self.tidy_after=now;
                    }
                }
                Err(e) => {
                    if matches!(job, Some(LogJob::Write(_))) {
                        self.journal_admission.rejected(&e);
                    }
                    if cleanup && self.discard.is_some() {
                        self.parked=None;
                        self.log_base = None;
                    }
                    self.log_warning = Some(format!("本地恢复记录  {e}"));
                    self.log_retry = now + RETRY_SECONDS;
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
            || self.discard.is_some()
            || self.retire_child.is_some()
            || !editor.committed_unsaved()
            || base.revision != editor.revision();
        if let Some(LogJob::Compact(t,_)) = &self.log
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
        let (reservation,retry)=compact_room(mds::compact_reservation(editor.doc(),&base,3),
            pool.stats().memory_limit,self.log_retry_room.take());
        match pool.submit(Priority::Idle, reservation, move |ctx| {
            Ok(mds::compact_with_limit(path,&base,3,reservation,ctx)?.stamp)
        }) {
            Ok(task) => self.log = Some(LogJob::Compact(task,retry)),
            Err(_) => self.tidy_after = now + 60.,
        }
    }
    fn update_log(
        &mut self,
        editor: &Editor,
        title: &str,
        pool: &Scheduler,
        cache:&mds::JournalCache,
        saved:Option<u64>,
        now: f64,
        admission: &mut Admission,
    ) -> Result<(), String> {
        if self.log.is_some() || now < self.log_retry || !self.log_path.is_absolute() {
            return Ok(());
        }
        // Only the ordinary foreground backoff can restore this allowance
        // after a second refusal of the same revision.
        if self.log_retry > 0. {
            self.journal_admission.spent = None;
        }
        self.journal_admission.refusal = None;
        let retiring=self.discard.is_some()||self.retire_child.is_some();
        if self.log_base.is_none()&&(!editor.committed_unsaved()||retiring)&&!(retiring&&self.parked.is_some()){
            return Ok(());
        }
        if self.log_base.as_ref().is_some_and(|s| s.revision == editor.revision())
            && editor.committed_unsaved() && !retiring
        {
            return Ok(());
        }
        if !pool.save_slot_available() {
            // Keep cleanup as well as new writes visible to pause/exit.
            // No snapshot or ticket has been created yet.
            self.waiting_log = true;
            return Ok(());
        }
        let path = self.log_path.clone();
        let base = self.log_base.clone();
        if retiring || !editor.committed_unsaved() {
            if let Some(expected) = base {
                let reservation=expected.directory_reservation().max(256<<10);
                let keep=!retiring&&!self.embedded&&self.failed.is_none()
                    &&saved==Some(expected.revision)&&editor.revision()==expected.revision;
                let cache=cache.clone();
                let t=pool.submit(Priority::Save,reservation,move|ctx|{
                    cache.retire(&path,&expected,keep,ctx).map(|kept|kept.then_some(reservation))
                })?;
                self.log=Some(LogJob::Clean(t));
            }else if retiring&&self.parked.is_some(){
                let cache=cache.clone();
                let t=pool.submit(Priority::Save,256<<10,move|_|{
                    cache.discard(&path);
                    Ok(None)
                })?;
                self.log=Some(LogJob::Clean(t));
            }
            return Ok(());
        }
        if let Some(reservation)=self.parked{
            if cache.remaining().is_some(){
                let cache=cache.clone();
                let ticket=pool.submit(Priority::Save,reservation,move|ctx|cache.resume(&path,ctx))?;
                self.log=Some(LogJob::Resume(ticket));
                return Ok(());
            }
            self.parked=None;
        }
        if admission.slots == 0 {
            self.waiting_log = true;
            return Ok(());
        }
        let Some((revision, mut doc)) = snapshot(editor) else {
            self.journal_admission.refusal = Some(JournalRefusal::Allocation);
            return Err(SNAPSHOT_MEMORY.into());
        };
        let label = serde_json::to_string(&safe_name(title)).map_err(|e| e.to_string())?;
        doc.metadata
            .insert("mousedraw.recovery.title".into(), label.into());
        // A coarse escape bound can exceed the queue limit. The worker
        // checks the precise requirement before writing the journal.
        let reservation=mds::log_reservation(&doc,base.as_ref()).min(pool.stats().memory_limit);
        let entered = self.journal_admission.start(revision, reservation);
        let task = pool.submit(Priority::Save, reservation, move |ctx| {
            entered.store(true, Ordering::Release);
            fs::create_dir_all(path.parent().ok_or("恢复位置无效")?).map_err(|e| e.to_string())?;
            mds::checkpoint_log_with_limit(&path, &doc, base.as_ref(), revision, reservation, ctx)
        })?;
        self.log = Some(LogJob::Write(task));
        admission.slots -= 1;
        Ok(())
    }
}
#[test]
fn recovery_and_allocation_retry_deadlines_survive_a_deferred_quiet_save() {
    let mut io = Writes::new(PathBuf::new());
    io.last_seen = Some(2);
    io.first = 1.;
    io.last = 2.;
    io.log_retry = 2. + RETRY_SECONDS;
    assert_eq!(io.next_wake(6.75, 650, true), 0.25);
    assert!(io.next_wake(6.75, 650, false) <= 0.);
    // A stale backoff cannot turn into a hot polling loop.
    assert_eq!(io.next_wake(7.25, 650, true), 2.75);
    io.failed = Some(SNAPSHOT_MEMORY.into());
    io.auto_retry = Some(3. + RETRY_SECONDS);
    assert_eq!(io.next_wake(7.875, 650, true), 0.125);
    assert_eq!(io.next_wake(7.875, 650, false), 0.125);
}

// A name collision chooses a sibling without overwriting the original. The
// codec's create-only commit still protects the result against a late race.
fn available(dir: &Path, title: &str, reserved: &[String]) -> Result<PathBuf, String> {
    if !dir.is_absolute() {
        return Err("尚未选择工程目录".into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let title = safe_name(title);
    for n in 1..=10000 {
        let name = if n == 1 {
            format!("{title}.mds")
        } else {
            format!("{title} {n}.mds")
        };
        // Include case-insensitive volumes and non-ASCII Windows names.
        if reserved.iter().any(|leaf| leaf.chars().flat_map(char::to_uppercase)
            .eq(name.chars().flat_map(char::to_uppercase))) { continue; }
        let path = dir.join(name);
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
        (revision, doc): (u64, Document),
        pool: &Scheduler,
        dest: Destination,
        automatic: bool,
    ) -> Result<WriteJob, String> {
        let base = self.base.clone();
        let path = self.path.clone();
        let dir = self.directory.clone();
        let title = self.title.clone();
        let reserved = if path.is_none() && matches!(dest, Destination::Library) {
            self.io.reserved_names()?
        } else { Vec::new() };
        let kind = dest.clone();
        let estimate=match &dest{
            Destination::Named(_,SaveKind::Legacy)=>mousedraw_legacy::write_reservation(&doc),
            Destination::Compact(keep)=>mds::compact_reservation(
                &doc,base.as_ref().ok_or("当前工程缺少版本信息")?,*keep),
            Destination::Library=>mds::save_reservation(&doc,base.as_ref()),
            Destination::Named(..)=>mds::save_reservation(&doc,None),
        };
        let limit=pool.stats().memory_limit;
        let (reservation,compact_retry)=if matches!(&dest,Destination::Compact(_)){
            compact_room(estimate,limit,self.io.compact_retry_room.take())
        }else{(estimate.min(limit),None)};
        let admission = self.io.reissue.is_none().then(|| Start {
            entered: Arc::new(AtomicBool::new(false)),
        });
        let entered = admission.as_ref().map(|s| s.entered.clone());
        let task = pool.submit(Priority::Save, reservation, move |ctx| {
            if let Some(flag) = entered { flag.store(true, Ordering::Release); }
            ctx.checkpoint()?;
            let (target, previous) = match dest {
                Destination::Library => {
                    if let Some(p) = path {
                        (p, base)
                    } else {
                        (available(&dir, &title, &reserved)?, None)
                    }
                }
                Destination::Named(p, SaveKind::Legacy) => {
                    mousedraw_legacy::write_with_limit(&p, &doc, &[], reservation,ctx)?;
                    return Ok(Commit {
                        path: p,
                        compatibility: mousedraw_legacy::compatibility_note(&doc),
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
                        mds::compact_with_limit(&p,base.as_ref().ok_or("当前工程缺少版本信息")?,keep,reservation,ctx)?;
                    return Ok(Commit {
                        path: p,
                        compatibility: None,
                        saved: Some(saved),
                    });
                }
            };
            let saved = mds::save_with_limit(&target,&doc,previous.as_ref(),revision,reservation,ctx)?;
            Ok(Commit {
                path: target,
                compatibility: None,
                saved: Some(saved),
            })
        })?;
        Ok(WriteJob {
            kind,
            revision,
            bytes: reservation,
            automatic,
            task,
            compact_retry,
            admission,
        })
    }
    fn accept(
        &mut self,
        editor: &mut Editor,
        feedback: &mut Feedback,
        job: WriteJob,
        result: Result<Commit, String>,
        now: f64,
    ) {
        let done = match result {
            Ok(v) => v,
            Err(e) if self.io.discard.is_none() && job.compact_retry.is_some()
                && mds::compact_needs_more_memory(&e) => {
                self.io.compact_retry_room=job.compact_retry;
                self.io.queued.push_front(job.kind);
                return;
            }
            Err(e) => {
                let retry = if job.kind.is_copy() {
                    Some(Retry::Copy(job.revision))
                } else if matches!(job.kind, Destination::Library) {
                    if mds::save_needs_more_memory(&e) {
                        Some(Retry::Directory { revision: job.revision, bytes: job.bytes })
                    } else if job.automatic && mds::save_allocation_refused(&e) {
                        Some(Retry::Allocation)
                    } else {
                        None
                    }
                } else {
                    None
                };
                let message = format!("{}  保存失败  {e}", self.title);
                self.io.reject(now, message.clone(), retry);
                feedback.alert = Some(message);
                return;
            }
        };
        let copy = job.kind.is_copy();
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
            if matches!(self.io.retry, Some(Retry::Copy(_))) {
                self.io.clear_failure();
            }
            let mut message = format!("已保存本机副本  {}", name(&done.path));
            if let Some(note) = done.compatibility {
                message.push('\n');
                message.push_str(note);
            }
            feedback.alert = Some(message);
            feedback.share = Some(done.path);
        } else if let Some(saved) = done.saved {
            self.io.clear_failure();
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
        cache:&mds::JournalCache,
        admission: &mut Admission,
    ) -> Feedback {
        let mut out = Feedback::default();
        if self.io.discard.is_some() && !self.io.discarding(editor) {
            self.io.discard = None;
        }
        if let Some(job) = &mut self.io.active
            && let Some(result) = job.task.try_take()
        {
            let job = self.io.active.take().unwrap();
            // A pause can enqueue its flush after the scheduler has evicted
            // the autosave, before we observe that eviction here. Only two
            // adjacent library requests share a destination. Never skip over
            // a copy, a change of file or an explicit history operation.
            let followed_by_flush = self.io.available_requests() != 0
                && matches!(&job.kind, Destination::Library)
                && matches!(self.io.queued.front(), Some(Destination::Library));
            if result.is_err()
                && let Some(start) = &job.admission
                && !start.entered.load(Ordering::Acquire)
                && job.bytes > pool.stats().memory_limit
            {
                if self.io.discard.is_none() && !followed_by_flush {
                    self.io.reissue = Some(Reissue {
                        kind: job.kind,
                        revision: job.revision,
                        automatic: job.automatic,
                    });
                }
            } else {
                // A successful in-flight write can also satisfy that flush,
                // but never consume a request for newer or in-progress ink.
                if followed_by_flush && result.is_ok() && job.revision == editor.revision()
                    && !controlled && !editor.drawing()
                {
                    self.io.queued.pop_front();
                }
                self.accept(editor, &mut out, job, result, now);
            }
        }
        if let Some(reissue) = &self.io.reissue
            && (self.io.discard.is_some() || reissue.revision != editor.revision()
                || (reissue.automatic && !enabled))
        {
            if self.io.discard.is_none() && !reissue.automatic {
                out.alert = Some("工作内存调整后，原保存任务未开始。画布已修改，请重新选择保存目标".into());
            }
            self.io.reissue = None;
        }
        if self.io.retire_child.is_some_and(|r|!self.io.embedded||r!=editor.revision()||editor.drawing()||controlled){
            self.io.retire_child=None;
        }
        self.io.maintain(pool, editor, now, controlled || admission.pause_tidy);
        self.io.poll_log(now);
        let start = Instant::now();
        // Waiting describes only this pass. A disabled store, a discarded
        // edit or an already clean document must not keep a tab busy.
        self.io.waiting_log = false;
        if enabled && let Err(e) = self.io.update_log(editor, &self.title, pool,cache,self.base.as_ref().map(|b|b.revision),now,admission) {
            if Scheduler::queue_full(&e) {
                self.io.waiting_log = true;
            } else {
                self.io.log_retry = now + RETRY_SECONDS;
                self.io.log_warning = Some(e);
            }
        }
        let dirty = editor.committed_unsaved() && self.io.discard.is_none();
        if !dirty {
            self.io.last_seen = None;
        } else if self.io.last_seen != Some(editor.revision()) {
            if self.io.last_seen.is_none() {
                self.io.first = now;
            }
            self.io.last = now;
            self.io.last_seen = Some(editor.revision());
        }
        if self.io.active.is_none() && self.io.discard.is_none() {
            let dispatch = !controlled && self.io.available_requests() != 0;
            let delayed_save = dispatch || (!controlled && self.io.queued.is_empty());
            let due = dirty
                && !self.io.embedded
                && enabled
                && (now - self.io.first >= FORCE_AFTER
                    || delayed_save && now - self.io.last >= delay as f64 / 1000.)
                && self.io.library_ready(now, editor.revision(),
                    self.path.is_some() && self.base.is_some(), pool);
            if self.io.reissue.is_some() && controlled {
                return out;
            }
            if (due || self.io.reissue.is_some() || dispatch)
                && !pool.save_slot_available()
            {
                return out;
            }
            let request = if let Some(pending) = &self.io.reissue {
                Some(pending.kind.clone())
            } else if dispatch {
                self.io.queued.pop_front()
            } else {
                None
            };
            let automatic = self.io.reissue.as_ref().map_or(request.is_none(), |r| r.automatic);
            #[cfg(feature="diagnostics")]
            {out.automatic=automatic;}
            if automatic && admission.slots == 0 {
                return out;
            }
            if let Some(kind) = request.or_else(|| due.then_some(Destination::Library)) {
                let retry_room = self.io.compact_retry_room;
                let capture = snapshot(editor);
                let refused = capture.is_none();
                let result = capture.ok_or_else(|| SNAPSHOT_MEMORY.to_owned())
                    .and_then(|doc| self.schedule(doc, pool, kind.clone(), automatic));
                match result {
                    Ok(job) => {
                        if automatic { admission.slots -= 1; }
                        if !job.kind.is_copy() && self.io.auto_retry.is_some() {
                            self.io.clear_failure();
                        }
                        self.io.reissue = None;
                        self.io.active = Some(job);
                        self.io.first = now;
                    }
                    Err(e) if Scheduler::queue_full(&e) => {
                        // The slot was taken after the advisory check. No
                        // worker started. Keep this tab's exact destination
                        // and ordering, including a user-selected copy.
                        self.io.compact_retry_room = retry_room;
                        if !automatic && self.io.reissue.is_none() {
                            self.io.queued.push_front(kind);
                        }
                        return out;
                    }
                    Err(e) => {
                        self.io.reissue = None;
                        #[cfg(feature="diagnostics")]
                        {out.schedule_error=true;}
                        let retry = if kind.is_copy() {
                            Some(Retry::Copy(editor.revision()))
                        } else if refused && automatic && matches!(kind, Destination::Library) {
                            Some(Retry::Allocation)
                        } else {
                            None
                        };
                        self.io.reject(now, e.clone(), retry);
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
    pub(super) fn save_controlled(&self) -> bool {
        self.editor.drawing() || self.paint.busy() || self.input.contact.is_some()
    }

    pub(super) fn tick_writes(&mut self, pool: &Scheduler) {
        let enabled = self.data.is_absolute();
        let controlled = self.save_controlled();
        let low = self.low_memory();
        let constrained = controlled || low || self.thermal.unwrap_or(0) >= 3;
        let evict=low||self.close;
        let p = &mut self.projects;
        if p.evicting.as_mut().is_some_and(|job|job.try_take().is_some()){
            p.evicting=None;
        }
        if p.evicting.is_none()&&p.journal_cache.remaining().is_some_and(|wait|evict||wait.is_zero()){
            let cache=p.journal_cache.clone();
            p.evicting=pool.submit(Priority::Save,256<<10,move |_|{
                cache.evict(evict);
                Ok(())
            }).ok();
        }
        let feedback = p.current.process(
            &mut self.editor,
            pool,
            self.now,
            p.delay_ms,
            enabled,
            controlled,
            &p.journal_cache,
            &mut Admission::unrestricted(constrained),
        );
        if let Some(s) = feedback.alert {
            self.message = s;
            if p.current.io.report_history_refusal {
                self.message.push('。');
                self.message.push_str(Self::HISTORY_SAVE_REFUSED);
            }
        }
        if p.current.io.report_history_refusal && !p.current.io.writing() {
            p.current.io.report_history_refusal = false;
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
        let mut background = Admission::background(&p.tabs, constrained, self.android);
        let len = p.tabs.len();
        let start = p.next_write.min(len.saturating_sub(1));
        for step in 0..len {
            let index = (start + step) % len;
            let tab = &mut p.tabs[index];
            let previous = background.slots;
            let mut immediate = Admission::unrestricted(constrained);
            // Explicit copies, close/pause flushes and their journals keep
            // the original destination order, even under thermal pressure.
            let admission = if !tab.file.io.queued.is_empty() || self.close
                || tab.file.io.reissue.as_ref().is_some_and(|r| !r.automatic) {
                &mut immediate
            } else {
                &mut background
            };
            if let Some(m) = tab.process(pool, self.now, p.delay_ms, enabled,&p.journal_cache,admission) {
                if background.slots < previous {
                    p.next_write = (index + 1) % len;
                }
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
        cache:&mds::JournalCache,
        admission: &mut Admission,
    ) -> Option<Feedback> {
        let editor = self.body.editor_mut()?;
        Some(self.file.process(editor, pool, now, delay, enabled, false,cache,admission))
    }
}
