//! Only the opt-in synthetic harness arms this probe. One storage worker
//! owns a complete freeze_snapshot call. Its checkpoint samples must not
//! include the other workers' checkpoints, or unrelated saves and restores.
//! No retained tile, file path, encoded data, identity or error string.
use crate::Priority;
use mousedraw_canvas::history::ColdSnapshot;
use std::{
    cell::RefCell,
    io::Write,
    sync::{OnceLock, atomic::{AtomicBool, AtomicU64, Ordering}},
    time::{Duration, Instant},
};

static ENABLED: AtomicBool = AtomicBool::new(false);
static START: OnceLock<Instant> = OnceLock::new();
static NEXT: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static ACTIVE: RefCell<Option<Report>> = const { RefCell::new(None) };
}

pub(super) fn enable(on: bool) {
    if on { START.get_or_init(Instant::now); }
    ENABLED.store(on, Ordering::Release);
}

fn relative(at: Instant) -> u64 {
    START.get().map_or(0, |start| at.saturating_duration_since(*start).as_micros() as u64)
}

pub(super) fn clock_us() -> u64 {
    relative(Instant::now())
}

#[derive(Clone, Copy)]
pub(super) enum Phase { Prepare, Encode, Sync, Readback, Publish }
const PHASES: [&str; 5] = ["prepare", "encode", "sync", "readback", "publish"];

// Timings within encode and readback, exclusive of the writer's step().
#[derive(Clone, Copy)]
pub(super) enum Item { Prior, Pixels, Compress, Append, Read, Expand }
const ITEMS: [&str; 6] = ["prior", "pixels", "compress", "append", "read", "expand"];

#[derive(Default)]
struct Stage {
    wall: Duration,
    checkpoints: u64,
    waits: u64,
    yielded: Duration,
}

struct Report {
    seq: u64,
    start: Instant,
    lap: Instant,
    phase: Phase,
    stages: [Stage; PHASES.len()],
    items: [(u64, Duration); ITEMS.len()],
    requested_ms: u64,
    drawing_wait: Duration,
    priority: Option<Priority>,
    bytes: u64,
    pages: Option<usize>,
}

impl Report {
    fn advance(&mut self, to: Phase, now: Instant) {
        self.stages[self.phase as usize].wall += now.saturating_duration_since(self.lap);
        self.phase = to;
        self.lap = now;
    }

    fn emit(mut self, end: Instant) {
        self.advance(self.phase, end);
        let calls: u64 = self.stages.iter().map(|s| s.checkpoints).sum();
        let waits: u64 = self.stages.iter().map(|s| s.waits).sum();
        let yielded: Duration = self.stages.iter().map(|s| s.yielded).sum();
        let mut log = std::io::stderr().lock();
        let _ = write!(log,
            "lean_step spill_time seq={} start_us={} end_us={} wall_us={} ok={} pages={} bytes={} priority={:?} cp={} waits={} requested_us={} wait_us={} drawing_wait_us={}",
            self.seq, relative(self.start), relative(end), end.duration_since(self.start).as_micros(),
            usize::from(self.pages.is_some()), self.pages.unwrap_or_default(), self.bytes, self.priority,
            calls, waits, self.requested_ms * 1000, yielded.as_micros(), self.drawing_wait.as_micros());
        for (name, s) in PHASES.into_iter().zip(self.stages) {
            let _ = write!(log, " {name}_us={} {name}_cp={} {name}_waits={} {name}_wait_us={}",
                s.wall.as_micros(), s.checkpoints, s.waits, s.yielded.as_micros());
        }
        for (name, (count, time)) in ITEMS.into_iter().zip(self.items) {
            let _ = write!(log, " {name}_n={count} {name}_us={}", time.as_micros());
        }
        let _ = writeln!(log);
    }
}

pub(super) struct Scope;

pub(super) fn start(snapshot: &ColdSnapshot) -> Option<Scope> {
    if !ENABLED.load(Ordering::Acquire) || ACTIVE.with_borrow(Option::is_some) {
        return None;
    }
    let start = Instant::now();
    let seq = NEXT.fetch_add(1, Ordering::Relaxed);
    let active = snapshot.plane_parts().map_or(0, |(_, pixels)| pixels.len());
    let _ = writeln!(std::io::stderr().lock(),
        "lean_step spill_start seq={seq} start_us={} active_pages={active}", relative(start));
    ACTIVE.set(Some(Report {
        seq, start, lap: start, phase: Phase::Prepare, stages: Default::default(),
        items: Default::default(), requested_ms: 0, drawing_wait: Duration::ZERO,
        priority: None, bytes: 0, pages: None,
    }));
    Some(Scope)
}

impl Drop for Scope {
    fn drop(&mut self) {
        let end = Instant::now();
        if let Some(report) = ACTIVE.take() { report.emit(end); }
    }
}

fn update(f: impl FnOnce(&mut Report)) {
    ACTIVE.with_borrow_mut(|slot| {
        if let Some(report) = slot { f(report); }
    });
}

pub(super) fn phase(phase: Phase) {
    update(|report| report.advance(phase, Instant::now()));
}

pub(super) fn verified(pages: usize) {
    update(|report| report.pages = Some(pages));
}

pub(super) fn wrote(bytes: u64) {
    update(|report| report.bytes += bytes);
}

pub(super) struct Span(Item, Instant);

pub(super) fn item(kind: Item) -> Option<Span> {
    ACTIVE.with_borrow(Option::is_some).then(|| Span(kind, Instant::now()))
}

impl Drop for Span {
    fn drop(&mut self) {
        let took = self.1.elapsed();
        update(|report| {
            let item = &mut report.items[self.0 as usize];
            item.0 += 1;
            item.1 += took;
        });
    }
}

// The condvar can wake early, or reacquiring the scheduler lock can
// take longer than requested. Only time actually spent there is counted.
pub(crate) struct Wait(bool, Instant);

pub(crate) fn checkpoint(priority: Priority, drawing: bool, ms: u64) -> Option<Wait> {
    ACTIVE.with_borrow_mut(|slot| {
        let report = slot.as_mut()?;
        report.priority = Some(priority);
        report.requested_ms += ms;
        report.stages[report.phase as usize].checkpoints += 1;
        (ms != 0).then(|| Wait(drawing, Instant::now()))
    })
}

impl Wait {
    pub(crate) fn finish(self) {
        let took = self.1.elapsed();
        update(|report| {
            let stage = &mut report.stages[report.phase as usize];
            stage.waits += 1;
            stage.yielded += took;
            if self.0 { report.drawing_wait += took; }
        });
    }
}
