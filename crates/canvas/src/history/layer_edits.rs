//! Isolate the directory and history part of layer operations. No GPU.
use super::*;
use std::{hint::black_box, time::Instant};

fn scene(n: usize, grouped: bool) -> Document {
    let mut d = Document::new(16384, 16384, Depth::Sixteen).unwrap();
    let mut blank = Tiles::default();
    blank.row_mut(178, 201, 16384)[0] = [210, 432, 633, 0];
    d.layers.clear();
    for i in 0..n {
        let id = (i as u64 + 1).wrapping_mul(6178133721237);
        let mut l = Layer::empty(id, format!("test-{i}"));
        l.group = grouped && i % 16 == 0;
        if grouped && !l.group { l.parent = Some(d.layers[i - i % 16].id); }
        l.pixels = blank.clone();
        if i % 3 == 1 { l.mask = Some(blank.clone()); }
        d.layers.push(l);
    }
    d.active = d.layers[n - 1].id;
    d.validate().unwrap();
    d
}

#[test]
fn moving_and_replacing_a_mask_and_layer_keeps_the_same_history_charge() {
    let mut e = Editor::new(scene(48, true));
    let before = e.doc().clone();
    e.edit("mask", |d| {
        d.layers.reverse();
        let n = d.layers.iter_mut().find(|l| l.mask.is_some()).unwrap();
        n.mask.as_mut().unwrap().row_mut(178, 201, 16384)[0] = [7; 4];
        n.pixels = Tiles::default();
        Ok(())
    }).unwrap();
    assert_eq!(e.history_bytes(), before.layers.len() * size_of::<Layer>() + 2 * tiles::BYTES);
    let cost = e.history_bytes();
    assert!(e.undo() && !e.can_undo());
    for (a, b) in e.doc().layers.iter().zip(&before.layers) {
        assert_eq!(a.id, b.id);
        assert!(a.pixels.same(&b.pixels));
        if let Some(m) = &b.mask { assert!(a.mask.as_ref().unwrap().same(m)); }
    }
    assert!(e.redo() && !e.can_redo());
    assert_eq!(e.history_bytes(), cost);
    let revision = e.revision();
    assert!(e.edit("invalid", |d| {
        d.layers[1].id = d.layers[0].id;
        Ok(())
    }).is_err());
    assert_eq!(e.history_bytes(), cost);
    assert_eq!(e.revision(), revision);
}

#[test]
#[ignore = "generated metadata edits with full validation, undo and redo"]
fn layer_index_cost() {
    let repeats = 96;
    for n in [24usize, 48, 128, 256, 512] {
        for mode in ["opacity", "move", "reverse"] {
            let mut ed = Editor::new(scene(n, mode != "opacity"));
            let active = ed.doc().active;
            let origin = ed.doc().layers[0].id;
            let mut digest = 0u64;
            let start = Instant::now();
            for _ in 0..repeats * 4 {
                black_box(ed.doc()).validate().unwrap();
            }
            let validate = start.elapsed().as_nanos();
            let start = Instant::now();
            for i in 0..repeats {
                ed.edit("layer", |d| {
                    match mode {
                        "move" => d.layers.rotate_left(1),
                        "reverse" => d.layers.reverse(),
                        _ => d.active_mut().opacity = 65534 - i as u16,
                    }
                    Ok(())
                }).unwrap();
                assert_eq!(ed.doc().active, active);
                let id = ed.doc().layers[0].id;
                digest = digest.rotate_left(11) ^ id ^ u64::from(ed.doc().active_layer().opacity);
                assert!(ed.undo() && !ed.can_undo());
                assert_eq!(ed.doc().layers[0].id, origin);
                assert!(ed.redo() && !ed.can_redo());
                assert_eq!(ed.doc().layers[0].id, id);
                assert!(ed.undo());
            }
            let edits = start.elapsed().as_nanos();
            println!("layer_index n={n} mode={mode} validate={validate} edits={edits} rounds={repeats} digest={digest} bytes={}", ed.history_bytes());
        }
    }
}
