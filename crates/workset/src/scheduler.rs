use std::{
    array,
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, Weak,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

const CANCELLED: &str = "后台任务已取消";
const SHUTDOWN: &str = "后台调度器已关闭";
const OVER_BUDGET: &str = "单个任务超出工作内存上限";
const FULL: &str = "后台队列已满，请稍后重试";

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[repr(usize)]
pub enum Priority {
    /// Required by the next interaction, such as reopening cold undo state.
    Interactive,
    /// Save and recovery jobs can make progress even during a long stroke.
    Save,
    /// Ordinary decoding, conversion, secondary rendering.
    Background,
    /// Eviction, compression and thumbnail work.
    Idle,
}

#[derive(Debug, Default, Copy, Clone, PartialEq)]
pub struct Load {
    /// Android thermal status, or zero if not available.
    pub thermal: u8,
    /// Current system availability, zero if not reported.
    pub available_mib: u32,
    pub low_memory: bool,
    pub frame_ms: f32,
    pub target_ms: f32,
    pub gpu_busy: bool,
}

impl Load {
    /// Effective pressure for lossless storage and speculative work.
    /// A zero sample with a known device capacity must set low_memory.
    /// Do not infer a memory warning from high thermals or frame times.
    pub fn critical_memory(self) -> bool {
        self.low_memory || (1..192).contains(&self.available_mib)
    }

    fn strain(self) -> u8 {
        let timing =
            self.target_ms.is_finite() && self.frame_ms.is_finite() && self.target_ms > 0.0;
        if self.critical_memory()
            || self.thermal >= 3
            || timing && self.frame_ms > self.target_ms * 1.5
        {
            2
        } else if self.thermal >= 2
            || self.gpu_busy
            || (1..512).contains(&self.available_mib)
            || timing && self.frame_ms > self.target_ms * 1.05
        {
            1
        } else {
            0
        }
    }
}

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub struct Stats {
    pub workers: usize,
    pub queued: usize,
    pub running: usize,
    pub running_bytes: usize,
    pub memory_limit: usize,
    /// Advisory sum of concurrent reservations. One larger job may run
    /// by itself, up to memory_limit.
    pub parallel_limit: usize,
    pub drawing: bool,
    pub background_limit: usize,
    pub queued_by_priority: [usize; 4],
    pub active_by_priority: [usize; 4],
    pub completed: u64,
    pub cancelled: u64,
    pub rejected: u64,
}

#[derive(Default)]
struct Flag {
    cancelled: AtomicBool,
    finished: AtomicBool,
    // One observer, the ticket owner. Only a paused project arms this.
    awaiting_save_step: AtomicBool,
    owner: Option<Arc<AtomicBool>>,
}

impl Flag {
    fn cancelled(&self) -> bool {
        if self.cancelled.load(Ordering::Acquire){return true;}
        if self.owner.as_ref().is_some_and(|signal|signal.load(Ordering::Acquire)){
            self.cancel();
            return true;
        }
        false
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    fn finish(&self) {
        self.finished.store(true, Ordering::Release);
    }
}

type Finish = Box<dyn FnOnce() + Send>;
type Run = Box<dyn FnOnce(&Context) -> Finish + Send>;
type Completion = Arc<dyn Fn() + Send + Sync>;

struct Job {
    flag: Arc<Flag>,
    bytes: usize,
    priority: Priority,
    run: Run,
}

#[derive(Clone, Copy)]
struct Lanes {
    ordinary: usize,
    idle: bool,
    retry: Option<Duration>,
}

struct Queue {
    workers: usize,
    started: usize,
    capacity: usize,
    hard_limit: usize,
    device: Option<(usize, usize)>,
    jobs: [VecDeque<Job>; 4],
    active: [usize; 4],
    signals: Vec<(Weak<Flag>, Weak<AtomicBool>)>,
    running_bytes: usize,
    drawing: bool,
    cooling: Option<Instant>,
    load: Load,
    closed: bool,
    completed: u64,
    cancelled: u64,
    rejected: u64,
}

impl Queue {
    fn new(workers: usize, capacity: usize, hard_limit: usize) -> Self {
        Self {
            workers,
            started: workers,
            capacity,
            hard_limit,
            device: None,
            jobs: array::from_fn(|_| VecDeque::new()),
            active: [0; 4],
            signals: Vec::new(),
            running_bytes: 0,
            drawing: false,
            cooling: None,
            load: Load::default(),
            closed: false,
            completed: 0,
            cancelled: 0,
            rejected: 0,
        }
    }

    fn len(&self) -> usize {
        self.jobs.iter().map(VecDeque::len).sum()
    }

    // A mobile queue may start with one worker. A flight of ordinary
    // jobs restricted to one lane must not initialize two extra stacks.
    // Interactive requests count independently, including during drawing.
    fn reserve_worker(&mut self) -> Option<usize> {
        if self.started >= self.workers { return None; }
        let urgent = self.active[0] + self.jobs[0].len();
        let other = self.active[1..].iter().sum::<usize>()
            + self.jobs[1..].iter().map(VecDeque::len).sum::<usize>();
        let full = self.workers.saturating_sub(1).max(1);
        let lanes = self.device.map_or(full, |(_, n)| n.min(full));
        if urgent + other.min(lanes) <= self.started { return None; }
        let id = self.started;
        self.started += 1;
        Some(id)
    }

    fn notify_cancelled(&mut self) {
        let closed = self.closed;
        self.signals.retain(|(owner, listener)| {
            let (Some(owner), Some(listener)) = (owner.upgrade(), listener.upgrade()) else {
                return false;
            };
            let finished = owner.finished.load(Ordering::Acquire);
            if owner.cancelled() || (closed && !finished) {
                listener.store(true, Ordering::Release);
                return false;
            }
            !finished
        });
    }

    fn admits(&self, priority: Priority) -> bool {
        let queued = self.len();
        if queued < self.capacity {
            return true;
        }
        if queued >= self.capacity + 2 {
            return false;
        }
        // All ordinary slots can belong to thumbnails paused for ink or
        // thermal pressure. Keep one path to disk without stealing the
        // interactive reserve. A waiting save already guarantees progress.
        match priority {
            Priority::Save => self.jobs[Priority::Save as usize].is_empty(),
            Priority::Interactive => {
                queued == self.capacity || self.jobs[Priority::Interactive as usize].is_empty()
            }
            Priority::Background | Priority::Idle => false,
        }
    }

    fn parallel_limit(&self) -> usize {
        self.device.map_or(self.hard_limit, |(bytes, _)| bytes.min(self.hard_limit))
    }

    fn lanes(&self, now: Instant) -> Lanes {
        // Keep one worker free for a newly requested interactive restore.
        let full = self.workers.saturating_sub(1).max(1);
        let steady = match self.load.strain() {
            2 => 1,
            1 => full.div_ceil(2),
            _ => full,
        };
        let steady = self.device.map_or(steady, |(_, jobs)| steady.min(jobs));
        if self.drawing {
            return Lanes {
                ordinary: 0,
                idle: false,
                retry: None,
            };
        }
        if let Some(at) = self.cooling {
            let elapsed = now.saturating_duration_since(at);
            for (ms, cap) in [(80, 0), (240, 1), (600, steady.div_ceil(2))] {
                let delay = Duration::from_millis(ms);
                if elapsed < delay {
                    return Lanes {
                        ordinary: steady.min(cap),
                        idle: false,
                        retry: Some(delay - elapsed),
                    };
                }
            }
        }
        Lanes {
            ordinary: steady,
            idle: self.load.thermal < 5,
            retry: None,
        }
    }

    fn needs_release(&self, bytes: usize) -> bool {
        let parallel = self.parallel_limit();
        self.running_bytes > parallel
            || bytes > parallel - self.running_bytes && self.active.iter().any(|&n| n != 0)
    }

    /// A verified undo plane can return memory to the active contact.
    /// Never remove the normal delay for a busy display, thermal warning,
    /// foreground read, pending save or any other kind of background job.
    fn defer_spill_delay(&self, priority: Priority, elapsed: Duration) -> bool {
        let load = self.load;
        priority == Priority::Save && elapsed < Duration::from_millis(8)
            && load.critical_memory() && load.thermal < 2 && !load.gpu_busy
            && !(load.target_ms.is_finite() && load.target_ms > 0.
                && load.frame_ms > load.target_ms * 1.05)
            && self.active[0] == 0 && self.active[1] <= 1
            && self.jobs[0].is_empty() && self.jobs[1].is_empty()
    }

    fn checkpoint_delay(&self, priority: Priority) -> u64 {
        if priority == Priority::Interactive {
            return 0;
        }
        // Yield to input and runnable foreground work. When a foreground
        // read cannot even start until we return our budget or worker,
        // sleeping for each small item only delays *both* jobs. Keep the
        // normal pressure/thermal policy in that case.
        let can_run = self.jobs[0].front().is_some_and(|next| {
            self.active[0] != 0 || (!self.needs_release(next.bytes)
                && self.active.iter().sum::<usize>() < self.workers)
        });
        if self.drawing || can_run {
            return match priority {
                Priority::Save => 1,
                Priority::Background => 4,
                Priority::Idle => 8,
                Priority::Interactive => 0,
            };
        }
        match self.load.strain() {
            2 => 3,
            1 => 1,
            _ => 0,
        }
    }

    fn next(&mut self, lanes: Lanes) -> Option<Job> {
        let ordinary: usize = self.active[1..].iter().sum();
        for priority in [
            Priority::Interactive,
            Priority::Save,
            Priority::Background,
            Priority::Idle,
        ] {
            let i = priority as usize;
            let Some(job) = self.jobs[i].front() else {
                continue;
            };
            let allowed = match priority {
                Priority::Interactive => true,
                Priority::Save => ordinary < lanes.ordinary.max(1),
                Priority::Background => ordinary < lanes.ordinary,
                Priority::Idle => lanes.idle && ordinary < lanes.ordinary,
            };
            if !allowed {
                continue;
            }
            // Do not let a stream of small jobs starve a higher priority or
            // older job waiting for another task to release working memory.
            // The device target controls overlap only. Let an admitted
            // operation larger than that target start when the pool empties.
            if self.needs_release(job.bytes) {
                return None;
            }
            self.running_bytes += job.bytes;
            self.active[i] += 1;
            return self.jobs[i].pop_front();
        }
        None
    }

    fn stats(&self) -> Stats {
        Stats {
            workers: self.workers,
            queued: self.len(),
            running: self.active.iter().sum(),
            running_bytes: self.running_bytes,
            memory_limit: self.hard_limit,
            parallel_limit: self.parallel_limit(),
            drawing: self.drawing,
            background_limit: self.lanes(Instant::now()).ordinary,
            queued_by_priority: array::from_fn(|i| self.jobs[i].len()),
            active_by_priority: self.active,
            completed: self.completed,
            cancelled: self.cancelled,
            rejected: self.rejected,
        }
    }
}

struct Shared {
    completion: std::sync::OnceLock<Completion>,
    queue: Mutex<Queue>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn start_worker(self: &Arc<Self>, id: usize) -> std::io::Result<()> {
        let shared = Arc::clone(self);
        thread::Builder::new().name(format!("MouseDraw-job-{id}"))
            .spawn(move || shared.work()).map(|_| ())
    }

    // Never spawn under the scheduler lock. A failure to expand a pool
    // cannot cancel accepted work. The first worker is always running.
    fn expand(self: &Arc<Self>, extra: Option<usize>) {
        if let Some(id) = extra && self.start_worker(id).is_err() {
            self.lock().started -= 1;
        }
    }

    // Run already erases the closure and result types. Keep one copy of
    // queue policy, lock cleanup and worker startup across all submitters.
    #[inline(never)]
    fn admit(self: &Arc<Self>, mut job: Job, speculative: bool) -> Result<(), String> {
        let extra = {
            let mut state = self.lock();
            if job.bytes > state.hard_limit {
                state.rejected += 1;
                return Err(OVER_BUDGET.into());
            }
            if !state.admits(job.priority) {
                state.rejected += 1;
                return Err(FULL.into());
            }
            // Check admission as Idle first. Decide under the queue lock so
            // two parallel requesters cannot both claim the same spare lane.
            if speculative
                && state.load.strain() == 0
                && state.active.iter().sum::<usize>() + 1 < state.workers
                && state.active[Priority::Interactive as usize] == 0
                && state.jobs[Priority::Interactive as usize].is_empty()
                && state.jobs[Priority::Save as usize].is_empty()
                && job.bytes <= state.parallel_limit().saturating_sub(state.running_bytes) / 2
            {
                job.priority = Priority::Interactive;
            }
            state.jobs[job.priority as usize].push_back(job);
            state.reserve_worker()
        };
        self.wake.notify_all();
        self.expand(extra);
        Ok(())
    }

    // Also reached when an admission error drops an unpublished ticket.
    // Keep the queue search and the out-of-lock destructor independent of T.
    #[inline(never)]
    fn cancel_queued(&self, flag: &Arc<Flag>) {
        let removed = {
            let mut state = self.lock();
            state.notify_cancelled();
            let removed = state.jobs.iter_mut().find_map(|queue| {
                let pos = queue.iter().position(|job| Arc::ptr_eq(&job.flag, flag))?;
                queue.remove(pos)
            });
            if removed.is_some() {
                state.cancelled += 1;
                flag.finish();
            }
            removed
        };
        self.wake.notify_all();
        drop(removed);
    }

    fn poll(&self) -> Option<Job> {
        let mut state = self.lock();
        loop {
            if state.closed {
                return None;
            }
            let lanes = state.lanes(Instant::now());
            if let Some(job) = state.next(lanes) {
                return Some(job);
            }
            state = if let Some(delay) = lanes.retry.filter(|_| state.len() > 0) {
                self.wake
                    .wait_timeout(state, delay)
                    .unwrap_or_else(|e| e.into_inner())
                    .0
            } else {
                self.wake.wait(state).unwrap_or_else(|e| e.into_inner())
            };
        }
    }

    fn work(self: Arc<Self>) {
        while let Some(Job {
            flag,
            priority,
            bytes,
            run,
        }) = self.poll()
        {
            let context = Context {
                shared: Some(Arc::clone(&self)),
                flag: Arc::clone(&flag),
                priority,
            };
            let send = run(&context);
            {
                let mut state = self.lock();
                state.active[priority as usize] -= 1;
                state.running_bytes -= bytes;
                if flag.cancelled() {
                    state.cancelled += 1;
                } else {
                    state.completed += 1;
                }
            }
            self.wake.notify_all();
            // Never run user code or destructors with the queue mutex held.
            send();
            flag.finish();
        }
    }

    fn stop(&self) {
        let abandoned = {
            let mut state = self.lock();
            state.closed = true;
            state.notify_cancelled();
            std::mem::take(&mut state.jobs)
        };
        self.wake.notify_all();
        for job in abandoned.into_iter().flatten() {
            job.flag.cancel();
            job.flag.finish();
        }
    }
}

/// Cooperative cancellation and throttling. Call checkpoint between bounded
/// work units, e.g. between tile blocks. It never interrupts an in-flight write.
pub struct Context {
    shared: Option<Arc<Shared>>,
    flag: Arc<Flag>,
    priority: Priority,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ColdRead { Heap, Mapped, Tight }

impl Context {
    /// Only large reads opt into individually reclaimable buffers. Keep
    /// CPU-heavy range decoding off the normal path on a compact device.
    pub(super) fn cold_read(&self, pages: usize) -> ColdRead {
        if pages < 128 { return ColdRead::Heap; }
        let Some(shared) = &self.shared else { return ColdRead::Heap; };
        let queue = shared.lock();
        if queue.load.critical_memory() { return ColdRead::Tight; }
        if queue.device.is_none() { return ColdRead::Heap; }
        match queue.load.available_mib {
            1..=768 => ColdRead::Tight,
            _ => ColdRead::Mapped,
        }
    }

    /// Sample once at the beginning of a decode. Only influences the
    /// resident representation of losslessly interchangeable pixels.
    pub fn prefer_compact_tiles(&self) -> bool {
        self.shared.as_ref().is_some_and(|shared| {
            let queue = shared.lock();
            queue.device.is_some() || queue.load.critical_memory()
        })
    }

    /// Advisory workspace target for a task that can trade storage for
    /// additional passes. Sample at an operation boundary. Never increase
    /// the caller's reservation or reject a job solely for missing a hint.
    pub fn preferred_workspace(&self) -> Option<usize> {
        let queue = self.shared.as_ref()?.lock();
        if queue.load.critical_memory() {
            // Use the smallest steady device target on an OS warning,
            // including when total physical memory is large or unknown.
            Some(queue.parallel_limit().min(48 << 20))
        } else {
            queue.device.map(|_| queue.parallel_limit())
        }
    }

    pub fn standalone() -> Self {
        Self {
            shared: None,
            flag: Arc::default(),
            priority: Priority::Interactive,
        }
    }

    /// Cooperative cancellation for a dedicated worker that has its own
    /// lifetime. Checkpoints observe its stop flag without acquiring any
    /// scheduler lock. The worker cannot change that flag through Context.
    pub fn from_stop(owner:Arc<AtomicBool>)->Self{
        Self{
            shared:None,
            flag:Arc::new(Flag{owner:Some(owner),..Flag::default()}),
            priority:Priority::Interactive,
        }
    }

    pub fn cancelled(&self) -> bool {
        self.flag.cancelled() || self.shared.as_ref().is_some_and(|s| s.lock().closed)
    }

    /// One-way notification for decoders that poll an atomic flag. Each
    /// subscriber owns a separate flag. Changing it cannot cancel or revive
    /// the task, nor change what another decoder sees.
    pub fn cancel_signal(&self) -> Arc<AtomicBool> {
        let Some(shared) = &self.shared else {
            return Arc::new(AtomicBool::new(self.flag.cancelled()));
        };
        // Registration and notification use the same mutex. A concurrent
        // cancellation either finds our entry or precedes the check below.
        let mut state = shared.lock();
        state.notify_cancelled();
        let cancelled = state.closed || self.flag.cancelled();
        let listener = Arc::new(AtomicBool::new(cancelled));
        if !cancelled {
            state.signals.push((Arc::downgrade(&self.flag), Arc::downgrade(&listener)));
        }
        listener
    }

    pub fn checkpoint(&self) -> Result<(), String> {
        self.checkpoint_spill(None)
    }

    pub(crate) fn checkpoint_spill(&self, last: Option<&std::cell::Cell<Instant>>) -> Result<(), String> {
        if self.flag.cancelled() {
            return Err(CANCELLED.into());
        }
        let Some(shared) = &self.shared else {
            return Ok(());
        };
        let state = shared.lock();
        if state.closed {
            return Err(SHUTDOWN.into());
        }
        // A delay is optional. All cancellation, shutdown and progress
        // checks still happen at the original work interval.
        let skip = last.is_some_and(|at| state.defer_spill_delay(self.priority, at.get().elapsed()));
        let delay = if skip { 0 } else { state.checkpoint_delay(self.priority) };
        #[cfg(feature = "heap-trace")]
        let observed = crate::spool::spill_time::checkpoint(self.priority, state.drawing, delay);
        if delay != 0 {
            let (state, _) = shared
                .wake
                .wait_timeout(state, Duration::from_millis(delay))
                .unwrap_or_else(|e| e.into_inner());
            #[cfg(feature = "heap-trace")]
            if let Some(wait) = observed { wait.finish(); }
            if state.closed {
                return Err(SHUTDOWN.into());
            }
        }
        if self.flag.cancelled() {
            return Err(CANCELLED.into());
        }
        if !skip && let Some(at) = last { at.set(Instant::now()); }
        // Coalesce any number of successful checkpoints between owner
        // polls. An unobserved job never writes this flag. The result
        // channel alone orders publication of actual document contents.
        if self.priority == Priority::Save && self.flag.awaiting_save_step.load(Ordering::Relaxed) {
            self.flag.awaiting_save_step.store(false, Ordering::Relaxed);
        }
        Ok(())
    }
}

/// A bounded, single-result channel. Dropping the ticket cancels work unless
/// detach() was requested. poll from the UI with try_take(), never wait there.
pub struct Ticket<T> {
    result: Option<Receiver<Result<T, String>>>,
    flag: Arc<Flag>,
    shared: Weak<Shared>,
}

// The one-shot channel and delivery closure depend only on the result,
// even when many unrelated tasks return that type. Keep the callback
// snapshot taken at submission and the existing single completion box.
struct Reply<T> {
    sender: mpsc::SyncSender<Result<T, String>>,
    callback: Option<Completion>,
}

impl<T: Send + 'static> Reply<T> {
    #[inline(never)]
    fn open(shared: &Arc<Shared>) -> (Ticket<T>, Self) {
        let (sender, receiver) = mpsc::sync_channel(1);
        let callback = shared.completion.get().cloned();
        let ticket = Ticket {
            result: Some(receiver),
            flag: Arc::new(Flag::default()),
            shared: Arc::downgrade(shared),
        };
        (ticket, Self { sender, callback })
    }

    // Let a large result move directly into the return closure.
    #[inline(always)]
    fn finish(self, result: Result<T, String>) -> Finish {
        Box::new(move || {
            if self.sender.send(result).is_ok()
                && let Some(wake) = self.callback
            {
                let _ = catch_unwind(AssertUnwindSafe(|| wake()));
            }
        })
    }
}

impl<T> Ticket<T> {
    /// Let an already admitted disk write make progress when a long
    /// foreground operation pauses ordinary work. Never submit a second
    /// copy, jump a waiting save or consume another reserved queue slot.
    /// A job already picked up by a worker continues with its own policy.
    pub fn promote_pending_save(&self) -> bool {
        let Some(shared) = self.shared.upgrade() else { return false };
        let mut state = shared.lock();
        if self.flag.cancelled() || state.closed {
            return false;
        }
        for old in [Priority::Background, Priority::Idle] {
            let queue = &mut state.jobs[old as usize];
            if let Some(i) = queue.iter().position(|job| Arc::ptr_eq(&job.flag, &self.flag)) {
                let mut job = queue.remove(i).expect("locked queue");
                job.priority = Priority::Save;
                state.jobs[Priority::Save as usize].push_back(job);
                drop(state);
                shared.wake.notify_all();
                return true;
            }
        }
        false
    }

    pub fn cancel(&self) {
        if self.is_finished() {
            return;
        }
        self.flag.cancel();
        let Some(shared) = self.shared.upgrade() else {
            return;
        };
        shared.cancel_queued(&self.flag);
    }

    pub fn is_finished(&self) -> bool {
        self.result.is_none() || self.flag.finished.load(Ordering::Acquire)
    }

    /// True once for a newly observed ticket, then only when its Save
    /// worker has crossed a checkpoint since the last observation. Does
    /// not signal, promote, poll the result, or alter cancellation.
    pub fn observe_save_progress(&self) -> bool {
        !self.flag.awaiting_save_step.swap(true, Ordering::Relaxed)
    }

    fn disconnected(&self) -> String {
        if self.flag.cancelled() {
            CANCELLED
        } else {
            SHUTDOWN
        }
        .into()
    }

    pub fn try_take(&mut self) -> Option<Result<T, String>> {
        let value = match self.result.as_ref()?.try_recv() {
            Ok(value) => value,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err(self.disconnected()),
        };
        self.result = None;
        Some(value)
    }

    /// Blocking receive for an external worker or test harness. Do not call
    /// from another scheduled job on the same pool.
    pub fn join(mut self) -> Result<T, String> {
        let receiver = self.result.take().ok_or("任务结果已取走")?;
        receiver.recv().map_err(|_| self.disconnected())?
    }

    pub fn detach(mut self) {
        self.result = None;
    }
}

impl<T> Drop for Ticket<T> {
    fn drop(&mut self) {
        if self.result.is_some() {
            self.cancel();
        }
    }
}

struct Owner(Arc<Shared>);

impl Drop for Owner {
    fn drop(&mut self) {
        self.0.stop();
    }
}

#[derive(Clone)]
pub struct Scheduler(Arc<Owner>);

impl Scheduler {
    /// Capacity limits waiting jobs, with at most one additional slot each
    /// for interaction and saving. The byte limit bounds active reservations
    /// independently of those slots, excluding caller-owned snapshots.
    pub fn new(workers: usize, capacity: usize, memory_bytes: usize) -> Result<Self, String> {
        Self::build(workers, capacity, memory_bytes, workers)
    }

    /// Start the first lane only. As soon as actual work can overlap,
    /// admit additional workers up to the same ceiling as new(). Job
    /// priority, reservations, cooling and the public capacity stay fixed.
    pub fn on_demand(workers: usize, capacity: usize, memory_bytes: usize) -> Result<Self, String> {
        Self::build(workers, capacity, memory_bytes, 1)
    }

    fn build(workers: usize, capacity: usize, memory_bytes: usize, initial: usize) -> Result<Self, String> {
        if !(1..=32).contains(&workers) || !(1..=4096).contains(&capacity) || memory_bytes == 0 {
            return Err("后台线程数、队列容量或内存预算无效".into());
        }
        let state = Arc::new(Shared {
            completion: Default::default(),
            queue: Mutex::new(Queue::new(workers, capacity, memory_bytes)),
            wake: Condvar::new(),
        });
        let handle = Self(Arc::new(Owner(Arc::clone(&state))));
        state.lock().started = initial;
        for i in 0..initial {
            state.start_worker(i).map_err(|e| format!("无法启动后台线程（{e}）"))?;
        }
        Ok(handle)
    }

    fn shared(&self) -> &Arc<Shared> {
        &self.0.0
    }

    pub fn stats(&self) -> Stats {
        self.shared().lock().stats()
    }
    /// Bind once to the owning event loop. Called after the result becomes
    /// visible, outside the scheduler lock, only for live result receivers.
    pub fn on_completion(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        let _ = self.shared().completion.set(wake);
    }

    pub fn set_drawing(&self, drawing: bool) {
        let shared = self.shared();
        {
            let mut state = shared.lock();
            if state.drawing == drawing {
                return;
            }
            state.drawing = drawing;
            state.cooling = (!drawing).then(Instant::now);
        }
        shared.wake.notify_all();
    }

    pub fn adapt(&self, load: Load) {
        let shared = self.shared();
        {
            let mut state = shared.lock();
            let changed =
                state.load.strain() != load.strain() || state.load.thermal != load.thermal;
            state.load = load;
            if !changed {
                return;
            }
        }
        shared.wake.notify_all();
    }

    /// Limit overlapping memory reservations and ordinary worker lanes on
    /// small devices. Changing this hint leaves all accepted jobs intact.
    /// Pass None to return to the user's normal resource policy.
    pub fn set_parallel_limits(&self, limits: Option<(usize, usize)>) {
        let shared = self.shared();
        let next = limits.map(|(bytes, lanes)| (bytes.max(1), lanes.max(1)));
        let mut extra = {
            let mut queue = shared.lock();
            if queue.device == next {
                return;
            }
            queue.device = next;
            queue.reserve_worker()
        };
        shared.wake.notify_all();
        // A raised device limit can make an already queued job runnable.
        // No worker is created if the existing lanes cover that work.
        while let Some(id) = extra {
            if shared.start_worker(id).is_err() {
                shared.lock().started -= 1;
                break;
            }
            extra = shared.lock().reserve_worker();
        }
    }

    /// Already-running tasks are never killed. Pending jobs made impossible
    /// by a smaller ceiling are cancelled and return a visible error.
    pub fn set_memory_limit(&self, bytes: usize) {
        let shared = self.shared();
        let mut removed = Vec::new();
        {
            let mut state = shared.lock();
            let ceiling = bytes.max(1);
            state.hard_limit = ceiling;
            for queue in &mut state.jobs {
                for job in std::mem::take(queue) {
                    if job.bytes > ceiling {
                        removed.push(job);
                    } else {
                        queue.push_back(job);
                    }
                }
            }
            state.cancelled += removed.len() as u64;
        }
        shared.wake.notify_all();
        for job in removed {
            job.flag.cancel();
            job.flag.finish();
        }
    }

    /// Advisory only. Avoid building a document snapshot when no save could
    /// enter the queue. Submission rechecks under the scheduler mutex.
    pub fn save_slot_available(&self) -> bool {
        self.shared().lock().admits(Priority::Save)
    }

    /// Only for errors returned directly by submit, never a task's result.
    pub fn queue_full(error: &str) -> bool {
        error == FULL
    }

    pub fn submit<T, F>(
        &self,
        priority: Priority,
        bytes: usize,
        task: F,
    ) -> Result<Ticket<T>, String>
    where
        T: Send + 'static,
        F: FnOnce(&Context) -> Result<T, String> + Send + 'static,
    {
        self.enqueue(priority, bytes, false, task)
    }

    /// Speculative preparation of the next interaction. It may use a free
    /// worker during UI cooldown only if one remains free for demanded work.
    /// It never consumes a reserved queue slot or changes ordinary throttling.
    pub fn prepare_if_spare<T, F>(&self, bytes: usize, task: F) -> Result<Ticket<T>, String>
    where
        T: Send + 'static,
        F: FnOnce(&Context) -> Result<T, String> + Send + 'static,
    {
        self.enqueue(Priority::Idle, bytes, true, task)
    }

    fn enqueue<T, F>(
        &self,
        priority: Priority,
        bytes: usize,
        speculative: bool,
        task: F,
    ) -> Result<Ticket<T>, String>
    where
        T: Send + 'static,
        F: FnOnce(&Context) -> Result<T, String> + Send + 'static,
    {
        let shared = self.shared();
        let (ticket, reply) = Reply::open(shared);
        let job = Job {
            flag: Arc::clone(&ticket.flag),
            bytes,
            priority,
            run: Box::new(move |context| {
                let result = catch_unwind(AssertUnwindSafe(|| {
                    context.checkpoint()?;
                    task(context)
                }))
                .unwrap_or_else(|_| Err("后台任务异常退出，已保留原始数据".to_owned()));
                reply.finish(result)
            }),
        };
        shared.admit(job, speculative)?;
        Ok(ticket)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod workspace;

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn a_save_observer_consumes_one_hint_per_checkpoint_batch_on_its_own_ticket() {
        // Two ordinary save lanes plus the reserved interactive lane.
        let pool = Scheduler::new(3, 4, 16).unwrap();
        let (advance, wait) = channel();
        let (reply, ready) = channel();
        let task = pool.submit(Priority::Save, 1, move |ctx| {
            reply.send(()).unwrap();
            for _ in 0..2 {
                wait.recv_timeout(Duration::from_secs(5)).unwrap();
                for _ in 0..64 {
                    ctx.checkpoint()?;
                }
                reply.send(()).unwrap();
            }
            Ok(123)
        }).unwrap();
        ready.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(task.observe_save_progress());
        assert!(!task.observe_save_progress());
        pool.submit(Priority::Save, 1, |ctx| ctx.checkpoint()).unwrap().join().unwrap();
        assert!(!task.observe_save_progress());
        for _ in 0..2 {
            advance.send(()).unwrap();
            ready.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(task.observe_save_progress());
            assert!(!task.observe_save_progress());
        }
        assert_eq!(task.join().unwrap(), 123);
    }

    #[test]
    fn an_actor_stop_is_observed_once_and_does_not_affect_other_sessions(){
        let stop=Arc::new(AtomicBool::new(false));
        let ctx=Context::from_stop(stop.clone());
        let other=Context::standalone();
        ctx.checkpoint().unwrap();
        ctx.cancel_signal().store(true,Ordering::Release);
        assert!(!stop.load(Ordering::Acquire));
        assert!(!ctx.cancelled());
        stop.store(true,Ordering::Release);
        assert!(ctx.checkpoint().is_err());
        stop.store(false,Ordering::Release);
        assert!(ctx.cancelled()&&ctx.cancel_signal().load(Ordering::Acquire));
        other.checkpoint().unwrap();
    }

    #[test]
    fn decoder_signals_are_independent_and_cover_racing_and_late_subscribers() {
        let timeout = Duration::from_secs(5);
        for shutdown in [false, true] {
            let pool = Scheduler::new(1, 2, 8).unwrap();
            let (ready, started) = channel();
            let (release, wait) = channel();
            let ticket = pool.submit(Priority::Interactive, 1, move |ctx| {
                let first = ctx.cancel_signal();
                first.store(true, Ordering::Release);
                assert!(!ctx.cancelled());
                let other = ctx.cancel_signal();
                assert!(!other.load(Ordering::Acquire));
                first.store(false, Ordering::Release);
                ready.send(other.clone()).unwrap();
                let racing = ctx.cancel_signal();
                wait.recv_timeout(timeout).unwrap();
                assert!(first.load(Ordering::Acquire));
                assert!(racing.load(Ordering::Acquire));
                first.store(false, Ordering::Release);
                assert!(other.load(Ordering::Acquire));
                assert!(ctx.cancelled());
                assert!(ctx.cancel_signal().load(Ordering::Acquire));
                Ok(())
            }).unwrap();
            let observed = started.recv_timeout(timeout).unwrap();
            if shutdown { drop(pool); } else { ticket.cancel(); }
            assert!(observed.load(Ordering::Acquire));
            release.send(()).unwrap();
            ticket.join().unwrap();
        }
    }
}
