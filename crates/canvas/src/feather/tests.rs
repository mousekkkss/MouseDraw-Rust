use super::*;
use crate::{Depth, Document, Editor, Selection, flatten_tile, mul, sample, vector_mask};
use std::sync::Arc;

fn sheet(w: u32, h: u32) -> Document {
    let mut doc = Document::new(w, h, Depth::Sixteen).unwrap();
    doc.paper = None;
    for y in 0..h {
        let mut x = 0;
        while x < w {
            let row = doc.active_mut().pixels.row_mut(x, y, w);
            row.fill([1, 3179, 123, 65535]);
            x += row.len() as u32;
        }
    }
    doc
}

#[test]
fn imported_radius_softens_a_hard_edge_across_pages_without_touching_the_user_mask() {
    let mut doc = sheet(266, 25);
    let mut mask = Selection::rectangle(doc.dimensions(), [0, 0], [128, 25]);
    mask.row_mut(127, 12)[0] = 50001;
    mask.install_mask(doc.active_mut());
    doc.active_mut().metadata.insert(
        OLD_ROW.into(),
        r#"{"tag":"test","maskFeather":1.75}"#.into(),
    );
    let original = doc.active_layer().mask.clone().unwrap();
    let mut previous = u16::MAX;
    for x in 121..136 {
        let pixel = sample(&doc, x, 12, false);
        let v = doc.active_layer().mask_weight_at(doc.dimensions(), x, 12);
        assert_eq!(pixel[3], v);
        assert!(v <= previous);
        previous = v;
        if x == 127 || x == 128 {
            assert!(v > 0 && v < 65535);
            assert_ne!(v % 257, 0);
            let flat = flatten_tile(&doc, tiles::coord(x, 12), false);
            assert_eq!(flat[tiles::offset(x, 12)], pixel);
        }
    }
    let l = doc.active_layer();
    assert!(original.same(l.mask.as_ref().unwrap()));
    assert_eq!(l.mask.as_ref().unwrap().pixel(127, 12)[3], 50001);
    let mut editor = Editor::new(doc);
    let soft = sample(editor.doc(), 128, 12, false);
    editor.remove_mask(true).unwrap();
    assert_eq!(sample(editor.doc(), 128, 12, false), soft);
    assert_eq!(editor.doc().active_layer().mask_feather(), 0.);
    assert!(editor.undo());
    assert!(original.same(editor.doc().active_layer().mask.as_ref().unwrap()));
    assert_eq!(editor.doc().active_layer().mask_feather(), 1.75);
    assert!(editor.redo());
    editor.add_mask(true).unwrap();
    assert_eq!(editor.doc().active_layer().mask_feather(), 0.);
    assert!(editor.doc().active_layer().metadata[OLD_ROW].contains("test"));
}

#[test]
fn wide_fractional_radii_match_complete_float_passes_even_at_a_crop_boundary() {
    let mut d = sheet(517, 43);
    let mut field = Selection::new(d.dimensions(), 11999);
    let mut alpha = vec![0.; 517 * 43];
    for y in 0..43 {
        for x in 0..517 {
            let v = if x < 150 || x > 318 {
                11999
            } else {
                ((x * 127 + y * 31 + 79) % 65535) as u16
            };
            if v != 11999 {
                field.row_mut(x, y)[0] = v;
            }
            alpha[(y * 517 + x) as usize] = v as f64;
        }
    }
    field.install_mask(d.active_mut());
    for radius in [0.25, 3.9, 4., 4.125, 9.75, 56.5, 512.] {
        d.active_mut().set_mask_feather(radius).unwrap();
        let mut reference = alpha.clone();
        Kernel::new(radius, true)
            .apply(&mut reference, [517, 43], false, || Ok::<_, ()>(()))
            .unwrap();
        for cy in [0, 1, 19, 20, 41, 42] {
            for x in 0..517 {
                let expected = reference[(cy * 517 + x) as usize].round().clamp(0., 65535.) as u16;
                let got = d.active_layer().mask_weight_at(d.dimensions(), x, cy);
                assert_eq!(got, expected, "r={radius}, x={x}, y={cy}");
            }
        }
    }
}

#[test]
fn projection_cache_tracks_edits_size_defaults_and_undo_without_stale_neighbors() {
    let mut doc = sheet(257, 30);
    Selection::new(doc.dimensions(), 0).install_mask(doc.active_mut());
    doc.active_mut().set_mask_feather(2.).unwrap();
    let prior = doc.clone();
    assert!(doc.active_layer().mask_tile([257, 30], [1, 0]).is_none());
    doc.active_mut()
        .mask
        .as_mut()
        .unwrap()
        .row_mut(127, 14, 257)[0] = [0, 0, 0, 65535];
    let first = doc.active_layer().mask_tile([257, 30], [1, 0]).unwrap();
    let same = doc.active_layer().mask_tile([257, 30], [1, 0]).unwrap();
    assert!(Arc::ptr_eq(&first, &same));
    assert!(sample(&doc, 128, 14, false)[3] > 0);
    assert_eq!(sample(&prior, 128, 14, false)[3], 0);
    doc.active_mut().mask_default = 65535;
    let full = doc.active_layer().mask_weight_at([257, 30], 244, 12);
    let half = doc.active_layer().mask_weight_at([245, 30], 244, 12);
    assert!(half < full);
    let current = doc.active_layer().mask_tile([257, 30], [1, 0]).unwrap();
    assert!(!Arc::ptr_eq(&first, &current));
    trim();
    assert_eq!(
        doc.active_layer()
            .mask_tile([257, 30], [1, 0])
            .unwrap()
            .pixels(),
        current.pixels()
    );
    assert_eq!(doc.active_layer().mask_weight_at([245, 30], 244, 12), half);
}

#[test]
fn density_then_vector_and_pass_group_use_the_same_soft_coverage() {
    let mut doc = sheet(266, 32);
    let mut group = Layer::empty(2, "外组");
    group.group = true;
    group.passthrough = true;
    doc.active_mut().parent = Some(2);
    Selection::rectangle(doc.dimensions(), [0, 0], [128, 32]).install_mask(&mut group);
    group.mask_density = 37259;
    group.metadata.insert("psd.feather".into(), "2.5".into());
    doc.layers.push(group);
    let v = Selection::new(doc.dimensions(), 40113);
    vector_mask::set(&mut doc, 2, Some(&v)).unwrap();
    let raw = doc
        .layer(2)
        .unwrap()
        .mask_tile(doc.dimensions(), [1, 0])
        .unwrap();
    let weight = raw.pixels()[tiles::offset(128, 15)][3];
    assert!(weight != 0 && weight != 65535);
    let expected = mul(!mul(!weight, 37259), 40113);
    assert_eq!(
        vector_mask::weight(&doc, doc.layer(2).unwrap(), 128, 15),
        expected
    );
    assert_eq!(sample(&doc, 128, 15, false)[3], expected);
    doc.layer_mut(2).unwrap().mask_enabled = false;
    assert_eq!(sample(&doc, 128, 15, false)[3], 40113);
    assert!(
        doc.layer_mut(2)
            .unwrap()
            .set_mask_feather(f64::NAN)
            .is_err()
    );
    assert_eq!(doc.layer(2).unwrap().mask_feather(), 2.5);
}

#[test]
fn sparse_giant_extent_only_acquires_a_local_halo() {
    let mut l = Layer::empty(1, "大蒙版");
    l.mask = Some(Tiles::default());
    l.set_mask_feather(512.).unwrap();
    assert!(l.mask_tile([65536, 65536], [128, 256]).is_none());
    assert!(l.mask_tile([65536, 65536], [u32::MAX, 0]).is_none());
    l.mask_default = 65535;
    assert_eq!(l.mask_weight_at([65536, 65536], 32000, 4096), 65535);
    assert!(l.mask_weight_at([65536, 65536], 0, 0) < 65535);
}

#[test]
fn edited_pixels_outside_a_block_do_not_flush_other_projections() {
    let mut d = sheet(6 * EDGE, 2 * EDGE);
    let mut raw = Tiles::default();
    raw.row_mut(33, 12, 6 * EDGE)[0] = [0, 0, 0, 65535];
    d.active_mut().mask = Some(raw);
    d.active_mut().set_mask_feather(3.).unwrap();
    let before = d.active_layer().mask_tile(d.dimensions(), [0, 0]).unwrap();
    let key = Source::capture(d.active_layer(), d.dimensions())
        .unwrap()
        .stamp([0, 0]);
    d.active_mut()
        .mask
        .as_mut()
        .unwrap()
        .row_mut(5 * EDGE, 12, 6 * EDGE)[0] = [0, 0, 0, 50001];
    let other = Source::capture(d.active_layer(), d.dimensions()).unwrap();
    assert!(key.matches(&other));
    assert!(Arc::ptr_eq(&before, &other.resolve([0, 0]).unwrap()));
    d.active_mut()
        .mask
        .as_mut()
        .unwrap()
        .row_mut(EDGE, 12, 6 * EDGE)[0] = [0, 0, 0, 53001];
    let next = Source::capture(d.active_layer(), d.dimensions()).unwrap();
    assert!(!key.matches(&next));
    let after = next.resolve([0, 0]).unwrap();
    assert!(after.pixels()[tiles::offset(127, 12)][3] > 0);
    assert_eq!(before.pixels()[tiles::offset(127, 12)][3], 0);
    assert_eq!(other.resolve([0, 0]).unwrap().pixels(), before.pixels());
}
