//! Exercise both orders of the archive/commit race. No I/O or real-time
//! delays: hold the would-be worker's roots across each transition.
use super::*;

const HIDDEN: Color = [313, 41829, 65431, 0];
const PREFIX: Color = [5011, 301, 23019, 13277];
const FINAL: Color = [1003, 65511, 2109, 47005];

fn editor() -> Editor {
    let mut d = scene(24);
    d.active_mut().pixels.row_mut(6, 7, 16384)[0] = HIDDEN;
    d.active_mut().pixels.row_mut(160, 7, 16384)[0] = PREFIX;
    Editor::new(d)
}

fn spec() -> StrokeSpec {
    StrokeSpec {
        brush: Brush { size: 8., ..Brush::default() },
        tool: Tool::Brush, color: FINAL, seed: 35,
    }
}

fn packet(e: &mut Editor, color: Color, sealed: Option<bool>) {
    let mut pixels = e.doc().current_plane().clone();
    pixels.row_mut(6, 7, 16384)[0] = color;
    e.raster_update(pixels, Change::Tiles(BTreeSet::from([[0, 0]])), sealed);
}

fn sample(d: &Document) -> Color {
    d.current_plane().pixel(6, 7)
}

#[test]
fn early_receipt_waits_for_seal_and_restores_the_same_roots_as_a_concurrent_save() {
    let mut e = editor();
    assert!(e.prepare_live_snapshot(0, 0).is_none());
    assert!(e.begin(spec()));
    assert!(e.prepare_live_snapshot(2, 1).is_none());
    packet(&mut e, PREFIX, None);
    assert!(e.prepare_live_snapshot(3, 1).is_none());
    assert!(e.prepare_live_snapshot(2, 2).is_none());
    let before = &e.live.as_ref().unwrap().before;
    let directory = Arc::strong_count(&before.base);
    let active = before.pixels.owners();
    let tile = Arc::strong_count(before.pixels.tile([0, 0]).unwrap());
    let layer = before.base.layers[8].pixels.owners();
    let (id, early) = e.prepare_live_snapshot(2, 1).unwrap();
    assert!(e.preparing(id) && e.prepare_live_snapshot(0, 0).is_none());
    let (base, plane) = early.plane_parts().unwrap();
    assert!(base.current_plane().is_empty());
    assert_eq!(Arc::strong_count(base), directory + 1);
    assert_eq!(plane.owners(), active + 1);
    assert_eq!(Arc::strong_count(plane.tile([0, 0]).unwrap()), tile);
    assert_eq!(base.layers[8].pixels.owners(), layer);
    let (revision, saved) = e.try_snapshot().unwrap();
    assert!(plane.same(saved.current_plane()));
    assert_eq!(sample(&saved), HIDDEN);
    assert_eq!(sample(e.doc()), PREFIX);
    let verified = early.try_into_document().unwrap();
    assert!(!e.park(id) && e.cold_snapshot(0).is_none());
    assert_eq!((e.history_cursor(), e.history_bytes()), (0, 0));
    packet(&mut e, FINAL, Some(true));
    assert!(!e.preparing(id));
    assert_eq!(e.history_bytes(), tiles::BYTES);
    assert!(e.park(id) && !e.park(id));
    assert_eq!(e.waiting_for(false), Some(id));
    assert_eq!(e.history_bytes(), 0);
    e.saved_revision(revision);
    assert!(e.unsaved());
    assert!(e.resume_history(false, id, verified).unwrap());
    assert!(!e.unsaved());
    assert!(e.doc().current_plane().same(saved.current_plane()));
    assert_eq!(sample(e.doc()), HIDDEN);
    assert_eq!(e.doc().current_plane().pixel(160, 7), PREFIX);
    assert_eq!(e.doc().selection.as_ref().unwrap().base(), 59154);
    assert_eq!(e.doc().active_layer().mask_default, 43719);
    assert!(e.redo() && !e.park(id));
    assert_eq!(sample(e.doc()), FINAL);
}

#[test]
fn abandoned_offers_never_match_a_restarted_stroke_even_with_identical_roots() {
    for mode in 0..5 {
        let mut e = editor();
        assert!(e.begin(spec()));
        let (discarded, late) = e.prepare_live_snapshot(2, 0).unwrap();
        if mode != 3 { packet(&mut e, PREFIX, None); }
        match mode {
            0 => e.cancel(),
            1 => packet(&mut e, FINAL, Some(false)),
            2 => assert!(e.undo()),
            3 => assert!(!e.end()),
            _ => {
                e.test_stroke_memory().refuse();
                assert!(!e.end() && e.stroke_refused());
            }
        }
        assert!(!e.preparing(discarded) && !e.park(discarded));
        assert_eq!(sample(e.doc()), HIDDEN);
        assert_eq!((e.history_cursor(), e.revision()), (0, 0));
        assert!(e.begin(spec()));
        if mode == 4 { e.recover_on_release(); }
        let (fresh, copy) = e.prepare_live_snapshot(2, 0).unwrap();
        let (old_base, old_plane) = late.plane_parts().unwrap();
        let (new_base, new_plane) = copy.plane_parts().unwrap();
        assert!(Arc::ptr_eq(old_base, new_base) && old_plane.same(new_plane));
        assert_ne!(fresh, discarded);
        assert!(e.preparing(fresh) && !e.preparing(discarded));
        packet(&mut e, FINAL, Some(true));
        assert!(!e.park(discarded));
        let (committed, ordinary) = e.cold_snapshot(0).unwrap();
        assert_eq!(committed, fresh);
        let (base, plane) = ordinary.plane_parts().unwrap();
        assert!(Arc::ptr_eq(new_base, base) && new_plane.same(plane));
        assert!(e.undo() && !e.park(fresh));
        assert!(e.redo() && !e.park(fresh));
        assert_eq!(sample(e.doc()), FINAL);
    }
}

#[test]
fn dropped_offer_allows_normal_local_commit_and_late_park_releases_old_pixels() {
    let mut e = editor();
    let old = Arc::downgrade(e.doc().current_plane().tile([0, 0]).unwrap());
    assert!(e.begin(spec()));
    let (id, offer) = e.prepare_live_snapshot(2, 0).unwrap();
    drop(offer);
    e.push(InkPoint::new(6.5, 7.5, 1., 1000));
    assert!(e.end());
    assert_ne!(sample(e.doc()), HIDDEN);
    let (key, ordinary) = e.cold_snapshot(0).unwrap();
    assert_eq!(key, id);
    drop(ordinary);
    let directory = e.plane_base.clone();
    assert!(old.upgrade().is_some());
    assert!(e.park(id));
    assert!(old.upgrade().is_none() && directory.upgrade().is_none());
}

#[test]
fn older_residents_and_even_parked_redos_precede_speculative_work() {
    let mut e = editor();
    assert!(e.begin(spec()));
    // A full invalidation without tile keys can still produce a resident.
    let replacement = e.doc().current_plane().clone();
    e.raster_update(replacement, Change::All, Some(true));
    assert_eq!(e.history_bytes(), 0);
    let (older, _) = e.cold_snapshot(0).unwrap();
    assert!(e.begin(spec()));
    assert!(e.prepare_live_snapshot(0, 0).is_none());
    assert!(e.park(older));
    let (id, _) = e.prepare_live_snapshot(2, 0).unwrap();
    packet(&mut e, FINAL, Some(true));
    assert!(e.undo() && !e.park(id));
    let (redo, _) = e.cold_snapshot(0).unwrap();
    assert!(e.park(redo));
    e.set_nonlinear_history(true);
    assert!(e.begin(spec()));
    assert!(e.prepare_live_snapshot(0, 0).is_none());
    e.cancel();
    assert_eq!(e.waiting_for(true), Some(redo));
    assert_eq!(e.waiting_for(false), Some(older));
}

#[test]
fn replacement_editor_and_target_cannot_adopt_a_late_receipt() {
    let mut e = editor();
    assert!(e.begin(spec()));
    let (old, late) = e.prepare_live_snapshot(2, 0).unwrap();
    e.cancel();
    let replacement = e.doc().clone();
    drop(e.adopt_remote(replacement).unwrap());
    assert!(e.begin(spec()));
    let (next, offer) = e.prepare_live_snapshot(2, 0).unwrap();
    let (old_base, old_plane) = late.plane_parts().unwrap();
    let (base, plane) = offer.plane_parts().unwrap();
    assert!(old_plane.same(plane) && !Arc::ptr_eq(old_base, base));
    e.cancel();
    assert!(e.activate(9) && e.begin(spec()));
    packet(&mut e, FINAL, Some(true));
    assert!(!e.park(old) && !e.park(next));
    assert!(e.undo());
    assert_eq!(e.doc().active, 9);
    assert_eq!(sample(&late.into_document()), HIDDEN);
}

#[test]
fn worker_only_mask_and_restoration_strokes_cannot_reserve_a_receipt() {
    let mut e = editor();
    assert!(e.begin(spec()));
    e.publish_raster_only();
    assert!(e.prepare_live_snapshot(0, 0).is_none());
    e.cancel();
    let source = HistoryInk::plain(Tiles::default(), e.doc().dimensions());
    assert!(e.begin_history(spec(), source));
    assert!(e.prepare_live_snapshot(0, 0).is_none());
    e.cancel();
    assert!(e.edit_mask(true) && e.begin(spec()));
    assert!(e.prepare_live_snapshot(0, 0).is_none());
    e.cancel();
    assert!(!e.can_undo() && !e.can_redo());
}

#[test]
fn mask_rows_across_tiles_survive_refusal_undo_and_replay_with_exact_defaults() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        for alpha in [0, 43_719, u16::MAX] {
            let mut doc = Document::new(201, 43, depth).unwrap();
            doc.edit_mask = true;
            doc.active_mut().mask_default = alpha;
            doc.active_mut().mask = Some(Tiles::default());
            doc.active_mut().pixels.row_mut(123, 20, 201)[0] = HIDDEN;
            let mut filled = doc.clone();
            for y in 0..43 {
                for x in [0, 128] {
                    filled.active_mut().mask.as_mut().unwrap().row_mut(x, y, 201)
                        .fill([0, 0, 0, alpha]);
                }
            }
            let mut sparse = Editor::new(doc);
            let mut dense = Editor::new(filled);
            let mut brush = spec();
            brush.color = if alpha == 0 { [65535; 4] } else { [0, 0, 0, 65535] };
            brush.brush.stabilization = 0.;
            if alpha == u16::MAX { brush.tool = Tool::Eraser; }
            let p = |x, time| InkPoint::new(x, 20.5, 0.87, time);
            let check = |e: &Editor| {
                assert!(e.doc().edit_mask);
                assert_eq!(e.doc().active_layer().mask_default, alpha);
                assert_eq!(e.doc().active_layer().pixels.pixel(123, 20), HIDDEN);
            };
            assert!(sparse.begin(brush.clone()));
            sparse.push(p(120.5, 0));
            sparse.test_stroke_memory().refuse();
            sparse.push(p(146.5, 10_000));
            assert!(!sparse.drawing() && sparse.stroke_refused());
            assert!(sparse.doc().current_plane().is_empty() && !sparse.can_undo());
            check(&sparse);
            for e in [&mut sparse, &mut dense] {
                assert!(e.begin(brush.clone()));
                e.pack_on_release();
                e.push(p(120.5, 0));
                e.push(p(130.5, 9_000));
                assert!(e.end_at(p(146.5, 18_000)));
                check(e);
            }
            let compare = |e: &Editor| {
                let want = dense.doc().current_plane();
                for y in 0..43 {
                    for x in [0, 128] {
                        assert_eq!(e.doc().current_plane().row(x, y, 201), want.row(x, y, 201));
                    }
                }
            };
            compare(&sparse);
            assert!(sparse.undo() && sparse.doc().current_plane().is_empty());
            check(&sparse);
            assert!(sparse.redo());
            compare(&sparse);
            check(&sparse);
        }
    }
}
