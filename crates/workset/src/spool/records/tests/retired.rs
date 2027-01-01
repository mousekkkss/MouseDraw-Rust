use super::*;
use crate::codec::HEADER;
use crate::spool::{WriteIndex, Writer};
use mousedraw_canvas::{PIXELS, Tile, Tiles};
use std::sync::Arc;

#[test]
fn slot_548_can_split_after_the_alias_index_was_already_retired() {
    let retired = 543;
    let target = FIRST + 17 * WIDTH;
    assert_eq!(target, 548);
    let count = target + FIRST + 1;
    let word = |i: usize| [i as u16 + 1, 32709, 121, 0];
    let mut samples = vec![word(0); PIXELS];
    let mut tile = |i| {
        samples.fill(word(i));
        Arc::new(Tile::compact_samples(&samples, true).unwrap())
    };
    let mut old = Tiles::default();
    old.set([0, 0], Some(tile(count)));
    let mut inputs = [Tiles::default(), Tiles::default()];
    let coord = |i: usize| [(i % 32) as u32, (i / 32) as u32];
    for i in 0..retired { inputs[0].set(coord(i), Some(tile(i))); }
    for i in retired..count { inputs[1].set(coord(i - retired), Some(tile(i))); }
    let alias = inputs[1].tile(coord(target - retired)).cloned();
    inputs[1].set(coord(count - retired), alias);

    let dir = tempfile::tempdir().unwrap();
    let bytes = (HEADER + 8) as u64;
    let cap = (count as u64 + 1) * bytes;
    let disk = crate::Spool::new(dir.path(), cap).unwrap();
    let ctx = crate::Context::standalone();
    let previous = disk.store(&[old], &ctx).unwrap();
    let mut writer = Writer::new(&disk.disk, &ctx, Weak::new(), &inputs);
    writer.history = true;
    writer.index = Some(WriteIndex::for_history(&inputs));
    writer.plane(None).unwrap();
    assert_eq!(writer.created.len(), retired);
    // Reproduce the same index state without relying on randomized hash
    // bucket placement or the allocator's choice of a growth boundary.
    assert!(writer.reclaim_index("test_retire"));
    assert!(writer.index.is_none());
    fragmented(0, || writer.plane(None)).unwrap();
    assert_eq!(writer.created.len(), count);
    let archive = writer.finish().unwrap();
    assert_eq!(disk.index_fallbacks(), 1);
    assert_eq!(disk.used_bytes(), cap);
    assert_eq!(archive.disk_bytes(), count as u64 * bytes);
    assert_eq!(archive.page_count(), count + 1);
    let second = &archive.0.planes[1];
    let first = &second[target - retired].1;
    assert_eq!(first.offset, target as u64 * bytes);
    assert!(first.same_record(&second[count - retired].1));
    assert!(matches!(first.segment.records.leaf(target, false).unwrap().get(), Some(Block::Split(_))));
    drop(inputs);
    // Exercise the compact history decoder after the live witnesses expire.
    let loaded = archive.decode(&ctx, true, &[], None).unwrap();
    for i in 0..count {
        let (p, j) = if i < retired { (0, i) } else { (1, i - retired) };
        let page = loaded[p].tile(coord(j)).unwrap();
        assert_eq!(page.pixel(0), word(i));
        assert_eq!(page.pixel(PIXELS - 1), word(i));
    }
    assert!(Arc::ptr_eq(loaded[1].tile(coord(target - retired)).unwrap(),
        loaded[1].tile(coord(count - retired)).unwrap()));
    assert_eq!(previous.restore(&ctx).unwrap()[0].pixel(0, 0), word(count));
    drop((archive, previous));
    assert_eq!(disk.used_bytes(), 0);
}

#[test]
fn refused_piece_after_retirement_discards_the_append_but_keeps_the_prior_archive() {
    let dir = tempfile::tempdir().unwrap();
    let disk = crate::Spool::new(dir.path(), 1 << 20).unwrap();
    let ctx = crate::Context::standalone();
    let mut plane = Tiles::default();
    plane.row_mut(0, 0, 1)[0] = [71, 9, 124, 0];
    let old = disk.store(std::slice::from_ref(&plane), &ctx).unwrap();
    let used = disk.used_bytes();
    let mut inputs = [Tiles::default(), Tiles::default()];
    let target = FIRST + WIDTH;
    for i in 0..target {
        let page = Tile::compact_samples(&vec![[i as u16, 7, 19, 0]; PIXELS], true).unwrap();
        inputs[0].set([i as u32, 0], Some(Arc::new(page)));
    }
    inputs[1].row_mut(0, 0, 1)[0] = [912, 65531, 563, 0];
    let mut writer = Writer::new(&disk.disk, &ctx, Weak::new(), &inputs);
    writer.plane(None).unwrap();
    assert_eq!(writer.created.len(), target);
    let key = writer.created.get(0).unwrap().header.key;
    assert!(writer.reclaim_index("test_retire"));
    // The dense leaf is too large. Accept the split directory, then
    // deny only the first piece. A second attempt would wrongly succeed.
    REFUSE.set(Some((1, 1)));
    let result = fragmented(0, || writer.plane(None));
    assert!(REFUSE.get().is_none());
    assert!(matches!(result, Err(e) if e == NO_MEMORY));
    assert_eq!(writer.created.len(), target);
    drop(writer);
    assert!(disk.disk.find(key).is_none());
    assert_eq!(disk.index_fallbacks(), 0);
    assert_eq!(disk.used_bytes(), used);
    assert_eq!(old.restore(&ctx).unwrap()[0].pixel(0, 0), [71, 9, 124, 0]);
    assert_eq!(inputs[1].pixel(0, 0), [912, 65531, 563, 0]);
}

#[test]
fn indexless_writer_never_retries_parents_pieces_or_an_already_attempted_split() {
    let records = Records::default();
    let insert = |n| records.insert_with_retry(n, record(n), |request| {
        matches!(request, Retry::Fallback { can_split: true })
    }).map(drop);
    for n in [0, FIRST, FIRST + SMALL] {
        REFUSE.set(Some((0, 1)));
        assert_eq!(insert(n), Err(NO_MEMORY));
        assert!(REFUSE.get().is_none());
        assert!(records.get(n).is_none());
    }
    insert(FIRST).unwrap();
    let saved = records.get(FIRST).unwrap();
    let target = FIRST + WIDTH;
    fragmented(0, || {
        // A refusal of the smaller directory, then of its first piece.
        for after in [0, 1] {
            REFUSE.set(Some((after, 1)));
            assert_eq!(insert(target), Err(NO_MEMORY));
            assert!(REFUSE.get().is_none());
            assert!(records.get(target).is_none());
        }
        insert(target).unwrap();
        REFUSE.set(Some((0, 1)));
        assert_eq!(insert(target + FIRST), Err(NO_MEMORY));
        assert!(REFUSE.get().is_none());
        assert!(records.get(target + FIRST).is_none());
        // Force a successful split retry once. Subsequent leaves try
        // splitting automatically and cannot ask for a second retry.
        insert(target + WIDTH).unwrap();
        REFUSE.set(Some((0, 1)));
        assert_eq!(insert(target + WIDTH * 2), Err(NO_MEMORY));
        assert!(REFUSE.get().is_none());
        assert!(records.get(target + WIDTH * 2).is_none());
    });
    assert!(std::ptr::eq(saved, records.get(FIRST).unwrap()));
    assert_eq!(records.get(target).unwrap().offset, target as u64);
}

#[test]
fn record_split_preserves_cancellation_first_allocation_and_total_scan_bounds() {
    let dir = tempfile::tempdir().unwrap();
    let disk = crate::Spool::new(dir.path(), 1 << 20).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let ctx = crate::Context::from_stop(Arc::clone(&stop));
    let mut plane = Tiles::default();
    plane.row_mut(0, 0, 1)[0] = [7, 97, 1025, 65535];
    let inputs = [plane.clone(), plane];
    let mut writer = Writer::new(&disk.disk, &ctx, Weak::new(), &inputs);
    assert!(writer.reclaimable_index().is_none());
    assert!(!writer.record_retry(true));
    writer.index = None;
    assert!(!writer.record_retry(true));
    writer.plane(None).unwrap();
    assert!(!writer.record_retry(false));
    assert!(!writer.reclaim_index("test_no_retry"));
    writer.selection_pages = WriteIndex::SCAN_PAGES - 1;
    assert!(!writer.record_retry(true));
    writer.selection_pages -= 1;
    assert!(writer.record_retry(true));
    stop.store(true, Ordering::Release);
    assert!(!writer.record_retry(true));
    assert!(writer.finish().is_err());
    assert_eq!(disk.index_fallbacks(), 0);
    assert_eq!(disk.used_bytes(), 0);
}

#[test]
fn first_piece_denial_reclaims_once_without_repeating_the_append() {
    let target = FIRST + WIDTH;
    let color = |i: usize| [i as u16 + 1, 129, 65001, 0];
    let mut samples = vec![color(0); PIXELS];
    let mut inputs = [Tiles::default(), Tiles::default()];
    for i in 0..=target {
        samples.fill(color(i));
        let tile = Arc::new(Tile::compact_samples(&samples, true).unwrap());
        inputs[i / target].set([(i % target) as u32, 0], Some(tile));
    }
    let dir = tempfile::tempdir().unwrap();
    let bytes = (HEADER + 8) as u64;
    let cap = (target + 1) as u64 * bytes;
    let disk = crate::Spool::new(dir.path(), cap).unwrap();
    // First exceed the scan ceiling by one logical page, next refuse
    // both piece attempts, and finally allow only the post-reclaim one.
    for denials in [0, 2, 1] {
        let stop = Arc::new(AtomicBool::new(false));
        let ctx = crate::Context::from_stop(stop.clone());
        let mut writer = Writer::new(&disk.disk, &ctx, Weak::new(), &inputs);
        writer.plane(None).unwrap();
        assert_eq!(writer.created.len(), target);
        let key = writer.created.get(0).unwrap().header.key;
        writer.selection_pages = WriteIndex::SCAN_PAGES - (target + 1);
        assert!(writer.reclaimable_index().is_some());
        if denials == 0 {
            writer.selection_pages += 1;
            assert!(writer.reclaimable_index().is_none());
        } else {
            // Fragmentation refuses the dense block. Allow the smaller
            // directory, then refuse its first four-record piece.
            REFUSE.set(Some((1, denials)));
        }
        let result = fragmented(0, || writer.plane(None));
        assert!(REFUSE.get().is_none());
        assert_eq!(writer.index.is_some(), denials == 0);
        let records = &writer.created.files[0].segment.records;
        assert_eq!(records.leaf(target, false).unwrap().get().is_some(), denials != 0);
        if denials != 1 {
            assert!(matches!(result, Err(e) if e == NO_MEMORY));
            assert!(records.get(target).is_none());
            assert_eq!((writer.created.next_slot(), writer.created.len()), (target, target));
            if denials == 0 {
                writer.selection_pages -= 1;
                assert!(writer.reclaimable_index().is_some());
                stop.store(true, Ordering::Release);
                assert!(writer.reclaimable_index().is_none());
            }
            drop(writer);
            assert!(disk.disk.find(key).is_none());
            assert_eq!(disk.index_fallbacks(), 0);
        } else {
            result.unwrap();
            assert_eq!(records.get(target).unwrap().offset, target as u64 * bytes);
            assert_eq!((writer.created.next_slot(), writer.created.len()), (target + 1, target + 1));
            let archive = writer.finish().unwrap();
            assert_eq!(disk.index_fallbacks(), 1);
            assert_eq!((archive.disk_bytes(), disk.used_bytes()), (cap, cap));
            assert_eq!(archive.restore(&ctx).unwrap()[1].pixel(0, 0), color(target));
        }
        assert_eq!(disk.used_bytes(), 0);
    }
}
