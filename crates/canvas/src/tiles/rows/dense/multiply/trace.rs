//! Synthetic pressure diagnostics. The caller arms these process-wide
//! counters before dispatching a contact and drains them after the reply.
//! No per-page index, persistent borrow, coordinate or pixel data.
use super::*;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};

static ENABLED: AtomicBool = AtomicBool::new(false);

mod reuse;
pub(super) use reuse::{ReadTag, denied, detached, mask_read, mask_transferred, mask_verified, old_read};

pub(super) struct Counts {
    name: &'static str,
    yes: AtomicUsize,
    no: AtomicUsize,
    tail: AtomicUsize,
}

impl Counts {
    const fn new(name: &'static str) -> Self {
        Self {
            name, yes: AtomicUsize::new(0), no: AtomicUsize::new(0), tail: AtomicUsize::new(0),
        }
    }

    #[inline]
    pub(super) fn check<T>(&self, result: Option<T>) -> Option<T> {
        if ENABLED.load(Relaxed) {
            let count = if result.is_some() { &self.yes } else { &self.no };
            count.fetch_add(1, Relaxed);
        }
        result
    }
}

macro_rules! counters {
    ($group:ident, $($name:ident),+) => {
        $(pub(super) static $name: Counts = Counts::new(stringify!($name));)+
        const $group: &[&Counts] = &[$(&$name),+];
    };
}

// UPDATE and TAIL count baseline lookups. CURRENT checks the destination.
// INITIAL, DETACH and TERMINAL count 32 KiB weight allocations.
counters!(STAGES, UPDATE, TAIL, CURRENT, INITIAL, DETACH, TERMINAL, HANDLE, DIRECTORY);
counters!(BASES, RAW, SOLID, ROWS, RAMP, PINNED, BUSY, COAT, MULTIPLY, FIRST, STRIPS, RANGES, RAMPS,
    SPARSE, PALETTE, PAIR, RGBA8, ALPHA, ALPHA8, RGB8, RGB16, CHANNELS);

fn kind(tile: &Tile) -> &'static Counts {
    if matches!(tile.storage(), Some(Storage::Raw(_))) { return &RAW; }
    if tile.contiguous_pixels().is_some() { return &PINNED; }
    let page = match &tile.body {
        Body::Solid(..) | Body::Ordinary(_, Storage::Solid(_)) => return &SOLID,
        Body::Ramp(..) | Body::Ordinary(_, Storage::Ramp(_)) => return &RAMP,
        Body::Ordinary(_, Storage::Rows(_)) => return &ROWS,
        Body::Ordinary(_, Storage::Dense(page)) => page,
        Body::Ordinary(_, Storage::Raw(_)) => return &RAW,
    };
    let Ok(guard) = page.encoded.try_read() else { return &BUSY; };
    match guard.as_ref() {
        None => &PINNED,
        Some(Samples::Coat(_)) => &COAT,
        Some(Samples::Multiply(_)) => &MULTIPLY,
        Some(Samples::First(..)) => &FIRST,
        Some(Samples::Strips(_)) => &STRIPS,
        Some(Samples::Ranges(_)) => &RANGES,
        Some(Samples::Ramps(_)) => &RAMPS,
        Some(Samples::Sparse(_)) => &SPARSE,
        Some(Samples::Palette(_)) => &PALETTE,
        Some(Samples::Pair(..)) => &PAIR,
        Some(Samples::Rgba8(_)) => &RGBA8,
        Some(Samples::Alpha(..)) => &ALPHA,
        Some(Samples::Alpha8(..)) => &ALPHA8,
        Some(Samples::Rgb8(..)) => &RGB8,
        Some(Samples::Rgb16(..)) => &RGB16,
        Some(Samples::SharedBytes(..)) => &CHANNELS,
    }
}

pub(super) fn declined(base: &Tile, tail: bool) {
    if !ENABLED.load(Relaxed) { return; }
    let counts = kind(base);
    let field = if tail { &counts.tail } else { &counts.no };
    field.fetch_add(1, Relaxed);
}

pub(super) fn installed(base: &Tile) {
    if ENABLED.load(Relaxed) { kind(base).yes.fetch_add(1, Relaxed); }
}

static PREVIOUS: [AtomicUsize; 5] = [const { AtomicUsize::new(0) }; 5];
pub(super) fn observe_previous(page: &Dense) -> Option<(usize, std::time::Instant)> {
    let guard = page.encoded.try_read().ok()?;
    let Samples::Multiply(v) = guard.as_ref()? else { return None; };
    let transferable = match v.base.storage() {
        Some(Storage::Raw(_)) => true,
        Some(Storage::Dense(d)) => d.opaque.is_none() && d.full.get().is_some(),
        _ => false,
    };
    let index = if !transferable { 2 } else if Arc::strong_count(&v.base) == 1 { 0 } else { 1 };
    Some((index, std::time::Instant::now()))
}

pub(super) fn record_previous(before: Option<(usize, std::time::Instant)>, settled: bool) {
    if let Some((index, when)) = before {
        PREVIOUS[index].fetch_add(1, Relaxed);
        PREVIOUS[3].fetch_add(usize::from(settled), Relaxed);
        PREVIOUS[4].fetch_add(when.elapsed().as_micros() as usize, Relaxed);
    }
}

fn drain(reason: &str, failed_page: Option<&Tile>) {
    let mut log = std::io::stderr().lock();
    let page = failed_page.map_or("none", |t| kind(t).name);
    let _ = write!(log, "lean_step multiply_counts reason={reason} page={page}");
    for stage in STAGES {
        let ok = stage.yes.swap(0, Relaxed);
        let miss = stage.no.swap(0, Relaxed);
        let _ = write!(log, " {}_ok={ok} {}_none={miss}", stage.name, stage.name);
    }
    let _ = writeln!(log);
    reuse::drain(&mut log, reason);
    let [sole, held, compact, reused, cost_us] =
        std::array::from_fn(|i| PREVIOUS[i].swap(0, Relaxed));
    if sole | held | compact | reused != 0 {
        let _ = writeln!(log,
            "lean_step previous_weights reason={reason} sole={sole} held={held} compact={compact} reused={reused} cost_us={cost_us}");
    }
    // Only first installations count as pages. A rejected baseline may be
    // examined repeatedly for unchanged spans and again by the final writer.
    for base in BASES {
        let pages = base.yes.swap(0, Relaxed);
        let update = base.no.swap(0, Relaxed);
        let tail = base.tail.swap(0, Relaxed);
        if pages | update | tail != 0 {
            let _ = writeln!(log, "lean_step multiply_base type={} installed_pages={pages} declined_update_spans={update} declined_tail_spans={tail}", base.name);
        }
    }
}

// Report here as a failed retry can end the harness before the next poll.
pub(in crate::tiles::rows::dense) fn failed(reason: &'static str, tile: Option<&Tile>) {
    if ENABLED.load(Relaxed) { drain(reason, tile); }
}

impl Tiles {
    /// Arm once before dispatch, then dump and reset between synthetic contacts.
    #[doc(hidden)]
    pub fn trace_multiply() {
        if ENABLED.swap(true, Relaxed) { drain("snapshot", None); }
    }
}
