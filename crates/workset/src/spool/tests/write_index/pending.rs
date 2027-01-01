use super::*;

#[test]
fn a_thousand_distinct_records_need_only_one_extra_owner_per_file() {
    let dir = tempdir().unwrap();
    let ctx = Context::standalone();
    let n = 1025;
    let bytes = n as u64 * (HEADER as u64 + 8);
    let disk = Spool::new(dir.path(), bytes).unwrap();
    let mut plane = Tiles::default();
    let coord = |i: usize| [(i % 64) as u32, (i / 64) as u32];
    let mut words = vec![[0; 4]; PIXELS];
    for i in 0..n {
        words.fill([i as u16 + 1, 64367, 7, 0]);
        let tile = Tile::compact_samples(&words, true).unwrap();
        plane.set(coord(i), Some(Arc::new(tile)));
    }
    let inputs = [plane];
    let mut writer = Writer::new(&disk.disk, &ctx, Weak::new(), &inputs);
    writer.history = true;
    writer.index = Some(WriteIndex::for_history(&inputs));
    writer.plane(None).unwrap();
    let entries = &writer.directory.planes[0];
    let owners = Arc::strong_count(&entries[0].1.segment);
    assert_eq!(entries.len(), n);
    assert!(Arc::ptr_eq(&entries[0].1.segment, &entries[n - 1].1.segment));
    assert!(writer.index.is_some());
    let archive = writer.finish().unwrap();
    drop(inputs);
    assert_eq!(disk.used_bytes(), bytes);
    let restored = archive.decode(&ctx, true, &[], None).unwrap();
    for i in 0..n {
        let tile = restored[0].tile(coord(i)).unwrap();
        assert_eq!(tile.pixel(PIXELS - 1), [i as u16 + 1, 64367, 7, 0]);
    }
    drop(archive);
    assert_eq!(disk.used_bytes(), 0);
    // Every directory slot pins its segment. The writer only needs one
    // more owner while it is syncing and validating that entire file.
    assert_eq!(owners, n + 1);
}
