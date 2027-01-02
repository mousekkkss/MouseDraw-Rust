use crate::{Color, Coord, Depth, Document, Layer, LayerId, Tiles, rgba8, rgba16, tiles};
use mousedraw_ink::{Brush, Dab, InkPoint, Stroke, Surface, Tool};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeSet, VecDeque};

mod timeline;
mod resident;
mod sleep;
mod retention;
pub mod standby;
use resident::{Plane, Resident};
mod partition;
#[cfg(any(target_os = "linux", target_os = "android"))]
mod handoff;
#[cfg(any(target_os = "linux", target_os = "android"))]
pub use handoff::HandoffWindow;
#[cfg(test)]
mod measurement;
#[cfg(test)]
mod layer_edits;
#[cfg(test)]
mod prepared;
pub mod comps;
pub use timeline::{HistoryPoint, HistoryValue};
mod restore;
pub use restore::{ArtStyle,HistoryInk,restore_area};

#[derive(Clone, Serialize, Deserialize)]
pub struct StrokeSpec {
    pub brush: Brush,
    pub tool: Tool,
    pub color: Color,
    pub seed: u64,
}

#[derive(Clone, Debug, Default)]
pub enum Change {
    #[default]
    None,
    Tiles(BTreeSet<Coord>),
    All,
}
impl Change {
    pub fn mark(&mut self, c: Coord) {
        match self {
            Self::All => {}
            Self::None => *self = Self::Tiles(BTreeSet::from([c])),
            Self::Tiles(coords) => {
                coords.insert(c);
            }
        }
    }
    pub fn merge(&mut self, other: Self) {
        match other {
            Self::All => *self = Self::All,
            Self::Tiles(keys) if !keys.is_empty() => match self {
                Self::None => *self = Self::Tiles(keys),
                Self::Tiles(current) => current.extend(keys),
                Self::All => {}
            },
            _ => {}
        }
    }

    // History keeps its own change set. Copy only keys missing from the
    // effective invalidation, never a temporary tree beside both owners.
    fn include(&mut self, keys: &BTreeSet<Coord>) {
        match self {
            Self::None if !keys.is_empty() => *self = Self::Tiles(keys.clone()),
            Self::Tiles(current) => current.extend(keys.iter().copied()),
            _ => {}
        }
    }
}
/// Identifies exactly one immutable history entry, even across branches,
/// document switches and the same numeric revision in a different editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HistoryId(u64);
impl HistoryId {
    fn fresh() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// An immutable history value independent of subsequent edits or exchanges.
/// A plane snapshot shares the original directory and the exact edited plane.
pub struct ColdSnapshot(Resident);

impl ColdSnapshot {
    /// Materialize on the storage worker, reusing a uniquely held directory.
    pub fn into_document(self) -> Document {
        self.0.into_document()
    }
}

struct Entry {
    key: HistoryId,
    doc: Option<Resident>,
    state: u64,
    change: Change,
    cost: usize,
    label: Cow<'static, str>,
}
struct Live {
    before: Plane,
    // Reserved only if the owner starts archiving this immutable before-image.
    // Cancellation and empty transactions discard it with the contact.
    archive_id: Option<HistoryId>,
    pack_stroke: bool,
    raster_only: bool,
    retry: bool,
    #[cfg(any(target_os = "linux", target_os = "android"))]
    owner_handoff: bool,
    compact_wide: bool,
    constrained_return: bool,
    wide: bool,
    pigment: Option<[u16; 3]>,
    mask_default: Option<u16>,
    stroke: Stroke,
    dirty: BTreeSet<Coord>,
    lower: Option<Underlay>,
    restore:Option<Box<restore::BrushMask>>,
}
/// Lazily flattened *lower* layers at pointer-down. Only rows touched by
/// pickup allocate page slots. Reset between samples to bound cache memory.
type CellRow = Vec<std::cell::OnceCell<Vec<Color>>>;
struct Underlay {
    doc: Document,
    rows: Vec<std::cell::OnceCell<CellRow>>,
    pages: std::cell::Cell<usize>,
}
impl Underlay {
    fn new(current: &Document) -> Self {
        let doc = current.below(current.active);
        let rows = (0..doc.height.div_ceil(tiles::EDGE))
            .map(|_| Default::default())
            .collect();
        Self {
            doc,
            rows,
            pages: std::cell::Cell::new(0),
        }
    }
    fn row(&self, x: u32, y: u32) -> &[Color] {
        let [cx, cy] = tiles::coord(x, y);
        let band = self.rows[cy as usize].get_or_init(|| {
            (0..self.doc.width.div_ceil(tiles::EDGE))
                .map(|_| Default::default())
                .collect()
        });
        let tile = band[cx as usize].get_or_init(|| {
            self.pages.set(self.pages.get() + 1);
            crate::flatten_tile(&self.doc, [cx, cy], false)
        });
        let i = tiles::offset(x, y);
        &tile[i..i + tiles::span(x, self.doc.width)]
    }
    fn trim(&mut self) {
        if self.pages.get() >= 128 {
            for band in &mut self.rows {
                band.take();
            }
            self.pages.set(0);
        }
    }
}

/// A mutable session has a single owner. Published snapshots share immutable tiles.
pub struct Editor {
    doc: Document,
    live: Option<Live>,
    memory: mousedraw_ink::StrokeMemory,
    plane_base: std::sync::Weak<Document>,
    undo: VecDeque<Entry>,
    redo: VecDeque<Entry>,
    state: u64,
    sequence: u64,
    saved: Option<u64>,
    change: Change,
    budget: usize,
    reheat_limit: usize,
    spillable: bool,
    steps: usize,
    used: usize,
    first_label: Cow<'static, str>,
    nonlinear: bool,
}
/// History and saved-revision identity preserved while a document is on disk.
/// This value can be created only from a quiescent editor with parked entries.
pub struct Suspended(Editor);
impl Suspended {
    pub fn resume(mut self, doc: Document) -> Editor {
        self.0.doc = doc;
        self.0.change = Change::All;
        self.0
    }
}
#[cfg(test)]
thread_local! {
    // First pressure probe followed by the separate pen-up probe.
    pub(crate) static MASK_PRESSURE: std::cell::Cell<Option<[bool; 2]>> = const { std::cell::Cell::new(None) };
}

struct Target<'a> {
    // One refused allocation, on the worker's already released packet only.
    // Never wait with a tile lock held or replay any accepted pixels here.
    reclaim: Option<&'a dyn Fn() -> bool>,
    // Only the terminal packet can defer completed bands until it is wide enough.
    seal_band: Option<(Depth, Option<u32>)>,
    retry_multiply: bool,
    allow_mask: bool,
    initial_mask: Option<mousedraw_ink::MultiplyMask>,
    share_coats: bool,
    tail: tiles::CoatTail,
    transient: bool,
    memory: &'a mousedraw_ink::StrokeMemory,
    // The worker can fail to allocate even one more row. Keep the
    // refusal sink on this call's stack, uninitialized on the hot path.
    discarded: Option<[Color; tiles::SIDE]>,
    pixels: &'a mut Tiles,
    pigment: Option<[u16; 3]>,
    mask_row: Option<&'a [Color; tiles::SIDE]>,
    selection: Option<&'a crate::Selection>,
    baseline: &'a Tiles,
    lower: Option<&'a Underlay>,
    size: [u32; 2],
    lock: bool,
    change: &'a mut Change,
    dirty: &'a mut BTreeSet<Coord>,
}
impl Target<'_> {
    fn finish_ink_band(&mut self, end: u32) {
        let Some((Depth::Sixteen, deferred)) = &mut self.seal_band else { return; };
        let tint = self.pigment.filter(|_| self.share_coats).map(|rgb| (self.baseline, rgb));
        self.pixels.seal_finished_bands(deferred, end, self.size, self.dirty, tint);
    }

    #[inline(always)]
    fn apply_multiply(&mut self, x: u32, y: u32, rgb: [u16; 3], weights: &[u16], touched: &[bool],
                      #[cfg(feature = "heap-trace")] probe: Option<&mousedraw_ink::MaskProbe<'_>>) -> bool {
        if !self.retry_multiply || self.memory.refused() { return false; }
        match self.pixels.apply_multiply(self.baseline, x, y, rgb, weights, touched, self.initial_mask.as_ref(),
                                         #[cfg(feature = "heap-trace")] probe) {
            None => false,
            Some(false) => true,
            Some(true) => {
                let key = tiles::coord(x, y);
                self.change.mark(key);
                self.dirty.insert(key);
                true
            }
        }
    }
}

impl Surface for Target<'_> {
    fn recover_multiply(&self) -> bool { self.retry_multiply }

    #[cfg(test)]
    fn tight_multiply(&self, bytes: usize) -> bool {
        if let Some(pair) = MASK_PRESSURE.get() { return pair[usize::from(self.allow_mask)]; }
        #[cfg(any(target_os = "linux", target_os = "android"))]
        { memmap2::MmapMut::map_anon(bytes).is_err() }
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        { false }
    }

    fn terminal_multiply_mask(&mut self, mask: mousedraw_ink::MultiplyMask) {
        if self.allow_mask && self.retry_multiply && matches!(self.seal_band, Some((Depth::Sixteen, _))) {
            self.initial_mask = Some(mask);
        }
    }

    fn share_coats(&self) -> bool { self.share_coats }

    fn retire_coat(&mut self, key: Coord) {
        self.pixels.retire_private_coat(key);
    }

    fn finish_opening(&mut self) {
        if !self.memory.refused() { self.pixels.hold_opening(self.dirty); }
    }

    fn publish_coat(&mut self, key: Coord, blocks: [Option<mousedraw_ink::CoatBlock>; 16]) -> bool {
        if !self.share_coats || self.memory.refused() ||
            !self.pixels.publish_coat(self.baseline, key, blocks)
        {
            return false;
        }
        self.change.mark(key);
        self.dirty.insert(key);
        true
    }

    fn project_coat(&mut self, x: u32, y: u32, n: usize) -> Option<&mut [Color]> {
        if !self.share_coats || self.memory.refused() { return None; }
        let row = self.tail.project(self.pixels, self.baseline, x, y, n)?;
        let key = tiles::coord(x, y);
        debug_assert!(self.dirty.contains(&key));
        self.change.mark(key);
        Some(row)
    }

    fn coated_span(&self, x: u32, _: u32) -> Option<usize> {
        Some(tiles::span(x, self.size[0]))
    }

    fn write_multiply(&mut self, x: u32, y: u32, rgb: [u16; 3], weights: &[u16]) -> bool {
        if !self.retry_multiply || self.memory.refused() { return false; }
        if !self.pixels.write_multiply(self.baseline, x, y, rgb, weights) { return false; }
        let key = tiles::coord(x, y);
        self.change.mark(key);
        self.dirty.insert(key);
        true
    }

    fn update_multiply(&mut self, x: u32, y: u32, rgb: [u16; 3],
                       weights: &[u16], touched: &[bool]) -> bool {
        self.apply_multiply(x, y, rgb, weights, touched, #[cfg(feature = "heap-trace")] None)
    }

    #[cfg(feature = "heap-trace")]
    fn trace_terminal_multiply(&mut self, x: u32, y: u32, rgb: [u16; 3],
                               weights: &[u16], touched: &[bool], probe: &mousedraw_ink::MaskProbe<'_>) -> bool {
        self.apply_multiply(x, y, rgb, weights, touched, Some(probe))
    }

    fn finish_scanline(&mut self, y: u32) {
        let bottom = y + 1;
        if self.share_coats && bottom.is_multiple_of(tiles::EDGE) { self.tail.finish(self.pixels); }
        let Some((depth, deferred)) = &mut self.seal_band else { return; };
        if bottom % tiles::EDGE != 0 && deferred.is_none() { return; }
        if self.memory.refused() { return; }
        match depth {
            Depth::Eight => self.pixels.seal_byte_band(y / tiles::EDGE, self.size, self.dirty),
            Depth::Sixteen => self.finish_ink_band(bottom / tiles::EDGE),
        }
    }

    fn finish_terminal_band(&mut self, bottom: u32) {
        if self.share_coats && !bottom.is_multiple_of(tiles::EDGE) { self.tail.finish(self.pixels); }
        if bottom % tiles::EDGE != 0 && !self.memory.refused() {
            self.finish_ink_band(bottom.div_ceil(tiles::EDGE));
        }
    }

    fn size(&self) -> [u32; 2] {
        self.size
    }
    fn row(&self, x: u32, y: u32) -> &[Color] {
        if let Some(row) = self.mask_row
            && self.pixels.tile(tiles::coord(x, y)).is_none()
        {
            return &row[..tiles::span(x, self.size[0])];
        }
        self.pixels.row(x, y, self.size[0])
    }
    fn scan<'a>(&'a self, x: u32, y: u32, scratch: &'a mut mousedraw_ink::Scanline) -> &'a [Color] {
        if let Some(row) = self.mask_row
            && self.pixels.tile(tiles::coord(x, y)).is_none()
        {
            return &row[..tiles::span(x, self.size[0])];
        }
        self.pixels.scan_row(x, y, self.size[0], scratch)
    }
    fn scan_baseline<'a>(&'a self, x: u32, y: u32, scratch: &'a mut mousedraw_ink::Scanline) -> Option<&'a [Color]> {
        if let Some(row) = self.mask_row
            && self.baseline.tile(tiles::coord(x, y)).is_none()
        {
            return Some(&row[..tiles::span(x, self.size[0])]);
        }
        Some(self.baseline.scan_row(x, y, self.size[0], scratch))
    }
    fn pixel(&self, x: u32, y: u32) -> Color {
        self.pixels.pixel_or(x, y, self.mask_row.map_or(tiles::CLEAR, |r| r[0]))
    }
    fn baseline_pixel(&self, x: u32, y: u32) -> Option<Color> {
        Some(self.baseline.pixel_or(x, y, self.mask_row.map_or(tiles::CLEAR, |r| r[0])))
    }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        if !self.memory.refused() {
            let blank = self.mask_row.map_or(tiles::CLEAR, |r| r[0]);
            let row = if self.transient {
                self.pixels.transient_with(x, y, self.size[0], blank, true, &mut self.reclaim)
            } else {
                self.pixels.ink_row(x, y, self.size[0], blank)
            };
            if let Some(span) = row {
                let key = tiles::coord(x, y);
                self.change.mark(key);
                self.dirty.insert(key);
                return span;
            }
            self.memory.refuse();
        }
        // The Surface contract still needs a full writable span while
        // unwinding the current algorithm. Never publish this scratch row.
        let sink = self.discarded.get_or_insert_with(|| [tiles::CLEAR; tiles::SIDE]);
        &mut sink[..tiles::span(x, self.size[0])]
    }
    fn write_span(&mut self, x: u32, y: u32, src: &[Color]) -> usize {
        if let Some(rgb) = self.pigment {
            let n = tiles::span(x, self.size[0]).min(src.len());
            if self.memory.refused() { return n; }
            if !self.pixels.deposit_pigment(x, y, rgb, &src[..n], self.transient)
                && (!self.reclaim.take().is_some_and(|ready| ready())
                    || !self.pixels.deposit_pigment(x, y, rgb, &src[..n], self.transient))
            {
                self.memory.refuse();
                return n;
            }
            let key = tiles::coord(x, y);
            self.change.mark(key);
            self.dirty.insert(key);
            n
        } else {
            let dst = self.row_mut(x, y);
            let n = dst.len().min(src.len());
            dst[..n].copy_from_slice(&src[..n]);
            n
        }
    }
    fn write_blank_coverage(&mut self, x: u32, y: u32, [r,g,b,_]: Color,
                            cap: u16, coverage: &[u16]) -> usize {
        if self.pigment != Some([r,g,b]) { return 0; }
        let key = tiles::coord(x, y);
        if self.baseline.tile(key).is_some() { return 0; }
        let n = tiles::span(x, self.size[0]).min(coverage.len());
        if self.memory.refused() { return n; }
        let mut line = [0; tiles::SIDE];
        for (v, &a) in line.iter_mut().zip(&coverage[..n]) {
            *v = crate::mul(a, cap);
        }
        let Some(changed) = self.pixels.deposit_levels(x, y, [r,g,b], &line[..n], self.transient) else {
            return 0;
        };
        if changed {
            self.change.mark(key);
            self.dirty.insert(key);
        }
        n
    }
    fn mask_paint(&self) -> bool {
        self.mask_row.is_some()
    }
    fn mask(&self, x: u32, y: u32) -> Option<&[u16]> {
        self.selection.map(|s| s.row(x, y))
    }
    fn alpha_lock(&self) -> bool {
        self.lock
    }
    fn has_baseline(&self) -> bool {
        true
    }
    fn unmasked_layer(&self) -> bool {
        self.selection.is_none() && self.mask_row.is_none() && !self.lock
    }
    fn immutable_pickup(&self) -> bool {
        // The baseline shares pre-stroke tiles, and Tiles::row supplies an
        // immutable transparent span for every absent page.
        true
    }
    fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> {
        if let Some(row) = self.mask_row
            && self.baseline.tile(tiles::coord(x, y)).is_none()
        {
            return Some(&row[..tiles::span(x, self.size[0])]);
        }
        Some(self.baseline.row(x, y, self.size[0]))
    }
    fn lower_row(&self, x: u32, y: u32) -> Option<&[Color]> {
        self.lower.map(|l| l.row(x, y))
    }
    fn reset_to_baseline(&mut self) {
        *self.pixels = self.baseline.clone();
        for &key in self.dirty.iter() {
            self.change.mark(key);
        }
    }
}
// A partially edited mask may still use a compact representation.
// Only alpha controls withdrawal. Asking for persistent rows here could
// allocate 128 KiB to decide that a page can be dropped.
fn mask_is_default(page: &crate::Tile, default: u16) -> bool {
    if let Some(words) = page.contiguous_pixels() {
        return words.iter().all(|p| p[3] == default);
    }
    let mut alpha = [0; tiles::SIDE];
    for y in 0..tiles::SIDE {
        page.copy_alpha_span(y * tiles::SIDE, &mut alpha);
        if alpha.iter().any(|&a| a != default) { return false; }
    }
    true
}

impl Editor {
    pub fn new(doc: Document) -> Self {
        Self {
            doc,
            live: None,
            memory: Default::default(),
            plane_base: Default::default(),
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            change: Change::All,
            sequence: 0,
            state: 0,
            saved: Some(0),
            budget: 384 * 1024 * 1024,
            reheat_limit: 0,
            spillable: false,
            steps: 128,
            used: 0,
            first_label: "打开时的状态".into(),
            nonlinear: false,
        }
    }
    pub fn doc(&self) -> &Document {
        &self.doc
    }
    pub fn revision(&self) -> u64 {
        self.state
    }
    pub fn mark_dirty(&mut self) {
        self.saved = None;
    }
    pub fn committed_unsaved(&self) -> bool {
        self.saved != Some(self.state)
    }
    pub fn suspendable(&self) -> bool {
        !self.drawing() && self.undo.iter().chain(&self.redo).all(|e| e.doc.is_none())
    }
    /// The caller retains an independently verified snapshot to supply on resume.
    pub fn suspend(mut self) -> Result<Suspended, Self> {
        if !self.suspendable() {
            return Err(self);
        }
        self.plane_base = Default::default();
        self.doc = Document::new(1, 1, self.doc.depth).unwrap();
        Ok(Suspended(self))
    }
    pub fn drawing(&self) -> bool {
        self.live.is_some()
    }
    pub fn unsaved(&self) -> bool {
        self.saved != Some(self.state) || self.drawing()
    }
    pub fn saved_revision(&mut self, state: u64) {
        self.saved = Some(state);
    }
    pub fn snapshot(&self) -> (u64, Document) {
        let saved = match &self.live {
            Some(live) => live.before.document(),
            None => self.doc.clone(),
        };
        (self.state, saved)
    }
    pub fn take_change(&mut self) -> Change {
        std::mem::take(&mut self.change)
    }
    /// A peer edit cannot be undone by swapping back a local full snapshot.
    /// The collaboration worker retains reversible guarded deltas for local
    /// edits. Return the old branch so expensive drops can run off the UI.
    pub fn adopt_remote(&mut self, mut next: Document) -> Result<Editor, String> {
        if self.drawing() {
            return Err("请先结束当前笔迹".into());
        }
        if let Some(l) = next.layer(self.doc.active) {
            let mask = self.doc.edit_mask && l.mask.is_some();
            next.active = self.doc.active;
            next.edit_mask = mask;
        }
        next.validate()?;
        let mut fresh = Editor::new(next);
        fresh.sequence = self.sequence.checked_add(1).ok_or("工程版本已达上限")?;
        fresh.state = fresh.sequence;
        fresh.saved = self.saved;
        fresh.budget = self.budget;
        fresh.spillable = self.spillable;
        fresh.steps = self.steps;
        fresh.nonlinear = self.nonlinear;
        fresh.first_label = "同步后的状态".into();
        Ok(std::mem::replace(self, fresh))
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn history(&self) -> impl DoubleEndedIterator<Item = &str> {
        self.undo.iter().map(|entry| entry.label.as_ref())
    }
    pub fn history_bytes(&self) -> usize {
        self.used
    }
    pub fn set_history_limit(&mut self, bytes: usize, steps: usize) {
        self.spillable = false;
        self.reheat_limit = 0;
        self.budget = bytes;
        self.steps = steps.max(1);
        self.trim();
    }
    fn trim(&mut self) {
        let mut recheck = true;
        while self.undo.len() + self.redo.len() > 1
            && (self.used > self.budget || self.undo.len() + self.redo.len() > self.steps)
        {
            if recheck && self.spillable && self.undo.len() + self.redo.len() <= self.steps
                && self.fits_compact_history()
            {
                break;
            }
            // Evict from the far end, never leave a hole in a traversable chain.
            let oldest = if self.undo.len() >= self.redo.len() {
                let removed=self.undo.pop_front();
                if let Some(step)=&removed{self.first_label.clone_from(&step.label);}
                removed
            } else {
                self.redo.pop_front()
            };
            recheck = oldest.as_ref().is_some_and(|e| e.doc.is_some())
                || self.undo.len() + self.redo.len() == self.steps;
            if let Some(entry) = oldest
                && entry.doc.is_some()
            {
                self.used = self.used.saturating_sub(entry.cost);
            }
        }
    }
    fn cold_entries(&self, keep: usize) -> impl Iterator<Item = &Entry> {
        let (a, b) = if self.undo.len() >= self.redo.len() {
            (&self.undo, &self.redo)
        } else {
            (&self.redo, &self.undo)
        };
        [a, b].into_iter().flat_map(move |q| {
            q.iter().take(q.len().saturating_sub(keep))
        }).filter(|e| e.doc.is_some())
    }

    /// Take an immutable COW snapshot, without discarding the resident copy.
    /// The caller must obtain durable scratch storage before calling park.
    pub fn cold_candidate(&self, keep: usize) -> Option<(HistoryId, Document)> {
        self.cold_entries(keep).find_map(|e| e.doc.as_ref().map(|d| (e.key, d.document())))
    }

    /// No layer tree or layer name is copied while queuing a snapshot.
    /// Only park the returned identity after the storage worker has
    /// verified its durable copy.
    pub fn cold_snapshot(&self, keep: usize) -> Option<(HistoryId, ColdSnapshot)> {
        let entry = self.cold_entries(keep).next()?;
        Some((entry.key, ColdSnapshot(entry.doc.as_ref()?.clone())))
    }

    /// Capture only the plane handles of a short run of neighbouring
    /// strokes in an inactive document. Clone metadata on the storage
    /// worker as it consumes the iterator. Directory changes, masks and
    /// layer switches all end the run.
    pub fn hibernation_run(&self)
        -> Option<impl ExactSizeIterator<Item = (HistoryId, Document)> + use<>>
    {
        let mut entries = self.cold_entries(0);
        let first = entries.next()?;
        let Resident::Plane(start) = first.doc.as_ref()? else { return None; };
        let mut run = Vec::with_capacity(4);
        run.push((first.key, start.pixels.clone()));
        for e in entries.take(3) {
            let Some(Resident::Plane(plane)) = &e.doc else { break; };
            if !std::sync::Arc::ptr_eq(&plane.base, &start.base) { break; }
            run.push((e.key, plane.pixels.clone()));
        }
        if run.len() < 2 { return None; }
        let base = start.base.clone();
        Some(run.into_iter().map(move |(id, pixels)| {
            let plane = Plane { base: base.clone(), pixels };
            (id, plane.document())
        }))
    }
    /// Only the exact entry offered above may be released. An in-flight
    /// snapshot of an exchanged or discarded entry is harmless.
    pub fn park(&mut self, key: HistoryId) -> bool {
        if let Some(e) = self
            .undo
            .iter_mut()
            .chain(self.redo.iter_mut())
            .find(|e| e.key == key)
            && e.doc.take().is_some()
        {
            self.used = self.used.saturating_sub(e.cost);
            return true;
        }
        false
    }
    pub fn parked(&self) -> impl Iterator<Item = HistoryId> + '_ {
        self.undo
            .iter()
            .chain(&self.redo)
            .filter(|e| e.doc.is_none())
            .map(|e| e.key)
    }
    pub fn waiting_for(&self, redo: bool) -> Option<HistoryId> {
        let e = if redo {
            self.redo.back()
        } else {
            self.undo.back()
        }?;
        e.doc.is_none().then_some(e.key)
    }
    /// A delayed disk read must never replace newer painting or a different
    /// branch. Perform the swap only after validating the requested document.
    pub fn resume_history(
        &mut self,
        redo: bool,
        key: HistoryId,
        doc: Document,
    ) -> Result<bool, String> {
        if self.drawing() || self.waiting_for(redo) != Some(key) {
            return Ok(false);
        }
        doc.validate()?;
        let e = if redo {
            self.redo.back_mut()
        } else {
            self.undo.back_mut()
        }
        .unwrap();
        e.doc = Some(Resident::full(doc));
        self.used = self.used.saturating_add(e.cost);
        self.account_restored_entry();
        Ok(if redo { self.redo() } else { self.undo() })
    }
    pub fn activate(&mut self, id: LayerId) -> bool {
        if self.drawing() || !self.doc.layers.iter().any(|l| l.id == id) {
            return false;
        }
        if self.doc.active != id || self.doc.edit_mask {
            self.plane_base = Default::default();
        }
        self.doc.active = id;
        self.doc.edit_mask = false;
        true
    }
    pub(crate) fn set_target(&mut self, mask: bool) {
        if self.doc.edit_mask != mask {
            self.plane_base = Default::default();
        }
        self.doc.edit_mask = mask;
    }
    /// Sticky until a new contact begins. Refusal is different from an
    /// unchanged stroke and invalidates both halves of a parallel render.
    pub fn stroke_refused(&self) -> bool { self.memory.refused() }

    #[cfg(test)]
    pub(crate) fn test_stroke_memory(&self) -> mousedraw_ink::StrokeMemory { self.memory.clone() }

    #[cfg(feature = "heap-trace")]
    #[doc(hidden)]
    pub fn live_blocks(&self) -> [usize; 5] {
        self.live.as_ref().map_or([0; 5], |v| v.stroke.live_blocks())
    }

    pub fn begin(&mut self, spec: StrokeSpec) -> bool {
        let layer = self.doc.active_layer();
        let mask = self.doc.edit_mask;
        if self.drawing()
            || !self.doc.editable(layer.id)
            || (!mask && (layer.group || layer.lock_pixels || crate::effect::protected(layer)))
        {
            return false;
        }
        if !mask && layer.alpha_lock && spec.tool == Tool::Eraser {
            return false;
        }
        let mask_default = layer.mask_default;
        let sample_lower = spec.brush.sample_lower;
        let wide = spec.brush.size >= 1024.;
        let mut stroke = Stroke::new(
            spec.brush.at_contact(spec.tool, self.doc.depth == Depth::Sixteen),
            spec.tool, spec.color, spec.seed,
        );
        self.memory = stroke.track_memory();
        self.live = Some(Live {
            before: self.capture_plane(),
            archive_id: None,
            pack_stroke: false,
            raster_only: false,
            retry: false,
            #[cfg(any(target_os = "linux", target_os = "android"))]
            owner_handoff: false,
            compact_wide: false,
            constrained_return: false,
            wide,
            pigment: None,
            mask_default: mask.then_some(mask_default),
            lower: (!mask && sample_lower && self.doc.active_index() != Some(0))
                .then(|| Underlay::new(&self.doc)),
            stroke,
            dirty: BTreeSet::new(),
            restore:None,
        });
        true
    }
    pub fn push(&mut self, point: InkPoint) -> Vec<Dab> {
        let mut dabs = Vec::new();
        self.push_into(point, &mut dabs);
        dabs
    }
    /// Keep one undo transaction and lift only the brush cursor. The next
    /// input starts a new disconnected part of the same physical contact.
    pub fn start_segment(&mut self){
        if let Some(live)=&mut self.live{live.stroke.start_segment();}
    }
    fn batchable(&self, points: &[InkPoint], release: bool) -> bool {
        if self.doc.edit_mask { return false; }
        let Some(live) = self.live.as_ref() else { return false; };
        if points.len() < 3 && !(release && live.pack_stroke && live.stroke.large_tail())
            && !(!release && !points.is_empty() && live.compact_wide
                && (live.stroke.live_display() ||
                    self.doc.depth == Depth::Sixteen && live.stroke.live_multiply()))
        {
            return false;
        }
        live.restore.is_none() && live.lower.is_none() && live.before.base.selection.is_none()
            && live.stroke.can_batch_layer() && !self.doc.active_layer().alpha_lock
    }

    /// Only for a disposable worker whose owner commits via raster_update.
    /// Applies to this contact alone. Keep all rollback data until sealing.
    pub fn publish_raster_only(&mut self) {
        if let Some(live) = &mut self.live { live.raster_only = true; }
    }

    /// Seal the final worker run together with a supplied hardware release.
    /// None consumes nothing. Some(false) is a completed empty transaction.
    pub fn try_end_batch_at(
        &mut self, points: &[InkPoint], raw: InkPoint, dabs: &mut Vec<Dab>,
    ) -> Option<bool> {
        if !self.batchable(points, true) { return None; }
        Some(self.end_inner(Some(raw), Some((points, dabs))).0)
    }

    /// As above, but permit the worker to reclaim a previously submitted
    /// history plane on a real allocation refusal. A false callback or a
    /// second failure follows the original refusal and rollback protocol.
    pub fn try_end_batch_with_reclaim(
        &mut self, points: &[InkPoint], raw: InkPoint, dabs: &mut Vec<Dab>,
        reclaim: &dyn Fn() -> bool,
    ) -> Option<bool> {
        if !self.batchable(points, true) { return None; }
        Some(self.end_with_reclaim(Some(raw), Some((points, dabs)), Some(reclaim)).0)
    }

    /// Worker-only batching for a consecutive packet of ordinary pigment.
    /// False means nothing was consumed. The caller keeps its original
    /// one-event loop in that case (including restore and lower sampling).
    pub fn try_push_batch_into(&mut self, points: &[InkPoint], dabs: &mut Vec<Dab>) -> bool {
        if !self.batchable(points, false) { return false; }
        let Some(live) = self.live.as_mut() else { return false; };
        let size = self.doc.dimensions();
        let mut target = Target {
            reclaim: None,
            transient: live.pack_stroke && live.wide,
            seal_band: None,
            retry_multiply: live.compact_wide && self.doc.depth == Depth::Sixteen,
            allow_mask: false, initial_mask: None,
            tail: tiles::CoatTail::default(),
            share_coats: live.compact_wide && live.stroke.needs_projection(live.before.pixels.is_empty()),
            memory: &self.memory, discarded: None,
            pigment: live.pigment,
            pixels: self.doc.active_mut().plane_mut(false),
            baseline: &live.before.pixels,
            selection: None, mask_row: None, lower: None, size, lock: false,
            change: &mut self.change,
            dirty: &mut live.dirty,
        };
        live.stroke.push_batch_into(points, &mut target, dabs);
        if self.memory.refused() { self.cancel(); }
        true
    }

    pub fn push_into(&mut self, point: InkPoint, dabs: &mut Vec<Dab>) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        if let Some(lower) = &mut live.lower {
            lower.trim();
        }
        let size = self.doc.dimensions();
        let mask = self.doc.edit_mask;
        let layer = self.doc.active_mut();
        let lock = !mask && layer.alpha_lock;
        let pixels = layer.plane_mut(mask);
        let mask_row = live.mask_default.map(|alpha| [[0, 0, 0, alpha]; tiles::SIDE]);
        let mut target = Target {
            reclaim: None,
            transient: live.pack_stroke && live.wide,
            seal_band: None,
            retry_multiply: false,
            allow_mask: false, initial_mask: None,
            tail: tiles::CoatTail::default(),
            share_coats: false,
            memory: &self.memory, discarded: None,
            pigment: live.pigment,
            pixels,
            baseline: &live.before.pixels,
            selection: live.before.base.selection.as_ref(),
            mask_row: mask_row.as_ref(),
            lower: live.lower.as_ref(),
            size,
            lock,
            change: &mut self.change,
            dirty: &mut live.dirty,
        };
        if let Some(restore)=&mut live.restore{
            restore.push(&mut live.stroke,point,dabs,&mut target);
        }else{
            live.stroke.push_into(point, &mut target, dabs);
        }
        if self.memory.refused() { self.cancel(); }
    }
    pub fn predict(&self, horizon_us: u64) -> Option<InkPoint> {
        self.live.as_ref()?.stroke.predict(horizon_us)
    }
    pub fn cancel(&mut self) {
        if let Some(live) = self.live.take() {
            live.before.revert(&mut self.doc);
            self.change.merge(Change::Tiles(live.dirty));
        }
    }
    pub fn end(&mut self) -> bool {
        self.end_inner(None, None).0
    }
    pub fn end_at(&mut self, raw: InkPoint) -> bool {
        // A lift may reach the worker in a packet with no new move.
        // Avoid allocating a full-sized speculative deposit for it.
        if self.batchable(&[], true) {
            self.end_inner(Some(raw), Some((&[], &mut Vec::new()))).0
        } else {
            self.end_inner(Some(raw), None).0
        }
    }
    /// End exactly once. Return (changed, compatible with the original 8-bit
    /// quantizer). A withdrawn virtual mask page would have turned black
    /// with that quantizer, so old peers must receive the finished tiles.
    pub fn end_replay(&mut self, raw: Option<InkPoint>) -> (bool,bool) {
        self.end_inner(raw, None)
    }
    fn end_inner(&mut self, raw: Option<InkPoint>, pending: Option<(&[InkPoint], &mut Vec<Dab>)>) -> (bool,bool) {
        self.end_with_reclaim(raw, pending, None)
    }
    fn end_with_reclaim(&mut self, raw: Option<InkPoint>, pending: Option<(&[InkPoint], &mut Vec<Dab>)>,
                        reclaim: Option<&dyn Fn() -> bool>) -> (bool,bool) {
        let Some(mut live) = self.live.take() else {
            return (false,true);
        };
        let size = self.doc.dimensions();
        let depth = self.doc.depth;
        let eight = depth == Depth::Eight;
        // Unmap before returning the terminal result, on success
        // and on every path out of a failed recovery.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let _handoff = handoff::hold(&live, depth);
        let mask = self.doc.edit_mask;
        let layer = self.doc.active_mut();
        let lock = !mask && layer.alpha_lock;
        let pixels = layer.plane_mut(mask);
        if live.compact_wide && !eight && !mask && !lock && pending.is_some()
            && !live.dirty.is_empty() && live.stroke.live_multiply()
        {
            let _settled = pixels.settle_multiply_prefix(&live.before.pixels, &live.dirty);
            #[cfg(feature = "heap-trace")]
            if _settled != 0 && std::env::var_os("MD_TEST_SHALLOW_TRACE").is_some() {
                eprintln!("lean_step settle_prefix pages={_settled}");
            }
        }
        let mask_row = live.mask_default.map(|alpha| [[0, 0, 0, alpha]; tiles::SIDE]);
        let mut target = Target {
            reclaim,
            // Prefer recycling the colour prefix's heap as bands finish.
            // On a large existing plane the new material can instead be
            // handed off to several readers and pin many allocator pages.
            // Use raw capacity as a cheap upper bound, never decode a page
            // just to choose an allocator. Under severe pressure use the
            // same threshold as a large cold read. The writer and recall
            // worker can have separate heaps even on a single-core device.
            transient: live.pack_stroke && live.wide && (live.retry || live.dirty.is_empty()
                || live.constrained_return
                || live.compact_wide && live.before.pixels.len() >= (64 << 20) / tiles::BYTES),
            seal_band: (live.pack_stroke && pending.is_some() && !mask && (eight || live.wide))
                .then_some((depth, None)),
            tail: tiles::CoatTail::default(),
            share_coats: pending.is_some() && live.compact_wide && live.stroke.needs_projection(live.before.pixels.is_empty()),
            retry_multiply: (live.retry || live.compact_wide) && !eight && pending.is_some() && !mask && !lock
                && live.before.base.selection.is_none() && live.lower.is_none() && live.restore.is_none(),
            allow_mask: live.compact_wide && !live.retry, initial_mask: None,
            memory: &self.memory, discarded: None,
            pigment: live.pigment,
            pixels,
            baseline: &live.before.pixels,
            selection: live.before.base.selection.as_ref(),
            mask_row: mask_row.as_ref(),
            lower: live.lower.as_ref(),
            size,
            lock,
            change: &mut self.change,
            dirty: &mut live.dirty,
        };
        let resolve_coats = live.compact_wide && live.stroke.needs_projection(live.before.pixels.is_empty());
        let label=restore::label(live.restore.as_deref());
        if let Some(restore)=&mut live.restore{
            restore.end(live.stroke,raw,&mut target);
        }else if let Some(raw) = raw {
            if let Some((points, dabs)) = pending {
                live.stroke.finish_batch_at_into(points, raw, &mut target, dabs);
            } else {
                live.stroke.finish_at(raw, &mut target);
            }
        } else {
            live.stroke.finish(&mut target);
        }
        drop(target);
        // The raster has been consumed. Resolve remaining display-only
        // prefixes one tile at a time before history or depth conversion.
        let withdrawn = if self.memory.refused()
            || resolve_coats && !pixels.resolve_display(&live.dirty, (!eight && !mask).then_some(size), live.pigment)
        {
            None
        } else if !eight {
            Some(false)
        } else if live.pack_stroke && !mask {
            pixels.quantize_visible::<true>(size, &live.dirty)
        } else {
            pixels.quantize_visible::<false>(size, &live.dirty)
        };
        let Some(withdrawn) = withdrawn else {
            self.memory.refuse();
            live.before.revert(&mut self.doc);
            self.change = Change::All;
            return (false, false);
        };
        let compatible = !withdrawn || live.mask_default.is_none_or(|alpha| alpha == 0);
        if let Some(blank) = live.mask_default {
            for &key in &live.dirty {
                if pixels
                    .tile(key)
                    .is_some_and(|page| mask_is_default(page, blank))
                {
                    pixels.set(key, None);
                }
            }
        } else {
            pixels.prune(&live.dirty);
        }
        let prev = &live.before.pixels;
        live.dirty.retain(|&key| {
            let old = prev.tile(key);
            let now = pixels.tile(key);
            let changed = match (old, now) {
                (Some(a), Some(b)) => !std::sync::Arc::ptr_eq(a, b) && !a.same_pixels(b),
                (None, None) => false,
                _ => true,
            };
            if !changed {
                pixels.set(key, old.cloned());
            }
            changed
        });
        if live.dirty.is_empty() {
            live.before.revert(&mut self.doc);
            return (false,compatible);
        }
        if live.pack_stroke {
            pixels.pack_stroke(&live.dirty);
        }
        if live.raster_only {
            // The parent owns the undo transaction. This worker is dropped
            // immediately after returning the last region and pixel roots.
            if eight { self.change.merge(Change::Tiles(live.dirty)); }
            return (true, compatible);
        }
        let cost = live.dirty.len() * tiles::BYTES;
        if eight {
            self.change.include(&live.dirty);
        }
        self.commit(Resident::Plane(live.before), Change::Tiles(live.dirty), cost, label.into(), live.archive_id);
        (true,compatible)
    }
    /// Install confirmed spans from the ordered raster lane. The visible paper and the
    /// snapshot used for saving remain distinct until the last span is acknowledged.
    pub fn raster_update(&mut self, pixels: Tiles, change: Change, finished: Option<bool>) {
        let Some(live) = &mut self.live else {
            return;
        };
        // Release the previous display before growing either dirty
        // set. When a full redraw is pending, move the packet's tree.
        let mask = self.doc.edit_mask;
        *self.doc.active_mut().plane_mut(mask) = pixels;
        if let Change::Tiles(keys) = change {
            if matches!(self.change, Change::All) && live.dirty.is_empty() {
                live.dirty = keys;
            } else {
                if finished != Some(false) { live.dirty.extend(keys.iter().copied()); }
                self.change.merge(Change::Tiles(keys));
            }
        } else {
            self.change.merge(change);
        }
        if let Some(changed) = finished {
            if changed {
                let live = self.live.take().unwrap();
                let cost = live.dirty.len() * tiles::BYTES;
                let label=restore::label(live.restore.as_deref());
                self.commit(Resident::Plane(live.before), Change::Tiles(live.dirty), cost, label.into(), live.archive_id);
            } else {
                self.cancel();
            }
        }
    }
    fn commit(&mut self, doc: Resident, change: Change, cost: usize, label: Cow<'static, str>,
        archive_id: Option<HistoryId>)
    {
        if self.nonlinear&&!self.redo.is_empty(){
            self.branch_commit(doc,cost,label);
            return;
        }
        for discarded in self.redo.drain(..) {
            if discarded.doc.is_some() {
                self.used = self.used.saturating_sub(discarded.cost);
            }
        }
        self.undo.push_back(Entry {
            key: archive_id.unwrap_or_else(HistoryId::fresh),
            doc: Some(doc),
            state: self.state,
            change,
            cost,
            label,
        });
        self.used = self.used.saturating_add(cost);
        self.trim();
        self.sequence += 1;
        self.state = self.sequence;
    }
    /// A local painting tool has already applied the selection and alpha lock.
    /// Publish only the listed COW pages. An unchanged exterior from a crop
    /// still belongs to this layer and is deliberately retained.
    pub fn edit_plane(&mut self,label:&str,pixels:Tiles,dirty:BTreeSet<Coord>)->Result<(),String>{
        if self.drawing(){return Err("请先完成当前笔迹".into());}
        let layer=self.doc.active_layer();
        let mask=self.doc.edit_mask;
        if !self.doc.editable(layer.id)||if mask{layer.mask.is_none()}else{
            layer.group||layer.lock_pixels||crate::effect::protected(layer)
        }{return Err("图层当前不允许绘制，请先解锁或编辑原图".into());}
        let [cols,rows]=self.doc.dimensions().map(|n|n.div_ceil(tiles::EDGE));
        if dirty.iter().any(|&[x,y]|x>=cols||y>=rows){return Err("笔迹图块超出当前画布".into());}
        if dirty.is_empty(){return Ok(());}
        let old=self.capture_plane();
        let target=self.doc.active_mut().plane_mut(mask);
        for &key in &dirty{target.set(key,pixels.tile(key).cloned());}
        let cost=dirty.len()*tiles::BYTES;
        self.change.include(&dirty);
        let change=Change::Tiles(dirty);
        self.commit(Resident::Plane(old),change,cost,Cow::Owned(label.to_owned()),None);
        Ok(())
    }
    /// Atomic metadata or tool edit. A failed edit leaves document and history unchanged.
    pub fn edit<F>(&mut self, label: &str, f: F) -> Result<(), String>
    where
        F: FnOnce(&mut Document) -> Result<(), String>,
    {
        if self.drawing() {
            return Err("请先结束笔画".into());
        }
        let mut next = self.doc.clone();
        f(&mut next)?;
        self.accept_edit(label, next)
    }

    /// Publish an already constructed document through the ordinary edit
    /// transaction. The async caller still checks its revision token before
    /// handing over the result. No clone of the old layer list is needed.
    pub fn edit_document(&mut self, label: &str, next: Document) -> Result<(), String> {
        if self.drawing() {
            return Err("请先结束笔画".into());
        }
        self.accept_edit(label, next)
    }

    // One copy of the validation and accounting code for every tool.
    // Nothing is published before all checks on the proposed layer tree.
    #[inline(never)]
    fn accept_edit(&mut self, label: &str, mut next: Document) -> Result<(), String> {
        crate::effect::prune(&mut next);
        crate::vector_mask::prune(&mut next);
        comps::prune(&mut next);
        if next.active != self.doc.active {
            next.edit_mask = false;
        }
        let mut ids = crate::tree::Index::new();
        next.validate_with_index(&mut ids)?;
        let old = std::mem::replace(&mut self.doc, next);
        let mut cost = old.layers.len() * size_of::<Layer>();
        for (key, plane) in &old.planes {
            if self.doc.planes.get(key).is_none_or(|n| !plane.same(n)) {
                cost = cost.saturating_add(plane.len() * tiles::BYTES);
            }
        }
        for (key, asset) in &old.assets {
            if self
                .doc
                .assets
                .get(key)
                .is_none_or(|n| !std::sync::Arc::ptr_eq(asset, n))
            {
                cost = cost.saturating_add(asset.len());
            }
        }
        if let Some(s) = old.selection.as_ref()
            && self.doc.selection.as_ref().is_none_or(|n| !s.same(n))
        {
            cost = cost.saturating_add(s.bytes());
        }
        for l in &old.layers {
            let n = ids.find(&self.doc.layers, l.id);
            if n.is_none_or(|n| !l.pixels.same(&n.pixels)) {
                cost += l.pixels.len() * tiles::BYTES
            }
            if let Some(m) = &l.mask
                && n.and_then(|n| n.mask.as_ref()).is_none_or(|nm| !m.same(nm))
            {
                cost += m.len() * tiles::BYTES;
            }
        }
        self.change = Change::All;
        self.plane_base = Default::default();
        self.commit(Resident::full(old), Change::All, cost, Cow::Owned(label.to_owned()), None);
        Ok(())
    }
    pub fn add_layer(&mut self) -> Result<(), String> {
        self.edit("新建图层", |d| {
            let id = d.next_id();
            let index = d.active_index().unwrap();
            let mut layer = Layer::empty(id, format!("图层 {}", d.layers.len() + 1));
            let old = d.active_layer();
            layer.parent = if old.group { Some(old.id) } else { old.parent };
            let at = if old.group { index } else { index + 1 };
            d.layers.insert(at, layer);
            d.active = id;
            d.canonicalize()
        })
    }
    pub fn clear_layer(&mut self) -> Result<(), String> {
        self.edit("清除图层", |d| {
            let mask = d.edit_mask;
            let l = d.active_mut();
            if !mask && crate::effect::protected(l){
                return Err("请先编辑原图或栅格化可编辑效果".into());
            }
            if l.locked || !mask && (l.alpha_lock || l.lock_pixels || l.group) {
                return Err("图层已锁定或是图层组".into());
            }
            *l.plane_mut(mask) = Tiles::default();
            l.forget_exterior(mask);
            if mask {
                l.mask_default = 0;
            }
            Ok(())
        })
    }
    fn exchange(&mut self, mut entry: Entry) -> Entry {
        self.replace_resident(entry.doc.as_mut().expect("resident history entry"));
        entry.key = HistoryId::fresh();
        std::mem::swap(&mut self.state, &mut entry.state);
        match &entry.change {
            Change::All => self.change = Change::All,
            Change::Tiles(keys) => self.change.include(keys),
            Change::None => {}
        }
        entry
    }
    pub fn undo(&mut self) -> bool {
        if self.drawing() {
            self.cancel();
            return true;
        }
        if self.waiting_for(false).is_some() {
            return false;
        }
        let Some(entry) = self.undo.pop_back() else {
            return false;
        };
        let redo = self.exchange(entry);
        self.redo.push_back(redo);
        self.trim();
        true
    }
    pub fn redo(&mut self) -> bool {
        if self.drawing() {
            return false;
        }
        if self.waiting_for(true).is_some() {
            return false;
        }
        let Some(entry) = self.redo.pop_back() else {
            return false;
        };
        let undo = self.exchange(entry);
        self.undo.push_back(undo);
        self.trim();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_keeps_disjoint_and_shared_damage_for_repeated_history_visits() {
        let sets = [
            Change::None, Change::Tiles(BTreeSet::new()), Change::All,
            Change::Tiles((0..127).map(|x| [x, 1]).collect()),
            Change::Tiles((64..256).map(|x| [x, 1]).collect()),
        ];
        for a in &sets {
            for b in &sets {
                let mut reference = a.clone();
                let mut borrowed = a.clone();
                match b {
                    Change::All => { reference = Change::All; borrowed = Change::All; }
                    Change::None => (),
                    Change::Tiles(keys) => {
                        for &k in keys { reference.mark(k); }
                        borrowed.include(keys);
                    }
                }
                let mut owned = a.clone();
                owned.merge(b.clone());
                for v in [owned, borrowed] {
                    match (&reference, &v) {
                        (Change::None, Change::None) | (Change::All, Change::All) => (),
                        (Change::Tiles(x), Change::Tiles(y)) => assert_eq!(x, y),
                        _ => panic!("invalidation changed"),
                    }
                }
            }
        }
    }

    #[test]
    fn mask_withdrawal_needs_no_persistent_view_and_checks_the_last_alpha() {
        for value in [0, 39281, 65535] {
            let mut data = vec![[7117, 129, 65013, value]; tiles::PIXELS];
            let compressed = crate::Tile::compact_samples(&data, true).unwrap();
            let bytes = compressed.buffer_bytes();
            assert!(mask_is_default(&compressed, value));
            assert!(!mask_is_default(&compressed, !value));
            assert_eq!(compressed.buffer_bytes(), bytes);
            assert!(compressed.contiguous_pixels().is_none());
            let last = data.last_mut().unwrap();
            last[3] = value ^ 1;
            let other = crate::Tile::compact_samples(&data, true).unwrap();
            let bytes = other.buffer_bytes();
            assert!(!mask_is_default(&other, value));
            assert_eq!(other.buffer_bytes(), bytes);
            let plain = crate::Tile::from_pixels(data).unwrap();
            assert!(!mask_is_default(&plain, value));
        }
    }

    #[test]
    fn remote_paint_is_a_new_revision_and_preserves_local_target() {
        let mut e = editor();
        e.add_layer().unwrap();
        let local = e.doc().active;
        let state = e.revision();
        let mut remote = e.doc().clone();
        remote.active = remote.layers[0].id;
        remote.active_mut().pixels.row_mut(0, 0, 1)[0] = [9; 4];
        let old = e.adopt_remote(remote).unwrap();
        e.saved_revision(state);
        assert!(old.can_undo() && e.unsaved() && !e.can_undo());
        assert_eq!(e.doc().active, local);
        assert_eq!(e.doc().layers[0].pixels.pixel(0, 0), [9; 4]);
        e.clear_layer().unwrap();
        assert!(e.undo());
        assert_eq!(e.doc().layers[0].pixels.pixel(0, 0), [9; 4]);
    }
    fn editor() -> Editor {
        Editor::new(Document::new(16384, 16384, Depth::Sixteen).unwrap())
    }
    fn draw(e: &mut Editor) {
        assert!(e.begin(StrokeSpec {
            brush: Brush {
                size: 20.,
                ..Brush::default()
            },
            tool: Tool::Brush,
            color: [317, 60000, 65530, 65535],
            seed: 31
        }));
        for i in 0..20 {
            e.push(InkPoint::new(116. + i as f32, 127., 1., i * 1000));
        }
    }
    #[test]
    fn only_the_editor_receiving_the_raster_owns_a_history_transaction() {
        for depth in [Depth::Eight, Depth::Sixteen] {
            let baseline = Document::new(257, 183, depth).unwrap();
            let mut owner = Editor::new(baseline.clone());
            let mut worker = Editor::new(baseline.clone());
            let mut direct = Editor::new(baseline);
            let spec = StrokeSpec {
                brush: Brush { size: 83., opacity: 0.79, spacing: 0.17, ..Default::default() },
                tool: Tool::Brush, color: [317, 60000, 65530, 55555], seed: 311,
            };
            let moves: Vec<_> = (0..21).map(|i|
                InkPoint::new(17. + i as f32 * 9., 132., 0.57 + (i % 4) as f32 * 0.1, i * 4800)
            ).collect();
            let up = InkPoint::new(221., 102., 0., 102000);
            let mut scratch = Vec::new();
            for editor in [&mut owner, &mut worker, &mut direct] {
                editor.take_change();
                assert!(editor.begin(spec.clone()));
            }
            let worker_rev = worker.revision();
            worker.publish_raster_only();
            for &p in &moves { direct.push(p); }
            assert!(direct.end_at(up));
            for &p in &moves[..9] { worker.push(p); }
            owner.raster_update(worker.doc().current_plane().clone(), worker.take_change(), None);
            let rest = &moves[9..];
            let done = worker.try_end_batch_at(rest, up, &mut scratch).unwrap_or_else(|| {
                for &p in rest { worker.push(p); }
                worker.end_at(up)
            });
            assert!(done && !worker.can_undo() && !worker.drawing());
            assert_eq!(worker.revision(), worker_rev);
            assert_eq!(worker.undo.capacity(), 0);
            owner.raster_update(worker.doc().current_plane().clone(), worker.take_change(), Some(done));
            assert_eq!(owner.undo.len(), 1);
            assert!(matches!(owner.undo[0].label, Cow::Borrowed("笔迹")));
            assert!(owner.undo() && !owner.can_undo());
            assert_eq!(owner.doc().stored_tiles(), 0);
            assert!(owner.redo() && !owner.can_redo());
            for y in 0..183 {
                for x in 0..257 {
                    assert_eq!(owner.doc().current_plane().pixel(x, y), direct.doc().current_plane().pixel(x, y));
                }
            }
            // A cancelled delivery must not affect the next local contact.
            assert!(worker.begin(spec));
            worker.publish_raster_only();
            worker.push(moves[0]);
            worker.cancel();
            draw(&mut worker);
            assert!(worker.end() && worker.can_undo());
        }
    }

    #[test]
    fn a_dry_packet_keeps_one_undo_and_the_original_depth_boundary() {
        for depth in [Depth::Eight, Depth::Sixteen] {
            let baseline = Document::new(257, 137, depth).unwrap();
            let mut grouped = Editor::new(baseline.clone());
            let mut serial = Editor::new(baseline);
            let spec = StrokeSpec {
                brush: Brush { size: 147., spacing: 0.117, opacity: 0.66, hardness: 0.56,
                    contact: mousedraw_ink::Contact::Legacy, ..Default::default() },
                tool: Tool::Brush,
                color: [301, 2193, 65331, 50129], seed: 24,
            };
            let points: Vec<_> = (0..27).map(|i| {
                InkPoint::new(20. + 8. * i as f32, 52.34, 0.32 + (i%5) as f32*0.13, i*4167)
            }).collect();
            let up = InkPoint::new(247.75, 73.38, 0., 118000);
            let mut dabs = Vec::new();
            assert!(grouped.begin(spec.clone()));
            assert!(!grouped.try_push_batch_into(&points[..1], &mut dabs));
            assert!(dabs.is_empty());
            assert!(grouped.try_push_batch_into(&points, &mut dabs));
            assert_eq!(grouped.snapshot().1.stored_tiles(), 0);
            grouped.cancel();
            assert_eq!(grouped.doc().stored_tiles(), 0);
            assert!(grouped.begin(spec.clone()));
            assert!(serial.begin(spec));
            for part in points.chunks(9) {
                dabs.clear();
                assert!(grouped.try_push_batch_into(part, &mut dabs));
                let mut expected = Vec::new();
                for &p in part { serial.push_into(p, &mut expected); }
                assert_eq!(dabs,expected);
            }
            assert!(serial.end_at(up) && grouped.end_at(up));
            assert!(grouped.undo() && !grouped.can_undo() && grouped.redo());
            for y in 0..137 {
                for x in 0..257 {
                    assert_eq!(serial.doc().active_layer().pixels.pixel(x,y),
                        grouped.doc().active_layer().pixels.pixel(x,y));
                }
            }
        }
    }

    #[test]
    fn terminal_worker_consumes_the_up_once_with_or_without_a_confirmed_prefix() {
        let spec = StrokeSpec {
            brush: Brush { size: 173., spacing: 0.127, opacity: 0.51, hardness: 0.61,
                flow: 0.217, contact: mousedraw_ink::Contact::Legacy, ..Default::default() },
            tool: Tool::Brush, color: [301, 2193, 65331, 50129], seed: 94,
        };
        let points: Vec<_> = (0..29).map(|i| {
            let x = 17.95 + 15.4 * (i as i32 - 14).unsigned_abs() as f32;
            InkPoint::new(x, 57.89, 0.71 + (i%3) as f32*0.11, i*4167)
        }).collect();
        let up = InkPoint::new(217.2, 83.4, 0., 126000);
        for depth in [Depth::Eight, Depth::Sixteen] {
            let doc = Document::new(257, 137, depth).unwrap();
            let mut expected = Editor::new(doc.clone());
            assert!(expected.begin(spec.clone()));
            let mut scratch = Vec::new();
            assert!(expected.try_push_batch_into(&points, &mut scratch));
            assert!(expected.end_at(up));
            for split in [0, 1, 19] {
                let mut actual = Editor::new(doc.clone());
                let mut dabs = Vec::new();
                assert!(actual.begin(spec.clone()));
                assert_eq!(actual.try_end_batch_at(&points[..2], up, &mut dabs), None);
                assert!(actual.drawing() && dabs.is_empty());
                for &point in &points[..split] { actual.push_into(point, &mut dabs); }
                assert_eq!(actual.try_end_batch_at(&points[split..], up, &mut dabs), Some(true));
                assert!(!actual.drawing() && !actual.end_at(up));
                assert!(actual.undo() && !actual.can_undo());
                assert_eq!(actual.doc().stored_tiles(), 0);
                assert!(actual.redo());
                for y in 0..137 {
                    for x in 0..257 {
                        assert_eq!(actual.doc().active_layer().pixels.pixel(x, y),
                            expected.doc().active_layer().pixels.pixel(x, y));
                    }
                }
            }
            let mut empty = Editor::new(doc);
            let outside = [InkPoint::new(-512., -600., 1., 1); 3];
            assert!(empty.begin(spec.clone()));
            scratch.clear();
            assert_eq!(empty.try_end_batch_at(&outside, outside[0], &mut scratch), Some(false));
            assert!(!empty.drawing() && !empty.can_undo());
            assert_eq!(empty.doc().stored_tiles(), 0);
        }
    }

    #[test]
    fn preview_is_not_saved_and_cancel_is_clean() {
        let mut e = editor();
        draw(&mut e);
        assert_eq!(e.snapshot().1.stored_tiles(), 0);
        assert!((2..=4).contains(&e.doc().stored_tiles()));
        e.cancel();
        assert!(!e.unsaved());
        assert!(!e.can_undo());
        assert_eq!(e.doc().stored_tiles(), 0);
    }
    #[test]
    fn four_corners_share_one_sparse_undo_and_cancel_baseline() {
        let mut e = editor();
        let begin = |e: &mut Editor| {
            assert!(e.begin(StrokeSpec {
                brush: Brush {
                    size: 14.,
                    symmetry: mousedraw_ink::Symmetry::XY,
                    ..Brush::default()
                },
                tool: Tool::Brush,
                color: [17, 55012, 1317, 65535],
                seed: 204,
            }));
            e.push(InkPoint::new(30.5, 37.5, 1., 1000));
            e.push(InkPoint::new(65.5, 39.5, 0.73, 2000));
        };
        begin(&mut e);
        assert_eq!(e.doc().stored_tiles(), 4);
        assert_eq!(e.snapshot().1.stored_tiles(), 0);
        e.cancel();
        assert_eq!(e.doc().stored_tiles(), 0);
        assert!(!e.can_undo());
        begin(&mut e);
        assert!(e.end_at(InkPoint::new(66.5, 40.5, 0., 3000)));
        let corners = |e: &Editor| {
            for x in [30, 16383 - 30] {
                for y in [37, 16383 - 37] {
                    assert_eq!(
                        e.doc().active_layer().pixels.pixel(x, y),
                        [17, 55012, 1317, 65535]
                    );
                }
            }
            assert_eq!(e.doc().stored_tiles(), 4);
        };
        corners(&e);
        assert!(e.undo() && !e.can_undo());
        assert_eq!(e.doc().stored_tiles(), 0);
        assert!(e.redo() && !e.can_redo());
        corners(&e);
    }
    #[test]
    fn undo_redo_and_late_save() {
        let mut e = editor();
        draw(&mut e);
        assert!(e.end());
        let marked = e.doc().active_layer().pixels.pixel(128, 127);
        assert!(marked[3] > 0);
        let saved = e.revision();
        e.add_layer().unwrap();
        e.saved_revision(saved);
        assert!(e.unsaved());
        assert!(e.undo() && !e.unsaved());
        assert!(e.undo() && e.unsaved());
        assert_eq!(e.doc().stored_tiles(), 0);
        assert!(e.redo());
        assert_eq!(marked, e.doc().active_layer().pixels.pixel(128, 127));
        e.clear_layer().unwrap();
        assert!(!e.can_redo());
        assert!(e.revision() > saved + 1);
    }
    #[test]
    fn packed_history_is_guarded_across_undo_redo_and_branching() {
        let mut e = editor();
        e.add_layer().unwrap();
        e.add_layer().unwrap();
        let (a, original) = e.cold_candidate(1).unwrap();
        assert!(e.park(a));
        assert!(e.undo());
        assert_eq!(e.waiting_for(false), Some(a));
        assert!(!e.undo());
        let mut bad = original.clone();
        bad.layers.clear();
        assert!(e.resume_history(false, a, bad).is_err());
        assert_eq!(e.doc().layers.len(), 2);
        assert!(e.redo());
        assert!(!e.resume_history(false, a, original.clone()).unwrap());
        assert!(e.undo());
        assert!(e.resume_history(false, a, original).unwrap());
        assert_eq!(e.doc().layers.len(), 1);
        let (b, redo) = e.cold_candidate(1).unwrap();
        assert!(e.park(b));
        assert!(e.redo() && !e.redo());
        e.add_layer().unwrap();
        assert!(!e.resume_history(true, b, redo).unwrap());
        assert_eq!(e.parked().count(), 0);
        let (c, _) = e.cold_candidate(0).unwrap();
        while e.undo() {}
        assert!(!e.park(c));
    }
    #[test]
    fn invalid_edit_is_atomic() {
        let mut e = editor();
        assert!(
            e.edit("bad", |d| {
                d.layers.clear();
                Ok(())
            })
            .is_err()
        );
        assert!(!e.can_undo());
        assert_eq!(e.doc().active, 1);
    }
}
