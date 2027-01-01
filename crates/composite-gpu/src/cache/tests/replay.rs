//! CPU-only cache planning and rectangle staging. Run in release mode
//! with --ignored --exact cache::tests::replay::upload_replay.
//! No adapter, driver transfer, GPU submission or scanout is measured.
//! Keep this driver portable to versions without opening leases.
use super::super::{OutputCache, Scene, SourceCache, Upload};
use egui::{Pos2, Rect, pos2};
use mousedraw_canvas::{
    Brush, CLEAR, Color, Coord, Depth, Document, EDGE, Editor, InkPoint,
    PIXELS, SIDE, StrokeSpec, Tile, Tool,
};
use mousedraw_ink::{Paper, Texture};
use std::{hash::{DefaultHasher, Hasher}, sync::Arc, time::Instant};

const W: u32 = 1792;
const H: u32 = 1391;
const PAGES: u32 = W.div_ceil(EDGE) * H.div_ceil(EDGE);
const FOCUS: Coord = [5, 4];
const NEIGHBOUR: Coord = [6, 4];
const HIDDEN: Color = [57773, 311, 26119, 0];
const AT: usize = 61 * SIDE + 43;

fn document() -> Document {
    let mut doc = Document::new(W, H, Depth::Sixteen).unwrap();
    for y in (8..H).step_by(53) {
        for x in (0..W).step_by(SIDE) {
            let v = ((x + 39 * y) as u16).wrapping_mul(251);
            let row = doc.active_mut().pixels.row_mut(x, y, W);
            for (i, word) in row.iter_mut().enumerate() {
                *word = [v, !v, (i as u16).wrapping_mul(313), [0, 1, 32769, 65535][i % 4]];
            }
        }
    }
    assert_eq!(doc.current_plane().len(), PAGES as usize);
    doc
}

fn specimen(size: u32) -> StrokeSpec {
    let tip = (0..97 * 89).map(|i: u16| {
        let v = i.wrapping_mul(2087);
        let hole = (46..52).contains(&(i % 97)) && (42..48).contains(&(i / 97));
        [v, !v, v.rotate_left(3), if hole { 0 } else { v.max(1) }]
    }).collect();
    let brush = Brush {
        size: size as f32, opacity: 0.76, flow: 0.52, hardness: 0.63,
        stabilization: 0., angle: 0.43, ratio: 0.82, spacing: 0.085, minimum_size: 0.41,
        tip: Texture::colored(97, 89, tip),
        texture: Texture::new(67, 59, (0..67 * 59)
            .map(|i: u16| i.wrapping_mul(35023)).collect()),
        texture_angle: 0.39, texture_strength: 0.81, texture_scale: 1.31,
        paper: Some(Paper { depth: 0.71, stretch: 1.25 }),
        ..Brush::studio_default(Tool::Brush)
    };
    assert!(brush.dynamic_ceiling() && brush.tip.is_some());
    StrokeSpec { brush, tool: Tool::Brush, color: [1611, 23971, 11039, 61787], seed: 157 }
}

fn path() -> [InkPoint; 6] {
    std::array::from_fn(|i| InkPoint::new(
        466.8 + i as f32 * 134., 536.6 + i as f32 * 21.7,
        0.74 + i as f32 * 0.025, i as u64 * 4167,
    ))
}

fn up(point: InkPoint) -> InkPoint {
    InkPoint { pressure: 0., time_us: point.time_us + 4167, ..point }
}

struct Truth {
    down: Document,
    moved: Document,
    lifted: Document,
    tapped: Document,
}

// No worker packets, preview sharing, packing hints or cache code.
fn truth(base: &Document, spec: &StrokeSpec) -> Truth {
    let points = path();
    let mut ed = Editor::new(base.clone());
    assert!(ed.begin(spec.clone()));
    let _ = ed.push(points[0]);
    let down = ed.doc().clone();
    for &point in &points[1..] { let _ = ed.push(point); }
    let moved = ed.doc().clone();
    assert!(ed.end_at(up(points[5])) && !ed.stroke_refused());
    let lifted = ed.doc().clone();
    let mut tap = Editor::new(base.clone());
    assert!(tap.begin(spec.clone()));
    let _ = tap.push(points[0]);
    assert!(tap.end_at(up(points[0])) && !tap.stroke_refused());
    Truth { down, moved, lifted, tapped: tap.doc().clone() }
}

fn writer(base: &Document, spec: &StrokeSpec, replay: bool) -> Editor {
    let mut ed = Editor::new(base.clone());
    assert!(ed.begin(spec.clone()));
    ed.pack_large_on_release();
    if replay { ed.enable_opening_replay(); }
    let mut dabs = Vec::new();
    assert!(ed.try_push_batch_into(&path()[..1], &mut dabs));
    assert_eq!(dabs.len(), 1);
    assert!(!ed.stroke_refused());
    ed
}

fn page(doc: &Document, at: Coord) -> &Arc<Tile> {
    doc.current_plane().tile(at).unwrap()
}

// Avoid promoting the shared old preview while manufacturing a new
// allocation. Edit the reference independently through its normal COW API.
fn pixel_edit(frame: &Document, reference: &Document) -> (Document, Document) {
    let mut words = vec![CLEAR; PIXELS];
    page(frame, FOCUS).copy_pixels(&mut words);
    assert_ne!(words[AT], HIDDEN);
    words[AT] = HIDDEN;
    let mut edited = frame.clone();
    edited.active_mut().pixels.set(FOCUS, Some(Arc::new(Tile::from_pixels(words).unwrap())));
    let mut expected = reference.clone();
    expected.active_mut().pixels.row_mut(FOCUS[0] * EDGE + 43, FOCUS[1] * EDGE + 61, W)[0] = HIDDEN;
    (edited, expected)
}

struct Cache {
    size: u32,
    mode: &'static str,
    output: OutputCache,
    source: SourceCache,
    slots: Vec<Color>,
    staging: Vec<Color>,
    expected: Vec<Color>,
}

impl Cache {
    fn new(size: u32, replay: bool, capacity: u32) -> Self {
        Self {
            size, mode: if replay { "replay" } else { "strong" },
            output: OutputCache::default(), source: SourceCache::default(),
            slots: vec![CLEAR; capacity as usize * PIXELS],
            staging: Vec::with_capacity(PIXELS), expected: vec![CLEAR; PIXELS],
        }
    }

    fn frame(&mut self, phase: &str, frame: &Document, reference: &Document,
             mut interleave: Option<&mut dyn FnMut()>) -> usize {
        let corners = [Pos2::ZERO, pos2(W as f32, 0.), pos2(W as f32, H as f32), pos2(0., H as f32)];
        let racing = interleave.is_some();
        // Four by two complete pages, with room for the texture halo.
        let clip = if racing {
            Rect::from_min_max(pos2(516., 516.), pos2(1020., 764.))
        } else { Rect::EVERYTHING };
        let capacity = (self.slots.len() / PIXELS) as u32;
        let start = Instant::now();
        let scene = Scene::plan(frame, corners, clip, 1., false).unwrap().unwrap();
        let mut changes = self.output.update(&scene, capacity);
        let plan_ns = start.elapsed().as_nanos();
        assert_eq!(scene.tiles.len(), if racing { 8 } else { PAGES as usize });
        let (mut bytes, mut uploads) = (0, 0);
        let (mut stage_ns, mut shadow_ns, mut callback_ns) = (0, 0, 0);
        let start = Instant::now();
        let soft = self.source.prepare(&mut changes.dirty, capacity, |slot, tile, area| {
            let entered = Instant::now();
            // Force a deterministic handoff *after* planning and before
            // the first read. Raster time is excluded from all counters.
            if let Some(advance) = interleave.take() { advance(); }
            let timer = Instant::now();
            let pixels = std::hint::black_box(tile.rectangle(
                area.columns.clone(), area.rows.clone(), &mut self.staging));
            stage_ns += timer.elapsed().as_nanos();
            let copy = Instant::now();
            let width = area.columns.len();
            assert_eq!(pixels.len(), width * area.rows.len());
            let first = slot as usize * PIXELS + area.columns.start as usize;
            for (y, row) in area.rows.zip(pixels.chunks_exact(width)) {
                let i = first + y as usize * SIDE;
                self.slots[i..i + width].copy_from_slice(row);
            }
            shadow_ns += copy.elapsed().as_nanos();
            bytes += std::mem::size_of_val(pixels);
            uploads += 1;
            callback_ns += entered.elapsed().as_nanos();
        });
        let prep_ns = start.elapsed().as_nanos() - callback_ns;
        assert!(soft.is_empty() && interleave.is_none());
        if racing { assert_eq!(uploads, 8); }
        if matches!(phase, "raw_pixel" | "live_pixel" | "restore_live")
            || self.mode == "strong" && matches!(phase, "stale_pixel" | "restore_stale")
        {
            assert_eq!((uploads, bytes), (1, 8));
            assert_eq!(changes.dirty.len(), 1);
            assert_eq!(changes.dirty[0].damage, Upload { rows: 61..62, columns: 43..44 });
        }
        // Slots and native hash-map visitation order differ between
        // runs. Verify all words in logical order, including clean tiles.
        let mut ordered: Vec<_> = scene.tiles.iter().collect();
        ordered.sort_unstable_by_key(|s| s.coord);
        let mut hash = DefaultHasher::new();
        for stack in ordered {
            let [leaf] = stack.leaves.as_slice() else { panic!("expected one source") };
            let slot = self.source.slot(leaf.color.as_ref().unwrap()) as usize;
            let actual = &self.slots[slot * PIXELS..(slot + 1) * PIXELS];
            page(reference, stack.coord).copy_pixels(&mut self.expected);
            if let Some(i) = actual.iter().zip(&self.expected).position(|(a, b)| a != b) {
                panic!("{phase} {:?} index {i}: {:?} != {:?}", stack.coord, actual[i], self.expected[i]);
            }
            hash.write_u32(stack.coord[0]);
            hash.write_u32(stack.coord[1]);
            hash.write(bytemuck::cast_slice(actual));
        }
        println!("replay_cache size={} mode={} phase={phase} prep_ns={prep_ns} stage_ns={stage_ns} shadow_ns={shadow_ns} bytes={bytes} uploads={uploads} dirty={} hash={} plan_ns={plan_ns}",
            self.size, self.mode, changes.dirty.len(), hash.finish());
        bytes
    }
}

fn moving(size: u32, replay: bool, base: &Document, spec: &StrokeSpec, oracle: &Truth) {
    let mut ed = writer(base, spec, replay);
    let first = ed.doc().clone();
    let (edit, expected) = pixel_edit(&first, &oracle.down);
    let mut atlas = Cache::new(size, replay, PAGES + 6);
    atlas.frame("fresh", &first, &oracle.down, None);
    atlas.frame("live_pixel", &edit, &expected, None);
    atlas.frame("restore_live", &first, &oracle.down, None);
    let points = path();
    Cache::new(size, replay, 8).frame("overlap", &first, &oracle.down, Some(&mut || {
        let mut dabs = Vec::new();
        assert!(ed.try_push_batch_into(&points[1..], &mut dabs));
        assert!(!dabs.is_empty() && !ed.stroke_refused());
    }));
    let moved = ed.doc().clone();
    atlas.frame("motion", &moved, &oracle.moved, None);
    assert!(ed.end_at(up(points[5])) && !ed.stroke_refused());
    atlas.frame("lift", ed.doc(), &oracle.lifted, None);
    let (raw, reference) = pixel_edit(ed.doc(), &oracle.lifted);
    atlas.frame("raw_pixel", &raw, &reference, None);
    atlas.frame("held", &first, &oracle.down, None);
    atlas.frame("stale_pixel", &edit, &expected, None);
    atlas.frame("restore_stale", &first, &oracle.down, None);
    // The old color page is also required by a different output.
    // Replacing the first location must not overwrite its resident slot.
    let old = page(&first, FOCUS);
    let old_slot = atlas.source.slot(old);
    let mut duplicate = edit.clone();
    duplicate.active_mut().pixels.set(NEIGHBOUR, Some(old.clone()));
    let mut truth = expected.clone();
    truth.active_mut().pixels.set(NEIGHBOUR, Some(page(&oracle.down, FOCUS).clone()));
    let bytes = atlas.frame("duplicate", &duplicate, &truth, None);
    assert_eq!(bytes, PIXELS * size_of::<Color>());
    assert_eq!(atlas.source.slot(old), old_slot);
    assert_ne!(atlas.source.slot(page(&duplicate, FOCUS)), old_slot);
}

#[test]
#[ignore = "synthetic 16-bit cache preparation and CPU staging, no GPU timing"]
fn upload_replay() {
    let selected = std::env::var("MD_REPLAY_TIP").ok().map(|v| v.parse::<u32>().unwrap());
    assert!(selected.is_none_or(|v| matches!(v, 2048 | 4096)));
    let base = document();
    for size in [2048, 4096] {
        if selected.is_some_and(|v| v != size) { continue; }
        let spec = specimen(size);
        let oracle = truth(&base, &spec);
        for replay in [false, true] {
            moving(size, replay, &base, &spec, &oracle);
            let mut tap = writer(&base, &spec, replay);
            let first = tap.doc().clone();
            let mut cache = Cache::new(size, replay, PAGES + 6);
            cache.frame("tap", &first, &oracle.down, None);
            assert!(tap.end_at(up(path()[0])) && !tap.stroke_refused());
            cache.frame("tap_lift", tap.doc(), &oracle.tapped, None);
            drop(first);
        }
    }
}
