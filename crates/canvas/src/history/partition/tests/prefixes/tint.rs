//! One compact editor and its delayed display. No device or brush files.
//! The scalar oracle and history checks run after the timed packets.
use super::*;
use crate::{EDGE, PIXELS, Tile};
use std::sync::Weak;

mod standard;

fn material(kind: &str) -> StrokeSpec {
    let mut spec = specimen(1024, "paper");
    let b = &mut spec.brush;
    b.stabilization = 0.;
    b.spacing = 0.085;
    b.minimum_size = 0.53;
    b.pressure_opacity = true;
    b.contact = mousedraw_ink::Contact::Fine;
    match kind {
        "round" => b.tip = None,
        "bitmap" => {
            assert!(b.tip.is_some());
            b.angle = 0.43;
            b.ratio = 0.82;
        }
        _ => panic!("unknown tip"),
    }
    assert!(b.paper_enabled() && b.dynamic_ceiling());
    spec
}

fn scene(base: &str, [w, h]: Coord) -> Document {
    let mut d = Document::new(w, h, Depth::Sixteen).unwrap();
    d.paper = None;
    if base == "empty" { return d; }
    assert!(matches!(base, "multi" | "duo"));
    for cy in 0..h.div_ceil(EDGE) {
        for cx in 0..w.div_ceil(EDGE) {
            let mut p = vec![[0; 4]; PIXELS];
            for y in cy * EDGE..h.min((cy + 1) * EDGE) {
                for x in cx * EDGE..w.min((cx + 1) * EDGE) {
                    let n = (x * 31373 + y * 33137) as u16;
                    p[tiles::offset(x, y)] = if base == "duo" {
                        if n & 1024 == 0 { [379, 60000, 1883, 65535] }
                        else { [33567, 17621, 54211, 21403] }
                    } else {
                        [!n, n, n.rotate_right(7), if n % 17 == 0 { 0 } else { n.rotate_left(3) }]
                    };
                }
            }
            let packed = if base == "duo" { Tile::compact_samples(&p, true) } else { None };
            let page = packed.unwrap_or_else(|| Tile::from_pixels(p).unwrap());
            d.active_mut().pixels.set([cx, cy], Some(Arc::new(page)));
        }
    }
    d
}

fn path([w, h]: Coord) -> ([InkPoint; 12], InkPoint) {
    let points = std::array::from_fn(|i| {
        let x = if i <= 6 { i } else { 12 - i };
        let scale = if w < 512 { 42. } else { 134. };
        InkPoint::new(w as f32 / 2. + (x as f32 - 3.) * scale,
            h as f32 / 2. + (i as f32 - 5.) * scale * 0.19,
            0.52 + (i * 7 % 11) as f32 * 0.045, i as u64 * 4167)
    });
    let mut up = points[11];
    up.x -= 59.75;
    up.y += 11.25;
    up.pressure = 0.;
    up.time_us += 4167;
    (points, up)
}

fn start(ed: &mut Editor, spec: StrokeSpec) {
    assert!(ed.begin(spec));
    ed.pack_large_on_release();
    ed.enable_opening_replay();
    let live = ed.live.as_ref().unwrap();
    assert!(live.compact_wide && !live.retry && live.stroke.can_batch_layer());
}

// The old writer declines a single monochrome event. It must consume
// nothing before the regular one-event path draws that very same mark.
fn packet(ed: &mut Editor, points: &[InkPoint], dabs: &mut Vec<Dab>) -> bool {
    dabs.clear();
    if ed.try_push_batch_into(points, dabs) { return true; }
    assert_eq!(points.len(), 1);
    assert!(dabs.is_empty());
    ed.push_into(points[0], dabs);
    false
}

#[track_caller]
fn same(left: &Tiles, right: &Tiles) {
    assert_eq!(left.len(), right.len());
    for (key, tile) in left.iter() {
        assert!(right.tile(key).is_some_and(|other| tile.same_pixels(other)), "tile {key:?}");
    }
}

// Ignore unmodified pages and pages the final plane can legitimately
// reuse. No other displayed page should be pinned by undo or the writer.
fn retired(frames: &[Tiles], base: &Tiles, current: &Tiles) -> Vec<Weak<Tile>> {
    frames.iter().flat_map(Tiles::iter).filter_map(|(key, page)| {
        let retained = |t: &Tiles| t.tile(key).is_some_and(|p| Arc::ptr_eq(p, page));
        (!retained(base) && !retained(current)).then(|| Arc::downgrade(page))
    }).collect()
}

fn history(ed: &mut Editor, base: &Tiles, end: &Tiles) {
    assert!(!ed.stroke_refused() && !ed.drawing());
    assert!(ed.undo() && !ed.can_undo());
    same(ed.doc().current_plane(), base);
    assert!(ed.redo() && !ed.can_redo());
    same(ed.doc().current_plane(), end);
}

#[test]
fn pressure_prefixes_match_ordered_points_through_gaps_and_lift() {
    for kind in ["round", "bitmap"] {
        for base in ["multi", "duo", "empty"] {
            let doc = scene(base, [283, 209]);
            let (points, up) = path(doc.dimensions());
            let mut ed = Editor::new(doc.clone());
            let mut ordinary = Editor::new(doc.clone());
            start(&mut ed, material(kind));
            assert!(ordinary.begin(material(kind)));
            let mut dabs = Vec::new();
            let mut held = Vec::new();
            let mut expected = Vec::new();
            for (i, run) in [&points[..1], &points[1..5], &points[5..9]].into_iter().enumerate() {
                if i == 2 && base == "duo" {
                    ed.start_segment();
                    ordinary.start_segment();
                }
                for &p in run { ordinary.push(p); }
                packet(&mut ed, run, &mut dabs);
                if base == "empty" {
                    // A projected frame would retain the marker and
                    // pressure channels instead of just one A16 plane.
                    assert!(!ed.live.as_ref().unwrap().stroke.needs_projection(true));
                }
                assert!(ed.drawing() && !ed.stroke_refused());
                held.push(ed.doc().current_plane().clone());
                expected.push(ordinary.doc().current_plane().clone());
                for (actual, want) in held.iter().zip(&expected) { same(actual, want); }
                // A legacy reader may promote one live tile. Keep another
                // unpromoted for all subsequent COW and projection checks.
                if i == 1 && base == "multi" {
                    let key = [1, 0];
                    let p = held[i].tile(key).unwrap().pixels();
                    assert!(expected[i].tile(key).unwrap().matches_pixels(p));
                }
            }
            for &p in &points[9..] { ordinary.push(p); }
            assert!(ordinary.end_at(up));
            dabs.clear();
            assert_eq!(ed.try_end_batch_at(&points[9..], up, &mut dabs), Some(true));
            let end = ordinary.doc().current_plane();
            same(ed.doc().current_plane(), end);
            history(&mut ed, doc.current_plane(), end);
            for (actual, want) in held.iter().zip(&expected) { same(actual, want); }
            let old = retired(&held, doc.current_plane(), ed.doc().current_plane());
            assert!(!old.is_empty());
            drop(held);
            assert!(old.iter().all(|w| w.upgrade().is_none()));
        }
    }
}

#[test]
fn cancelled_and_refused_prefixes_preserve_redo_and_release_their_pages() {
    for kind in ["round", "bitmap"] {
        let doc = scene("multi", [251, 179]);
        let (points, up) = path(doc.dimensions());
        let mut ed = Editor::new(doc.clone());
        let mut reference = Editor::new(doc.clone());
        assert!(reference.begin(material(kind)));
        for &p in &points[..5] { reference.push(p); }
        let mut earlier = material(kind);
        earlier.brush.size = 37.;
        earlier.color = [5713, 33849, 119, 65535];
        assert!(ed.begin(earlier));
        ed.push(points[3]);
        assert!(ed.end());
        let prior = ed.doc().current_plane().clone();
        assert!(ed.undo());
        let revision = ed.revision();
        let mut dabs = Vec::new();
        for fault in ["cancel", "motion", "lift"] {
            start(&mut ed, material(kind));
            packet(&mut ed, &points[..5], &mut dabs);
            let held = ed.doc().current_plane().clone();
            same(&held, reference.doc().current_plane());
            if fault == "cancel" {
                ed.cancel();
            } else {
                // Inject the worker's sticky allocation failure locally.
                // This checks transaction recovery, not process OOM.
                ed.memory.refuse();
                if fault == "motion" {
                    packet(&mut ed, &points[5..9], &mut dabs);
                } else {
                    assert!(!ed.end_at(up));
                }
            }
            assert_eq!(ed.stroke_refused(), fault != "cancel");
            assert!(!ed.drawing() && !ed.can_undo() && ed.can_redo());
            assert_eq!(ed.revision(), revision);
            same(ed.doc().current_plane(), doc.current_plane());
            assert!(ed.redo());
            same(ed.doc().current_plane(), &prior);
            assert!(ed.undo());
            same(&held, reference.doc().current_plane());
            let old = retired(std::slice::from_ref(&held), doc.current_plane(), &prior);
            assert!(!old.is_empty());
            drop(held);
            assert!(old.iter().all(|w| w.upgrade().is_none()));
        }
        start(&mut ed, material(kind));
        packet(&mut ed, &points[..5], &mut dabs);
        for &p in &points[5..] { reference.push(p); }
        assert!(reference.end_at(up));
        dabs.clear();
        assert_eq!(ed.try_end_batch_at(&points[5..], up, &mut dabs), Some(true));
        assert!(!ed.can_redo());
        same(ed.doc().current_plane(), reference.doc().current_plane());
        history(&mut ed, doc.current_plane(), reference.doc().current_plane());
    }
}

fn memory() -> (Option<u64>, Option<u64>) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let kib = |key| status.lines().find_map(|s| {
        s.strip_prefix(key)?.split_whitespace().next()?.parse().ok()
    });
    (kib("VmRSS:"), kib("VmHWM:"))
}

// Time CPU gathering alone, with a single reusable upload-sized scratch
// page. Include every straight RGBA word and key in the untimed digest.
fn read(plane: &Tiles, scratch: &mut Vec<Color>) -> (u64, u64) {
    let mut check = DefaultHasher::new();
    let mut elapsed = 0;
    for (key, tile) in plane.iter() {
        let start = Instant::now();
        let words = tile.rectangle(0..EDGE, 0..EDGE, scratch);
        std::hint::black_box(words);
        elapsed += start.elapsed().as_nanos() as u64;
        key.hash(&mut check);
        words.hash(&mut check);
    }
    (check.finish(), elapsed)
}

#[test]
#[ignore = "one synthetic 16-bit single-worker pressure case per fresh process"]
fn held_prefix_cost() {
    let case = std::env::var("MD_TINT_CASE").unwrap();
    let (kind, base) = case.split_once(' ').unwrap();
    let size: u32 = std::env::var("MD_TINT_WIDTH").map_or(1024, |n| n.parse().unwrap());
    let mut brush = material(kind);
    brush.brush.size = size as f32;
    let doc = scene(base, match size {
        1024 => [1667, 1219],
        2048 => [2741, 1953],
        4096 => [4227, 3603],
        _ => panic!("invalid benchmark tip"),
    });
    let (points, up) = path(doc.dimensions());
    let runs = [&points[..1], &points[1..5], &points[5..9], &points[9..]];
    let mut ed = Editor::new(doc.clone());
    start(&mut ed, brush.clone());
    let mut dabs = Vec::new();
    let mut scratch = Vec::with_capacity(PIXELS);
    let mut frames = Vec::with_capacity(4);
    let mut hashes = [0u64; 4];
    let mut writes = [0u64; 4];
    let mut reads = [0u64; 4];
    let mut delayed = [0u64; 4];
    let mut frame_bytes = [0; 4];
    let mut retained = [0; 4];
    let mut rss = [None; 4];
    let mut batched_down = false;
    let original = hash(doc.current_plane());
    let initial = memory().0;
    for (i, run) in runs.into_iter().enumerate() {
        dabs.clear();
        let start = Instant::now();
        if i == 3 {
            assert_eq!(ed.try_end_batch_at(run, up, &mut dabs), Some(true));
        } else {
            let batched = packet(&mut ed, run, &mut dabs);
            if i == 0 { batched_down = batched; }
        }
        writes[i] = start.elapsed().as_nanos() as u64;
        assert!(!ed.stroke_refused());
        let frame = ed.doc().current_plane().clone();
        (hashes[i], reads[i]) = read(&frame, &mut scratch);
        assert_ne!(hashes[i], if i == 0 { original } else { hashes[i - 1] });
        frame_bytes[i] = bytes(std::slice::from_ref(&frame));
        frames.push(frame);
        // Deduplicate outer Arc<Tile> identities. The tile charge includes
        // any shared base or pigment retained inside a display proxy, so
        // keep these conservative bytes separate from process RSS.
        retained[i] = bytes(&frames);
        rss[i] = memory().0;
    }
    for (i, frame) in frames.iter().enumerate() {
        let (digest, ns) = read(frame, &mut scratch);
        assert_eq!(hashes[i], digest);
        delayed[i] = ns;
    }
    let peak = memory().1;
    history(&mut ed, doc.current_plane(), &frames[3]);
    let old = retired(&frames[..3], doc.current_plane(), ed.doc().current_plane());
    assert!(!old.is_empty());
    // Exclude the independent point-by-point oracle from the peak and
    // timings. Compare all words, including hidden RGB, after redo.
    let mut ordinary = Editor::new(doc.clone());
    assert!(ordinary.begin(brush));
    for (i, run) in runs.into_iter().enumerate() {
        for &p in run { ordinary.push(p); }
        if i == 3 { assert!(ordinary.end_at(up)); }
        same(&frames[i], ordinary.doc().current_plane());
    }
    drop(ordinary);
    let before_drop = memory().0;
    drop(frames);
    assert!(old.iter().all(|w| w.upgrade().is_none()));
    let released = memory().0;
    println!("\ntint_profile {}", serde_json::json!({
        "kind": kind, "base": base, "depth": 16, "size": size,
        "arch": std::env::consts::ARCH, "batched_down": batched_down,
        "digest": hashes.map(|v| format!("{v:016x}")),
        "write_ns": writes, "read_ns": reads, "held_ns": delayed,
        "frame_bytes": frame_bytes, "retained_bytes": retained,
        "initial_kib": initial, "rss_kib": rss, "peak_kib": peak,
        "before_drop_kib": before_drop, "released_kib": released,
    }));
}
