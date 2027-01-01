use super::*;
use crate::Selection;
use std::time::Instant;
mod live;

fn scene(count: usize) -> Document {
    let mut d = Document::new(16384, 16384, Depth::Sixteen).unwrap();
    d.layers.clear();
    for id in 1..=count as u64 {
        let mut l = Layer::empty(id, format!("Layer {id}"));
        l.metadata.insert("description".into(), format!("{{\"seed\":{id}}}").into());
        if id % 9 == 0 {
            l.pixels.row_mut(7, 0, d.width).fill([813; 4]);
            d.planes.insert(format!("mask-{id}"), l.pixels.clone());
        }
        d.layers.push(l);
    }
    d.active = count as u64;
    d.active_mut().mask = Some(Tiles::default());
    d.active_mut().mask_default = 43719;
    d.selection = Some(Selection::new(d.dimensions(), 59154));
    d.assets.insert("asset".into(), vec![23; 120].into());
    d.validate().unwrap();
    d
}

fn set(e: &mut Editor, level: u16) {
    let mut t = Tiles::default();
    t.row_mut(6, 7, 16384)[0] = [0, 0, 0, level];
    e.edit_plane("local", t, BTreeSet::from([[0, 0]])).unwrap();
}

fn current(d: &Document) -> u16 {
    d.current_plane().pixel(6, 7)[3]
}

fn version(e: &Editor, id: u64) -> Document {
    let HistoryValue::Live(doc) = e.history_value(id).unwrap() else { panic!("parked") };
    doc
}

#[test]
fn queued_plane_snapshot_shares_its_directory_and_survives_target_exchange() {
    let mut doc = scene(128);
    doc.edit_mask = true;
    doc.active_mut().mask.as_mut().unwrap().row_mut(6, 7, 16384)[0] = [0, 0, 0, 733];
    let mut e = Editor::new(doc);
    set(&mut e, 123);
    assert!(e.cold_snapshot(1).is_none());
    let Some(Resident::Plane(plane)) = &e.undo[0].doc else { panic!() };
    let base_refs = Arc::strong_count(&plane.base);
    let plane_refs = plane.pixels.owners();
    let other_refs = plane.base.layers[8].pixels.owners();
    let asset_refs = Arc::strong_count(&plane.base.assets["asset"]);
    let (id, pending) = e.cold_snapshot(0).unwrap();
    assert_eq!(Arc::strong_count(&plane.base), base_refs + 1);
    assert_eq!(plane.pixels.owners(), plane_refs + 1);
    assert_eq!(plane.base.layers[8].pixels.owners(), other_refs);
    assert_eq!(Arc::strong_count(&plane.base.assets["asset"]), asset_refs);
    let (eager_id, eager) = e.cold_candidate(0).unwrap();
    assert_eq!(eager_id, id);
    assert!(e.activate(2));
    assert!(e.undo());
    assert!(!e.park(id));
    assert!(e.redo());
    assert_eq!(e.doc().active, 2);
    let frozen = pending.into_document();
    assert!(frozen.edit_mask && frozen.active == 128);
    assert!(frozen.current_plane().same(eager.current_plane()));
    assert_eq!(current(&frozen), 733);
    assert_eq!(frozen.selection.unwrap().base(), 59154);
}

#[test]
fn deferred_full_snapshots_keep_old_and_redo_versions_across_a_branch() {
    let mut e = Editor::new(scene(3));
    e.add_layer().unwrap();
    let (old, before) = e.cold_snapshot(0).unwrap();
    let Resident::Full(held) = &before.0 else { panic!("expected a full edit") };
    let Some(Resident::Full(entry)) = &e.undo.back().unwrap().doc else { panic!("missing edit") };
    assert!(std::sync::Arc::ptr_eq(held, entry));
    assert_eq!(std::sync::Arc::strong_count(held), 2);
    assert!(e.undo());
    assert_eq!(std::sync::Arc::strong_count(held), 1);
    let (redo, after) = e.cold_snapshot(0).unwrap();
    assert_ne!(old, redo);
    assert_eq!(e.cold_candidate(0).unwrap().0, redo);
    set(&mut e, 83);
    assert!(!e.park(old) && !e.park(redo));
    assert_eq!(before.into_document().layers.len(), 3);
    assert_eq!(after.into_document().layers.len(), 4);
    assert_eq!(current(e.doc()), 83);
}

#[test]
fn hibernation_takes_bounded_neighbours_without_releasing_any_live_entry() {
    let mut e = Editor::new(scene(12));
    e.set_history_limit(64 << 20, 32);
    for v in 1..=6 { set(&mut e, v); }
    let first = e.hibernation_run().unwrap();
    assert_eq!(first.len(), 4);
    assert_eq!(e.parked().count(), 0);
    assert!(e.edit_mask(true));
    set(&mut e, 71);
    set(&mut e, 72);
    let mut saved = Vec::new();
    for (expected, (id, doc)) in first.enumerate() {
        assert_eq!(current(&doc), expected as u16);
        assert_eq!(doc.active, 12);
        assert!(!doc.edit_mask);
        assert_eq!(doc.assets["asset"].len(), 120);
        assert!(e.park(id));
        saved.push(doc);
    }
    assert_eq!(e.parked().count(), 4);
    let next: Vec<_> = e.hibernation_run().unwrap().collect();
    assert_eq!(next.len(), 2);
    assert_eq!([current(&next[0].1), current(&next[1].1)], [4, 5]);
    assert!(next.iter().all(|(_, d)| !d.edit_mask));
    assert_eq!(current(e.doc()), 72);
    assert!(e.undo());
    assert_eq!(current(e.doc()), 71);
    assert_eq!(current(&saved[3]), 3);
}

#[test]
fn retained_strokes_share_one_directory_but_never_pin_retired_pixels() {
    let mut d = scene(120);
    d.active_mut().pixels.row_mut(6, 7, 16384)[0] = [2048; 4];
    let first = Arc::downgrade(d.current_plane().tile([0, 0]).unwrap());
    let mut e = Editor::new(d);
    e.set_history_limit(6 * tiles::BYTES, 6);
    for i in 1..=16 { set(&mut e, i); }
    assert!(first.upgrade().is_none());
    let token = e.plane_base.clone();
    assert_eq!(token.strong_count(), 6);
    assert!(token.upgrade().unwrap().current_plane().is_empty());
    for i in (10..16).rev() {
        assert!(e.undo());
        assert_eq!(current(e.doc()), i);
        assert_eq!(token.strong_count(), 6);
    }
    assert!(!e.undo());
    for i in 11..=16 {
        assert!(e.redo());
        assert_eq!(current(e.doc()), i);
    }
    // Release every resident. The current editor only keeps a weak hint.
    while let Some((key, saved)) = e.cold_candidate(0) {
        assert!(saved.assets.contains_key("asset"));
        assert!(e.park(key));
    }
    assert!(token.upgrade().is_none());
    assert_eq!(e.history_bytes(), 0);
    assert!(e.suspendable());
    let doc = e.snapshot().1;
    let mut e = e.suspend().ok().unwrap().resume(doc);
    set(&mut e, 57);
    assert!(e.undo());
    assert_eq!(current(e.doc()), 16);
}

#[test]
fn switching_target_or_editing_any_metadata_invalidates_the_shared_run() {
    let mut e = Editor::new(scene(3));
    set(&mut e, 1);
    set(&mut e, 2);
    assert!(e.edit_mask(true));
    set(&mut e, 3);
    set(&mut e, 4);
    assert!(e.activate(2));
    set(&mut e, 5);
    e.edit("shape", |doc| {
        doc.layers[2].name = "updated".into();
        doc.selection = Some(Selection::new(doc.dimensions(), 13121));
        doc.assets.clear();
        doc.active_mut().metadata.clear();
        doc.planes.insert("alpha".into(), doc.layers[2].pixels.clone());
        Ok(())
    }).unwrap();
    set(&mut e, 7);
    let stored: Vec<_> = (0..=7).map(|i| version(&e, i)).collect();
    assert_eq!(stored.iter().map(current).collect::<Vec<_>>(), [0, 1, 0, 3, 0, 5, 5, 7]);
    let check = |d: &Document, i: usize| {
        assert_eq!(d.active, if i < 4 {3} else {2});
        assert_eq!(d.edit_mask, (2..4).contains(&i));
        assert_eq!(d.layers[2].pixels.pixel(6, 7)[3], i.min(2) as u16);
        assert_eq!(d.layers[2].mask.as_ref().unwrap().pixel(6, 7)[3], [0,0,0,3,4,4,4,4][i]);
        assert_eq!(d.layers[2].name == "updated", i >= 6);
        assert_eq!(d.selection.as_ref().unwrap().base(), if i < 6 {59154} else {13121});
        assert_eq!(d.assets.is_empty(), i >= 6);
        assert_eq!(d.planes.contains_key("alpha"), i >= 6);
        assert_eq!(d.layers[1].metadata.is_empty(), i >= 6);
        assert_eq!(current(d), current(&stored[i]));
    };
    for i in (0..7).rev() { assert!(e.undo()); check(e.doc(), i); }
    for i in 1..=7 { assert!(e.redo()); check(e.doc(), i); }
    for i in [2, 4, 0, 6, 7, 3] {
        e.jump_history(i as u64, None).unwrap();
        check(e.doc(), i);
    }
    e.set_nonlinear_history(true);
    set(&mut e, 9000);
    assert_eq!(current(e.doc()), 9000);
    assert!(e.undo());
    check(e.doc(), 7);
    e.jump_history(3, None).unwrap();
    check(e.doc(), 3);
    assert!(e.undo());
    check(e.doc(), 2);
}

#[test]
fn unpark_an_isolated_plane_after_several_neighbours_have_been_discarded() {
    let mut e = Editor::new(scene(32));
    for i in 1..=9 { set(&mut e, i); }
    let key = e.undo[4].key;
    let fourth = version(&e, 4);
    for k in [key, e.undo[2].key, e.undo[3].key, e.undo[5].key] {
        assert!(e.park(k));
    }
    assert!(e.jump_history(4, None).is_err());
    e.jump_history(4, Some((key, fourth))).unwrap();
    assert_eq!(current(e.doc()), 4);
    assert_eq!(e.doc().layers.len(), 32);
    set(&mut e, 27);
    assert!(e.undo());
    assert_eq!(current(e.doc()), 4);
    assert_eq!(e.parked().count(), 2);
    assert!(e.redo());
    assert_eq!(current(e.doc()), 27);
    assert!(e.doc().planes.contains_key("mask-27"));
}

#[test]
#[ignore = "release-only CPU and resident directory count"]
fn synthetic_descriptors_stroke_history() {
    // Isolate creation of an in-memory undo value, without raster or disk
    // work. Keep both values alive until after the timed region.
    for n in [1, 120, crate::MAX_LAYERS] {
        let mut e = Editor::new(scene(n));
        for i in 1..=128 { set(&mut e, i); }
        assert_eq!(e.plane_base.strong_count(), 128);
        let mut samples = [Vec::with_capacity(200), Vec::with_capacity(200)];
        for i in 0..200 {
            for full in [i % 2 == 0, i % 2 != 0] {
                let start = Instant::now();
                let (elapsed, level) = if full {
                    let old = std::hint::black_box(e.doc().clone());
                    (start.elapsed().as_nanos(), current(&old))
                } else {
                    let local = std::hint::black_box(e.capture_plane());
                    (start.elapsed().as_nanos(), local.pixels.pixel(6, 7)[3])
                };
                assert_eq!(level, 128);
                samples[usize::from(!full)].push(elapsed);
            }
        }
        for s in &mut samples { s.sort_unstable(); }
        for i in (0..128).rev() {
            assert!(e.undo());
            assert_eq!(current(e.doc()), i);
        }
        for i in 1..=128 {
            assert!(e.redo());
            assert_eq!(current(e.doc()), i);
        }
        let [before, after] = samples;
        println!(
            "measurement history_capture layers={n} pairs=200 resident_states=128 directories=1 old_p50_ns={} old_p95_ns={} new_p50_ns={} new_p95_ns={}",
            before[99], before[189], after[99], after[189]
        );
    }
}

#[test]
#[ignore = "release-only full metadata queue and consumer costs"]
fn synthetic_full_history_handoff() {
    // Oversize layer trees are rejected by the project format. Exercise
    // the actual upper boundary without adding a layer beyond it.
    let mut invalid = scene(1);
    invalid.layers.extend((2..=1024).map(|id| Layer::empty(id, "extra")));
    assert!(invalid.validate().is_err());
    for n in [24, 48, 128, 256, crate::MAX_LAYERS] {
        let mut editor = Editor::new(scene(n));
        editor.edit("rename", |doc| {
            doc.active_mut().name = "renamed".into();
            Ok(())
        }).unwrap();
        let Some(Resident::Full(entry)) = &editor.undo.back().unwrap().doc else { panic!("missing full edit") };
        let key = editor.undo.back().unwrap().key;
        for shared in [false, true, true, false, true, false] {
            let mut queue = std::time::Duration::ZERO;
            let mut consume = std::time::Duration::ZERO;
            for _ in 0..512 {
                let begin = Instant::now();
                let (id, snapshot) = if shared {
                    editor.cold_snapshot(0).unwrap()
                } else {
                    // Simulate queuing the complete eager directory.
                    let (id, doc) = editor.cold_candidate(0).unwrap();
                    (id, ColdSnapshot(Resident::full(doc)))
                };
                let ready = Instant::now();
                let Resident::Full(owner) = &snapshot.0 else { panic!("wrong record") };
                assert_eq!(Arc::ptr_eq(owner, entry), shared);
                let doc = std::hint::black_box(snapshot).into_document();
                consume += ready.elapsed();
                queue += ready.duration_since(begin);
                assert_eq!(key, id);
                assert_eq!(doc.layers.len(), n);
                assert_eq!(doc.layers.last().unwrap().name, entry.layers.last().unwrap().name);
                assert_eq!(doc.active_layer().mask_default, 43719);
                assert_eq!(doc.selection.as_ref().unwrap().base(), 59154);
            }
            eprintln!("handoff_full count={n} shared={shared} layer_bytes={} queue_ns={} consume_ns={}",
                std::mem::size_of::<Layer>(), queue.as_nanos() / 512, consume.as_nanos() / 512);
        }
    }
}
