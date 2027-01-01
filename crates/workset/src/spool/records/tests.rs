use super::*;
use crate::spool::{Codec, Identity, Resident};
use std::{cell::Cell, sync::{Mutex, Weak}};

mod retired;
mod retained;

thread_local! {
    // Successful directory allocations before denial, then consecutive denials.
    static REFUSE: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
    // After this many successful allocations only a four-record hole fits.
    static SMALL_ONLY: Cell<Option<usize>> = const { Cell::new(None) };
}

pub(super) fn fail(bytes: usize) -> bool {
    if let Some(left) = SMALL_ONLY.get() {
        if left == 0 {
            if bytes > size_of::<[OnceLock<Record>; FIRST]>() { return true; }
        } else {
            SMALL_ONLY.set(Some(left - 1));
        }
    }
    REFUSE.with(|r| match r.get() {
        None => false,
        Some((0, 1)) => { r.set(None); true }
        Some((0, left)) => { r.set(Some((0, left - 1))); true }
        Some((n, left)) => { r.set(Some((n - 1, left))); false }
    })
}

fn fragmented<T>(after: usize, run: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) { SMALL_ONLY.set(None); }
    }
    let _reset = Reset;
    assert!(SMALL_ONLY.replace(Some(after)).is_none());
    let result = run();
    assert_eq!(SMALL_ONLY.get(), Some(0));
    result
}

fn record(n: usize) -> Record {
    let mut codec = Codec::new();
    let key = codec.mask(&vec![n as u16; mousedraw_canvas::PIXELS]).unwrap();
    let header = codec.compress(key, true).unwrap();
    Record {
        offset: n as u64,
        header,
        identity: Identity {
            proof: codec.proof(header),
            resident: Mutex::new(Resident::Rgba(Weak::new())),
        },
    }
}

#[test]
fn stable_ids_and_slot_boundaries_never_replace_a_record() {
    let records = Records::default();
    let ids = [0, FIRST - 1, FIRST, FIRST + WIDTH - 1, FIRST + WIDTH,
        FIRST + SMALL - 1, FIRST + SMALL, FIRST + SMALL * 2,
        FIRST + SMALL * WIDTH + SMALL, MAX_PAGES - 1];
    let addresses = ids.map(|id| {
        assert!(records.get(id).is_none());
        records.insert(id, record(id)).unwrap();
        std::ptr::from_ref(records.get(id).unwrap())
    });
    assert!(records.get(MAX_PAGES).is_none());
    assert_eq!(records.insert(MAX_PAGES, record(0)), Err(TOO_LARGE));
    for (id, address) in ids.into_iter().zip(addresses) {
        assert_eq!(records.insert(id, record(1)), Err(BAD));
        let old = records.get(id).unwrap();
        assert_eq!(old.offset, id as u64);
        assert!(std::ptr::eq(old, address));
    }
}

#[test]
fn no_lazy_read_and_no_change_to_existing_handles_on_any_refused_level() {
    for (target, levels) in [(0, 1), (FIRST, 2), (FIRST + SMALL, 4)] {
        for stop in 0..levels {
            let records = Records::default();
            if target > 0 { records.insert(0, record(17)).unwrap(); }
            let saved = records.get(0).map(std::ptr::from_ref);
            REFUSE.with(|r| r.set(Some((stop, 1))));
            assert!(records.get(target).is_none());
            assert_eq!(records.insert(target, record(19)), Err(NO_MEMORY));
            assert!(records.get(target).is_none());
            assert_eq!(records.get(0).map(std::ptr::from_ref), saved);
            records.insert(target, record(21)).unwrap();
            assert_eq!(records.get(target).unwrap().offset, 21);
            if target > 0 { assert_eq!(records.get(0).unwrap().offset, 17); }
        }
    }
}

#[test]
fn refused_metadata_after_append_does_not_publish_or_charge_a_partial_segment() {
    let dir = tempfile::tempdir().unwrap();
    let spool = crate::Spool::new(dir.path(), 1 << 20).unwrap();
    let ctx = crate::Context::standalone();
    let page = |word| {
        let mut data = mousedraw_canvas::Tiles::default();
        data.row_mut(0, 0, 1)[0] = [word, 9, 41, 0];
        data
    };
    let old = spool.store(&[page(5)], &ctx).unwrap();
    let used = spool.used_bytes();
    REFUSE.with(|r| r.set(Some((0, 1))));
    assert!(matches!(spool.store(&[page(7)], &ctx), Err(s) if s == NO_MEMORY));
    assert_eq!(spool.used_bytes(), used);
    assert_eq!(old.restore(&ctx).unwrap()[0].pixel(0, 0), [5,9,41,0]);
    let next = spool.store(&[page(7)], &ctx).unwrap();
    assert_eq!(next.restore(&ctx).unwrap()[0].pixel(0, 0), [7,9,41,0]);
    drop((old, next));
    assert_eq!(spool.used_bytes(), 0);
}

#[test]
fn retry_only_the_unpublished_slot_once_and_never_recharge_the_file() {
    use crate::codec::HEADER;
    use mousedraw_canvas::{PIXELS, Tile, Tiles};
    use std::sync::Arc;

    let ctx = crate::Context::standalone();
    let tile = |word| Arc::new(Tile::from_pixels(vec![[word, 53, 65534, 0]; PIXELS]).unwrap());
    let count = FIRST + 3;
    let mut input = Tiles::default();
    for i in 0..count { input.set([i as u32, 0], Some(tile(i as u16))); }
    input.set([count as u32, 0], input.tile([0, 0]).cloned());
    let mut previous = Tiles::default();
    previous.set([0, 0], Some(tile(8191)));
    let bytes = (HEADER + 8) as u64;
    let cap = (count as u64 + 1) * bytes;
    // Fail either the pointer row or its first record block, after FIRST
    // successfully staged records. Only the latter has a smaller request
    // to deny before reclaim. Denial after reclaim must roll it all back.
    for after in [1, 2] {
        let attempts = 1 + usize::from(after == 2);
        let dir = tempfile::tempdir().unwrap();
        let spool = crate::Spool::new(dir.path(), cap).unwrap();
        let old = spool.store(std::slice::from_ref(&previous), &ctx).unwrap();
        assert_eq!(spool.used_bytes(), bytes);
        REFUSE.set(Some((after, attempts + 1)));
        assert!(matches!(spool.store(std::slice::from_ref(&input), &ctx), Err(e) if e == NO_MEMORY));
        assert!(REFUSE.get().is_none());
        assert_eq!(spool.used_bytes(), bytes);
        assert_eq!(input.pixel(0, 0), [0, 53, 65534, 0]);
        assert_eq!(old.restore(&ctx).unwrap()[0].pixel(0, 0), [8191, 53, 65534, 0]);

        assert_eq!(spool.index_fallbacks(), 0);
        REFUSE.set(Some((after, attempts)));
        let archive = spool.store(std::slice::from_ref(&input), &ctx).unwrap();
        assert!(REFUSE.get().is_none());
        assert_eq!(spool.used_bytes(), cap);
        assert_eq!(archive.disk_bytes(), cap - bytes);
        assert_eq!(spool.clone().index_fallbacks(), 1);
        assert_eq!(archive.page_count(), count + 1);
        let restored = archive.restore(&ctx).unwrap();
        for (coord, page) in input.iter() {
            assert!(restored[0].tile(coord).unwrap().same_pixels(page));
        }
        assert!(Arc::ptr_eq(restored[0].tile([0, 0]).unwrap(),
            restored[0].tile([count as u32, 0]).unwrap()));
        drop((old, archive));
        assert_eq!(spool.used_bytes(), 0);
    }
}

#[test]
fn a_fragmented_leaf_never_moves_published_records_or_allocates_on_read() {
    let records = Records::default();
    records.insert(FIRST, record(7)).unwrap();
    let target = FIRST + 7 * WIDTH;
    let retained = fragmented(0, || records.insert_with_retry(target, record(8),
        |request| matches!(request, Retry::Fallback { can_split: true }))).unwrap();
    assert!(!retained);
    let before = records.get(target).unwrap();
    let next = target + FIRST;
    // The missing piece is not allocated by a read. Failure to add it
    // leaves both the preceding piece and the regular block untouched.
    REFUSE.set(Some((0, 1)));
    assert!(records.get(next).is_none());
    assert_eq!(records.insert(next, record(9)), Err(NO_MEMORY));
    assert!(REFUSE.get().is_none());
    assert!(records.get(next).is_none());
    records.insert(next, record(10)).unwrap();
    assert_eq!(records.insert(target, record(11)), Err(BAD));
    assert_eq!(records.get(FIRST).unwrap().offset, 7);
    assert_eq!(records.get(next).unwrap().offset, 10);
    assert_eq!(before.offset, 8);
    assert!(std::ptr::eq(before, records.get(target).unwrap()));
    // New blocks try the ordinary dense layout again once space returns.
    records.insert(target + WIDTH, record(12)).unwrap();
    let row = records.regular.get().unwrap();
    assert!(matches!(row[7].get(), Some(Block::Split(_))));
    assert!(matches!(row[8].get(), Some(Block::Full(_))));
}

#[test]
fn slot_228_and_later_small_holes_preserve_quota_aliases_and_verified_words() {
    use crate::codec::HEADER;
    use mousedraw_canvas::{Depth, Document, EDGE, PIXELS, Tile};
    use std::sync::Arc;

    let dir = tempfile::tempdir().unwrap();
    let ctx = crate::Context::standalone();
    let target = FIRST + 7 * WIDTH;
    assert_eq!(target, 228);
    let count = target + WIDTH + FIRST + 1;
    let coord = |i: usize| [(i % 32) as u32, (i / 32) as u32];
    let color = |i: usize| [i as u16, 32709, 121, 0];
    let mut doc = Document::new(32 * EDGE, 9 * EDGE, Depth::Sixteen).unwrap();
    let plane = &mut doc.active_mut().pixels;
    for i in 0..count {
        let page = Tile::from_pixels(vec![color(i); PIXELS]).unwrap();
        plane.set(coord(i), Some(Arc::new(page.compact_rows().unwrap())));
    }
    plane.set(coord(count), plane.tile(coord(target)).cloned());
    let bytes = count as u64 * (HEADER + 8) as u64;
    let disk = crate::Spool::new(dir.path(), bytes).unwrap();
    let limit = crate::Spool::restore_charge(&doc);
    // Four initial slots, the pointer row and seven ordinary leaves.
    // Returning the indexes cannot make a full leaf allocation succeed.
    let first_allocations = 2 + 7;
    let write = || fragmented(first_allocations, || disk.freeze_history(&doc, None, limit, &ctx));
    // Allow the piece directory and first piece, then deny the next one
    // both before and after returning the indexes.
    // No receipt, published index entry or byte charge can survive this.
    REFUSE.set(Some((first_allocations + 2, 2)));
    assert!(matches!(write(), Err(reason) if reason == NO_MEMORY));
    assert!(REFUSE.get().is_none());
    assert_eq!(disk.used_bytes(), 0);
    assert_eq!(disk.index_fallbacks(), 0);
    assert!(crate::spool::lock(&disk.disk.blocks).is_empty());
    // Refuse the smaller directory once as well as the full leaf, so a
    // successful write still requires the original index-release path.
    REFUSE.set(Some((first_allocations, 1)));
    let saved = write().unwrap();
    assert!(REFUSE.get().is_none());
    drop(doc);
    assert_eq!(disk.index_fallbacks(), 1);
    assert_eq!(disk.used_bytes(), bytes);
    let archive = &saved.0.pages;
    assert_eq!(archive.disk_bytes(), bytes);
    assert_eq!(archive.page_count(), count + 1);
    let records = &archive.0.planes[0];
    let first = &records[target].1;
    assert!(first.same_record(&records[count].1));
    assert_eq!(first.offset, target as u64 * (HEADER + 8) as u64);
    assert_eq!(disk.disk.find(first.header.key).unwrap().id(), first.id());
    let mut loaded = saved.thaw_with_limit(&ctx, limit).unwrap();
    let pixels = loaded.current_plane();
    for i in 0..count {
        let page = pixels.tile(coord(i)).unwrap();
        assert_eq!(page.pixel(0), color(i));
        assert_eq!(page.pixel(PIXELS - 1), color(i));
    }
    assert!(Arc::ptr_eq(pixels.tile(coord(target)).unwrap(), pixels.tile(coord(count)).unwrap()));
    let [x, y] = coord(count);
    loaded.active_mut().pixels.row_mut(x * EDGE, y * EDGE, 32 * EDGE)[0] = [121; 4];
    assert_eq!(loaded.current_plane().tile(coord(target)).unwrap().pixel(0), color(target));
    assert_eq!(loaded.current_plane().tile(coord(count)).unwrap().pixel(0), [121; 4]);
    drop(saved);
    assert_eq!(disk.used_bytes(), 0);
}
