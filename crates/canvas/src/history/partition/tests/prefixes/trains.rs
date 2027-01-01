//! Keep an existing layer, a live stroke, successive confirmations and its
//! undo record. Each child starts cold, with the same two stamp sequences.
use super::*;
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
