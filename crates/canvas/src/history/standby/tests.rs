use super::*;
use crate::{Change, Depth, EDGE, Layer, tiles::BYTES};

fn example() -> Editor {
    let mut doc = Document::new(EDGE * 64, EDGE, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(0, 3, EDGE * 64)[0] = [15, 10, 17, 0];
    let mut editor = Editor::new(doc);
    editor.edit("hide", |doc| {
        doc.active_mut().visible = false;
        Ok(())
    }).unwrap();
    editor.take_change();
    editor
}

fn apply(editor: &mut Editor) -> usize {
    let mut cursor = Cursor::default();
    let result = cursor.next(editor).unwrap().run(|| Ok(())).unwrap();
    cursor.adopt(editor, result)
}

#[test]
fn swaps_unchanged_aliases_without_making_a_history_step() {
    let mut e = example();
    let rev = e.revision();
    e.saved_revision(rev);
    assert!(apply(&mut e) > BYTES * 9 / 10);
    assert!(matches!(e.take_change(), Change::None));
    assert!(!e.unsaved());
    assert_eq!(rev, e.revision());
    assert_eq!(e.history().count(), 1);
    let packed = e.doc().active_layer().pixels.clone();
    assert_eq!(packed.pixel(0, 3), [15, 10, 17, 0]);
    assert!(packed.tile([0, 0]).unwrap().buffer_bytes() < BYTES / 10);
    assert!(e.undo() && e.doc().active_layer().visible);
    assert!(e.doc().active_layer().pixels.same(&packed));
    assert!(e.redo() && !e.doc().active_layer().visible);
    assert!(e.doc().active_layer().pixels.same(&packed));
    assert_eq!(apply(&mut e), 0);
}

#[test]
fn refuses_an_outside_alias_and_then_a_stale_undo_or_edit() {
    let mut e = example();
    let pinned = e.snapshot();
    assert_eq!(apply(&mut e), 0);
    assert!(pinned.1.active_layer().pixels.same(&e.doc().active_layer().pixels));
    drop(pinned);
    let mut cursor = Cursor::default();
    let result = cursor.next(&e).unwrap().run(|| Ok(())).unwrap();
    assert!(e.undo());
    assert_eq!(cursor.adopt(&mut e, result), 0);
    assert!(e.redo());
    let mut cursor = Cursor::default();
    let result = cursor.next(&e).unwrap().run(|| Ok(())).unwrap();
    e.edit("replace", |doc| {
        doc.active_mut().pixels.row_mut(0, 3, EDGE * 64)[0] = [999, 22, 0, 1];
        Ok(())
    }).unwrap();
    assert_eq!(cursor.adopt(&mut e, result), 0);
    assert_eq!(e.doc().active_layer().pixels.pixel(0, 3), [999, 22, 0, 1]);
}

#[test]
fn same_numbered_layer_in_an_unrelated_editor_cannot_be_replaced() {
    let e = example();
    let mut other = example();
    let mut cursor = Cursor::default();
    let packed = cursor.next(&e).unwrap().run(|| Ok(())).unwrap();
    assert_eq!(cursor.adopt(&mut other, packed), 0);
    assert!(!e.doc().active_layer().pixels.same(&other.doc().active_layer().pixels));
}

#[test]
fn compresses_disabled_mask_only_and_resumes_at_the_correct_column() {
    let mut doc = Document::new(EDGE * 64, EDGE, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(0, 3, EDGE * 64)[0] = [65535; 4];
    let mut m = Tiles::default();
    for i in 0..59 {
        m.row_mut(i * EDGE, i, EDGE * 64)[0] = [100 + i as u16; 4];
    }
    doc.active_mut().mask = Some(m);
    doc.active_mut().mask_enabled = false;
    doc.layers.push(Layer::empty(2, "other"));
    let mut e = Editor::new(doc);
    let mut cursor = Cursor::default();
    assert!(cursor.next(&e).unwrap().run(|| Err("stop".into())).is_err());
    for count in [48, 11] {
        let packed = cursor.next(&e).unwrap().run(|| Ok(())).unwrap();
        assert!(cursor.adopt(&mut e, packed) > count * BYTES * 9 / 10);
    }
    assert!(cursor.next(&e).is_none() && cursor.finished(e.doc()));
    let layer = e.doc().active_layer();
    assert_eq!(layer.pixels.tile([0, 0]).unwrap().buffer_bytes(), BYTES);
    for i in 0..59 {
        assert_eq!(layer.mask.as_ref().unwrap().pixel(i * EDGE, i), [100 + i as u16; 4]);
    }
}

#[test]
fn shared_pages_and_different_versions_of_a_band_are_not_replicated() {
    let mut e = example();
    let page = e.doc().active_layer().pixels.tile([0, 0]).unwrap().clone();
    assert_eq!(apply(&mut e), 0);
    drop(page);
    let mut alias = e.doc().active_layer().pixels.clone();
    alias.row_mut(0, EDGE, EDGE * 64)[0] = [65535; 4];
    assert_eq!(apply(&mut e), 0);
    drop(alias);
    assert!(apply(&mut e) > 0);
}
