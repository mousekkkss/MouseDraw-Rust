use super::*;
use mousedraw_canvas::{Depth, Editor, Layer};
use std::{collections::BTreeSet, sync::atomic::AtomicBool};
use tempfile::tempdir;

const WIDTH: u32 = 8192;
const LIMIT: usize = 8 << 20;

fn plane(value: u16, mask: bool) -> Tiles {
    let mut plane = Tiles::default();
    plane.row_mut(7, 31, WIDTH)[0] = if mask {
        [0, 0, 0, value]
    } else {
        // Invisible, straight RGBA16 is part of history too.
        [value, 47_903, 65_534, 0]
    };
    plane
}

fn scene(count: u64) -> Editor {
    let mut d = Document::new(WIDTH, WIDTH, Depth::Sixteen).unwrap();
    d.layers = (1..=count)
        .map(|id| Layer::empty(id, format!("合成图层 {id} · {}", "x".repeat(96))))
        .collect();
    d.active = count;
    d.layers[0].visible = false;
    d.layers[0].pixels = plane(501, false);
    d.active_mut().pixels = plane(1, false);
    d.active_mut().mask = Some(plane(271, true));
    d.active_mut().mask_default = 37_983;
    d.active_mut().metadata.insert("custom".into(), "[2,1]".into());
    d.metadata.insert("version".into(), "3".into());
    d.planes.insert("spot".into(), plane(903, false));
    d.assets.insert("payload".into(), vec![2, 81, 33].into());
    let mut alpha = Selection::new(d.dimensions(), 43_911);
    alpha.row_mut(WIDTH - 2, WIDTH - 1)[0] = 52_917;
    d.selection = Some(alpha);
    d.validate().unwrap();
    Editor::new(d)
}

fn stroke(e: &mut Editor, value: u16) {
    let data = plane(value, e.doc().edit_mask);
    e.edit_plane("paint", data, BTreeSet::from([[0, 0]])).unwrap();
}

fn check_scene(d: &Document, value: u16) {
    assert_eq!(d.dimensions(), [WIDTH; 2]);
    assert_eq!(d.depth, Depth::Sixteen);
    assert_eq!(d.active, d.layers.len() as u64);
    assert!(!d.edit_mask);
    assert_eq!(d.current_plane().pixel(7, 31), [value, 47_903, 65_534, 0]);
    assert_eq!(d.active_layer().mask_default, 37_983);
    assert_eq!(d.active_layer().mask.as_ref().unwrap().pixel(7, 31), [0, 0, 0, 271]);
    assert_eq!(d.active_layer().metadata["custom"].as_ref(), "[2,1]");
    assert!(!d.layers[0].visible);
    assert_eq!(d.layers[0].pixels.pixel(7, 31), [501, 47_903, 65_534, 0]);
    assert_eq!(d.metadata["version"].as_ref(), "3");
    assert_eq!(d.assets["payload"].as_ref(), &[2, 81, 33]);
    assert_eq!(d.planes["spot"].pixel(7, 31), [903, 47_903, 65_534, 0]);
    let s = d.selection.as_ref().unwrap();
    assert_eq!(s.base(), 43_911);
    assert_eq!(s.value(WIDTH - 2, WIDTH - 1), 52_917);
}

// Count only unique live Vec<Layer> backing storage and UTF-8 name buffers.
// This is a lower bound. It does not count map nodes, pixels or allocator padding.
fn directory_bytes(records: &[FrozenDocument]) -> (usize, usize, usize) {
    let (mut unique, mut layers, mut names) = (0, 0, 0);
    for (index, record) in records.iter().enumerate() {
        let doc = &record.0.metadata;
        if records[..index].iter().any(|prev| Arc::ptr_eq(&prev.0.metadata, doc)) {
            continue;
        }
        unique += 1;
        layers += doc.layers.capacity() * size_of::<Layer>();
        names += doc.layers.iter().map(|layer| layer.name.capacity()).sum::<usize>();
    }
    (unique, layers, names)
}

#[test]
fn eight_strokes_share_one_empty_directory_and_release_all_pixel_roots() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 16 << 20).unwrap();
    let ctx = Context::standalone();
    let mut e = scene(128);
    let original = Arc::downgrade(e.doc().current_plane().tile([0, 0]).unwrap());
    let hidden = Arc::downgrade(e.doc().layers[0].pixels.tile([0, 0]).unwrap());
    let extra = Arc::downgrade(e.doc().planes["spot"].tile([0, 0]).unwrap());
    let alpha = Arc::downgrade(e.doc().selection.as_ref().unwrap().shared_pages().next().unwrap().1);
    for step in 2..=9 { stroke(&mut e, step); }
    let mut control = Vec::new();
    let mut saved: Vec<FrozenDocument> = Vec::new();
    while let Some((id, snapshot)) = e.cold_snapshot(0) {
        // Run the old owned-directory route on exactly the same immutable state.
        let (again, eager) = e.cold_snapshot(0).unwrap();
        assert_eq!(again, id);
        let doc = eager.try_into_document().unwrap();
        let old = spool.freeze_owned_history(doc, control.last(), LIMIT, &ctx).unwrap();
        let new = spool.freeze_snapshot(snapshot, saved.last(), LIMIT, &ctx).unwrap();
        assert_eq!(old.restore_bytes(), new.restore_bytes());
        assert_eq!(old.page_count(), new.page_count());
        assert!(planes(&new.0.metadata).all(Tiles::is_empty));
        assert!(new.0.metadata.selection.is_none());
        assert!(new.0.source.upgrade().is_some());
        if let Some(prev) = saved.last() {
            assert!(Arc::ptr_eq(&prev.0.metadata, &new.0.metadata));
            assert!(prev.0.source.ptr_eq(&new.0.source));
        }
        control.push(old);
        saved.push(new);
        assert!(e.park(id));
        assert!(original.upgrade().is_none());
    }
    assert_eq!(saved.len(), 8);
    assert!(saved.iter().all(|record| record.0.source.upgrade().is_none()));
    check_scene(e.doc(), 9);
    drop(e);
    assert!(hidden.upgrade().is_none());
    assert!(extra.upgrade().is_none());
    assert!(alpha.upgrade().is_none());

    let (before, old_layers, old_names) = directory_bytes(&control);
    let (after, layers, names) = directory_bytes(&saved);
    assert_eq!((before, after), (8, 1));
    assert!(layers > 0 && names > 0 && layers < old_layers && names < old_names);
    eprintln!(
        "snapshot_dirs records={before} shared={} layer_capacity_bytes={old_layers}->{layers} name_capacity_bytes={old_names}->{names}",
        before - after
    );
    drop(control);
    for (i, record) in saved.iter().enumerate().rev() {
        let d = record.thaw_with_limit(&ctx, record.restore_bytes()).unwrap();
        check_scene(&d, i as u16 + 1);
    }
}

fn same_state(expected: &Document, got: &Document) {
    assert_eq!((got.active, got.edit_mask), (expected.active, expected.edit_mask));
    assert_eq!(got.assets, expected.assets);
    assert_eq!(got.metadata, expected.metadata);
    assert_eq!(got.layers.len(), expected.layers.len());
    for (a, b) in expected.layers.iter().zip(&got.layers) {
        assert_eq!((a.id, &a.name, a.visible), (b.id, &b.name, b.visible));
        assert_eq!((a.mask.is_some(), a.mask_default), (b.mask.is_some(), b.mask_default));
        assert_eq!(a.metadata, b.metadata);
    }
    assert!(expected.planes.keys().eq(got.planes.keys()));
    for (before, after) in planes(expected).zip(planes(got)) {
        assert_eq!(before.len(), after.len());
        for (key, tile) in before.iter() {
            assert!(tile.read_pixels() == after.tile(key).unwrap().read_pixels());
        }
    }
    let (a, b) = (expected.selection.as_ref().unwrap(), got.selection.as_ref().unwrap());
    assert_eq!(a.base(), b.base());
    assert!(a.iter().eq(b.iter()));
}

#[test]
fn mask_layer_name_and_order_changes_never_reuse_a_different_base() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 16 << 20).unwrap();
    let ctx = Context::standalone();
    let mut e = scene(4);
    for v in [11, 12] { stroke(&mut e, v); }
    assert!(e.edit_mask(true));
    for v in [21, 22] { stroke(&mut e, v); }
    assert!(e.activate(2));
    for v in [31, 32] { stroke(&mut e, v); }
    e.edit("rename", |d| {
        d.active_mut().name = "renamed".into();
        Ok(())
    }).unwrap();
    for v in [41, 42] { stroke(&mut e, v); }
    e.edit("reorder", |d| {
        d.layers.swap(1, 3);
        Ok(())
    }).unwrap();
    for v in [51, 52] { stroke(&mut e, v); }

    // None denotes a full metadata edit. After it, deliberately offer
    // the last *plane* receipt with the old name or order as the hint.
    let groups = [
        Some(0), Some(0), Some(1), Some(1), Some(2), Some(2), None,
        Some(3), Some(3), None, Some(4), Some(4),
    ];
    let mut saved: Vec<FrozenDocument> = Vec::new();
    let mut prior: Option<usize> = None;
    for (i, group) in groups.iter().enumerate() {
        let (key, snapshot) = e.cold_snapshot(0).unwrap();
        let (check, expected) = e.cold_candidate(0).unwrap();
        assert_eq!(check, key);
        let hint = prior.map(|index| &saved[index]);
        for (j, old) in saved.iter().enumerate() {
            assert_eq!(old.matches_directory(&snapshot), group.is_some() && group == &groups[j]);
        }
        let receipt = spool.freeze_snapshot(snapshot, hint, LIMIT, &ctx).unwrap();
        for (j, old) in saved.iter().enumerate() {
            let same_run = group.is_some() && group == &groups[j];
            assert_eq!(Arc::ptr_eq(&old.0.metadata, &receipt.0.metadata), same_run);
        }
        assert!(e.park(key));
        same_state(&expected, &receipt.thaw(&ctx).unwrap());
        saved.push(receipt);
        if group.is_some() { prior = Some(i); }
    }
    assert!(e.cold_snapshot(0).is_none());
    drop(e);
    let mask = saved[3].thaw(&ctx).unwrap();
    assert!(mask.edit_mask);
    assert_eq!(mask.current_plane().pixel(7, 31), [0, 0, 0, 21]);
    assert_eq!(mask.active_layer().pixels.pixel(7, 31)[0], 12);
    let last = saved.last().unwrap().thaw(&ctx).unwrap();
    assert_eq!(last.layers[3].id, 2);
    assert_eq!(last.layers[3].name, "renamed");
    assert_eq!(last.current_plane().pixel(7, 31)[0], 51);
}

#[test]
fn first_write_counts_unchanged_layers_and_masks_without_a_previous_directory() {
    let large = |v: &[usize]| super::large_initial_write(v.iter().copied());
    assert!(!large(&[]));
    assert!(!large(&[0, 2047]));
    assert!(!large(&[20; 102]));
    assert!(large(&[0, 1024, 1024]));
    assert!(large(&[20; 153]));
    assert!(large(&[1, usize::MAX]));
    let stop = [2047usize, 1].into_iter().chain(std::iter::from_fn(|| panic!("past threshold")));
    assert!(super::large_initial_write(stop));
}

#[test]
fn moderate_strokes_reserve_capture_only_behind_a_large_prior_directory() {
    for (active, previous, claim) in [
        (0, usize::MAX, false), (127, 3060, false), (128, 1023, false),
        (128, 1024, true), (157, 3060, true), (176, 3234, true),
        (511, 0, false), (512, 0, true), (usize::MAX, usize::MAX, true),
    ] {
        assert_eq!(super::anticipate_capture(active, previous), claim);
    }
}

#[test]
fn expired_base_is_not_revived_by_an_identical_new_directory() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 16 << 20).unwrap();
    let ctx = Context::standalone();
    let mut e = scene(4);
    stroke(&mut e, 2);
    let (id, s) = e.cold_snapshot(0).unwrap();
    let first = spool.freeze_snapshot(s, None, LIMIT, &ctx).unwrap();
    assert!(e.park(id));
    assert!(first.0.source.upgrade().is_none());
    // The current editor has only a weak hint. Its next stroke captures
    // an independent directory despite identical layer IDs and names.
    stroke(&mut e, 3);
    let (id, s) = e.cold_snapshot(0).unwrap();
    assert!(!first.matches_directory(&s));
    let second = spool.freeze_snapshot(s, Some(&first), LIMIT, &ctx).unwrap();
    assert!(!Arc::ptr_eq(&first.0.metadata, &second.0.metadata));
    assert!(!first.0.source.ptr_eq(&second.0.source));
    assert!(e.park(id));
    assert!(second.0.source.upgrade().is_none());
    drop(e);
    check_scene(&first.thaw(&ctx).unwrap(), 1);
    check_scene(&second.thaw(&ctx).unwrap(), 2);
}

#[test]
fn denied_or_cancelled_second_snapshot_keeps_the_first_and_retries_before_undo() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 16 << 20).unwrap();
    let ctx = Context::standalone();
    let mut e = scene(4);
    stroke(&mut e, 2);
    stroke(&mut e, 3);
    let (old_key, s) = e.cold_snapshot(0).unwrap();
    let old = spool.freeze_snapshot(s, None, LIMIT, &ctx).unwrap();
    assert!(e.park(old_key));
    let (new_key, candidate) = e.cold_candidate(0).unwrap();
    let bytes = Spool::restore_charge(&candidate);
    drop(candidate);
    let stopped = Context::from_stop(Arc::new(AtomicBool::new(true)));
    for (limit, context) in [(bytes - 1, &ctx), (bytes, &stopped)] {
        let (key, next) = e.cold_snapshot(0).unwrap();
        assert_eq!(key, new_key);
        assert!(spool.freeze_snapshot(next, Some(&old), limit, context).is_err());
        assert!(e.parked().eq([old_key]));
        assert_eq!(e.waiting_for(false), None);
        check_scene(e.doc(), 3);
        check_scene(&old.thaw(&ctx).unwrap(), 1);
    }
    let (key, retry) = e.cold_snapshot(0).unwrap();
    assert_eq!(key, new_key);
    let new = spool.freeze_snapshot(retry, Some(&old), bytes, &ctx).unwrap();
    assert!(Arc::ptr_eq(&old.0.metadata, &new.0.metadata));
    assert_eq!(new.restore_bytes(), bytes);
    assert!(e.park(new_key));
    assert!(new.thaw_with_limit(&ctx, bytes - 1).is_err());
    assert!(!e.resume_history(false, old_key, old.thaw(&ctx).unwrap()).unwrap());
    for (key, saved, expected) in [(new_key, &new, 2), (old_key, &old, 1)] {
        assert_eq!(e.waiting_for(false), Some(key));
        let request = saved.history_read(e.doc());
        let limit = request.restore_bytes();
        let state = spool.restore_history(request, &ctx, limit).unwrap();
        assert!(e.resume_history(false, key, state).unwrap());
        check_scene(e.doc(), expected);
    }
    for expected in [2, 3] {
        assert!(e.redo());
        check_scene(e.doc(), expected);
    }
    check_scene(&old.thaw(&ctx).unwrap(), 1);
    check_scene(&new.thaw(&ctx).unwrap(), 2);
}

#[test]
fn replacement_plane_aliases_an_extension_under_the_exact_shared_budget() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 16 << 20).unwrap();
    let ctx = Context::standalone();
    let mut e = scene(4);
    let spot = e.doc().planes["spot"].clone();
    e.edit_plane("copy", spot, BTreeSet::from([[0, 0]])).unwrap();
    stroke(&mut e, 3);
    let (id, first) = e.cold_snapshot(0).unwrap();
    let old = spool.freeze_snapshot(first, None, LIMIT, &ctx).unwrap();
    assert!(e.park(id));
    let (id, candidate) = e.cold_candidate(0).unwrap();
    let full = Spool::restore_charge(&candidate);
    let shared = alias_charge(&candidate, full).unwrap();
    assert!(shared < full);
    assert!(Arc::ptr_eq(
        candidate.current_plane().tile([0, 0]).unwrap(),
        candidate.planes["spot"].tile([0, 0]).unwrap(),
    ));
    drop(candidate);
    let (_, denied) = e.cold_snapshot(0).unwrap();
    assert!(spool.freeze_snapshot(denied, Some(&old), shared - 1, &ctx).is_err());
    let (key, next) = e.cold_snapshot(0).unwrap();
    assert_eq!(key, id);
    let new = spool.freeze_snapshot(next, Some(&old), shared, &ctx).unwrap();
    assert_eq!(new.restore_bytes(), shared);
    assert!(Arc::ptr_eq(&old.0.metadata, &new.0.metadata));
    assert!(e.park(key));
    drop(e);
    let mut thawed = new.thaw_with_limit(&ctx, shared).unwrap();
    check_scene(&thawed, 903);
    assert!(Arc::ptr_eq(
        thawed.current_plane().tile([0, 0]).unwrap(),
        thawed.planes["spot"].tile([0, 0]).unwrap(),
    ));
    thawed.active_mut().pixels.row_mut(7, 31, WIDTH)[0] = [1; 4];
    assert_eq!(thawed.planes["spot"].pixel(7, 31), [903, 47_903, 65_534, 0]);
    check_scene(&old.thaw(&ctx).unwrap(), 1);
    check_scene(&new.thaw(&ctx).unwrap(), 903);
}

thread_local! {
    static READBACK_DENIAL: std::cell::Cell<Option<(&'static str, usize, bool)>> =
        const { std::cell::Cell::new(None) };
}

pub(in crate::spool) fn before_readback() -> Result<(), String> {
    if let Some((reason, count, allow_last)) = READBACK_DENIAL.get() {
        if count == 0 {
            assert!(allow_last, "unexpected extra writer after {reason}");
            READBACK_DENIAL.set(Some((reason, 0, false)));
            return Ok(());
        }
        READBACK_DENIAL.set(Some((reason, count - 1, allow_last)));
        return Err(reason.into());
    }
    Ok(())
}

fn deny_readback<T>(reason: &'static str, count: usize, allow_last: bool, f: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) { READBACK_DENIAL.set(None); }
    }
    assert!(READBACK_DENIAL.replace(Some((reason, count, allow_last))).is_none());
    let _reset = Reset;
    let result = f();
    assert_eq!(READBACK_DENIAL.get(), Some((reason, 0, false)));
    result
}

#[test]
fn only_scratch_refusal_can_restart_an_unpublished_history_writer_once() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 16 << 20).unwrap();
    let ctx = Context::standalone();
    let mut e = scene(4);
    stroke(&mut e, 2);
    stroke(&mut e, 3);
    let (first, snapshot) = e.cold_snapshot(0).unwrap();
    let old = spool.freeze_snapshot(snapshot, None, LIMIT, &ctx).unwrap();
    assert!(e.park(first));
    let used = spool.used_bytes();
    assert_ne!(used, 0);
    let second = e.cold_candidate(0).unwrap().0;
    for (reason, times) in [(SCRATCH_MEMORY, 2), (BAD, 1), (NO_MEMORY, 1), (FULL, 1), (WRITE, 1)] {
        let (key, next) = e.cold_snapshot(0).unwrap();
        assert_eq!(key, second);
        let result = deny_readback(reason, times, false, || {
            spool.freeze_snapshot(next, Some(&old), LIMIT, &ctx)
        });
        assert_eq!(result.err().as_deref(), Some(reason));
        assert_eq!(spool.used_bytes(), used);
        assert_eq!(spool.scratch_restarts(), 0);
        assert!(e.parked().eq([first]));
        check_scene(e.doc(), 3);
        check_scene(&old.thaw(&ctx).unwrap(), 1);
    }
    let (key, next) = e.cold_snapshot(0).unwrap();
    assert_eq!(key, second);
    let new = deny_readback(SCRATCH_MEMORY, 1, true, || {
        spool.freeze_snapshot(next, Some(&old), LIMIT, &ctx)
    }).unwrap();
    assert_eq!(spool.scratch_restarts(), 1);
    assert!(e.park(second));
    for (key, record, value) in [(second, &new, 2), (first, &old, 1)] {
        assert_eq!(e.waiting_for(false), Some(key));
        assert!(e.resume_history(false, key, record.thaw(&ctx).unwrap()).unwrap());
        check_scene(e.doc(), value);
    }
    for value in [2, 3] {
        assert!(e.redo());
        check_scene(e.doc(), value);
    }
    drop((e, old, new));
    assert_eq!(spool.used_bytes(), 0);
}

#[test]
fn failed_page_reservation_stops_before_replaying_the_directory() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 16 << 20).unwrap();
    let ctx = Context::standalone();
    let mut e = scene(4);
    stroke(&mut e, 2);
    let (first, snapshot) = e.cold_snapshot(0).unwrap();
    let result = Codec::deny_capture_twice_for_test(|| {
        spool.freeze_snapshot(snapshot, None, LIMIT, &ctx)
    });
    assert_eq!(result.err().as_deref(), Some(SCRATCH_MEMORY));
    assert_eq!(spool.last_scratch_failure(), Some(("scratch_pixels", 0)));
    assert_eq!(spool.used_bytes(), 0);
    assert_eq!(spool.scratch_restarts(), 0);
    let (key, next) = e.cold_snapshot(0).unwrap();
    assert_eq!(key, first);
    check_scene(e.doc(), 2);
    let saved = spool.freeze_snapshot(next, None, LIMIT, &ctx).unwrap();
    assert!(e.park(key));
    check_scene(&saved.thaw(&ctx).unwrap(), 1);
    assert_eq!(spool.scratch_restarts(), 0);
}

#[test]
fn first_page_moves_from_admission_to_the_storage_worker_and_obeys_trim() {
    let dir = tempdir().unwrap();
    let mut few = scene(47);
    stroke(&mut few, 9);
    assert!(FirstCapture::reserve(&few.cold_snapshot(0).unwrap().1).is_none());
    let mut e = scene(48);
    stroke(&mut e, 2);
    let (id, snapshot) = e.cold_snapshot(0).unwrap();
    assert!(Codec::deny_initial_for_test(|| FirstCapture::reserve(&snapshot)).is_none());
    let only = FirstCapture::reserve(&snapshot).unwrap();
    assert!(only.0.is_empty());
    assert_eq!(only.0.capacity(), mousedraw_canvas::tiles::BYTES);
    let path = dir.path().join("spool");
    assert!(!path.exists());
    let spool = std::thread::spawn(move || only.open(path, 16 << 20).unwrap()).join().unwrap();
    let lease = || buffers::Workspace::take(Arc::downgrade(&spool.buffers));
    {
        let mut scratch = lease();
        assert_eq!(scratch.reserved(), mousedraw_canvas::tiles::BYTES);
        let tile = e.doc().active_layer().pixels.tile([0, 0]).unwrap();
        scratch.pixels(tile).unwrap();
        assert_eq!(scratch.reserved(), mousedraw_canvas::tiles::BYTES);
    }
    let ctx = Context::standalone();
    let saved = spool.freeze_snapshot(snapshot, None, LIMIT, &ctx).unwrap();
    assert!(e.park(id));
    assert!(spool.buffer_expiry().is_some());
    spool.release_buffers();
    assert_eq!(lease().reserved(), 0);
    check_scene(&saved.thaw(&ctx).unwrap(), 1);
    check_scene(e.doc(), 2);
    assert_eq!(spool.last_scratch_failure(), None);
    assert_eq!(spool.scratch_restarts(), 0);
}

#[test]
fn empty_active_plane_with_a_large_backdrop_is_eligible_without_pixel_access() {
    let mut d = Document::new(WIDTH, WIDTH, Depth::Sixteen).unwrap();
    d.layers = (1..=128).map(|id| Layer::empty(id, "empty")).collect();
    d.active = 128;
    d.layers[0].pixels = plane(119, false);
    let mut e = Editor::new(d);
    stroke(&mut e, 2);
    let (_, snapshot) = e.cold_snapshot(0).unwrap();
    assert!(snapshot.plane_parts().unwrap().1.is_empty());
    let page = FirstCapture::reserve(&snapshot).unwrap();
    drop(page);
    assert!(e.undo() && e.doc().current_plane().is_empty());
    assert!(e.redo());
    assert_eq!(e.doc().current_plane().pixel(7, 31)[0], 2);
}
