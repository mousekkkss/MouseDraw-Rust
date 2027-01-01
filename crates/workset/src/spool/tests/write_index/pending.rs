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

fn full_segment_planes() -> [Tiles; 3] {
    let mut state = 79u32;
    let mut tile = |i: u16| {
        let mut words: Vec<_> = (0..PIXELS).map(|_| std::array::from_fn(|_| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u16
        })).collect();
        words[0] = [i, 61680, 5, 0];
        Arc::new(Tile::from_pixels(words).unwrap())
    };
    let mut first = Tiles::default();
    let mut last = Tiles::default();
    for i in 0..130 {
        let t = tile(i);
        first.set([u32::from(i), 0], Some(t.clone()));
        // Independent allocations force content lookups on both sides
        // of the real segment split. No aliases or extra appends allowed.
        if [0, 126, 127, 128, 129].contains(&i) {
            let words = (0..PIXELS).map(|j| t.pixel(j)).collect();
            last.set([u32::from(i), 0], Some(Arc::new(Tile::from_pixels(words).unwrap())));
        }
    }
    let mut middle = Tiles::default();
    middle.set([0, 0], Some(tile(130)));
    [first, middle, last]
}

#[test]
fn indexed_and_scanned_duplicates_span_real_file_boundaries_and_validate_before_publish() {
    let inputs = full_segment_planes();
    let ctx = Context::standalone();
    for damaged in [false, true] {
        let dir = tempdir().unwrap();
        let disk = Spool::new(dir.path(), 32 << 20).unwrap();
        let mut writer = Writer::new(&disk.disk, &ctx, Weak::new(), &inputs);
        writer.plane(None).unwrap();
        writer.plane(None).unwrap();
        assert_eq!(writer.created.files.len(), 2);
        let used = disk.used_bytes();
        disk.set_limit(used);
        if damaged { writer.index = None; }
        writer.plane(None).unwrap();
        assert_eq!(writer.created.len(), 131);
        assert!(writer.created.get(131).is_none());
        assert_eq!(writer.created.locations().count(), 131);
        let planes = &writer.directory.planes;
        let at = |i: usize| if i < 130 { &planes[0][i].1 } else { &planes[1][0].1 };
        for i in 0..131 {
            let block = at(i);
            assert!(block.same_record(&writer.created.get(i).unwrap()));
            assert!(block.same_record(&writer.created.newest(block.header.key).unwrap().unwrap()));
        }
        for (i, (_, copy)) in [0, 126, 127, 128, 129].into_iter().zip(planes[2].iter()) {
            assert!(copy.same_record(at(i)));
        }
        assert!(lock(&disk.disk.blocks).is_empty());
        if damaged {
            let bad = at(130);
            lock(&bad.segment.file).set_len(bad.offset + HEADER as u64).unwrap();
            assert!(writer.finish().is_err());
            assert!(lock(&disk.disk.blocks).is_empty());
            assert_eq!(disk.index_fallbacks(), 0);
        } else {
            let archive = writer.finish().unwrap();
            assert_eq!(archive.disk_bytes(), used);
            assert_eq!(lock(&disk.disk.blocks).len(), 131);
            for (i, (_, block)) in archive.0.planes[0].iter().enumerate() {
                assert_eq!(i as u16, inputs[0].pixel(i as u32 * 128, 0)[0]);
                assert!(disk.disk.find(block.header.key).unwrap().same_record(block));
            }
        }
        assert_eq!(disk.used_bytes(), 0);
    }
}
