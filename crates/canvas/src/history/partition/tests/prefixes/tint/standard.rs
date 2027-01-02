//! The fourth contact from the generated layered workload, isolated from
//! disk and the scheduler. Keep the display alive across the writer's lift.
use super::*;
use mousedraw_ink::{Contact, Paper};

mod profile;

fn bitmap(width: u32, height: u32, rgb: bool) -> Texture {
    let mut n = 1983u32;
    let words = (0..width * height).map(move |_| {
        n = n.wrapping_mul(1664525).wrapping_add(1013904223);
        [(n >> 2) as u16, (n >> 10) as u16, n as u16, (n >> 16) as u16]
    });
    if rgb {
        Texture::colored(width, height, words.collect()).unwrap()
    } else {
        Texture::new(width, height, words.map(|p| p[3]).collect()).unwrap()
    }
}

fn specimen8() -> StrokeSpec {
    let brush = Brush {
        size: 4096., spacing: 0.085, opacity: 0.76, flow: 0.52, hardness: 0.63,
        stabilization: 0., minimum_size: 0.41, angle: 0.43, ratio: 0.82,
        tip: Some(bitmap(97, 89, true)), texture: Some(bitmap(67, 59, false)),
        texture_angle: 0.39, texture_strength: 0.81, texture_scale: 1.31,
        paper: Some(Paper { depth: 0.71, stretch: 1.25 }),
        ..Brush::studio_default(Tool::Brush)
    };
    StrokeSpec { brush, tool: Tool::Brush, seed: 4004, color: [1751, 32133, 24084, 65535] }
}

fn samples([width, height]: Coord) -> [InkPoint; 33] {
    std::array::from_fn(|t| InkPoint::new(
        width as f32 * 0.5 - 768. + 48. * t as f32,
        height as f32 * 0.5 + ((t as i32 % 16 - 8).abs() - 4) as f32 * 28. + 99.,
        0.6 + (t % 7) as f32 * 0.063, 600_000 + t as u64 * 4167,
    ))
}

fn base([width, height]: Coord) -> Document {
    let mut doc = Document::new(width, height, Depth::Eight).unwrap();
    let band = |length: u32| if length == 8192 { 16..48 } else { 0..length.div_ceil(EDGE) };
    for y in band(height) {
        for x in band(width) {
            let pixels: Vec<_> = (0..PIXELS).map(|i| {
                let col = x * EDGE + i as u32 % EDGE;
                let row = y * EDGE + i as u32 / EDGE;
                if col >= width || row >= height {
                    // Cropped edges may contain previously visible high words.
                    return [131, 33009, 7, 0];
                }
                let n = (col * 31373 + row * 33137) as u16;
                rgba16([n as u8, (n >> 8) as u8, !n as u8, [0, 1, 119, 255][i % 4]])
            }).collect();
            let tile = Tile::compact_samples(&pixels, true)
                .unwrap_or_else(|| Tile::from_pixels(pixels).unwrap());
            doc.active_mut().pixels.set([x, y], Some(Arc::new(tile)));
        }
    }
    doc
}

// Resolve the automatic sampler and Standard contact at EIGHT bits first.
// A 16-bit document can then expose the true unrounded terminal words of
// the regular point-by-point writer, including a real hardware release.
fn oracle(doc: &Document, mut spec: StrokeSpec) -> Editor {
    spec.brush = spec.brush.at_contact(spec.tool, false);
    assert_eq!(spec.brush.contact, Contact::Standard);
    assert!(spec.brush.paper_enabled() && spec.brush.supports_coated_packets(spec.color));
    let mut raw = doc.clone();
    raw.depth = Depth::Sixteen;
    let mut editor = Editor::new(raw);
    assert!(editor.begin(spec));
    editor
}

fn rounded(raw: &Document, result: &Tiles) {
    let [width, height] = raw.dimensions();
    let src = raw.current_plane();
    for (key @ [x, y], tile) in src.iter() {
        let words = tile.read_pixels();
        let observed = result.tile(key).map(|p| p.read_pixels());
        for (i, &px) in words.iter().enumerate() {
            let visible = x * EDGE + i as u32 % EDGE < width && y * EDGE + i as u32 / EDGE < height;
            let expected = if visible { rgba16(rgba8(px)) } else { px };
            let stored = observed.as_ref().map_or([0; 4], |p| p[i]);
            assert_eq!(stored, expected, "8-bit lift {key:?}/{i}, original {px:?}");
        }
    }
    for (key, _) in result.iter() {
        assert!(src.tile(key).is_some(), "unexpected final tile {key:?}");
    }
}

fn begin(ed: &mut Editor, brush: StrokeSpec, mode: &str) {
    assert!(ed.begin(brush));
    ed.pack_large_on_release();
    match mode {
        "off" => {}
        "shared" => ed.enable_opening_replay(),
        "budget" => ed.enable_budgeted_opening(),
        _ => panic!("unknown Standard opening"),
    }
}

fn push(ed: &mut Editor, points: &[InkPoint], dabs: &mut Vec<Dab>) {
    dabs.clear();
    assert!(ed.try_push_batch_into(points, dabs));
    assert!(!ed.stroke_refused());
}

#[test]
fn rgb8_standard_held_words_survive_empty_motion_overlap_and_undo() {
    let doc = base([277, 183]);
    let points = samples(doc.dimensions());
    for mode in ["off", "shared", "budget"] {
        let mut worker = Editor::new(doc.clone());
        begin(&mut worker, specimen8(), mode);
        let mut plain = oracle(&doc, specimen8());
        let mut dabs = Vec::new();
        let mut held = Vec::new();
        let mut expected = Vec::new();
        let mut start = 0;
        for end in [1, 2, 11, 22] {
            let packet = &points[start..end];
            for &p in packet { plain.push(p); }
            push(&mut worker, packet, &mut dabs);
            assert_eq!(dabs.is_empty(), end == 2);
            let frame = worker.doc().current_plane().clone();
            if end == 2 { assert!(frame.same(&held[0])); }
            same(&frame, plain.doc().current_plane());
            expected.push(plain.doc().current_plane().clone());
            held.push(frame);
            start = end;
        }
        assert!(held[0].iter().any(|(_, t)| {
            t.read_pixels().iter().any(|p| *p != rgba16(rgba8(*p)) && p[3] != 0)
        }), "a live display must still contain high words");
        for &p in &points[start..32] { plain.push(p); }
        assert!(plain.end_at(points[32]));
        dabs.clear();
        assert_eq!(worker.try_end_batch_at(&points[start..32], points[32], &mut dabs), Some(true));
        let final_frame = worker.doc().current_plane().clone();
        rounded(plain.doc(), &final_frame);
        history(&mut worker, doc.current_plane(), &final_frame);
        rounded(plain.doc(), worker.doc().current_plane());
        for (old, reference) in held.iter().zip(expected) { same(old, &reference); }
        let weak = retired(&held, doc.current_plane(), &final_frame);
        assert!(!weak.is_empty());
        drop(held);
        assert!(weak.iter().all(|p| p.upgrade().is_none()));
    }
}

#[test]
fn rgb8_standard_last_overlap_is_exact_before_byte_rounding() {
    // Make the entire last run visible before lifting. An error smaller
    // than half a byte in a resumed register can disappear at quantization.
    let doc = base([269, 173]);
    let points = samples(doc.dimensions());
    let mut plain = oracle(&doc, specimen8());
    let mut ed = Editor::new(doc.clone());
    begin(&mut ed, specimen8(), "shared");
    let mut dabs = Vec::new();
    push(&mut ed, &points[..1], &mut dabs);
    plain.push(points[0]);
    let down = ed.doc().current_plane().clone();
    let original = plain.doc().current_plane().clone();
    push(&mut ed, &points[1..2], &mut dabs);
    assert!(dabs.is_empty());
    push(&mut ed, &points[2..], &mut dabs);
    assert!(dabs.len() > 1);
    for &p in &points[1..] { plain.push(p); }
    let live = ed.doc().current_plane().clone();
    let words = plain.doc().current_plane().clone();
    same(&live, &words);
    assert!(!live.same(&down));
    dabs.clear();
    assert!(plain.end_at(points[32]));
    assert_eq!(ed.try_end_batch_at(&[], points[32], &mut dabs), Some(true));
    let result = ed.doc().current_plane().clone();
    rounded(plain.doc(), &result);
    history(&mut ed, doc.current_plane(), &result);
    same(&down, &original);
    same(&live, &words);
}

#[test]
fn rgb8_standard_cancel_and_refusal_keep_old_display_and_redo() {
    let doc = base([189, 151]);
    let points = samples(doc.dimensions());
    let mut plain = oracle(&doc, specimen8());
    plain.push(points[0]);
    let mut ed = Editor::new(doc.clone());
    let mut dabs = Vec::new();
    begin(&mut ed, specimen8(), "off");
    push(&mut ed, &points[..1], &mut dabs);
    assert!(ed.end_at(points[0]));
    let target = ed.doc().current_plane().clone();
    assert!(ed.undo());
    let revision = ed.revision();
    for refuse in [false, true] {
        begin(&mut ed, specimen8(), "budget");
        push(&mut ed, &points[..1], &mut dabs);
        let held = ed.doc().current_plane().clone();
        push(&mut ed, &points[1..2], &mut dabs);
        assert!(dabs.is_empty());
        if refuse {
            ed.memory.refuse();
            assert_eq!(ed.try_end_batch_at(&points[2..32], points[32], &mut dabs), Some(false));
        } else {
            ed.cancel();
        }
        assert_eq!(ed.stroke_refused(), refuse);
        assert!(!ed.drawing() && !ed.can_undo() && ed.can_redo());
        assert_eq!(revision, ed.revision());
        same(&held, plain.doc().current_plane());
        same(ed.doc().current_plane(), doc.current_plane());
        assert!(ed.redo());
        same(ed.doc().current_plane(), &target);
        assert!(ed.undo());
    }
}

#[test]
fn rgb8_standard_zero_word_and_hidden_rgb_are_distinct_on_a_tap() {
    let doc = Document::new(143, 133, Depth::Eight).unwrap();
    let p = InkPoint::new(70.25, 65.75, 1., 70);
    for alpha in [0, 1, 127] {
        let mut spec = specimen8();
        spec.brush.flow = 0.25;
        spec.brush.tip = Texture::colored(5, 5, vec![[43001, 1703, 61811, alpha]; 25]);
        let mut ed = Editor::new(doc.clone());
        let mut plain = oracle(&doc, spec.clone());
        begin(&mut ed, spec, "shared");
        let mut dabs = Vec::new();
        plain.push(p);
        push(&mut ed, &[p], &mut dabs);
        let held = ed.doc().current_plane().clone();
        same(&held, plain.doc().current_plane());
        let visible = alpha == 127;
        assert_eq!(plain.end_at(p), visible);
        dabs.clear();
        assert_eq!(ed.try_end_batch_at(&[], p, &mut dabs), Some(visible));
        assert!(dabs.is_empty() && !ed.stroke_refused());
        same(&held, plain.doc().current_plane());
        rounded(plain.doc(), ed.doc().current_plane());
        if visible {
            assert!(held.iter().any(|(_, t)| t.read_pixels().iter().any(|p| (1..=128).contains(&p[3]))));
            assert!(ed.doc().current_plane().iter().any(|(_, t)| {
                t.read_pixels().iter().any(|p| p[3] == 0 && p[..3] != [0; 3])
            }));
        } else {
            assert!(!ed.can_undo() && ed.doc().current_plane().is_empty());
        }
    }
}
