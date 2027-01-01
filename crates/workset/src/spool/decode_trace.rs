//! Aggregate RGBA read diagnostics for the constrained-memory tests.
//! Use the decoder's bounded indexes only. Never hold another page, hash
//! table, file name, coordinate, error string or pixel sample for tracing.
use super::{ColdRead, HashSet, Tile};
use std::io::Write;

#[derive(Default)]
pub(super) struct Trace {
    enabled: bool,
    compact: bool,
    repeated: bool,
    pub(super) mode: Option<ColdRead>,
    pub(super) stage: &'static str,
    pub(super) shared: usize,
    pub(super) verified_shared: usize,
    pub(super) tiles: usize,
    pub(super) cached: usize,
    pub(super) proven: usize,
    rechecked: usize,
    misses: usize,
    fresh: usize,
    raw: usize,
    bytes: u64,
}

impl Trace {
    pub(super) fn new(compact: bool, repeated: bool) -> Self {
        Self {
            enabled: std::env::var_os("MD_TEST_SHALLOW_TRACE").is_some_and(|s| s == "1"),
            compact, repeated, stage: "checkpoint", ..Self::default()
        }
    }

    // A block already checked on a shared plane can still require a
    // separate lookup on a detached plane. Count that read independently.
    pub(super) fn checked_again(&mut self, checked: &HashSet<usize>, id: usize) {
        if self.enabled && checked.contains(&id) { self.rechecked += 1; }
    }

    pub(super) fn miss(&mut self) {
        self.stage = "restore_tile";
        self.misses += 1;
    }

    pub(super) fn restored(&mut self, tile: &Tile) {
        if !self.enabled { return; }
        self.fresh += 1;
        self.raw += usize::from(tile.contiguous_pixels().is_some());
        self.bytes += tile.buffer_bytes() as u64;
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        if !self.enabled { return; }
        // Emit on every Result exit, including a failed allocation. Hits
        // describe actual cache use, even when an index reached its cap.
        let weak = self.tiles.saturating_sub(self.cached + self.fresh);
        let shared_hits = self.shared.saturating_sub(self.verified_shared);
        let _ = writeln!(std::io::stderr().lock(),
            "lean_step archive stage={} mode={:?} compact={} repeated={} shared={} shared_hits={} tiles={} cached={} rechecked={} weak={} proven={} tries={} new={} raw={} bytes={}",
            self.stage, self.mode, self.compact, self.repeated, self.shared, shared_hits,
            self.tiles, self.cached, self.rechecked, weak, self.proven, self.misses,
            self.fresh, self.raw, self.bytes);
    }
}
