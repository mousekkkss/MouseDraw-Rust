//! Only the synthetic child receives a short address-space ceiling.
//! Verify the prior edit, cancel/finish semantics and a new attempt in
//! the same editor after the pressure signal is lifted.
use super::*;
use std::io::Write;

fn barrier(name: &str) {
    println!("pressure_gate {name} {}", std::process::id());
    std::io::stdout().flush().unwrap();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "resume");
}

fn line(ed: &mut Editor, spec: StrokeSpec, stage: &str) -> bool {
    let path = spec.brush.has_ribbon() || spec.brush.taper_end > 0. || spec.brush.controls.closed_fill;
    assert!(ed.begin(spec));
    ed.pack_on_release();
    if stage == "start" { barrier("start"); }
    if path {
        ed.push(InkPoint::new(172., 432., 0.93, 1));
        ed.push(InkPoint::new(1386., 874., 0.96, 5000));
        ed.push(InkPoint::new(1521., 1131., 0.72, 5600));
    } else {
        ed.push(InkPoint::new(998., 992., 0.93, 1));
        ed.push(InkPoint::new(1014., 1019., 0.96, 5000));
    }
    let held = ed.doc().current_plane().clone();
    if stage == "seal" { barrier("start"); }
    let changed = ed.end_at(InkPoint::new(1030., 1002., 0., 9901));
    drop(held);
    if !stage.is_empty() { barrier("finish"); }
    changed
}

fn equal(a: &Tiles, b: &Tiles) {
    assert_eq!(a.len(), b.len());
    for (key, tile) in a.iter() {
        assert!(tile.same_pixels(b.tile(key).unwrap()));
    }
}

#[test]
#[ignore = "requires isolated Linux pressure harness"]
fn bounded_stroke() {
    use mousedraw_ink::{DualStroke, DualTip};
    let mode = std::env::var("MD_DAB_CASE").unwrap();
    let depth = if mode.ends_with('8') { Depth::Eight } else { Depth::Sixteen };
    let mut ed = Editor::new(Document::new(2048,2048,depth).unwrap());
    let mut first = wide();
    first.brush.size = if mode.starts_with("over") || mode.starts_with("wet") || mode.starts_with("smudge") {
        2048.
    } else { 48. };
    first.brush.stabilization = 0.;
    first.brush.minimum_size = 1.;
    assert!(ed.begin(first));
    ed.push(InkPoint::new(998., 992., 1., 0));
    assert!(ed.end());
    let previous = ed.doc().current_plane().clone();
    let old = ed.revision();
    let mut spec = wide();
    spec.brush.size = 2048.;
    spec.brush.stabilization = 0.;
    spec.brush.minimum_size = 1.;
    spec.seed += 31;
    if mode.starts_with("dual") || mode.contains("_dual") {
        spec.brush.dual = Some(DualTip {
            independent: Some(DualStroke {
                spacing: 0.08, flow: 0.78, ..Default::default()
            }),
            ..Default::default()
        });
        assert!(spec.brush.independent_dual());
    }
    if mode.contains("_grain") {
        spec.brush.texture = spec.brush.tip.clone();
        spec.brush.texture_strength = 0.8;
        spec.brush.pressure_opacity = true;
    }
    if !mode.starts_with("bitmap") && !mode.starts_with("seal") && !mode.contains("_tip") {
        spec.brush.tip = None;
    }
    if mode.starts_with("ribbon") {
        spec.brush.controls.ribbon = Some(mousedraw_ink::Ribbon::default());
        spec.brush.size = 1024.;
    }
    if mode.starts_with("taper") {
        spec.brush.size = 1152.;
        spec.brush.taper_end = 367.;
    }
    if mode.starts_with("closed") {
        spec.brush.controls.closed_fill = true;
        spec.brush.size = 112.;
    }
    if mode.contains("edge") {
        spec.brush.controls.wet_edges = Some(mousedraw_ink::WetEdges { strength: 0.81, width: 0.04 });
    }
    if mode.starts_with("wet") { spec.brush.wetness = 0.68; }
    if mode.starts_with("smudge") { spec.tool = Tool::Smudge; }
    let stage = if mode.contains("seal") { "seal" } else { "start" };
    let done = line(&mut ed, spec.clone(), stage);
    assert!(!ed.drawing());
    assert_eq!(ed.stroke_refused(), !done);
    let first_image = done.then(|| ed.doc().current_plane().clone());
    if done {
        assert!(ed.undo());
    } else {
        assert!(!ed.can_redo(), "unpublished stroke entered history");
    }
    assert_eq!(ed.revision(), old);
    equal(ed.doc().current_plane(), &previous);
    assert!(ed.undo());
    assert!(ed.doc().current_plane().is_empty());
    assert!(ed.redo());
    equal(ed.doc().current_plane(), &previous);
    assert!(line(&mut ed, spec.clone(), ""));
    let mut expected = Editor::new(Document::new(2048, 2048, depth).unwrap());
    expected.doc.active_mut().pixels = previous;
    assert!(line(&mut expected, spec, ""));
    assert!(!ed.stroke_refused());
    equal(ed.doc().current_plane(), expected.doc().current_plane());
    if let Some(first) = first_image { equal(&first, ed.doc().current_plane()); }
    println!("pressure_stroke {mode} {done}");
}
