use mousedraw_canvas::{
    Brush, Depth, Document, Editor, InkPoint, Selection, StrokeSpec, Tool, sample,
};
fn dot(e: &mut Editor, point: [f32; 2], color: [u16; 4]) {
    let mut b = Brush::studio_default(Tool::Brush);
    b.stabilization = 0.;
    assert!(e.begin(StrokeSpec {
        brush: b,
        tool: Tool::Brush,
        color,
        seed: 11
    }));
    e.push(InkPoint::new(point[0], point[1], 1., 1));
    assert!(e.end());
}
#[test]
fn reveal_mask_on_16k_document_is_virtual_and_cross_tile_strokes_are_reversible() {
    let mut doc = Document::new(16384, 16384, Depth::Sixteen).unwrap();
    for x in 124..132 {
        doc.active_mut().pixels.row_mut(x, 70, 16384)[0] = [50003, 94, 60, 65535];
    }
    let old = doc.active_layer().pixels.clone();
    let mut e = Editor::new(doc);
    e.add_mask(true).unwrap();
    assert!(e.doc().edit_mask);
    assert_eq!(e.doc().stored_tiles(), 2);
    assert_eq!(sample(e.doc(), 128, 70, false)[3], 65535);
    dot(&mut e, [128., 70.], [0, 0, 0, 65535]);
    assert!(e.doc().active_layer().pixels.same(&old));
    assert_eq!(e.doc().stored_tiles(), 4);
    for x in 126..130 {
        assert_eq!(sample(e.doc(), x, 70, false)[3], 0);
    }
    e.undo();
    assert_eq!(e.doc().stored_tiles(), 2);
    e.redo();
    e.remove_mask(true).unwrap();
    assert_eq!(
        e.doc().active_layer().pixels.pixel(128, 70),
        [50003, 94, 60, 0]
    );
    assert!(!e.doc().edit_mask);
    e.undo();
    assert!(e.doc().edit_mask);
    dot(&mut e, [128., 70.], [65535; 4]);
    assert_eq!(sample(e.doc(), 127, 70, false)[3], 65535);
}
#[test]
fn selection_and_nested_masks_clip_without_modifying_unselected_pixels() {
    let mut d = Document::new(302, 170, Depth::Sixteen).unwrap();
    d.selection = Some(Selection::rectangle(d.dimensions(), [128, 0], [302, 170]));
    let mut e = Editor::new(d);
    dot(&mut e, [128., 128.], [65535; 4]);
    assert_eq!(sample(e.doc(), 127, 128, false)[3], 0);
    assert_eq!(sample(e.doc(), 128, 128, false)[3], 65535);
    e.group_layers(&[1]).unwrap();
    e.group_layers(&[2]).unwrap();
    assert_eq!(e.doc().display_order(), vec![2, 1, 0]);
    let original = e.doc().active;
    assert!(e.reparent(original, Some(2)).is_err());
    e.duplicate_layer().unwrap();
    assert_eq!(e.doc().layers.len(), 6);
    e.remove_layer().unwrap();
    assert_eq!(e.doc().layers.len(), 3);
    assert_eq!(e.doc().active, original);
    e.flatten_group().unwrap();
    assert_eq!(e.doc().layers.len(), 1);
    assert_eq!(sample(e.doc(), 128, 128, false)[3], 65535);
}
#[test]
fn invisible_and_locked_group_prevent_edits_to_children() {
    let mut e = Editor::new(Document::new(480, 360, Depth::Eight).unwrap());
    e.group_layers(&[1]).unwrap();
    let root = e.doc().active;
    e.edit("lock", |d| {
        d.active_mut().locked = true;
        Ok(())
    })
    .unwrap();
    e.activate(1);
    let spec = StrokeSpec {
        brush: Brush::default(),
        tool: Tool::Brush,
        color: [65535; 4],
        seed: 4,
    };
    assert!(!e.begin(spec.clone()));
    e.edit("hide", |d| {
        let g = d.layer_mut(root).unwrap();
        g.locked = false;
        g.visible = false;
        Ok(())
    })
    .unwrap();
    assert!(!e.begin(spec));
}
#[test]
fn weak_identity_invalidates_and_sparse_view_is_bounded() {
    let mut t = mousedraw_canvas::Tiles::default();
    for [x, y] in [[1, 2], [260, 23], [142, 156], [777, 377]] {
        t.row_mut(x, y, 1024)[0] = [11, 22, 33, 44];
    }
    assert_eq!(t.window([0, 0], [1, 1]).count(), 2);
    assert_eq!(t.window([1, 3], [0, 3]).count(), 0);
    assert!(t.within(7, 3));
    assert!(!t.within(6, 3));
    let token = t.token();
    assert!(token.matches(&t));
    t.row_mut(1, 2, 1024)[0] = [0; 4];
    assert!(!token.matches(&t));
}
