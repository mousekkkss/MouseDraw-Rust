//! Real writer records with an injected refusal of optional map growth.
//! No OS memory pressure or timing assumptions.
use super::*;

fn repeated() -> Tiles {
    let mut plane = Tiles::default();
    let shared = page(0);
    for i in 0..512 {
        let tile = if i == 1 { page(0) } else { shared.clone() };
        plane.set([i % 32, i / 32], Some(tile));
    }
    plane
}

// Make the test independent of which of the 16 groups fills up first.
// Use real keys and no knowledge of the selector or map's hash function.
fn family(index: &WriteIndex, count: usize) -> Vec<Key> {
    let mut codec = Codec::new();
    let mut groups = HashMap::new();
    let mut words = vec![0; PIXELS];
    for i in 0..=u16::MAX {
        words[0] = i;
        let key = codec.mask(&words).unwrap();
        let keys = groups.entry(std::ptr::from_ref(index.get(&key))).or_insert_with(Vec::new);
        if !keys.contains(&key) { keys.push(key); }
        if keys.len() == count { return std::mem::take(keys); }
    }
    panic!("not enough distinct synthetic keys")
}

#[test]
fn a_full_local_group_can_only_borrow_existing_slots_in_one_neighbour() {
    let mut index = WriteIndex::for_history(&[repeated()]);
    let capacity = HashMap::<Key, u32>::with_capacity(1).capacity();
    let keys = family(&index, 2 * capacity + 1);
    index.edit(&keys[0]).local.reserve(1);
    index.test_neighbour(&keys[0]).reserve(1);
    for (id, &key) in keys[..capacity].iter().enumerate() {
        assert!(index.remember_local(key, id as u32));
    }
    limited(0, || {
        for (id, &key) in keys.iter().enumerate().skip(capacity) {
            assert!(!index.remember_local(key, id as u32));
            assert_eq!(index.borrow_local(key, id as u32), id < 2 * capacity);
        }
    });
    for (id, key) in keys.iter().enumerate() {
        assert_eq!(index.local(key), (id < 2 * capacity).then_some(id as u32));
    }
    // RAM has recovered. Updating a repeated key must not create a
    // second candidate in the home table, even if it could grow now.
    for (id, key) in keys[..2 * capacity].iter().enumerate() {
        assert!(index.remember_local(*key, 1000 + id as u32));
        assert_eq!(index.local(key), Some(1000 + id as u32));
    }
    assert_eq!(index.get(&keys[0]).local.capacity(), capacity);
    assert_eq!(index.test_neighbour(&keys[0]).capacity(), capacity);
}

#[test]
fn borrowed_keys_keep_aliases_quota_and_the_newest_record_across_segments() {
    let ctx = Context::standalone();
    let bytes = (HEADER + 8) as u64;
    for (lend, corrupt) in [(true, false), (false, false), (true, true)] {
        let dir = tempdir().unwrap();
        let disk = Spool::new(dir.path(), if corrupt { 2 * bytes } else { bytes }).unwrap();
        let inputs = [repeated()];
        let mut writer = Writer::new(&disk.disk, &ctx, Weak::new(), &inputs);
        writer.history = true;
        let mut index = WriteIndex::for_history(&inputs);
        let tile = inputs[0].tile([0, 0]).unwrap();
        let key = writer.codec.pixels(tile).unwrap();
        if lend { index.test_neighbour(&key).reserve(1); }
        writer.index = Some(index);
        let first = limited(0, || writer.stage(key, Resident::Rgba(Arc::downgrade(tile)))).unwrap();
        assert_eq!(writer.index.is_some(), lend);
        assert_eq!(disk.used_bytes(), bytes);
        if corrupt {
            let mut file = lock(&first.segment.file);
            file.seek(SeekFrom::Start(first.offset + HEADER as u64)).unwrap();
            file.write_all(&[0xff]).unwrap();
            drop(file);
            // Force the next record to start a new segment at slot zero.
            writer.created.open(Segment::open(&disk.disk).unwrap());
        }
        writer.plane(None).unwrap();
        let newest = &writer.directory.planes[0][0].1;
        assert_eq!(writer.created.len(), if corrupt { 2 } else { 1 });
        assert_eq!(newest.slot, 0);
        assert_eq!(newest.same_record(&first), !corrupt);
        if let Some(index) = &writer.index {
            let id = index.local(&key).unwrap();
            assert!(newest.same_record(&writer.created.get(id as usize).unwrap()));
            assert!(index.get(&key).local.is_empty());
        }
        drop(first);
        if corrupt {
            assert!(writer.finish().is_err());
            assert!(lock(&disk.disk.blocks).is_empty());
        } else {
            let archive = writer.finish().unwrap();
            assert_eq!(archive.disk_bytes(), bytes);
            assert_eq!(archive.page_count(), 512);
            drop(inputs);
            let restored = archive.restore(&ctx).unwrap();
            let first = restored[0].tile([0, 0]).unwrap();
            assert_eq!(first.pixel(PIXELS - 1), [1, 405, 1317, 0]);
            assert!(restored[0].iter().all(|(_, p)| Arc::ptr_eq(p, first)));
        }
        assert_eq!(disk.index_fallbacks(), usize::from(!lend));
        assert_eq!(disk.used_bytes(), 0);
    }
}

#[test]
fn local_borrow_obeys_the_full_input_bound_selection_and_cancellation() {
    let dir = tempdir().unwrap();
    let disk = Spool::new(dir.path(), 1 << 20).unwrap();
    let inputs = vec![repeated(); WriteIndex::SCAN_PAGES / 512];
    let mut selection = Selection::new([4096, 2048], 0);
    selection.row_mut(0, 0)[0] = 161;
    for (cancel, mask) in [(false, false), (false, true), (true, false)] {
        let ctx = Context::from_stop(Arc::new(std::sync::atomic::AtomicBool::new(cancel)));
        let mut writer = Writer::new(&disk.disk, &ctx, Weak::new(), &inputs)
            .with_selection(mask.then_some(&selection));
        writer.history = true;
        let tile = inputs[0].tile([0, 0]).unwrap();
        let key = writer.codec.pixels(tile).unwrap();
        let mut index = WriteIndex::for_history(&inputs);
        index.test_neighbour(&key).reserve(1);
        writer.index = Some(index);
        drop(limited(0, || writer.stage(key, Resident::Rgba(Arc::downgrade(tile)))).unwrap());
        assert_eq!(writer.index.is_some(), !cancel && !mask);
        drop(writer);
        assert_eq!(disk.index_fallbacks(), 0);
        assert_eq!(disk.used_bytes(), 0);
    }
}
