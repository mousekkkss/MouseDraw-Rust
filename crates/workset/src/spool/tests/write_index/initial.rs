//! Refuse real scratch reserves, independently of OS timing or allocator bins.
use super::*;
use mousedraw_canvas::Editor;
use std::{collections::BTreeSet, sync::atomic::AtomicBool};

const DENY: (usize, bool) = (BYTES, true);
const PAGE: (usize, bool) = (BYTES, false);
const SOLID: (usize, bool) = (8, false);
const LIMIT: usize = 4 << 20;

// 127 background layers and 26 masks, 20 references each. Two allocations
// with identical invisible RGB force a complete collision comparison.
fn snapshot_editor() -> Editor {
    let mut d = Document::new(8192, 8192, Depth::Sixteen).unwrap();
    let mut t = Tiles::default();
    let shared = page(37);
    for x in 0..20 {
        let p = match x { 1 => page(37), 2 => page(38), _ => shared.clone() };
        t.set([x, 0], Some(p));
    }
    d.layers = (1..=128).map(|id| {
        let mut layer = Layer::empty(id, "synthetic");
        if id != 128 {
            layer.pixels = t.clone();
            if (id - 1) % 5 == 0 { layer.mask = Some(t.clone()); }
        }
        layer
    }).collect();
    d.active = 128;
    let mut editor = Editor::new(d);
    editor.edit_plane("ink", solid(721), BTreeSet::from([[0, 0]])).unwrap();
    editor
}

#[test]
fn first_capture_releases_empty_groups_before_restarting_a_large_history() {
    let ctx = Context::standalone();
    // Releasing the empty groups can help once. A second real refusal
    // still takes the original bounded writer restart. The last two
    // reserves in successful trials load and verify the equal candidate.
    const TRIALS: &[(&[(usize, bool)], Option<usize>)] = &[
        (&[DENY, DENY, PAGE, SOLID, PAGE], Some(0)),
        (&[DENY, DENY, DENY, PAGE, SOLID, PAGE], Some(1)),
        (&[DENY, DENY, DENY, DENY], None),
    ];
    for &(requests, expected) in TRIALS {
        let dir = tempdir().unwrap();
        let disk = Spool::new(dir.path(), 1 << 20).unwrap();
        let mut editor = snapshot_editor();
        let (id, snapshot) = editor.cold_snapshot(0).unwrap();
        let result = Codec::planned_reserves_for_test(requests, || {
            disk.freeze_snapshot(snapshot, None, LIMIT, &ctx)
        });
        assert_eq!(disk.last_scratch_failure(), Some(("scratch_pixels", 0)));
        assert_eq!(disk.index_fallbacks(), 0);
        assert_eq!(disk.scratch_restarts(), expected.unwrap_or(0));
        assert_eq!(editor.cold_snapshot(0).unwrap().0, id);
        assert_eq!(editor.doc().current_plane().pixel(0, 0)[0], 721);
        let Some(_) = expected else {
            assert_eq!(result.err().as_deref(), Some(SCRATCH_MEMORY));
            assert_eq!(disk.used_bytes(), 0);
            assert!(lock(&disk.disk.blocks).is_empty());
            assert!(editor.undo() && editor.doc().current_plane().is_empty());
            assert!(editor.redo());
            continue;
        };
        let archive = result.unwrap();
        assert_eq!(archive.page_count(), 3060);
        assert_eq!(archive.raw_bytes(), 3060 * BYTES);
        assert_eq!(disk.used_bytes(), 2 * (HEADER + 8) as u64);
        assert!(editor.park(id));
        let limit = archive.restore_bytes();
        assert!(limit <= LIMIT);
        assert!(archive.thaw_with_limit(&ctx, limit - 1).is_err());
        let old = archive.thaw_with_limit(&ctx, limit).unwrap();
        let first = old.layers[0].pixels.tile([0, 0]).unwrap();
        for t in planes(&old).take(153) {
            for (coord, tile) in t.iter() {
                if coord == [2, 0] {
                    assert_eq!(tile.pixel(17), [39, 405, 1317, 0]);
                } else {
                    assert!(Arc::ptr_eq(first, tile));
                    assert_eq!(tile.pixel(PIXELS - 1), [38, 405, 1317, 0]);
                }
            }
        }
        assert!(editor.resume_history(false, id, old).unwrap());
        assert!(editor.doc().current_plane().is_empty());
        assert!(editor.redo());
        assert_eq!(editor.doc().current_plane().pixel(0, 0)[0], 721);
        // A previous success cannot excuse a corrupt record on a later read.
        let block = &archive.0.pages.0.planes[0][0].1;
        lock(&block.segment.file).set_len(block.offset + HEADER as u64).unwrap();
        assert!(archive.thaw(&ctx).is_err());
        drop(archive);
        assert_eq!(disk.used_bytes(), 0);
    }
}

#[test]
fn first_capture_reclaims_only_unpublished_empty_groups_once_and_within_bounds() {
    let dir = tempdir().unwrap();
    let disk = Spool::new(dir.path(), 1 << 20).unwrap();
    let mut plane = Tiles::default();
    let shared = page(0);
    for i in 0..512 { plane.set([i % 32, i / 32], Some(shared.clone())); }
    let inputs = vec![plane; WriteIndex::SCAN_PAGES / 512];
    let mut selection = Selection::new([4096, 2048], 0);
    selection.row_mut(0, 0)[0] = 7;
    for (armed, stop, extra, reclaimed) in [
        (false, false, false, false),
        (true, true, false, false),
        (true, false, true, false),
        (true, false, false, true),
    ] {
        let ctx = Context::from_stop(Arc::new(AtomicBool::new(stop)));
        let mut writer = Writer::new(&disk.disk, &ctx, Weak::new(), &inputs)
            .with_selection(extra.then_some(&selection));
        writer.history = true;
        writer.unreserved_initial = armed;
        writer.index = Some(WriteIndex::for_history(&inputs));
        assert_eq!(writer.reclaim_initial_groups(), reclaimed);
        assert!(!writer.reclaim_initial_groups());
        assert_eq!(writer.index.as_mut().unwrap().release_empty_groups(), !reclaimed);
    }
    let mut index = WriteIndex::for_history(&inputs);
    let key = Codec::new().mask(&[7; PIXELS]).unwrap();
    assert!(index.remember_local(key, 8));
    assert!(!index.release_empty_groups());
    assert_eq!(index.local(&key), Some(8));
    assert!(!WriteIndex::default().release_empty_groups());
}
