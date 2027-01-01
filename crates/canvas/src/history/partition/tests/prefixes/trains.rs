//! Keep an existing layer, a live stroke, successive confirmations and its
//! undo record. Each child starts cold, with the same two stamp sequences.
use super::*;

mod frames;
use mousedraw_ink::{DualMode, DualStroke, DualTip};

#[test]
#[ignore = "release timing of independent tip masks"]
fn independent_footprint() {
    let args = std::env::var("MD_TWO_TIPS").unwrap();
    let mut items = args.split_whitespace();
    let depth = match items.next().unwrap() {
        "8" => Depth::Eight,
        "16" => Depth::Sixteen,
        _ => unreachable!(),
    };
    let size = items.next().unwrap().parse().unwrap();
    let kind = items.next().unwrap();
    let mut doc = Document::new(1792, 1391, depth).unwrap();
    for y in (13..1391u32).step_by(69) {
        for x in (0..1792u32).step_by(128) {
            let v = ((x + 39 * y) % 256) as u16 * 257;
            doc.active_mut().pixels.row_mut(x, y, 1792).fill([v, !v, 0, v]);
        }
    }
    let before = hash(doc.current_plane());
    if let Some((base, n)) = kind.split_once("_lift") {
        return short_suffix(doc, size, base, n.parse().unwrap());
    }
    let ribbon = kind.starts_with("strip");
    let mut spec = specimen(size, if ribbon { "rgb" } else { kind });
    let b = &mut spec.brush;
    b.stabilization = 0.;
    b.controls.pigment_jitter = if kind == "rgb" { [0.14, 0.17] } else { [0.; 2] };
    b.dual = Some(DualTip {
        mode: match kind {
            "paper" => DualMode::Subtract,
            "grain" => DualMode::Overlay,
            "rgb" => DualMode::Screen,
            _ => DualMode::Multiply,
        },
        strength: if kind == "round" { 1. } else { 0.83 },
        independent: Some(DualStroke {
            spacing: 0.19, flow: 0.68, scatter: 0.07, ..Default::default()
        }),
        ..Default::default()
    });
    if ribbon {
        b.controls.ribbon = Some(mousedraw_ink::Ribbon::default());
        if kind != "strip_dual" { b.dual = None; }
        if kind == "strip_wet" {
            b.controls.wet_edges = Some(mousedraw_ink::WetEdges { strength: 0.82, width: 0.018 });
        }
        if kind == "strip_axes" {
            b.symmetry = mousedraw_ink::Symmetry::X;
            b.tip = Texture::new(39, 31, (0..39*31).map(|i| (i as u16).wrapping_mul(907)).collect());
        }
    }
    let mut ed = Editor::new(doc);
    assert!(ed.begin(spec));
    ed.pack_on_release();
    let mut frames = Vec::with_capacity(4);
    let mut times = [0; 4];
    for (part, t) in times[..3].iter_mut().enumerate() {
        let start = Instant::now();
        for n in 0..4 {
            let i = part * 4 + n;
            let x = if i < 6 { i } else { 11 - i };
            ed.push(InkPoint::new(393.8 + x as f32 * 151., 540.6 + 20.8 * i as f32,
                0.66 + (i * 7 % 11) as f32 * 0.033, i as u64 * 4167));
        }
        *t = start.elapsed().as_micros();
        frames.push(ed.doc().current_plane().clone());
    }
    let start = Instant::now();
    assert!(ed.end_at(InkPoint::new(374.6, 788.5, 0., 50004)));
    times[3] = start.elapsed().as_micros();
    frames.push(ed.doc().current_plane().clone());
    let mut signature = DefaultHasher::new();
    for frame in &frames { hash(frame).hash(&mut signature); }
    let after = hash(&frames[3]);
    assert_ne!(before, after);
    assert!(ed.undo());
    assert_eq!(hash(ed.doc().current_plane()), before);
    assert!(ed.redo());
    assert_eq!(hash(ed.doc().current_plane()), after);
    let [a, b, c, d] = times;
    println!("double_train {} {a} {b} {c} {d} {}", signature.finish(), bytes(&frames));
}
// One short release with an already visible prefix, in its own process.
// Preserve the last few unprocessed motion samples and the real up packet.
fn short_suffix(doc: Document, size: u32, kind: &str, count: usize) {
    let mut spec = specimen(size, if kind == "blend" { "paper" } else { kind });
    spec.brush.stabilization = 0.;
    if kind == "blend" {
        spec.brush.paint_mode = mousedraw_ink::PaintMode::Color(mousedraw_ink::blend::Blend::Multiply);
    }
    doc.validate().unwrap();
    let before = hash(doc.current_plane());
    let all = std::env::var_os("MD_TRAIN_FINAL").is_some() && count == 0;
    let x = 805.7 - 0.22 * size as f32;
    let point = |i: usize| InkPoint::new(x + (i as f32) * size as f32 * 0.076,
        702.3 + (i as f32 - 2.).abs() * size as f32 * 0.009,
        0.79 + (i % 3) as f32 * 0.081, i as u64 * 4167);
    let points: Vec<_> = (0..4+count).map(point).collect();
    let mut up = point(points.len());
    up.pressure = 0.;
    let mut ed = Editor::new(doc);
    assert!(ed.begin(spec));
    ed.pack_on_release();
    if std::env::var_os("MD_TRAIN_RECOVER").is_some() { ed.recover_on_release(); }
    if std::env::var_os("MD_TRAIN_COMPACT").is_some() { ed.pack_large_on_release(); }
    let mut dabs = Vec::new();
    let start = Instant::now();
    if !all {
        assert!(ed.try_push_batch_into(&points[..4], &mut dabs), "{kind} {size}");
    }
    let prefix = start.elapsed().as_micros();
    let frame = ed.doc().current_plane().clone();
    let mut signature = DefaultHasher::new();
    hash(&frame).hash(&mut signature);
    dabs.clear();
    let rest = &points[if all { 0 } else { 4 }..];
    let start = Instant::now();
    let done = if !rest.is_empty() {
        ed.try_end_batch_at(rest, up, &mut dabs)
    } else { None };
    if let Some(changed) = done {
        assert!(changed);
    } else {
        for &p in rest { ed.push_into(p, &mut dabs); }
        assert!(ed.end_at(up));
    }
    let end = start.elapsed().as_micros();
    let final_image = ed.doc().current_plane().clone();
    let after = hash(&final_image);
    assert_ne!(before, after);
    after.hash(&mut signature);
    assert!(ed.undo());
    assert_eq!(hash(ed.doc().current_plane()), before);
    assert!(ed.redo());
    assert_eq!(hash(ed.doc().current_plane()), after);
    println!("double_train {} {prefix} 0 0 {end} {}", signature.finish(), bytes(&[frame, final_image]));
}

#[test]
fn short_worker_lifts_preserve_prefix_gaps_and_each_undo() {
    for (kind, count, depth) in [
        ("round",0,Depth::Eight), ("grain",1,Depth::Sixteen),
        ("rgb",2,Depth::Eight), ("paper",0,Depth::Sixteen),
    ] {
        let mut doc = Document::new(355, 231, depth).unwrap();
        doc.active_mut().pixels.row_mut(33,72,355)[0] = [257,514,771,0];
        let before = hash(doc.current_plane());
        let mut spec = specimen(291, kind);
        spec.brush.stabilization = 0.;
        let points: Vec<_> = (0..6).map(|i| InkPoint::new(
            92.1 + 27.8 * i as f32, 97.2 + (i % 3) as f32 * 17.3,
            0.62 + i as f32 * 0.07, i * 4167)).collect();
        let up = InkPoint::new(274., 135., 0., 29169);
        for gap in [false,true] {
            let mut outputs = Vec::new();
            for worker in [false,true] {
                let mut e = Editor::new(doc.clone());
                assert!(e.begin(spec.clone()));
                if worker { e.pack_on_release(); }
                let mut dabs = Vec::new();
                assert!(e.try_push_batch_into(&points[..4], &mut dabs));
                let prefix = e.doc().current_plane().clone();
                if gap { e.start_segment(); }
                let rest = &points[4..4+count];
                if worker && !gap && count != 0 {
                    assert_eq!(e.try_end_batch_at(rest, up, &mut dabs), Some(true));
                } else {
                    if gap { assert!(e.try_end_batch_at(rest, up, &mut dabs).is_none()); }
                    for &point in rest { e.push(point); }
                    assert!(e.end_at(up));
                }
                let after = hash(e.doc().current_plane());
                assert!(e.undo() && hash(e.doc().current_plane()) == before);
                assert!(e.redo() && hash(e.doc().current_plane()) == after);
                outputs.push((hash(&prefix), after));
            }
            assert_eq!(outputs[0], outputs[1], "{kind} gap={gap}");
        }
    }
}
