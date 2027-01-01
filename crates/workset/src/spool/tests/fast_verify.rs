use super::*;

#[test]
fn a_live_proof_never_bypasses_corruption_or_uses_detached_pixels() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 8 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(512, 256, Depth::Sixteen).unwrap();
    let layer = doc.active_mut();
    let payload: Vec<_> = (0..PIXELS as u16).map(|i| [197, i%189, 21, i/2048]).collect();
    let p = Tile::from_pixels(payload).unwrap();
    layer.pixels = solid(8);
    layer.pixels.set([2,0],Some(Arc::new(p)));
    let save = |d:&Document, prev:Option<&FrozenDocument>| {
        spool.freeze_history(d,prev,8 << 20,&ctx).unwrap()
    };
    let old = save(&doc,None);
    let block = &old.0.pages.0.planes[0][1].1;
    assert!(block.identity.proof.is_some());
    doc.active_mut().pixels.row_mut(128,0,256)[0] = [2,3,4,0];
    let next = save(&doc,Some(&old));
    assert!(block.same_record(&next.0.pages.0.planes[0][2].1));
    let first = next.history_read(&doc).thaw_with_limit(&ctx,0).unwrap();
    assert_eq!(first.current_plane().pixel(128,0),[2,3,4,0]);
    {
        let mut f = lock(&block.segment.file);
        f.seek(SeekFrom::Start(block.offset+HEADER as u64)).unwrap();
        f.write_all(&[0;16]).unwrap();
        f.flush().unwrap();
    }
    assert!(next.history_read(&doc).thaw_with_limit(&ctx,0).is_err());
    assert!(old.thaw_with_limit(&ctx,8 << 20).is_err());
    assert_eq!(first.current_plane().pixel(257,0),[197,1,21,0]);
    let fixed = save(&doc,Some(&next));
    assert!(!block.same_record(&fixed.0.pages.0.planes[0][2].1));
    doc.active_mut().pixels.row_mut(256,0,512)[1] = [737,0,0,0];
    let branch = save(&doc,Some(&fixed));
    drop(first);
    drop(doc);
    assert_eq!(fixed.thaw(&ctx).unwrap().current_plane().pixel(257,0),[197,1,21,0]);
    assert_eq!(branch.thaw(&ctx).unwrap().current_plane().pixel(257,0),[737,0,0,0]);
}

#[test]
fn shared_segment_only_trusts_a_still_live_page_after_rechecking_disk() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let mut tiles = solid(37);
    let first = spool.store(&[solid(13),tiles.clone()], &ctx).unwrap();
    let sibling = spool.store(&[solid(13)], &ctx).unwrap();
    let stored = &first.0.planes[1][0].1;
    let offset = stored.offset;
    let prior = stored.id();
    let prior_segment = Arc::downgrade(&stored.segment);
    let key = stored.header.key;
    let original_witness = std::ptr::from_ref(&stored.identity);
    let segment = Arc::clone(&stored.segment);
    let used = spool.used_bytes();
    drop(first);
    spool.set_limit(used);
    let back = spool.store(std::slice::from_ref(&tiles), &ctx).unwrap();
    let record = &back.0.planes[0][0].1;
    assert_eq!(prior, record.id());
    let witness = &record.identity;
    assert!(std::ptr::eq(original_witness, witness));
    let page = tiles.iter().next().unwrap().1;
    let same = Resident::Rgba(Arc::downgrade(page));
    assert!(same.same_live(&lock(&witness.resident)));
    drop(back);
    {
        let mut file = lock(&segment.file);
        file.seek(SeekFrom::Start(offset + HEADER as u64)).unwrap();
        file.write_all(&[0xff]).unwrap();
    }
    assert!(matches!(spool.store(std::slice::from_ref(&tiles), &ctx), Err(e) if e==FULL));
    tiles.row_mut(0,0,1)[0] = [37,19,4,0];
    let current = Resident::Rgba(Arc::downgrade(tiles.iter().next().unwrap().1));
    assert!(!same.same_live(&current));
    spool.set_limit(1<<20);
    let fixed = spool.store(&[tiles], &ctx).unwrap();
    assert_eq!(fixed.restore(&ctx).unwrap()[0].pixel(0,0), [37,19,4,0]);
    drop((sibling, fixed, segment));
    spool.collect();
    assert!(prior_segment.upgrade().is_none());
    assert!(spool.disk.find(key).is_none());
    assert!(lock(&spool.disk.blocks).is_empty());
    assert_eq!(spool.used_bytes(), 0);
}

#[test]
fn additional_coding_respects_remaining_quota_and_never_changes_existing_blocks() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 4096u64 << 20).unwrap();
    let ctx = Context::standalone();
    let make = |v: u16| {
        let mut tiles = Tiles::default();
        let pixels = (0..PIXELS as u16).map(|i| [i, i*3, i*2+v, !i]).collect();
        tiles.set([0,0],Some(Arc::new(Tile::from_pixels(pixels).unwrap())));
        tiles
    };
    let first = spool.store(&[make(1)], &ctx).unwrap();
    let a = &first.0.planes[0][0].1;
    assert!(!a.header.predictive());
    spool.set_limit((2048u64 << 20) + spool.used_bytes());
    let second = spool.store(&[make(2)], &ctx).unwrap();
    let b = &second.0.planes[0][0].1;
    if cfg!(target_endian="little") {
        assert!(b.header.predictive());
        assert!(b.header.bytes() < a.header.bytes());
    }
    for (arc, n) in [(&first,1),(&second,2)] {
        assert_eq!(arc.restore(&ctx).unwrap()[0].pixel(17,0), [17,51,34+n,!17]);
    }
}
