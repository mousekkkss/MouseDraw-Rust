//! Compare the original stack-wide matte rule with sibling-local replay.
//! The switch and counters are private to the thread doing the composition.
use super::*;
use crate::{Depth, Tile, Tiles};
use std::{cell::Cell, sync::Arc};

const GROUP: LayerId = 2;
const KEY: Coord = [14, 15];
const BACK: Color = [1987, 57931, 8173, 43912];

#[derive(Clone, Copy, Default)]
struct Trace {
    legacy: bool,
    full: usize,
    group: usize,
}

thread_local! {
    static TRACE: Cell<Option<Trace>> = const { Cell::new(None) };
}

pub(super) fn legacy() -> bool { TRACE.get().is_some_and(|s| s.legacy) }

pub(super) fn record(parent: Option<LayerId>) {
    if let Some(mut s) = TRACE.get() {
        s.full += 1;
        s.group += usize::from(parent == Some(GROUP));
        TRACE.set(Some(s));
    }
}

fn observe<T>(legacy: bool, f: impl FnOnce() -> T) -> (T, Trace) {
    struct Reset(Option<Trace>);
    impl Drop for Reset {
        fn drop(&mut self) { TRACE.set(self.0); }
    }
    let _reset = Reset(TRACE.replace(Some(Trace { legacy, ..Trace::default() })));
    (f(), TRACE.get().unwrap())
}

fn page(pixel: impl Fn(usize) -> Color) -> Arc<Tile> {
    Arc::new(Tile::from_pixels((0..PIXELS).map(pixel).collect()).unwrap())
}

fn varying() -> Arc<Tile> {
    page(|i| {
        let v = (i as u16).wrapping_mul(17573);
        let alpha = [0, 1, 32767, 32768, 65534, 65535, v, !v][i % 8];
        [!v, v.rotate_right(7), v, alpha]
    })
}

// Children deliberately intervene between the group and its next sibling
// in the flat layer directory. The backdrop has alpha where the child does not.
fn stack(child: Arc<Tile>) -> Document {
    let mut doc = Document::new(4096, 4096, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.set(KEY, Some(page(|_| BACK)));
    let mut group = Layer::empty(GROUP, "pass");
    group.group = true;
    group.passthrough = true;
    let mut pigment = Layer::empty(3, "pigment");
    pigment.parent = Some(GROUP);
    pigment.pixels.set(KEY, Some(child));
    let mut base = Layer::empty(4, "base");
    base.pixels.set(KEY, Some(page(|i| [21, 1547, 40741, (i as u16).wrapping_mul(4123)])));
    let mut clip = Layer::empty(5, "clip");
    clip.clip = true;
    clip.pixels.set(KEY, Some(page(|_| [63121, 2, 3131, 54817])));
    doc.layers.extend([group, pigment, base, clip]);
    doc
}

fn compare(doc: &Document, full: [usize; 2], group: [usize; 2]) -> Vec<Color> {
    doc.validate().unwrap();
    let (old, before) = observe(true, || flatten_tile(doc, KEY, false));
    let (new, after) = observe(false, || flatten_tile(doc, KEY, false));
    assert_eq!([before.full, after.full], full);
    assert_eq!([before.group, after.group], group);
    assert_eq!(old, new);
    let [x, y] = KEY.map(|v| v * EDGE);
    for (start, row, len) in [(0, 0, 128), (29, 61, 15), (37, 127, 34)] {
        let offset = (row * EDGE + start) as usize;
        let mut span = vec![CLEAR; len];
        sample_span(doc, x + start, y + row, false, &mut span);
        assert_eq!(span, old[offset..offset + len]);
        assert_eq!(sample(doc, x + start, y + row, false), old[offset]);
    }
    new
}

#[test]
fn unrelated_clips_do_not_replay_the_group() {
    let mut doc = stack(varying());
    compare(&doc, [3, 2], [2, 1]);
    // A masked group still needs the backdrop and interpolation, not a matte.
    let mut mask = Tiles::default();
    mask.set(KEY, Some(varying()));
    doc.layers[1].mask = Some(mask);
    doc.layers[1].mask_density = 53841;
    doc.layers[1].opacity = 37547;
    compare(&doc, [3, 2], [2, 1]);
    let mut adjustment = doc.clone();
    crate::effect::set_adjustment(&mut adjustment.layers[3],
        &mousedraw_tone::Adjustment::new(83, [0; 3], [255; 3]).unwrap()).unwrap();
    compare(&adjustment, [3, 2], [2, 1]);
    // The only clip is now below the folder.
    let clip = doc.layers.pop().unwrap();
    doc.layers.insert(1, clip);
    compare(&doc, [3, 2], [2, 1]);
}

#[test]
fn invisible_empty_and_zero_weight_siblings_reset_the_base() {
    let doc = stack(varying());
    let mut without_clip = doc.clone();
    without_clip.layers.truncate(3);
    let expected = flatten_tile(&without_clip, KEY, false);
    for kind in 0..4 {
        let mut d = doc.clone();
        let base = &mut d.layers[3];
        match kind {
            0 => base.visible = false,
            1 => base.opacity = 0,
            2 => base.pixels = Tiles::default(),
            _ => base.mask = Some(Tiles::default()),
        }
        assert_eq!(compare(&d, [3, 2], [2, 1]), expected);
    }
}

#[test]
fn clips_use_isolated_alpha_even_across_hidden_clips() {
    let mut doc = stack(varying());
    doc.layers[3].clip = true;
    doc.layers[3].visible = false;
    let expected = compare(&doc, [3, 3], [2, 2]);
    assert_eq!(expected[0], BACK);
    doc.layers.remove(3);
    assert_eq!(compare(&doc, [3, 3], [2, 2]), expected);
    doc.layers[1].mask = Some(Tiles::default());
    doc.layers[1].mask_default = 38097;
    assert_ne!(compare(&doc, [3, 3], [2, 2]), expected);
    // A clipped pass-through folder consumes the lower base itself.
    doc.layers[1].mask = None;
    doc.layers[1].clip = true;
    assert_ne!(compare(&doc, [2, 2], [1, 1])[0], BACK);
}

#[test]
fn nested_groups_only_share_mattes_that_their_own_siblings_need() {
    let mut doc = stack(varying());
    let mut inner = Layer::empty(6, "inner");
    inner.group = true;
    inner.passthrough = true;
    inner.parent = Some(GROUP);
    doc.layers[2].parent = Some(inner.id);
    doc.layers[3].parent = Some(GROUP);
    doc.layers[4].parent = Some(GROUP);
    doc.layers.insert(2, inner);
    let mut outer_clip = doc.layers[5].clone();
    outer_clip.id = 7;
    outer_clip.parent = None;
    doc.layers.push(outer_clip);
    // Twice through the outer group. Previously the inner matte was cached
    // on the first visit, even though the next child provided its own base.
    compare(&doc, [6, 5], [2, 2]);
    doc.layers[4].clip = true;
    compare(&doc, [6, 6], [2, 2]);
}

// Same 4096 px textured RGB motion as live_footprint's fixed, budgeted
// packets. Retain just the third frame's central tile after dropping the
// writer. A materialized tile would not measure repeated stamp decoding.
fn held_prefix() -> (Arc<Tile>, usize) {
    use crate::{Brush, Editor, InkPoint, StrokeSpec, Tool};
    use mousedraw_ink::{Paper, Texture};
    let tip = (0..65 * 39).map(|i: u16| {
        let v = i.wrapping_mul(5021);
        [!v, v.rotate_left(3), v, v.rotate_left(11)]
    }).collect();
    let brush = Brush {
        size: 4096., opacity: 0.79, flow: 0.58, hardness: 0.58,
        stabilization: 0., angle: 0.43, ratio: 0.82, spacing: 0.085, minimum_size: 0.41,
        tip: Texture::colored(65, 39, tip),
        texture: Texture::new(67, 59, (0..67 * 59)
            .map(|i: u16| i.wrapping_mul(35023)).collect()),
        texture_angle: 0.39, texture_strength: 0.81, texture_scale: 1.31,
        paper: Some(Paper { depth: 0.71, stretch: 1.25 }),
        ..Brush::studio_default(Tool::Brush)
    };
    let mut ed = Editor::new(Document::new(4096, 4096, Depth::Sixteen).unwrap());
    assert!(ed.begin(StrokeSpec {
        brush, tool: Tool::Brush, color: [65535, 2, 23123, 65283], seed: 9123,
    }));
    ed.pack_large_on_release();
    ed.enable_budgeted_opening();
    let path: [InkPoint; 11] = std::array::from_fn(|i| {
        let x = if i < 7 { i } else { 12 - i };
        InkPoint::new(1466.8 + x as f32 * 134., 1836.6 + i as f32 * 21.7,
            0.74, i as u64 * 4167)
    });
    let mut dabs = Vec::new();
    for packet in [&path[..1], &path[1..6], &path[6..]] {
        assert!(ed.try_push_batch_into(packet, &mut dabs));
        assert!(!ed.stroke_refused());
    }
    let held = ed.doc().current_plane().tile(KEY).unwrap().clone();
    drop(ed);
    assert!((3..=6).contains(&dabs.len()), "dabs={}", dabs.len());
    assert!(held.expired_opening(), "expected a deferred RGB prefix");
    (held, dabs.len())
}

#[test]
#[ignore = "paired release timing of a held 4096 px RGB prefix and its clipping siblings"]
fn held_rgb_clip_replay() {
    use std::{hash::{DefaultHasher, Hash, Hasher}, time::Instant};
    let (tile, dabs) = held_prefix();
    let mut doc = stack(tile.clone());
    let bytes = tile.buffer_bytes();
    for (case, full, group) in [
        ("other_base", [3, 2], [2, 1]),
        ("direct_clip", [3, 3], [2, 2]),
    ] {
        if case == "direct_clip" { doc.layers.remove(3); }
        let oracle = compare(&doc, full, group);
        let mut hash = DefaultHasher::new();
        oracle.hash(&mut hash);
        let digest = hash.finish();
        let mut ns = [Vec::new(), Vec::new()];
        // Alternate first position. No setup, hashing, checks, or output
        // destruction is charged to the timed flatten_tile call.
        for cycle in 0..22 {
            for i in [cycle % 2, 1 - cycle % 2] {
                let ((pixels, elapsed), trace) = observe(i == 0, || {
                    let start = Instant::now();
                    let pixels = flatten_tile(&doc, KEY, false);
                    (pixels, start.elapsed().as_nanos())
                });
                assert_eq!(pixels, oracle);
                assert_eq!((trace.full, trace.group), (full[i], group[i]));
                if cycle >= 2 { ns[i].push(elapsed); }
            }
        }
        for (i, times) in ns.iter_mut().enumerate() {
            times.sort_unstable();
            println!("measurement clip_replay case={case} mode={} dabs={dabs} depth=16 pixels={PIXELS} \
                full_renders={} group_renders={} bytes={bytes} digest={digest:016x} \
                n={} p50_ns={} p95_ns={} samples_ns={times:?}",
                ["legacy", "sibling"][i], full[i], group[i], times.len(), times[9], times[18]);
        }
        assert!(tile.expired_opening());
        assert_eq!(tile.buffer_bytes(), bytes);
    }
}
