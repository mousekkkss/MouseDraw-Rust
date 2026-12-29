use crate::{Color, Coord, Depth, Document, Layer, LayerId, Tiles, rgba8, rgba16, tiles};
use mousedraw_ink::{Brush, Dab, InkPoint, Stroke, Surface, Tool};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};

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
            Self::Tiles(keys) => {
                for k in keys {
                    self.mark(k)
                }
            }
            Self::None => {}
        }
    }
}
struct Entry {
    doc: Document,
    state: u64,
    change: Change,
    cost: usize,
    label: String,
}
struct Live {
    before: Document,
    mask_row: Option<Box<[Color; tiles::SIDE]>>,
    stroke: Stroke,
    dirty: BTreeSet<Coord>,
    lower: Option<Underlay>,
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
    undo: VecDeque<Entry>,
    redo: Vec<Entry>,
    state: u64,
    sequence: u64,
    saved: Option<u64>,
    change: Change,
    budget: usize,
    steps: usize,
    used: usize,
}
struct Target<'a> {
    pixels: &'a mut Tiles,
    mask_row: Option<&'a [Color; tiles::SIDE]>,
    selection: Option<&'a crate::Selection>,
    baseline: &'a Tiles,
    lower: Option<&'a Underlay>,
    size: [u32; 2],
    lock: bool,
    change: &'a mut Change,
    dirty: &'a mut BTreeSet<Coord>,
}
impl Surface for Target<'_> {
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
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        let key = tiles::coord(x, y);
        self.change.mark(key);
        self.dirty.insert(key);
        self.pixels.row_mut_with(
            x,
            y,
            self.size[0],
            self.mask_row.map_or(tiles::CLEAR, |r| r[0]),
        )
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
impl Editor {
    pub fn new(doc: Document) -> Self {
        Self {
            doc,
            live: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
            change: Change::All,
            sequence: 0,
            state: 0,
            saved: Some(0),
            budget: 384 * 1024 * 1024,
            steps: 128,
            used: 0,
        }
    }
    pub fn doc(&self) -> &Document {
        &self.doc
    }
    pub fn revision(&self) -> u64 {
        self.state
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
        let current = self.live.as_ref().map_or(&self.doc, |v| &v.before);
        (self.state, current.clone())
    }
    pub fn take_change(&mut self) -> Change {
        std::mem::take(&mut self.change)
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn history(&self) -> impl DoubleEndedIterator<Item = &str> {
        self.undo.iter().map(|entry| entry.label.as_str())
    }
    pub fn history_bytes(&self) -> usize {
        self.used
    }
    pub fn set_history_limit(&mut self, bytes: usize, steps: usize) {
        self.budget = bytes;
        self.steps = steps.max(1);
        self.trim();
    }
    fn trim(&mut self) {
        while self.undo.len() > 1 && (self.used > self.budget || self.undo.len() > self.steps) {
            self.used = self
                .used
                .saturating_sub(self.undo.pop_front().unwrap().cost);
        }
    }
    pub fn activate(&mut self, id: LayerId) -> bool {
        if self.drawing() || !self.doc.layers.iter().any(|l| l.id == id) {
            return false;
        }
        self.doc.active = id;
        self.doc.edit_mask = false;
        true
    }
    pub(crate) fn set_target(&mut self, mask: bool) {
        self.doc.edit_mask = mask;
    }
    pub fn begin(&mut self, spec: StrokeSpec) -> bool {
        let layer = self.doc.active_layer();
        let mask = self.doc.edit_mask;
        if self.drawing()
            || !self.doc.editable(layer.id)
            || (!mask && (layer.group || layer.lock_pixels))
        {
            return false;
        }
        if !mask && layer.alpha_lock && spec.tool == Tool::Eraser {
            return false;
        }
        self.live = Some(Live {
            before: self.doc.clone(),
            mask_row: mask.then(|| Box::new([[0, 0, 0, layer.mask_default]; tiles::SIDE])),
            lower: (!mask && spec.brush.sample_lower && self.doc.active_index() != Some(0))
                .then(|| Underlay::new(&self.doc)),
            stroke: Stroke::new(spec.brush, spec.tool, spec.color, spec.seed),
            dirty: BTreeSet::new(),
        });
        true
    }
    pub fn push(&mut self, point: InkPoint) -> Vec<Dab> {
        let mut dabs = Vec::new();
        self.push_into(point, &mut dabs);
        dabs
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
        let mut target = Target {
            pixels,
            baseline: live.before.current_plane(),
            selection: live.before.selection.as_ref(),
            mask_row: live.mask_row.as_deref(),
            lower: live.lower.as_ref(),
            size,
            lock,
            change: &mut self.change,
            dirty: &mut live.dirty,
        };
        live.stroke.push_into(point, &mut target, dabs);
    }
    pub fn predict(&self, horizon_us: u64) -> Option<InkPoint> {
        self.live.as_ref()?.stroke.predict(horizon_us)
    }
    pub fn cancel(&mut self) {
        if let Some(live) = self.live.take() {
            self.doc = live.before;
            self.change.merge(Change::Tiles(live.dirty));
        }
    }
    pub fn end(&mut self) -> bool {
        let Some(mut live) = self.live.take() else {
            return false;
        };
        let size = self.doc.dimensions();
        let eight = self.doc.depth == Depth::Eight;
        let mask = self.doc.edit_mask;
        let layer = self.doc.active_mut();
        let lock = !mask && layer.alpha_lock;
        let pixels = layer.plane_mut(mask);
        let mut target = Target {
            pixels,
            baseline: live.before.current_plane(),
            selection: live.before.selection.as_ref(),
            mask_row: live.mask_row.as_deref(),
            lower: live.lower.as_ref(),
            size,
            lock,
            change: &mut self.change,
            dirty: &mut live.dirty,
        };
        live.stroke.finish(&mut target);
        if eight {
            for &[cx, cy] in &live.dirty {
                let width = (size[0] - cx * tiles::EDGE).min(tiles::EDGE);
                for y in cy * tiles::EDGE..((cy + 1) * tiles::EDGE).min(size[1]) {
                    for p in pixels
                        .row_mut(cx * tiles::EDGE, y, size[0])
                        .iter_mut()
                        .take(width as usize)
                    {
                        *p = rgba16(rgba8(*p));
                    }
                }
            }
        }
        if let Some(blank) = live.mask_row.as_deref() {
            for &key in &live.dirty {
                if pixels
                    .tile(key)
                    .is_some_and(|page| page.pixels().iter().all(|p| p[3] == blank[0][3]))
                {
                    pixels.set(key, None);
                }
            }
        } else {
            pixels.prune(&live.dirty);
        }
        let prev = live.before.current_plane();
        live.dirty.retain(|&key| {
            let old = prev.tile(key);
            let now = pixels.tile(key);
            let changed = old.map(|p| p.pixels()) != now.map(|p| p.pixels());
            if !changed {
                pixels.set(key, old.cloned());
            }
            changed
        });
        if live.dirty.is_empty() {
            self.doc = live.before;
            return false;
        }
        let cost = live.dirty.len() * tiles::BYTES;
        if eight {
            self.change.merge(Change::Tiles(live.dirty.clone()));
        }
        self.commit(live.before, Change::Tiles(live.dirty), cost, "笔迹".into());
        true
    }
    /// Install confirmed spans from the ordered raster lane. The visible paper and the
    /// snapshot used for saving remain distinct until the last span is acknowledged.
    pub fn raster_update(&mut self, pixels: Tiles, change: Change, finished: Option<bool>) {
        let Some(live) = &mut self.live else {
            return;
        };
        if let Change::Tiles(keys) = &change {
            live.dirty.extend(keys);
        }
        let mask = self.doc.edit_mask;
        *self.doc.active_mut().plane_mut(mask) = pixels;
        self.change.merge(change);
        if let Some(changed) = finished {
            if changed {
                let live = self.live.take().unwrap();
                let cost = live.dirty.len() * tiles::BYTES;
                self.commit(live.before, Change::Tiles(live.dirty), cost, "笔迹".into());
            } else {
                self.cancel();
            }
        }
    }
    fn commit(&mut self, doc: Document, change: Change, cost: usize, label: String) {
        self.redo.clear();
        self.undo.push_back(Entry {
            doc,
            state: self.state,
            change,
            cost,
            label,
        });
        self.used += cost;
        self.trim();
        self.sequence += 1;
        self.state = self.sequence;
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
        if next.active != self.doc.active {
            next.edit_mask = false;
        }
        next.validate()?;
        let old = std::mem::replace(&mut self.doc, next);
        let mut cost = old.layers.len() * size_of::<Layer>();
        for l in &old.layers {
            let n = self.doc.layers.iter().find(|n| n.id == l.id);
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
        self.commit(old, Change::All, cost, label.into());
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
            if l.locked || !mask && (l.alpha_lock || l.lock_pixels || l.group) {
                return Err("图层已锁定或是图层组".into());
            }
            *l.plane_mut(mask) = Tiles::default();
            if mask {
                l.mask_default = 0;
            }
            Ok(())
        })
    }
    fn exchange(&mut self, mut entry: Entry) -> Entry {
        std::mem::swap(&mut self.doc, &mut entry.doc);
        std::mem::swap(&mut self.state, &mut entry.state);
        self.change.merge(entry.change.clone());
        entry
    }
    pub fn undo(&mut self) -> bool {
        if self.drawing() {
            self.cancel();
            return true;
        }
        let Some(entry) = self.undo.pop_back() else {
            return false;
        };
        self.used = self.used.saturating_sub(entry.cost);
        let redo = self.exchange(entry);
        self.redo.push(redo);
        true
    }
    pub fn redo(&mut self) -> bool {
        if self.drawing() {
            return false;
        }
        let Some(entry) = self.redo.pop() else {
            return false;
        };
        self.used += entry.cost;
        let undo = self.exchange(entry);
        self.undo.push_back(undo);
        self.trim();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
