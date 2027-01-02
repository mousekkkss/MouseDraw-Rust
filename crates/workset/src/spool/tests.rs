use super::*;
use crate::{Priority, Scheduler, codec::HEADER};
use mousedraw_canvas::{Depth, Layer, PIXELS, tiles::BYTES};
use tempfile::tempdir;

fn solid(n: u16) -> Tiles {
    let mut plane = Tiles::default();
    let tile = Tile::from_pixels(vec![[n, 39, 500, 65535]; PIXELS]).unwrap();
    plane.set([0, 0], Some(Arc::new(tile)));
    plane
}

fn noise() -> Tiles {
    let mut seed = 1187_u32;
    let mut pixels = Vec::with_capacity(PIXELS);
    for _ in 0..PIXELS {
        pixels.push(std::array::from_fn(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as u16
        }));
    }
    let mut plane = Tiles::default();
    plane.set([1, 2], Some(Arc::new(Tile::from_pixels(pixels).unwrap())));
    plane
}

#[test]
fn returning_anonymous_planes_to_disk_never_changes_the_restore_charge() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 24 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(2048, 1024, Depth::Sixteen).unwrap();
    for n in 0..128u32 {
        let words: Vec<_> = (0..PIXELS).map(|i| {
            let a = (i as u16).wrapping_mul(2717);
            [n as u16, 321, if n%2 == 0 { a.rotate_left(6) } else { 721 }, a]
        }).collect();
        let tile = Tile::compact_samples(&words, true).unwrap();
        doc.active_mut().pixels.set([n%16, n/16], Some(Arc::new(tile)));
    }
    let cost = Spool::restore_charge(&doc);
    let stored = spool.freeze_history(&doc, None, cost, &ctx).unwrap();
    drop(doc);
    let pool = Scheduler::new(1, 2, 24 << 20).unwrap();
    pool.set_parallel_limits(Some((12 << 20, 1)));
    let next = pool.submit(Priority::Interactive, cost, move |c| {
        assert!(c.prefer_compact_tiles());
        stored.thaw_with_limit(c, cost)
    }).unwrap().join().unwrap();
    assert_eq!(next.current_plane().pixel(15*128+1,7*128), [127,321,721,2717]);
    assert_eq!(Spool::restore_charge(&next), cost);
    assert!(spool.freeze_history(&next, None, cost - 1, &ctx).is_err());
    let second = spool.freeze_history(&next, None, cost, &ctx).unwrap();
    assert_eq!(second.restore_bytes(), cost);
    assert!(second.thaw_with_limit(&ctx, cost - 1).is_err());
}

#[test]
fn adjacent_history_steps_share_reloaded_pages_after_the_original_expires() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 4 << 20).unwrap();
    let ctx = Context::standalone();
    let shared = noise();
    let origin = Arc::downgrade(shared.tile([1, 2]).unwrap());
    let a = spool.store(&[shared.clone(), solid(1)], &ctx).unwrap();
    let b = spool.store(&[shared, solid(2)], &ctx).unwrap();
    assert!(origin.upgrade().is_none());
    let mut earlier = a.restore(&ctx).unwrap();
    let later = b.restore(&ctx).unwrap();
    let page = earlier[0].tile([1, 2]).unwrap();
    assert!(Arc::ptr_eq(page, later[0].tile([1, 2]).unwrap()));
    assert_eq!(earlier[1].pixel(0, 0)[0], 1);
    assert_eq!(later[1].pixel(0, 0)[0], 2);
    let live = Arc::downgrade(page);
    let expected = later[0].pixel(128, 256);
    earlier[0].row_mut(128, 256, 256)[0] = [91, 23, 71, 0];
    assert_eq!(later[0].pixel(128, 256), expected);
    drop(later);
    assert!(live.upgrade().is_none());
    assert_eq!(a.restore(&ctx).unwrap()[0].pixel(128, 256), expected);
}

#[test]
fn restored_selections_share_coverage_without_pinning_or_mutating_history() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(192, 128, Depth::Sixteen).unwrap();
    let mut mask = Selection::new(doc.dimensions(), 0);
    mask.row_mut(129, 1)[0] = 41177;
    let original = Arc::downgrade(mask.shared_pages().next().unwrap().1);
    doc.selection = Some(mask);
    let first = spool.freeze(&doc, &ctx).unwrap();
    doc.active_mut().pixels.row_mut(2, 1, 192)[0] = [99; 4];
    let last = spool.freeze(&doc, &ctx).unwrap();
    drop(doc);
    assert!(original.upgrade().is_none());
    let mut a = first.thaw(&ctx).unwrap().selection.unwrap();
    let b = last.thaw(&ctx).unwrap().selection.unwrap();
    let decoded = Arc::downgrade(b.shared_pages().next().unwrap().1);
    assert!(std::ptr::eq(
        a.page([1, 0]).unwrap(),
        b.page([1, 0]).unwrap()
    ));
    a.invert();
    assert_eq!(a.value(129, 1), !41177);
    assert_eq!(b.value(129, 1), 41177);
    drop(b);
    assert!(decoded.upgrade().is_none());
    let mut c = first.thaw(&ctx).unwrap().selection.unwrap();
    c.row_mut(129, 1)[0] = 7;
    assert_eq!(
        last.thaw(&ctx).unwrap().selection.unwrap().value(129, 1),
        41177
    );
    assert!(SelectionPage::new(vec![8; PIXELS - 1]).is_err());
    let valid = Arc::new(SelectionPage::new(vec![0; PIXELS]).unwrap());
    assert!(c.set_shared_page([2, 0], valid.clone()).is_err());
    c.set_shared_page([1, 0], valid).unwrap();
    assert_eq!(c.bytes(), 0);
}

#[test]
fn concurrent_restores_reuse_one_page_and_release_it_after_the_last_reader() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 1 << 20).unwrap();
    let archive = spool.store(&[noise()], &Context::standalone()).unwrap();
    let start = std::sync::Barrier::new(4);
    let readers = std::thread::scope(|workers| {
        let readers: Vec<_> = (0..4)
            .map(|_| {
                workers.spawn(|| {
                    start.wait();
                    let planes = archive.restore(&Context::standalone()).unwrap();
                    Arc::clone(planes[0].tile([1, 2]).unwrap())
                })
            })
            .collect();
        readers
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    let page = Arc::downgrade(&readers[0]);
    assert!(readers.iter().all(|tile| Arc::ptr_eq(tile, &readers[0])));
    drop(readers);
    assert!(page.upgrade().is_none());
    assert!(archive.restore(&Context::standalone()).is_ok());
}

#[test]
fn reloading_a_live_page_still_verifies_its_backing_bytes() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let data = spool.store(&[solid(12)], &ctx).unwrap();
    let first = data.restore(&ctx).unwrap();
    let block = &data.0.planes[0][0].1;
    lock(&block.segment.file).set_len(block.offset + 2).unwrap();
    assert!(data.restore(&ctx).is_err());
    assert_eq!(first[0].pixel(0, 0)[0], 12);
}

#[test]
fn a_verified_replacement_is_reused_and_detached_before_the_next_mutation() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let a = spool.store(&[solid(26)], &ctx).unwrap();
    let mut replaced = solid(26);
    let b = spool.store(std::slice::from_ref(&replaced), &ctx).unwrap();
    assert_eq!(spool.used_bytes(), HEADER as u64 + 8);
    let previous = a.restore(&ctx).unwrap();
    assert!(Arc::ptr_eq(
        previous[0].tile([0, 0]).unwrap(),
        replaced.tile([0, 0]).unwrap()
    ));
    drop(previous);
    replaced.row_mut(0, 0, EDGE)[0] = [19; 4];
    assert_eq!(b.restore(&ctx).unwrap()[0].pixel(0, 0)[0], 26);
}

#[test]
fn constrained_restore_keeps_packed_pages_shared_and_only_inflates_edited_pixels() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 10 << 20).unwrap();
    let page = solid(621);
    let alias = page.clone();
    let data = spool.store(&[page, alias, noise()], &Context::standalone()).unwrap();
    let pool = Scheduler::new(1, 4, 8 * BYTES).unwrap();
    pool.set_parallel_limits(Some((2 * BYTES, 1)));
    let mut planes = pool.submit(Priority::Interactive, 3 * BYTES, move |ctx| {
        assert!(data.restore_with_limit(ctx, 3 * BYTES - 1).is_err());
        data.restore_with_limit(ctx, 3 * BYTES)
    }).unwrap().join().unwrap();
    assert!(Arc::ptr_eq(planes[0].tile([0, 0]).unwrap(), planes[1].tile([0, 0]).unwrap()));
    assert_eq!(planes[2].tile([1, 2]).unwrap().buffer_bytes(), BYTES);
    planes[0].row_mut(1, 3, 128)[0] = [77; 4];
    assert_eq!(planes[1].pixel(1, 3), [621, 39, 500, 65535]);
    assert!(planes[1].tile([0, 0]).unwrap().buffer_bytes() < BYTES / 8);
    assert_eq!(planes[0].tile([0, 0]).unwrap().buffer_bytes(), BYTES);
}

#[test]
fn freezing_releases_pixels_and_restores_masks_selection_and_invisible_rgb() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 10 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(200, 133, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(0, 0, 200)[0] = [1, 62341, 300, 0];
    doc.active_mut().pixels.row_mut(198, 132, 200)[0] = [13, 107, 2208, 32200];
    let original = Arc::downgrade(doc.active_layer().pixels.tile([0, 0]).unwrap());
    let mut upper = Layer::empty(2, "透明细节");
    upper.mask_default = 65535;
    upper.mask = Some(Tiles::default());
    upper
        .mask
        .as_mut()
        .unwrap()
        .row_mut_with(150, 120, 200, [0, 0, 0, 65535])[0] = [0, 0, 0, 155];
    upper.visible = false;
    doc.layers.push(upper);
    let mut selection = Selection::new(doc.dimensions(), 65535);
    selection.row_mut(199, 132)[0] = 714;
    doc.selection = Some(selection);
    let frozen = spool.freeze(&doc, &ctx).unwrap();
    assert_eq!(frozen.page_count(), 4);
    assert_eq!(frozen.raw_bytes(), BYTES * 3 + PIXELS * 2);
    assert!(frozen.disk_bytes() < (frozen.raw_bytes() / 4) as u64);
    drop(doc);
    assert!(original.upgrade().is_none());
    assert!(
        frozen
            .thaw_with_limit(&ctx, frozen.raw_bytes() - 1)
            .is_err()
    );
    let revived = frozen.thaw(&ctx).unwrap();
    assert_eq!(
        revived.active_layer().pixels.pixel(0, 0),
        [1, 62341, 300, 0]
    );
    assert_eq!(
        revived.active_layer().pixels.pixel(198, 132),
        [13, 107, 2208, 32200]
    );
    let upper = &revived.layers[1];
    assert!(!upper.visible);
    assert_eq!(upper.mask_default, 65535);
    assert_eq!(upper.mask.as_ref().unwrap().pixel(150, 120), [0, 0, 0, 155]);
    let alpha = revived.selection.unwrap();
    assert_eq!(alpha.base(), 65535);
    assert_eq!(alpha.value(0, 0), 65535);
    assert_eq!(alpha.value(199, 132), 714);
    let keep = frozen.clone();
    drop(frozen);
    assert!(spool.used_bytes() > 0);
    drop(keep);
    assert_eq!(spool.used_bytes(), 0);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn shared_revisions_are_deduplicated_but_updates_are_isolated() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 4 << 20).unwrap();
    let ctx = Context::standalone();
    let mut plane = solid(17);
    let old = spool
        .store(&[plane.clone(), plane.clone(), Tiles::default()], &ctx)
        .unwrap();
    let charged = spool.used_bytes();
    assert_eq!(charged, HEADER as u64 + 8);
    assert_eq!(old.plane_count(), 3);
    assert_eq!(old.page_count(), 2);
    let identical = spool.store(&[solid(17)], &ctx).unwrap();
    assert_eq!(spool.used_bytes(), charged);
    plane.row_mut(0, 0, EDGE)[0] = [9; 4];
    let next = spool.store(std::slice::from_ref(&plane), &ctx).unwrap();
    assert!(spool.used_bytes() > charged);
    let mut restored = old.restore(&ctx).unwrap();
    assert!(Arc::ptr_eq(
        restored[0].tile([0, 0]).unwrap(),
        restored[1].tile([0, 0]).unwrap()
    ));
    restored[0].row_mut(0, 0, EDGE)[0] = [10; 4];
    assert_eq!(restored[1].pixel(0, 0)[0], 17);
    assert_eq!(next.restore(&ctx).unwrap()[0].pixel(0, 0), [9; 4]);
    assert!(restored[2].is_empty());
    drop(next);
    drop(old);
    assert_eq!(spool.used_bytes(), charged);
    spool.set_limit(0);
    assert_eq!(spool.limit_bytes(), 0);
    assert_eq!(identical.restore(&ctx).unwrap()[0].pixel(0, 0)[0], 17);
    drop(identical);
    spool.collect();
    assert_eq!(spool.used_bytes(), 0);
    assert!(lock(&spool.disk.blocks).is_empty());
}

#[test]
fn quota_or_io_failure_keeps_live_tiles_and_releases_partial_files() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), HEADER as u64 + 8).unwrap();
    let ctx = Context::standalone();
    let planes = vec![solid(33), solid(88)];
    assert!(spool.store(&planes, &ctx).is_err());
    assert_eq!(spool.used_bytes(), 0);
    assert_eq!(planes[0].pixel(0, 0)[0], 33);
    assert_eq!(planes[1].pixel(0, 0)[0], 88);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    dir.close().unwrap();
    assert!(spool.store(&planes, &ctx).is_err());
    assert_eq!(spool.used_bytes(), 0);
}

#[test]
fn incompressible_data_is_bounded_and_restorable_after_the_spool_handle_drops() {
    let dir = tempdir().unwrap();
    let ctx = Context::standalone();
    let plane = noise();
    let expected = plane.tile([1, 2]).unwrap().pixels().to_vec();
    let archive = {
        let spool = Spool::new(dir.path(), (BYTES + HEADER) as u64).unwrap();
        let archive = spool.store(&[plane], &ctx).unwrap();
        assert!(archive.disk_bytes() <= (BYTES + HEADER) as u64);
        archive
    };
    assert!(archive.restore_with_limit(&ctx, BYTES - 1).is_err());
    let output = archive.restore_with_limit(&ctx, BYTES).unwrap();
    assert_eq!(output[0].tile([1, 2]).unwrap().pixels(), expected);
}

#[test]
fn neither_corrupt_blocks_nor_truncated_headers_yield_partial_snapshots() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 2 << 20).unwrap();
    let ctx = Context::standalone();
    let input = vec![solid(7), solid(13)];
    let stored = spool.store(&input, &ctx).unwrap();
    let block = &stored.0.planes[1][0].1;
    {
        let mut file = lock(&block.segment.file);
        file.seek(SeekFrom::Start(block.offset + HEADER as u64))
            .unwrap();
        file.write_all(&[0xff]).unwrap();
    }
    assert!(stored.restore(&ctx).is_err());
    // The live source remains usable. A damaged dedup candidate is replaced.
    let fresh = spool.store(&input, &ctx).unwrap();
    assert_eq!(fresh.restore(&ctx).unwrap()[1].pixel(0, 0)[0], 13);
    lock(&block.segment.file).set_len(block.offset + 2).unwrap();
    assert!(stored.restore(&ctx).is_err());
    assert_eq!(input[1].pixel(0, 0)[0], 13);
}

#[test]
fn simultaneous_disk_writers_share_one_hard_limit() {
    let dir = tempdir().unwrap();
    let limit = HEADER as u64 + 8;
    let spool = Spool::new(dir.path(), limit).unwrap();
    let scheduler = Scheduler::new(2, 4, 4 << 20).unwrap();
    let write = |value| {
        let writer = spool.clone();
        scheduler
            .submit(Priority::Interactive, 1 << 20, move |ctx| {
                writer.store(&[solid(value)], ctx)
            })
            .unwrap()
    };
    let first = write(7);
    let second = write(13);
    let results = [first.join(), second.join()];
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(spool.used_bytes(), limit);
    drop(results);
    assert_eq!(spool.used_bytes(), 0);
}

#[test]
fn empty_and_full_selections_need_no_disk_blocks() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 0).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(65536, 65536, Depth::Eight).unwrap();
    doc.selection = Some(Selection::new(doc.dimensions(), 65535));
    let snapshot = spool.freeze(&doc, &ctx).unwrap();
    assert_eq!(snapshot.disk_bytes(), 0);
    let thawed = snapshot.thaw(&ctx).unwrap();
    assert_eq!(thawed.selection.unwrap().value(65535, 65535), 65535);
    doc.selection = None;
    assert!(
        spool
            .freeze(&doc, &ctx)
            .unwrap()
            .thaw(&ctx)
            .unwrap()
            .selection
            .is_none()
    );
}

#[test]
fn bounded_undo_reuses_unchanged_planes_and_honors_all_mask_bits_after_eviction() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 4 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(256, 384, Depth::Sixteen).unwrap();
    doc.active_mut().pixels = noise();
    let mut layer = Layer::empty(9, "Backdrop");
    let src = (0..PIXELS).map(|i| {
        [i as u8, (i >> 4) as u8, (i >> 8) as u8, 0u8].map(|v| 257 * u16::from(v))
    }).collect();
    let page = Tile::from_pixels(src).unwrap().compact_for_memory().unwrap();
    let weak = {
        let data = Arc::new(page);
        layer.pixels.set([0, 0], Some(data.clone()));
        Arc::downgrade(&data)
    };
    let mut mask = Tiles::default();
    let pixels = (0..PIXELS).map(|i| [11, 0, 0, i as u16]).collect();
    let m = Tile::from_pixels(pixels).unwrap().compact_for_memory().unwrap();
    mask.set([0, 0], Some(Arc::new(m)));
    layer.mask = Some(mask);
    doc.layers.push(layer);
    let mut sel = Selection::new(doc.dimensions(), 65535);
    sel.row_mut(8, 13)[0] = 3;
    doc.selection = Some(sel);
    let cost = Spool::restore_charge(&doc);
    assert!(cost < 3 * BYTES);
    assert!(spool.freeze_history(&doc, None, cost - 1, &ctx).is_err());
    assert_eq!(spool.used_bytes(), 0);
    let original = spool.freeze_history(&doc, None, cost, &ctx).unwrap();
    assert_eq!(original.restore_bytes(), cost);
    assert!(original.raw_bytes() > cost);
    doc.active_mut().pixels.row_mut(128, 256, 256)[0] = [33; 4];
    let next = spool.freeze_history(&doc, Some(&original), cost, &ctx).unwrap();
    assert!(!Arc::ptr_eq(&next.0.pages.0.planes[0], &original.0.pages.0.planes[0]));
    for n in [1, 2] {
        assert!(Arc::ptr_eq(&next.0.pages.0.planes[n], &original.0.pages.0.planes[n]));
    }
    drop(doc);
    assert!(weak.upgrade().is_none());
    assert!(next.thaw_with_limit(&ctx, cost - 1).is_err());
    let restored = next.thaw_with_limit(&ctx, cost).unwrap();
    let l = &restored.layers[1];
    assert_eq!(restored.current_plane().pixel(128, 256), [33; 4]);
    assert_eq!(l.pixels.pixel(7, 0), [1799, 0, 0, 0]);
    assert_eq!(l.mask.as_ref().unwrap().pixel(13, 3), [11, 0, 0, 397]);
    assert_eq!(restored.selection.as_ref().unwrap().row(8, 13)[0], 3);
    assert!(Spool::restore_charge(&restored) <= cost);
    assert_ne!(original.thaw_with_limit(&ctx, cost).unwrap().current_plane().pixel(128, 256), [33; 4]);
}

#[test]
fn damaged_or_foreign_unchanged_planes_are_rebuilt_before_parking() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 2 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(128, 128, Depth::Sixteen).unwrap();
    doc.active_mut().pixels = solid(17);
    let first = spool.freeze_history(&doc, None, BYTES, &ctx).unwrap();
    let block = &first.0.pages.0.planes[0][0].1;
    lock(&block.segment.file).set_len(block.offset + 2).unwrap();
    assert!(first.thaw(&ctx).is_err());
    let second = spool.freeze_history(&doc, Some(&first), BYTES, &ctx).unwrap();
    let other = Spool::new(dir.path(), 2 << 20).unwrap();
    let third = other.freeze_history(&doc, Some(&second), BYTES, &ctx).unwrap();
    assert!(other.used_bytes() > 0);
    drop(doc);
    for entry in [second, third] {
        assert_eq!(entry.thaw(&ctx).unwrap().current_plane().pixel(0, 0)[0], 17);
    }
}

/// Distinguish first spill, adjacent revision, fresh rehydration and
/// revalidation of a shared live page, all with the actual scratch codec.
mod measurement;
mod adjacent;
mod hibernate;
mod recall;
mod fast_verify;
mod verified;
mod pressure;

#[test]
fn history_requests_share_only_exact_roots_and_still_verify_the_disk() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 8 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(256, 384, Depth::Sixteen).unwrap();
    doc.active_mut().pixels = noise();
    let mut layer = Layer::empty(8, "Base");
    layer.pixels = solid(14);
    layer.mask = Some(solid(22));
    doc.layers.push(layer);
    let mut selection = Selection::new(doc.dimensions(), 0);
    selection.row_mut(0, 0)[17] = 219;
    let selection_bytes = selection.bytes();
    doc.selection = Some(selection);
    let full = Spool::restore_charge(&doc);
    let archive = spool.freeze_history(&doc, None, full, &ctx).unwrap();
    assert_eq!(archive.history_read(&doc).restore_bytes(), selection_bytes);
    let original = doc.current_plane().pixel(129, 258);
    doc.active_mut().pixels.row_mut(128, 258, 256)[1] = [5, 4, 3, 2];
    let changed = archive.history_read(&doc);
    assert_eq!(changed.restore_bytes(), selection_bytes + BYTES);
    assert!(changed.thaw_with_limit(&ctx, selection_bytes + BYTES - 1).is_err());
    let pending = archive.history_read(&doc);
    let base = doc.layers[1].pixels.token();
    let mask = doc.layers[1].mask.as_ref().unwrap().token();
    // A later contact must never change the in-flight read.
    doc.layers[1].pixels.row_mut(0, 0, 256)[0] = [0; 4];
    assert!(!base.matches(&doc.layers[1].pixels));
    let old = pending.thaw_with_limit(&ctx, selection_bytes + BYTES).unwrap();
    assert!(base.matches(&old.layers[1].pixels));
    assert!(mask.matches(old.layers[1].mask.as_ref().unwrap()));
    assert_eq!(old.layers[1].pixels.pixel(0, 0)[0], 14);
    assert_eq!(old.current_plane().pixel(129, 258), original);
    assert_eq!(old.selection.as_ref().unwrap().row(0, 0)[17], 219);
    assert_eq!(archive.history_read(&doc).restore_bytes(), selection_bytes + 2 * BYTES);
    assert!(archive.thaw_with_limit(&ctx, full - 1).is_err());
    // The live mask is intact, but a damaged backing block is still an error.
    let block = &archive.0.pages.0.planes[2][0].1;
    lock(&block.segment.file).set_len(block.offset + HEADER as u64 + 1).unwrap();
    assert!(archive.history_read(&doc).thaw_with_limit(&ctx, full).is_err());
    assert_eq!(doc.layers[1].mask.as_ref().unwrap().pixel(0, 0)[0], 22);
}

#[test]
fn alias_budget_survives_expired_sources_revised_planes_and_partial_live_reads() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 8 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(256, 384, Depth::Sixteen).unwrap();
    doc.active_mut().pixels = noise();
    let mut l = Layer::empty(8, "Duplicate");
    l.pixels = doc.current_plane().clone();
    l.mask = Some(doc.current_plane().clone());
    doc.layers.push(l);
    let cap = BYTES + 2 * 512;
    let key = [1, 2];
    let expected = doc.current_plane().pixel(131, 260);
    let weak = Arc::downgrade(doc.current_plane().tile(key).unwrap());
    assert_eq!(Spool::restore_charge(&doc), 3 * BYTES);
    assert!(Spool::fits_history(&doc, cap));
    assert!(!Spool::fits_history(&doc, cap - 1));
    assert!(spool.freeze_history(&doc, None, cap - 1, &ctx).is_err());
    assert_eq!(spool.used_bytes(), 0);
    let first = spool.freeze_history(&doc, None, 3 * BYTES, &ctx).unwrap();
    let next = spool.freeze_history(&doc, Some(&first), cap, &ctx).unwrap();
    assert_eq!(next.restore_bytes(), cap);
    assert_eq!(next.history_read(&doc).restore_bytes(), 0);
    doc.active_mut().pixels.row_mut(128, 260, 256)[3] = [59; 4];
    assert!(!Spool::fits_history(&doc, cap));
    assert_eq!(next.history_read(&doc).restore_bytes(), BYTES);
    let live = next.history_read(&doc).thaw_with_limit(&ctx, BYTES).unwrap();
    assert_eq!(live.current_plane().pixel(131, 260), expected);
    drop((doc, live, first));
    assert!(weak.upgrade().is_none());
    assert!(next.thaw_with_limit(&ctx, cap - 1).is_err());
    let mut restored = next.thaw_with_limit(&ctx, cap).unwrap();
    let src = restored.current_plane().tile(key).unwrap();
    assert!(Arc::ptr_eq(src, restored.layers[1].pixels.tile(key).unwrap()));
    assert!(Arc::ptr_eq(src, restored.layers[1].mask.as_ref().unwrap().tile(key).unwrap()));
    assert_eq!(restored.current_plane().pixel(131, 260), expected);
    restored.active_mut().pixels.row_mut(128, 260, 256)[3] = [73; 4];
    assert_eq!(restored.layers[1].pixels.pixel(131, 260), expected);
}

mod dense_pages;

#[test]
fn expired_version_reclaims_only_verified_bytes_already_charged_to_a_sibling() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let first = spool.store(&[solid(19), solid(37)], &ctx).unwrap();
    let used = spool.used_bytes();
    let entry = &first.0.planes[1][0].1;
    let gone = Arc::downgrade(&first.0.planes[1]);
    let record = entry.id();
    let segment = Arc::downgrade(&entry.segment);
    let key = entry.header.key;
    let offset = entry.offset;
    let sibling = spool.store(&[solid(19)], &ctx).unwrap();
    drop(first);
    assert!(gone.upgrade().is_none());
    // The sibling now holds the only file handle. The weak index can
    // still locate the retired version's slot in that same segment.
    assert_eq!(segment.strong_count(), 1);
    spool.collect();
    spool.set_limit(used);
    for _ in 0..5 {
        let back = spool.store(&[solid(37)], &ctx).unwrap();
        assert_eq!(record, back.0.planes[0][0].1.id());
        assert_eq!(back.restore(&ctx).unwrap()[0].pixel(0, 0)[0], 37);
        assert_eq!(spool.used_bytes(), used);
    }
    {
        let segment = &sibling.0.planes[0][0].1.segment;
        let mut file = lock(&segment.file);
        file.seek(SeekFrom::Start(offset + HEADER as u64)).unwrap();
        file.write_all(&[0xff]).unwrap();
    }
    assert!(matches!(spool.store(&[solid(37)], &ctx), Err(e) if e == FULL));
    assert_eq!(sibling.restore(&ctx).unwrap()[0].pixel(0, 0)[0], 19);
    spool.set_limit(1 << 20);
    let fresh = spool.store(&[solid(37)], &ctx).unwrap();
    // The damaged record is unreachable from new index lookups even
    // though the sibling still owns the segment containing its slot.
    assert_ne!(record, fresh.0.planes[0][0].1.id());
    assert!(spool.disk.find(key).unwrap().same_record(&fresh.0.planes[0][0].1));
    assert_eq!(fresh.restore(&ctx).unwrap()[0].pixel(0, 0)[0], 37);
    assert!(spool.used_bytes() > used);
    drop((sibling, fresh));
    assert!(segment.upgrade().is_none());
    assert_eq!(spool.used_bytes(), 0);
    spool.collect();
    assert!(lock(&spool.disk.blocks).is_empty());
}
mod pair_frames;
mod records;
mod record_cost;
pub(super) mod selection;
pub(super) mod write_index;
