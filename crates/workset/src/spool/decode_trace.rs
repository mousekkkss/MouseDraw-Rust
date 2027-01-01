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
    pub(super) projection_tries: usize,
    pub(super) projections: usize,
    rechecked: usize,
    misses: usize,
    fresh: usize,
    raw: usize,
    bytes: u64,
    new_heap: usize,
    new_maps: usize,
    new_other: usize,
    new_heap_bytes: u64,
    new_maps_bytes: u64,
    new_maps_meta: u64,
    new_other_bytes: u64,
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
        let bytes = tile.buffer_bytes() as u64;
        self.bytes += bytes;
        // Keep the original payload total comparable. Raw mapping
        // descriptors are an additional heap cost, reported separately.
        match tile.raw_backing_bytes() {
            Some((heap, 0)) => {
                self.new_heap += 1;
                self.new_heap_bytes += heap as u64;
            }
            Some((handle, mapped)) => {
                self.new_maps += 1;
                self.new_maps_bytes += mapped as u64;
                self.new_maps_meta += handle as u64;
            }
            None => {
                self.new_other += 1;
                self.new_other_bytes += bytes;
            }
        }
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
            concat!(
                "lean_step archive stage={} mode={:?} compact={} repeated={} shared={} shared_hits={} tiles={} cached={} rechecked={} weak={} proven={} tries={} new={} raw={} bytes={}",
                " new_heap={} new_maps={} new_other={} new_heap_bytes={} new_maps_bytes={} new_maps_meta={} new_other_bytes={} project_tries={} projected={}"
            ),
            self.stage, self.mode, self.compact, self.repeated, self.shared, shared_hits,
            self.tiles, self.cached, self.rechecked, weak, self.proven, self.misses,
            self.fresh, self.raw, self.bytes,
            self.new_heap, self.new_maps, self.new_other, self.new_heap_bytes,
            self.new_maps_bytes, self.new_maps_meta, self.new_other_bytes, self.projection_tries, self.projections);
    }
}

#[cfg(test)]
#[test]
fn restored_counts_only_fresh_backings_and_preserves_the_payload_total() {
    use mousedraw_canvas::tiles::BYTES;
    let raw = Tile::default();
    let other = Tile::compact_samples(raw.pixels(), true).unwrap();
    let mut trace = Trace::default();
    trace.restored(&raw);
    assert_eq!(trace.fresh, 0);
    trace.enabled = true;
    trace.restored(&raw);
    trace.restored(&other);
    let mapped = Tile::transient_copy(raw.pixels());
    if let Some(page) = &mapped { trace.restored(page); }
    trace.enabled = false;
    assert!(other.contiguous_pixels().is_none());
    assert_eq!(trace.new_heap, 1);
    assert_eq!(trace.new_heap_bytes, BYTES as u64);
    assert_eq!(trace.new_maps, usize::from(mapped.is_some()));
    assert_eq!(trace.new_maps_bytes, trace.new_maps as u64 * BYTES as u64);
    assert_eq!(trace.new_maps_meta > 0, mapped.is_some());
    assert_eq!(trace.new_other, 1);
    assert_eq!(trace.new_other_bytes, other.buffer_bytes() as u64);
    assert_eq!(trace.raw, trace.new_heap + trace.new_maps);
    assert_eq!(trace.fresh, trace.raw + trace.new_other);
    assert_eq!(trace.bytes, trace.new_heap_bytes + trace.new_maps_bytes + trace.new_other_bytes);
}
