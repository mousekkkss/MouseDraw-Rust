//! Page residency is independent of canvas IDs and layer names. Weak links
//! preserve allocation identity without retaining old 128 KiB CPU payloads.
use crate::scene::{Identity, Scene, Stack};
use mousedraw_canvas::{Coord, EDGE, Tile};
use std::{
    collections::HashMap,
    hash::Hash,
    ops::Range,
    sync::{Arc, Weak},
};

mod bands;
mod grid;
struct Entry<T> {
    slot: u32,
    epoch: u64,
    value: T,
}

struct Pool<K, T> {
    entries: HashMap<K, Entry<T>>,
    epoch: u64,
    capacity: u32,
    allocated: u32,
    free: Vec<u32>,
}

impl<K: Hash + Eq + Copy, T> Pool<K, T> {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            epoch: 0,
            capacity: 0,
            allocated: 0,
            free: Vec::new(),
        }
    }

    fn reserve(&mut self, capacity: u32, wanted: impl Iterator<Item = K>) {
        self.epoch = self.epoch.wrapping_add(1);
        // At a one-texel LOD one old atlas page can hold 262144 slots.
        // Assign never-used addresses lazily, even if most of that atlas
        // was allocated at a different scale before a pinch.
        if capacity < self.allocated {
            self.entries.clear();
            self.free.clear();
            self.allocated = 0;
        }
        self.capacity = capacity;
        let mut missing = 0;
        for key in wanted {
            match self.entries.get_mut(&key) {
                Some(old) => old.epoch = self.epoch,
                None => missing += 1,
            }
        }
        let spare = self.free.len() + (self.capacity - self.allocated) as usize;
        if missing <= spare {
            return;
        }
        let mut stale: Vec<_> = self
            .entries
            .iter()
            .filter_map(|(&key, v)| (v.epoch != self.epoch).then_some((key, v.epoch)))
            .collect();
        stale.sort_unstable_by_key(|v| v.1);
        for (key, _) in stale.into_iter().take(missing - spare) {
            if let Some(old) = self.entries.remove(&key) {
                self.free.push(old.slot);
            }
        }
    }

    fn insert(&mut self, key: K, value: T) -> u32 {
        let slot = if let Some(slot) = self.free.pop() {
            slot
        } else {
            assert!(self.allocated < self.capacity, "cache reservation precedes insertion");
            let slot = self.allocated;
            self.allocated += 1;
            slot
        };
        self.entries.insert(
            key,
            Entry {
                slot,
                value,
                epoch: self.epoch,
            },
        );
        slot
    }
}

pub(crate) struct Job<'a> {
    pub stack: &'a Stack,
    // Move the old weak identities here. Do not keep undo pages alive.
    previous: Vec<Identity>,
    pub damage: Upload,
    pub slot: u32,
}

pub(crate) struct Update<'a> {
    pub rows: Range<u32>,
    pub dirty: Vec<Job<'a>>,
}

pub(crate) struct OutputCache {
    pool: Pool<Coord, Vec<Identity>>,
    pub grid: grid::Grid,
    dimensions: Coord,
    bands: bands::Bands,
}

impl Default for OutputCache {
    fn default() -> Self {
        Self {
            pool: Pool::new(),
            grid: grid::Grid::default(),
            dimensions: [0; 2],
            bands: bands::Bands::default(),
        }
    }
}

impl OutputCache {
    pub fn update<'a>(&mut self, scene: &'a Scene, capacity: u32) -> Update<'a> {
        if self.dimensions != scene.size {
            self.dimensions = scene.size;
            self.pool = Pool::new();
            self.bands = bands::Bands::default();
        }
        let capacity = self.bands.prepare(
            &mut self.pool, scene.level, capacity, scene.tiles.len() as u32,
        );
        self.pool
            .reserve(capacity, scene.tiles.iter().map(|s| s.coord));
        self.grid.begin(scene.grid);
        let mut dirty = Vec::new();
        for stack in &scene.tiles {
            let coord = stack.coord;
            let capture = || stack.leaves.iter().map(|l| l.identity(coord)).collect();
            let slot = if let Some(entry) = self.pool.entries.get_mut(&coord) {
                let changed = !stack.matches(&entry.value);
                let (slot, ready) = self.bands.claim(entry.slot, changed);
                if changed || !ready {
                    // A signature shared with the other level does not imply
                    // this level has a baseline for a partial recomposition.
                    let previous = if changed {
                        std::mem::replace(&mut entry.value, capture())
                    } else {
                        Vec::new()
                    };
                    dirty.push(Job {
                        damage: Upload::all(),
                        previous: if ready { previous } else { Vec::new() },
                        stack,
                        slot,
                    });
                }
                slot
            } else {
                let logical = self.pool.insert(coord, capture());
                let (slot, _) = self.bands.claim(logical, true);
                dirty.push(Job { previous: Vec::new(), damage: Upload::all(), stack, slot });
                slot
            };
            self.grid.set(coord, slot + 1);
        }
        let rows = self.grid.finish(&scene.tiles);
        if let Some(at) = scene.focus {
            // A clipped or mirrored view is already inverted by the planner.
            // Group near-pointer work into the first resident source batch.
            dirty.sort_by_cached_key(|job| {
                let [x, y] = job.stack.coord.map(|n| (n * EDGE) as f32);
                let dx = (at.x - x).abs();
                let dy = (at.y - y).abs();
                let nearest_x = if at.x < x {
                    dx
                } else {
                    (dx - EDGE as f32).max(0.)
                };
                let nearest_y = if at.y < y {
                    dy
                } else {
                    (dy - EDGE as f32).max(0.)
                };
                (
                    (nearest_x * nearest_x + nearest_y * nearest_y).to_bits(),
                    job.slot,
                )
            });
        } else {
            dirty.sort_unstable_by_key(|j| j.slot);
        }
        Update { rows, dirty }
    }
}

pub(crate) struct SourceCache {
    pool: Pool<usize, Weak<Tile>>,
}

// At most eight complete 128x128 tiles. If a writer touches every
// protected block before submission, at most 1.25 MiB of pigment and
// pressure words can be retained by this batch. Never cache a lease.
const OPENING_BLOCKS: usize = 128;

impl Default for SourceCache {
    fn default() -> Self {
        Self { pool: Pool::new() }
    }
}

fn key(tile: &Arc<Tile>) -> usize {
    Arc::as_ptr(tile) as usize
}

// Scan from both ends and issue at most one contiguous upload. Tile::same_row
// also reads compact history pages without materializing a cold pixel buffer.
fn changed_rows(before: &Tile, after: &Tile) -> std::ops::Range<u32> {
    let differs = |&y: &u32| !before.same_row(after, y as usize);
    let Some(first) = (0..EDGE).find(differs) else { return 0..0 };
    let last = (first+1..EDGE).rfind(differs).unwrap_or(first);
    first..last + 1
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Upload {
    pub rows: Range<u32>,
    pub columns: Range<u32>,
}

impl Upload {
    fn all() -> Self { Self { rows: 0..EDGE, columns: 0..EDGE } }

    fn include(&mut self, other: &Self) {
        if self.rows.is_empty() {
            *self = other.clone();
            return;
        }
        self.rows.start = self.rows.start.min(other.rows.start);
        self.rows.end = self.rows.end.max(other.rows.end);
        self.columns.start = self.columns.start.min(other.columns.start);
        self.columns.end = self.columns.end.max(other.columns.end);
    }

    // The last valid document pixel may repeat across the remainder of
    // an edge tile. Cover that padding too, then round out to whole blocks.
    pub fn region(&self, coord: Coord, size: Coord, block: u32) -> (u32, u64) {
        let axis = |r: &Range<u32>, i: usize| {
            let valid = size[i].saturating_sub(coord[i] * EDGE);
            let end = if r.end >= valid { EDGE } else { r.end };
            (r.start / block, end.div_ceil(block))
        };
        let (x, right) = axis(&self.columns, 0);
        let (y, bottom) = axis(&self.rows, 1);
        let packed = x | (y << 8) | (right << 16) | (bottom << 24);
        let samples = (right - x) * (bottom - y) * block * block;
        (packed, u64::from(samples))
    }

    // A broad dab often spans the tile near its middle. Probe there first,
    // then check every remaining row until the width is provably full.
    // When one edge is known, decode only the opposite margin.
    fn changes(old: &Tile, next: &Tile) -> Option<Self> {
        let rows = changed_rows(old, next);
        if rows.is_empty() { return None; }
        let probe = rows.start + (rows.end - rows.start) / 2;
        let mut a = [[0; 4]; EDGE as usize];
        let mut b = [[0; 4]; EDGE as usize];
        let side = EDGE as usize;
        let (mut first, mut end) = (side, 0);
        for y in std::iter::once(probe).chain(rows.start..probe).chain(probe + 1..rows.end) {
            let lo = if first == 0 { end } else { 0 };
            let hi = if end == side { first } else { side };
            let at = y as usize * side + lo;
            let p = old.scan(at, &mut a[..hi - lo]);
            let q = next.scan(at, &mut b[..hi - lo]);
            if p == q { continue; }
            // The left search runs only when lo == 0. The right search
            // uses offsets within the potentially shortened row.
            if let Some(i) = (0..first).find(|&x| p[x] != q[x]) { first = i; }
            if let Some(i) = (end - lo..p.len()).rfind(|&x| p[x] != q[x]) { end = lo + i + 1; }
            if first == 0 && end == side { break; }
        }
        debug_assert!(first < end);
        Some(Self { rows, columns: first as u32..end as u32 })
    }
}

impl SourceCache {
    pub fn prepare(&mut self, jobs: &mut [Job<'_>], capacity: u32, mut upload: impl FnMut(u32, &Tile, Upload)) -> Vec<Option<Arc<Tile>>> {
        // Resolve only this dirty batch, after output residency checks.
        // A scaled-down view can cover many times the CPU mask cache.
        let soft:Vec<_> = jobs.iter().flat_map(|job| job.stack.leaves.iter()
            .filter_map(move |leaf| leaf.soft.as_ref().map(|m|m.resolve(job.stack.coord)))).collect();
        // Unique allocation keys allow a mask or duplicated layer to point
        // at a resident colour plane without another upload.
        let mut unique = HashMap::new();
        for job in jobs.iter() {
            for leaf in &job.stack.leaves {
                if leaf.inline { continue; }
                if let Some(table) = &leaf.channels {
                    for page in table.iter() {
                        unique.insert(key(page), page);
                    }
                }
                if let Some(color) = &leaf.color {
                    unique.insert(key(color), color);
                }
                if let Some(mask) = &leaf.mask {
                    unique.insert(key(mask), mask);
                }
                if let Some(mask) = &leaf.vector {
                    unique.insert(key(mask), mask);
                }
            }
        }
        for tile in soft.iter().flatten() { unique.insert(key(tile),tile); }
        // Upload callbacks may race the next stroke packet. Keep a
        // bounded set of live blocks for this call only. The ordinary
        // path does a single advisory atomic read for the entire batch.
        let opening = Tile::any_opening();
        let mut leases = Vec::new();
        if opening && leases.try_reserve_exact(OPENING_BLOCKS).is_ok() {
            for (&id, tile) in &unique {
                if capacity < self.pool.allocated || !self.pool.entries.contains_key(&id) {
                    tile.lease_opening(&mut leases, OPENING_BLOCKS);
                    if leases.len() == OPENING_BLOCKS { break; }
                }
            }
        }
        // Only retire a slot if no colour, mask, vector or LUT in this
        // batch still uses it. An index is just a hint: use the actual
        // resident page for the exact comparison even after layer reorder.
        if capacity >= self.pool.allocated {
            for job in jobs {
                let mut changed = Upload { rows: 0..0, columns: 0..0 };
                let mut exact = !job.previous.is_empty() && job.stack.leaves.len() == job.previous.len();
                for (leaf, prior) in job.stack.leaves.iter().zip(&job.previous) {
                    exact &= prior.same_operations(leaf);
                    if leaf.inline {
                        exact &= prior.matches(leaf);
                        continue;
                    }
                    for (next, old) in [(&leaf.color, &prior.color), (&leaf.mask, &prior.mask),
                                        (&leaf.vector, &prior.vector)] {
                        let (Some(next), Some(old)) = (next, old) else {
                            exact &= next.is_none() && old.is_none();
                            continue;
                        };
                        let id = key(next);
                        let prior_id = old.as_ptr() as usize;
                        if id == prior_id { continue; }
                        if self.pool.entries.contains_key(&id) || unique.contains_key(&prior_id) {
                            // A duplicate layer or a second output can still own
                            // either page. Never reuse an unrelated upload area.
                            exact &= next.matches_storage(old);
                            continue;
                        }
                        let Some(prior) = self.pool.entries.get(&prior_id) else {
                            exact &= next.matches_storage(old);
                            continue;
                        };
                        // Idle packing can release the old allocation before
                        // another layer dirties this output. Its weak identity
                        // still proves the resident texels are exact.
                        if !next.matches_storage(&prior.value) {
                            let Some(before) = prior.value.upgrade() else {
                                exact = false;
                                continue;
                            };
                            // Only a replaceable, unshared resident slot
                            // reaches this point. A complete new upload
                            // covers every channel and widens output
                            // damage to the entire tile, even on an edge.
                            let area = if opening && before.expired_opening() {
                                Some(Upload::all())
                            } else {
                                Upload::changes(&before, next)
                            };
                            if let Some(rect) = area {
                                changed.include(&rect);
                                upload(prior.slot, next, rect);
                            }
                        }
                        let mut entry = self.pool.entries.remove(&prior_id).unwrap();
                        entry.value = Arc::downgrade(next);
                        self.pool.entries.insert(id, entry);
                    }
                }
                if exact && !changed.rows.is_empty() { job.damage = changed; }
            }
        }
        self.pool.reserve(capacity, unique.keys().copied());
        for (id, plane) in unique {
            if !self.pool.entries.contains_key(&id) {
                let slot = self.pool.insert(id, Arc::downgrade(plane));
                upload(slot, plane, Upload::all());
            }
        }
        soft
    }

    pub fn slot(&self, tile: &Arc<Tile>) -> u32 {
        self.pool.entries[&key(tile)].slot
    }
}

#[cfg(test)]
mod tests {
    mod columns;
    mod levels;
    mod replay;

    use super::*;
    use egui::{Pos2, Rect, pos2};
    use mousedraw_canvas::{Depth, Document};

    fn view(d: &Document) -> Scene {
        let bounds = [Pos2::ZERO, pos2(256., 0.), pos2(256., 128.), pos2(0., 128.)];
        Scene::plan(d, bounds, Rect::EVERYTHING, 1., false)
            .unwrap()
            .unwrap()
    }

    fn opening(cols: u32) -> (mousedraw_canvas::Editor, Document) {
        use mousedraw_canvas::{Brush, Editor, InkPoint, StrokeSpec, Tool};
        use mousedraw_ink::{Paper, Texture};
        let mut editor = Editor::new(Document::new(cols * EDGE, EDGE, Depth::Sixteen).unwrap());
        let brush = Brush {
            size: 2048., flow: 0.52, opacity: 0.76, stabilization: 0., pressure_size: false,
            tip: Texture::colored(17, 19, (0..17 * 19).map(|i: u16| {
                let c = i.wrapping_mul(2071);
                [c, !c, c.rotate_left(7), 47291]
            }).collect()),
            texture: Texture::new(31, 27, vec![35121; 31 * 27]),
            paper: Some(Paper { depth: 0.45, stretch: 1.1 }),
            texture_strength: 0.55,
            ..Brush::studio_default(Tool::Brush)
        };
        assert!(editor.begin(StrokeSpec { brush, tool: Tool::Brush, color: [65535; 4], seed: 18 }));
        editor.pack_large_on_release();
        editor.enable_opening_replay();
        assert!(editor.try_push_batch_into(
            &[InkPoint::new(cols as f32 * 64., 64., 0.81, 0)], &mut Vec::new()));
        let held = editor.doc().clone();
        assert_eq!(held.current_plane().len(), cols as usize);
        assert!(Tile::any_opening());
        (editor, held)
    }

    #[test]
    fn upload_leases_hold_only_bounded_fresh_registers_and_end_with_the_batch() {
        let (mut editor, held) = opening(10);
        let before = held.current_plane().tile([0, 0]).unwrap();
        let mut pins = Vec::new();
        // A missing reservation is a fully supported path.
        before.lease_opening(&mut pins, OPENING_BLOCKS);
        assert_eq!((pins.capacity(), pins.len()), (0, 0));
        pins.try_reserve_exact(16).unwrap();
        before.lease_opening(&mut pins, 3);
        assert_eq!(pins.len(), 3);
        pins.clear();
        let scene = view(&held);
        let mut raw = SourceCache::default();
        let mut outputs = OutputCache::default();
        let mut update = outputs.update(&scene, 10);
        assert_eq!(update.dirty.len(), 10);
        let mut available = 0;
        let mut retired = 0;
        raw.prepare(&mut update.dirty, 10, |_, page, area| {
            // Dropping all writer buffers inside the first upload is
            // deterministic. The upload never owns a page lock.
            if available + retired == 0 { editor.cancel(); }
            assert_eq!(area, Upload::all());
            if page.expired_opening() { retired += 1; } else { available += 1; }
        });
        assert_eq!((available, retired), (OPENING_BLOCKS / 16, 10 - OPENING_BLOCKS / 16));
        assert!(held.current_plane().iter().all(|(_, tile)| tile.expired_opening()));
        assert!(outputs.update(&scene, 10).dirty.is_empty());
        before.lease_opening(&mut pins, 16);
        assert!(pins.is_empty());
    }

    #[test]
    fn expired_opening_replacement_uploads_complete_words_without_stealing_a_duplicate() {
        for duplicate in [false, true] {
            let (mut editor, held) = opening(2);
            let previous = held.current_plane().tile([0, 0]).unwrap();
            let mut words = previous.rectangle(0..EDGE, 0..EDGE, &mut Vec::new()).to_vec();
            let mut raw = SourceCache::default();
            let mut output = OutputCache::default();
            let scene = view(&held);
            raw.prepare(&mut output.update(&scene, 2).dirty, 2, |_, _, _| {});
            let old_slot = raw.slot(previous);
            editor.cancel();
            assert!(previous.expired_opening());
            words[(17 * EDGE + 73) as usize] = [777, 331, 4421, 0];
            let next = Arc::new(Tile::from_pixels(words.clone()).unwrap());
            // Without the early exit a complete old frame would have
            // been recomputed just to discover this single pixel.
            assert_eq!(Upload::changes(previous, &next), Some(Upload {
                rows: 17..18, columns: 73..74,
            }));
            let mut updated = held.clone();
            updated.active_mut().pixels.set([0, 0], Some(next.clone()));
            if duplicate { updated.active_mut().pixels.set([1, 0], Some(previous.clone())); }
            let scene = view(&updated);
            let mut change = output.update(&scene, 2);
            let mut count = 0;
            raw.prepare(&mut change.dirty, 2, |slot, page, area| {
                count += 1;
                assert_eq!(slot == old_slot, !duplicate);
                assert_eq!(area, Upload::all());
                assert!(page.rectangle(area.columns, area.rows, &mut Vec::new()) == &words[..]);
            });
            assert_eq!(count, 1);
            assert!(change.dirty.iter().all(|job| job.damage == Upload::all()));
            if duplicate {
                assert_eq!(raw.slot(previous), old_slot);
                assert_ne!(raw.slot(&next), old_slot);
            } else {
                assert_eq!(raw.slot(&next), old_slot);
            }
            assert!(output.update(&scene, 2).dirty.is_empty());

            // The unrelated old stamp is still alive. A normal raw
            // page must continue using a single exact partial upload.
            let mut ordinary = updated.clone();
            ordinary.active_mut().pixels.row_mut(43, 61, 2 * EDGE)[0] = [341, 57, 971, 0];
            let scene = view(&ordinary);
            let mut changed = output.update(&scene, 2);
            let one = Upload { rows: 61..62, columns: 43..44 };
            let mut patches = 0;
            raw.prepare(&mut changed.dirty, 2, |_, _, area| {
                patches += 1;
                assert_eq!(area, one);
            });
            assert_eq!(patches, 1);
            assert_eq!(changed.dirty[0].damage, one);
        }
    }

    #[test]
    fn retained_tap_owns_real_registers_and_does_not_consume_an_upload_lease() {
        let (mut editor, held) = opening(1);
        let tile = held.current_plane().tile([0, 0]).unwrap();
        let mut pins = Vec::with_capacity(16);
        tile.lease_opening(&mut pins, 16);
        assert_eq!(pins.len(), 16);
        pins.clear();
        let expected = tile.rectangle(0..EDGE, 0..EDGE, &mut Vec::new()).to_vec();
        assert!(editor.end_at(mousedraw_canvas::InkPoint::new(64., 64., 0., 4167)));
        assert!(!tile.expired_opening());
        tile.lease_opening(&mut pins, 16);
        assert!(pins.is_empty());
        assert!(tile.rectangle(0..EDGE, 0..EDGE, &mut Vec::new()) == &expected[..]);
        assert!(editor.undo());
        assert!(editor.redo());
        let next = editor.doc().current_plane().tile([0, 0]).unwrap();
        assert!(next.rectangle(0..EDGE, 0..EDGE, &mut Vec::new()) == &expected[..]);
    }

    #[test]
    fn covered_edits_do_not_rebuild_outputs_until_a_pixel_is_revealed() {
        let mut doc = Document::new(256, 128, Depth::Sixteen).unwrap();
        doc.active_mut().pixels.row_mut(51, 41, 256)[0] = [65535; 4];
        let mut cover = mousedraw_canvas::Layer::empty(2, "盖色");
        let tile = Tile::from_pixels(vec![[7,11,101,65535]; mousedraw_canvas::PIXELS]).unwrap();
        cover.pixels.set([0,0], Some(Arc::new(tile)));
        doc.layers.push(cover);
        let mut cache = OutputCache::default();
        let s = view(&doc);
        assert_eq!(s.tiles[0].leaves.len(), 1);
        assert_eq!(cache.update(&s, 2).dirty.len(), 1);
        doc.active_mut().pixels.row_mut(51, 41, 256)[0][0] = 12;
        assert!(cache.update(&view(&doc), 2).dirty.is_empty());
        let before = doc.clone();
        doc.layers[1].pixels.row_mut(51, 41, 256)[0][3] = 65534;
        let s = view(&doc);
        assert_eq!(s.tiles[0].leaves.len(), 2);
        assert_eq!(cache.update(&s, 2).dirty.len(), 1);
        for setting in 0..6 {
            let mut d = before.clone();
            let l = &mut d.layers[1];
            match setting {
                0 => l.opacity = 65534,
                1 => l.fill_opacity = 65534,
                2 => l.blend = mousedraw_canvas::Blend::Multiply,
                3 => l.clip = true,
                4 => {
                    l.mask = Some(Default::default());
                    l.mask_default = 65534;
                    l.mask_density = u16::MAX;
                }
                _ => l.visible = false,
            }
            assert_eq!(view(&d).tiles[0].leaves.len(), if setting == 5 { 1 } else { 2 });
        }
    }

    #[test]
    fn sparse_grid_matches_a_fresh_map_after_panning_eviction_and_resize() {
        let mut cache = OutputCache::default();
        let mut d = Document::new(65536, 65536, Depth::Sixteen).unwrap();
        d.active_mut().pixels.row_mut(0, 0, 65536)[0] = [65535; 4];
        let tile = d.active_layer().pixels.tile([0, 0]).unwrap().clone();
        let mut previous = Vec::new();
        let mut size = [0; 2];
        for i in 0..96u32 {
            if i == 64 { d = Document::new(777, 1611, Depth::Sixteen).unwrap(); }
            if i == 80 { d = Document::new(1611, 777, Depth::Sixteen).unwrap(); }
            let [w, h] = d.dimensions().map(|n| n.div_ceil(EDGE));
            d.active_mut().pixels = Default::default();
            for j in 0..=i%17 {
                let key = [(j * 23 + i) % w, (j * 107 + 9 * i) % h];
                d.active_mut().pixels.set(key, Some(tile.clone()));
            }
            let mut s = view(&d);
            if i % 9 == 8 { s.tiles.clear(); }
            let update = cache.update(&s, 17 + i%3);
            let mut fresh = vec![0; (w*h) as usize];
            for stack in &s.tiles {
                let [x, y] = stack.coord;
                fresh[(y*w+x) as usize] = cache.pool.entries[&stack.coord].slot + 1;
            }
            assert_eq!(cache.grid.cells, fresh);
            if size != [w, h] {
                assert_eq!(update.rows, 0..h);
            } else {
                for y in 0..h {
                    if !update.rows.contains(&y) {
                        let r = (w*y) as usize..(w*(y+1)) as usize;
                        assert_eq!(previous[r.clone()], fresh[r]);
                    }
                }
            }
            size = [w, h];
            previous = fresh;
            let addr = cache.grid.cells.as_ptr();
            let warm = cache.update(&s, 17 + i%3);
            assert!(warm.rows.is_empty() && warm.dirty.is_empty());
            assert_eq!(addr, cache.grid.cells.as_ptr());
        }
    }

    #[test]
    fn replacing_a_tile_invalidates_one_output_and_reuses_its_neighbour() {
        let mut d = Document::new(256, 128, Depth::Sixteen).unwrap();
        for x in [127, 128] {
            d.active_mut().pixels.row_mut(x, 0, 256)[0] = [1; 4];
        }
        let mut output = OutputCache::default();
        let mut source = SourceCache::default();
        let mut uploads = 0;
        {
            let scene = view(&d);
            let mut first = output.update(&scene, 2);
            assert_eq!(first.dirty.len(), 2);
            source.prepare(&mut first.dirty, 2, |_, _, _| uploads += 1);
            assert!(output.update(&scene, 2).dirty.is_empty());
        }
        d.active_mut().pixels.row_mut(128, 0, 256)[0] = [2; 4];
        {
            let scene = view(&d);
            let mut update = output.update(&scene, 2);
            assert_eq!(update.dirty.len(), 1);
            assert_eq!(update.dirty[0].stack.coord, [1, 0]);
            source.prepare(&mut update.dirty, 2, |_, _, _| uploads += 1);
            assert_eq!(uploads, 3);
        }
        d.active_mut().opacity = 30000;
        let scene = view(&d);
        let mut update = output.update(&scene, 2);
        assert_eq!(update.dirty.len(), 2);
        // The two-slot source cache may have evicted either previous source.
        source.prepare(&mut update.dirty, 2, |_, _, _| uploads += 1);
        assert!(uploads <= 4);
    }

    #[test]
    fn idle_compression_preserves_resident_outputs_until_the_first_real_edit() {
        use mousedraw_canvas::{Editor, history::standby::Cursor};
        let mut doc = Document::new(16 * EDGE, EDGE, Depth::Sixteen).unwrap();
        for col in 0..16 {
            doc.active_mut().pixels.row_mut(col * EDGE, 7, 16 * EDGE)[0] =
                [713, 318, col as u16, 37371];
        }
        let mut editor = Editor::new(doc);
        let mut raw = SourceCache::default();
        let mut output = OutputCache::default();
        let mut refresh = |doc: &Document| {
            let scene = view(doc);
            let mut changed = output.update(&scene, 16);
            let mut uploads = 0;
            raw.prepare(&mut changed.dirty, 16, |_, _, _| uploads += 1);
            (changed.dirty.len(), uploads)
        };
        assert_eq!(refresh(editor.doc()), (16, 16));
        let mut scan = Cursor::default();
        scan.restart(true);
        let ready = scan.next(&editor).unwrap().run(|| Ok(())).unwrap();
        assert!(scan.adopt(&mut editor, ready) > 0);
        assert_eq!(refresh(editor.doc()), (0, 0));
        let mut updated = editor.doc().clone();
        updated.active_mut().opacity = 20173;
        assert_eq!(refresh(&updated), (16, 0));
        updated.active_mut().pixels.row_mut(0, 7, 16 * EDGE)[0] = [713, 318, 91, 0];
        assert_eq!(refresh(&updated), (1, 1));
    }

    #[test]
    fn resident_slot_update_is_lossless_across_undo_and_duplicate_planes() {
        for depth in [Depth::Eight, Depth::Sixteen] {
            let mut d = Document::new(256, 128, depth).unwrap();
            let mut source = SourceCache::default();
            let mut output = OutputCache::default();
            let mut sync = |d: &Document, expected: &[std::ops::Range<u32>]| {
                let scene = view(d);
                let mut changes = output.update(&scene, 2);
                let mut sent = Vec::new();
                source.prepare(&mut changes.dirty, 2, |_, _, area| sent.push(area.rows));
                assert_eq!(sent, expected);
                for stack in &scene.tiles {
                    for leaf in &stack.leaves {
                        if let Some(page) = &leaf.color { assert!(source.slot(page) < 2); }
                    }
                }
            };
            d.active_mut().pixels.row_mut(0, 0, 256)[0] = [257; 4];
            sync(&d, &[0..EDGE]);
            let original = d.active_layer().pixels.clone();
            d.active_mut().pixels.row_mut(127, 17, 256)[0] = [514; 4];
            d.active_mut().pixels.row_mut(1, 45, 256)[0] = [771; 4];
            sync(&d, &[17..46]);
            let changed = d.active_layer().pixels.clone();
            d.active_mut().pixels = original.clone();
            sync(&d, &[17..46]);
            // An identical copy on write needs no transfer.
            d.active_mut().pixels.row_mut(0, 0, 256)[0] = [257; 4];
            sync(&d, &[]);
            let page = d.active_layer().pixels.tile([0,0]).unwrap().clone();
            d.active_mut().pixels.set([1,0], Some(page.clone()));
            d.active_mut().pixels.row_mut(0, 127, 256)[0] = [1028; 4];
            sync(&d, &[0..EDGE]); // the old slot is needed by the neighbour
            assert_ne!(page.row(127)[0], [1028; 4]);
            drop(changed);
        }
    }

    #[test]
    fn damage_rounds_out_at_the_last_padded_pixel_and_conservatively_handles_expired_sources() {
        let a = Upload { rows: 29..30, columns: 73..74 };
        assert_eq!(a.region([1, 0], [202, 30], 8).1, (16 - 9) * (16 - 3) * 64);
        assert_eq!(a.region([1, 0], [203, 31], 8).1, 64);
        assert_eq!(a.region([1, 0], [203, 31], 1).1, 1);
        let mut doc = Document::new(128, 128, Depth::Sixteen).unwrap();
        let mut out = OutputCache::default();
        let mut raw = SourceCache::default();
        let mut update = |d: &Document| {
            let s = view(d);
            let mut pending = out.update(&s, 1);
            raw.prepare(&mut pending.dirty, 3, |_, _, _| {});
            assert_eq!(pending.dirty.len(), 1);
            pending.dirty.remove(0).damage
        };
        doc.active_mut().pixels.row_mut(1, 10, 128)[0] = [300; 4];
        assert_eq!(update(&doc), Upload::all());
        let held = doc.clone();
        doc.active_mut().pixels.row_mut(73, 29, 128)[0] = [999; 4];
        assert_eq!(update(&doc), a);
        drop(held);
        doc.active_mut().pixels.row_mut(7, 44, 128)[0] = [42; 4];
        assert_eq!(update(&doc), Upload::all());
        let held = doc.clone();
        doc.active_mut().pixels.row_mut(77, 12, 128)[0] = [4; 4];
        doc.active_mut().opacity = 53201;
        assert_eq!(update(&doc), Upload::all());
        drop(held);
    }

    #[test]
    fn exact_upload_bounds_include_hidden_channels_and_non_monotonic_edits() {
        let a = Tile::from_pixels(vec![[0; 4]; (EDGE * EDGE) as usize]).unwrap();
        let b = a.compact_for_memory().unwrap();
        assert_eq!(Upload::changes(&a, &b), None);
        let mut c = vec![[0; 4]; (EDGE * EDGE) as usize];
        for (x, y) in [(57, 120), (119, 123), (1, 124), (38, 127)] {
            c[y * EDGE as usize + x] = [0, 1, 2, 0];
        }
        let next = Tile::from_pixels(c).unwrap().compact_for_memory().unwrap();
        let expected = Upload { rows: 120..128, columns: 1..120 };
        assert_eq!(Upload::changes(&b, &next), Some(expected.clone()));
        assert_eq!(Upload::changes(&next, &a), Some(expected));
    }

    #[test]
    fn feather_is_deferred_and_only_raw_neighbors_invalidate_retained_outputs() {
        use mousedraw_canvas::{Tiles, feather};
        let mut d=Document::new(20*EDGE,9*EDGE,Depth::Sixteen).unwrap();
        let l=d.active_mut();
        l.pixels.row_mut(0,0,20*EDGE)[0]=[65535;4];
        let page=l.pixels.tile([0,0]).unwrap().clone();
        let mut mask=Tiles::default();
        for y in 0..9 {
            for x in 0..20 {
                l.pixels.set([x,y],Some(page.clone()));
                mask.set([x,y],Some(page.clone()));
            }
        }
        l.mask=Some(mask);
        l.set_mask_feather(2.25).unwrap();
        let mut cache=OutputCache::default();
        {
            let s=view(&d);
            let mut update=cache.update(&s,180);
            assert_eq!(update.dirty.len(),180);
            assert!(update.dirty.iter().all(|j| {
                let leaf=&j.stack.leaves[0];
                leaf.soft.is_some() && leaf.mask.is_none()
            }));
            let mut raw=SourceCache::default();
            let mut uploaded=0;
            let resolved=raw.prepare(&mut update.dirty[..2],4,|_,_,_|uploaded+=1);
            assert_eq!(resolved.len(),2);
            assert!(resolved.iter().any(Option::is_some));
            assert!(uploaded<=3);
        }
        feather::trim();
        assert!(cache.update(&view(&d),180).dirty.is_empty());
        // New allocation with the same initial raw map. A single actual edit
        // must refresh every possible neighbor including sparse boundaries.
        let original=d.clone();
        d.active_mut().mask.as_mut().unwrap().row_mut(7*EDGE,4*EDGE,20*EDGE)[0][3]=0;
        let s=view(&d);
        let update=cache.update(&s,180);
        assert_eq!(update.dirty.len(),9);
        for j in update.dirty {
            let [x,y]=j.stack.coord;
            assert!(x.abs_diff(7)<=1 && y.abs_diff(4)<=1);
        }
        assert_eq!(cache.update(&view(&original),180).dirty.len(),9);
        d=original;
        d.active_mut().set_mask_feather(5.25).unwrap();
        assert_eq!(cache.update(&view(&d),180).dirty.len(),180);
        d.active_mut().mask_enabled=false;
        assert_eq!(cache.update(&view(&d),180).dirty.len(),180);
        assert!(cache.update(&view(&d),180).dirty.is_empty());
    }

    #[test]
    fn distant_zoom_does_not_materialize_millions_of_spare_addresses(){
        let mut pool=Pool::new();
        pool.reserve(512*512*64,[3,7].into_iter());
        assert_eq!(pool.free.capacity(),0);
        assert_eq!(pool.insert(3,()),0);
        assert_eq!(pool.insert(7,()),1);
        pool.reserve(3,[7,8,9].into_iter());
        pool.insert(8,());
        pool.insert(9,());
        assert_eq!(pool.entries[&7].slot,1);
        assert_eq!(pool.allocated,3);
        assert!(!pool.entries.contains_key(&3));
        pool.reserve(1,[8].into_iter());
        assert!(pool.entries.is_empty());
        assert_eq!(pool.insert(8,()),0);
    }

    #[test]
    fn eviction_protects_every_requested_slot_before_replacing_others() {
        let mut p = Pool::new();
        p.reserve(3, [1, 2, 3].into_iter());
        for i in 1..=3 {
            p.insert(i, i);
        }
        let keep = p.entries[&1].slot;
        p.reserve(3, [4, 5, 1].into_iter());
        p.insert(4, 4);
        p.insert(5, 5);
        assert_eq!(p.entries[&1].slot, keep);
        assert_eq!(p.entries.len(), 3);
    }
}

#[cfg(all(test, not(debug_assertions)))]
mod measurement;
