use super::*;

fn version(value: u16) -> Document {
    let mut doc = Document::new(8192, 128, Depth::Sixteen).unwrap();
    let t = solid(value).tile([0, 0]).unwrap().clone();
    let layer = doc.active_mut();
    for x in 0..64 {
        layer.pixels.set([x, 0], Some(t.clone()));
    }
    layer.mask = Some(solid(value + 1));
    doc
}

fn round_trip(spool: &Spool, value: u16) -> (Document, FrozenDocument) {
    let ctx = Context::standalone();
    let saved = spool.freeze_history(&version(value), None, 16 << 20, &ctx).unwrap();
    let blank = Document::new(8192, 128, Depth::Sixteen).unwrap();
    let restored = spool.restore_history(saved.history_read(&blank), &ctx, 16 << 20).unwrap();
    assert!(spool.history_expiry().is_some());
    (restored, saved)
}

#[test]
fn optional_directories_may_decline_without_losing_an_undo_or_bypassing_its_budget() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 16 << 20).unwrap();
    let ctx = Context::standalone();
    let doc = version(72);
    let saved = spool.freeze_history(&doc, None, 16 << 20, &ctx).unwrap();
    let shared = saved.history_read(&doc);
    assert!(shared.restore_bytes() < saved.restore_bytes());
    super::super::recall::REFUSE.set(Some(0));
    let plain = saved.history_read(&doc);
    assert_eq!(plain.restore_bytes(), saved.restore_bytes());
    assert!(plain.shared.is_empty());
    assert!(plain.thaw_with_limit(&ctx, saved.restore_bytes() - 1).is_err());
    for stage in [0, 1, 2] {
        let _ = spool.expire_history(true);
        super::super::recall::REFUSE.set(Some(stage));
        let read = saved.history_read(&doc);
        let limit = read.restore_bytes();
        let restored = spool.restore_history(read, &ctx, limit).unwrap();
        assert_eq!(super::super::recall::REFUSE.get(), None);
        assert_eq!(spool.history_expiry().is_some(), stage == 0);
        assert_eq!(restored.current_plane().pixel(8000, 0)[0], 72);
        assert_eq!(restored.active_layer().mask.as_ref().unwrap().pixel(0, 0)[0], 73);
    }
}

#[test]
fn recalled_directory_does_not_reuse_metadata_or_modified_masks() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 16 << 20).unwrap();
    let ctx = Context::standalone();
    let (mut live, saved) = round_trip(&spool, 32);
    let id = Arc::downgrade(&saved.0.pages.0.planes[0]);
    drop(saved);
    live.active_mut().opacity = 44231;
    live.active_mut().mask.as_mut().unwrap().row_mut(7, 0, 8192)[0] = [139, 7, 83, 0];
    let next = spool.freeze_history(&live, None, 16 << 20, &ctx).unwrap();
    assert!(spool.history_expiry().is_none());
    assert!(Arc::ptr_eq(&id.upgrade().unwrap(), &next.0.pages.0.planes[0]));
    let doc = next.thaw(&ctx).unwrap();
    assert_eq!(doc.current_plane().pixel(8000, 30)[0], 32);
    assert_eq!(doc.active_layer().opacity, 44231);
    assert_eq!(doc.active_layer().mask.as_ref().unwrap().pixel(7, 0), [139, 7, 83, 0]);
}

#[test]
fn a_damaged_recall_is_rebuilt_from_the_unchanged_live_page() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 16 << 20).unwrap();
    let ctx = Context::standalone();
    let (live, saved) = round_trip(&spool, 819);
    {
        let block = &saved.0.pages.0.planes[0][0].1;
        let mut file = lock(&block.segment.file);
        file.seek(SeekFrom::Start(block.offset)).unwrap();
        file.write_all(&[0; 16]).unwrap();
        file.flush().unwrap();
    }
    assert!(saved.thaw(&ctx).is_err());
    let next = spool.freeze_history(&live, None, 16 << 20, &ctx).unwrap();
    assert_eq!(next.thaw(&ctx).unwrap().current_plane().pixel(8000, 0)[0], 819);
}

#[test]
fn quota_reclaims_recalled_segments_without_pinning_pixels_or_losing_history() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 16 << 20).unwrap();
    let ctx = Context::standalone();
    let (live, old) = round_trip(&spool, 24);
    let page = Arc::downgrade(live.current_plane().tile([0, 0]).unwrap());
    let bytes = spool.used_bytes();
    drop((live, old));
    assert!(page.upgrade().is_none());
    assert!(bytes > 0 && spool.used_bytes() == bytes);
    spool.set_limit(bytes);
    let next = spool.freeze_history(&version(75), None, 16 << 20, &ctx).unwrap();
    assert_eq!(next.thaw(&ctx).unwrap().current_plane().pixel(0, 0)[0], 75);
    assert_eq!(spool.used_bytes(), bytes);
    assert!(spool.history_expiry().is_none());
    drop(next);
    assert_eq!(spool.used_bytes(), 0);
}

#[test]
fn expiry_releases_discretionary_handles_without_evicting_the_undo_owner() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 16 << 20).unwrap();
    let (old, saved) = round_trip(&spool, 12);
    let keep = spool.used_bytes();
    drop(old);
    drop(round_trip(&spool, 71));
    let both = spool.used_bytes();
    assert!(both > keep);
    assert!(spool.expire_history(false).is_empty());
    spool.recent.age_for_test();
    assert_eq!(spool.history_expiry(), Some(std::time::Duration::ZERO));
    let retired = spool.expire_history(false);
    assert_eq!(retired.len(), 2);
    assert!(spool.history_expiry().is_none());
    assert_eq!(spool.used_bytes(), both);
    drop(retired);
    assert_eq!(spool.used_bytes(), keep);
    let ctx = Context::standalone();
    assert_eq!(saved.thaw(&ctx).unwrap().current_plane().pixel(0, 0)[0], 12);
    drop(saved);
    assert_eq!(spool.used_bytes(), 0);
}

#[test]
fn recall_is_short_and_cannot_be_used_on_another_spool() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 16 << 20).unwrap();
    let other = Spool::new(dir.path(), 16 << 20).unwrap();
    let ctx = Context::standalone();
    for i in 1..=5 {
        let (doc, saved) = round_trip(&spool, i);
        other.restore_history(saved.history_read(&doc), &ctx, 16 << 20).unwrap();
    }
    assert!(other.history_expiry().is_none());
    assert_eq!(spool.expire_history(true).len(), 3);
    assert_eq!(spool.used_bytes(), 0);
}

#[test]
fn owned_spill_keeps_the_directory_and_shares_only_empty_placeholders() {
    let dir = tempdir().unwrap();
    let disk = Spool::new(dir.path(), 8 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = version(43);
    let pixel = Arc::downgrade(doc.current_plane().tile([0,0]).unwrap());
    for id in 2..=128 {
        let mut layer = Layer::empty(id, format!("Sheet {id}"));
        layer.mask = Some(Tiles::default());
        doc.layers.push(layer);
    }
    let pixels = solid(224);
    doc.planes.insert("aux".into(), pixels);
    let mut selection = Selection::new(doc.dimensions(), 0);
    selection.row_mut(12, 1)[0] = 12345;
    doc.selection = Some(selection);
    let charge = Spool::restore_charge(&doc);
    let ptr = doc.layers.as_ptr();
    let receipt = disk.freeze_owned_history(doc, None, charge, &ctx).unwrap();
    assert_eq!(ptr, receipt.0.metadata.layers.as_ptr());
    assert!(pixel.upgrade().is_none());
    let root = receipt.0.metadata.current_plane().token();
    assert!(planes(&receipt.0.metadata).all(|plane| plane.is_empty() && root.matches(plane)));
    assert_eq!(receipt.restore_bytes(), charge);
    assert!(receipt.thaw_with_limit(&ctx, charge - 1).is_err());
    let mut restored = receipt.thaw_with_limit(&ctx, charge).unwrap();
    assert_eq!(restored.current_plane().pixel(8001, 77)[0], 43);
    assert_eq!(restored.active_layer().mask.as_ref().unwrap().pixel(0, 0)[0], 44);
    assert_eq!(restored.selection.as_ref().unwrap().value(12, 1), 12345);
    assert_eq!(restored.planes["aux"].pixel(0, 0)[0], 224);
    restored.layers[1].pixels.row_mut(0, 0, 8192)[0] = [1, 2, 3, 0];
    assert!(restored.layers[2].pixels.is_empty());
    assert!(receipt.thaw(&ctx).unwrap().layers[1].pixels.is_empty());
}

#[test]
fn owned_repark_after_corruption_can_reclaim_the_previous_quota() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 16 << 20).unwrap();
    let ctx = Context::standalone();
    let (mut live, saved) = round_trip(&spool, 201);
    let bytes = spool.used_bytes();
    {
        let block = &saved.0.pages.0.planes[0][0].1;
        let mut file = lock(&block.segment.file);
        file.seek(SeekFrom::Start(block.offset)).unwrap();
        file.write_all(&[0; 16]).unwrap();
        file.flush().unwrap();
    }
    assert!(saved.thaw(&ctx).is_err());
    drop(saved);
    spool.set_limit(bytes);
    live.active_mut().name = "Latest".into();
    let ptr = live.layers.as_ptr();
    let next = spool.freeze_owned_history(live, None, 16 << 20, &ctx).unwrap();
    assert_eq!(ptr, next.0.metadata.layers.as_ptr());
    assert_eq!(spool.used_bytes(), bytes);
    let restored = next.thaw(&ctx).unwrap();
    assert_eq!(restored.active_layer().name, "Latest");
    assert_eq!(restored.current_plane().pixel(8000, 0)[0], 201);
    assert_eq!(restored.active_layer().mask.as_ref().unwrap().pixel(0,0)[0], 202);
}
