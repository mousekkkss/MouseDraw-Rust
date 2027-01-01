use super::*;

#[test]
fn block_and_index_share_one_header_and_one_inline_witness() {
    // Compare the actual target layouts, excluding allocator overhead and
    // the extra Arc control block that the former witness also required.
    type OldBlock = (Arc<Segment>, u64, Header, Arc<Identity>);
    type OldLocation = (Weak<OldBlock>, Weak<Segment>, u64, Header, Arc<Identity>);
    let word = size_of::<usize>();
    assert_eq!(size_of::<Location>(), 2 * word);
    assert_eq!(size_of::<Stored>(), 2 * word);
    assert_eq!(size_of::<(Coord, Stored)>(), size_of::<Coord>() + 2 * word);
    let old = size_of::<OldBlock>() + size_of::<Identity>() + size_of::<OldLocation>()
        + size_of::<(Coord, Arc<OldBlock>)>();
    let new = size_of::<Record>() + size_of::<Location>() + size_of::<(Coord, Stored)>();
    assert!(new + size_of::<Header>() + 2 * word <= old, "old={old} new={new}");
}

#[test]
fn shared_planes_and_repeated_lookups_retire_only_the_final_segment_owner() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let mut plane = solid(91);
    let original = Arc::downgrade(plane.tile([0, 0]).unwrap());
    for x in 1..64 { plane.set([x, 0], plane.tile([0, 0]).cloned()); }
    // Share the entire second directory. The third plane detaches and
    // addresses a previous tile through the writer's cross-plane index.
    let mut last = solid(42);
    last.set([1, 0], plane.tile([0, 0]).cloned());
    let archive = spool.store(&[plane.clone(), plane, last], &ctx).unwrap();
    assert!(original.upgrade().is_none());
    let planes = &archive.0.planes;
    assert!(Arc::ptr_eq(&planes[0], &planes[1]));
    let stored = &planes[0][0].1;
    let key = stored.header.key;
    let segment = Arc::downgrade(&stored.segment);
    let record = Arc::downgrade(&stored.record);
    assert!(planes[0].iter().all(|(_, b)| Arc::ptr_eq(&b.record, &stored.record)));
    assert!(Arc::ptr_eq(&planes[2][1].1.record, &stored.record));
    assert!(Arc::ptr_eq(&planes[2][0].1.segment, &stored.segment));
    assert!(!Arc::ptr_eq(&planes[2][0].1.record, &stored.record));
    assert!(Arc::ptr_eq(&lock(&spool.disk.blocks)[&key].record, &stored.record));
    assert_eq!(archive.raw_bytes(), 130 * BYTES);
    assert_eq!(archive.disk_bytes(), 2 * (HEADER + 8) as u64);
    let restored = archive.restore(&ctx).unwrap();
    let live = restored[2].tile([1, 0]).unwrap();
    assert!(Arc::ptr_eq(restored[1].tile([63, 0]).unwrap(), live));
    let pixel = Arc::downgrade(live);
    drop(restored);
    assert!(pixel.upgrade().is_none());

    let sibling = spool.store(&[solid(42)], &ctx).unwrap();
    drop(archive);
    assert_eq!(record.strong_count(), 1);
    for _ in 0..64 {
        let found = spool.disk.find(key).unwrap();
        assert!(Arc::ptr_eq(&found.record, &record.upgrade().unwrap()));
        drop(found.clone());
    }
    assert_eq!(spool.disk.stale.load(Ordering::Relaxed), 0);
    assert_eq!(spool.used_bytes(), 2 * (HEADER + 8) as u64);
    drop(sibling);
    assert!(segment.upgrade().is_none());
    assert!(spool.disk.find(key).is_none());
    assert_eq!(spool.used_bytes(), 0);
    assert_eq!(spool.disk.stale.load(Ordering::Relaxed), 2);
    spool.collect();
    assert!(record.upgrade().is_none());
    assert_eq!(spool.disk.stale.load(Ordering::Relaxed), 0);
}

#[test]
fn a_failed_writer_never_counts_as_published_and_the_next_sweep_keeps_live_files() {
    let dir = tempdir().unwrap();
    let spool = Spool::new(dir.path(), (HEADER + 8) as u64).unwrap();
    let ctx = Context::standalone();
    assert!(matches!(spool.store(&[solid(1), solid(2)], &ctx), Err(e) if e == FULL));
    assert_eq!(spool.used_bytes(), 0);
    assert_eq!(spool.disk.stale.load(Ordering::Relaxed), 0);
    assert!(lock(&spool.disk.blocks).is_empty());

    spool.set_limit(1 << 20);
    let keep = spool.store(&[solid(256)], &ctx).unwrap();
    let mut pages = Tiles::default();
    for x in 0..129 {
        let tile = solid(x as u16).tile([0, 0]).unwrap().compact_rows().unwrap();
        pages.set([x, 0], Some(Arc::new(tile)));
    }
    let old = spool.store(&[pages], &ctx).unwrap();
    let retired = Arc::downgrade(&old.0.planes[0][0].1.record);
    drop(old);
    assert_eq!(spool.disk.stale.load(Ordering::Relaxed), 129);
    let next = spool.store(&[solid(257)], &ctx).unwrap();
    assert!(retired.upgrade().is_none());
    assert_eq!(lock(&spool.disk.blocks).len(), 2);
    assert_eq!(keep.restore(&ctx).unwrap()[0].pixel(0, 0)[0], 256);
    assert_eq!(next.restore(&ctx).unwrap()[0].pixel(0, 0)[0], 257);
}
