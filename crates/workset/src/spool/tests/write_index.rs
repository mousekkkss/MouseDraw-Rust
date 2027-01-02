use super::*;
use std::cell::Cell;

// Force a real capacity-overflow error only on this thread and only for
// the optional writer indexes. Never depend on machine memory or timing.
#[derive(Clone, Copy)]
enum Growth { Normal, Remaining(usize), Refused }
thread_local! {
    static GROWTH: Cell<Growth> = const { Cell::new(Growth::Normal) };
}

pub(in crate::spool) fn refuse() -> bool {
    GROWTH.with(|g| match g.get() {
        Growth::Normal => false,
        Growth::Refused => true,
        Growth::Remaining(0) => { g.set(Growth::Refused); true }
        Growth::Remaining(n) => { g.set(Growth::Remaining(n - 1)); false }
    })
}

fn limited<T>(after: usize, run: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) { GROWTH.set(Growth::Normal); }
    }
    let _reset = Reset;
    GROWTH.set(Growth::Remaining(after));
    let value = run();
    assert!(matches!(GROWTH.get(), Growth::Refused));
    value
}

fn page(i: u16) -> Arc<Tile> {
    Arc::new(Tile::from_pixels(vec![[i + 1, 405, 1317, 0]; PIXELS]).unwrap())
}

fn fixture() -> Document {
    let mut doc = Document::new(1280, 128, Depth::Sixteen).unwrap();
    let t = &mut doc.active_mut().pixels;
    for i in 0..8 { t.set([i, 0], Some(page(i as u16))); }
    t.set([8, 0], t.tile([0, 0]).cloned());
    t.set([9, 0], Some(page(0))); // Independent allocation, identical hidden words.
    let mut layer = Layer::empty(8, "Shared");
    layer.pixels = t.clone();
    layer.mask = Some(t.clone());
    doc.layers.push(layer);
    let mut selection = Selection::new(doc.dimensions(), 0);
    for x in [0, 128] { selection.row_mut(x, 3)[0] = 31191; }
    doc.selection = Some(selection);
    doc
}

fn check(archive: &FrozenDocument, disk: &Spool, ctx: &Context) {
    let dir = &archive.0.pages.0;
    assert_eq!(dir.pages, 32);
    assert!(dir.repeated);
    assert_eq!(dir.raw_bytes, 30 * BYTES + 4 * PIXELS);
    assert_eq!(dir.disk_bytes, 8 * (HEADER + 8) as u64 + dir.selection[0].1.header.bytes());
    assert_eq!(disk.used_bytes(), dir.disk_bytes);
    assert!(dir.selection[0].1.same_record(&dir.selection[1].1));
    let cap = archive.restore_bytes();
    assert!(archive.thaw_with_limit(ctx, cap - 1).is_err());
    let next = archive.thaw_with_limit(ctx, cap).unwrap();
    for t in planes(&next) {
        for i in 0..10 {
            let source = if i < 8 { i } else { 0 };
            let tile = t.tile([i, 0]).unwrap();
            assert_eq!(tile.pixel(PIXELS - 1), [source as u16 + 1, 405, 1317, 0]);
            assert!(Arc::ptr_eq(tile, next.current_plane().tile([source, 0]).unwrap()));
        }
    }
    let selection = next.selection.unwrap();
    for x in [0, 128] { assert_eq!(selection.value(x, 3), 31191); }
}

#[test]
fn first_and_mid_plane_index_failures_preserve_bytes_identity_and_quota() {
    let ctx = Context::standalone();
    // Local CRC candidates, input aliases and unique block accounting,
    // on both the first insertion and a later growth in the same plane.
    for after in 0..6 {
        let dir = tempdir().unwrap();
        let disk = Spool::new(dir.path(), 1 << 20).unwrap();
        let doc = fixture();
        let cap = Spool::restore_charge(&doc);
        let archive = limited(after, || disk.freeze_history(&doc, None, cap, &ctx)).unwrap();
        disk.set_limit(disk.used_bytes());
        let next = limited(0, || disk.freeze_history(&doc, Some(&archive), cap, &ctx)).unwrap();
        drop((doc, archive));
        check(&next, &disk, &ctx);
        drop(next);
        assert_eq!(disk.used_bytes(), 0);
    }
}

#[test]
fn reduced_budget_counts_input_identity_even_without_an_index_or_live_pixels() {
    let dir = tempdir().unwrap();
    let disk = Spool::new(dir.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let doc = fixture();
    let cap = 9 * BYTES + 21 * 512 + doc.selection.as_ref().unwrap().bytes();
    assert!(limited(0, || Spool::fits_history(&doc, cap)));
    assert!(!limited(0, || Spool::fits_history(&doc, cap - 1)));
    assert!(limited(0, || disk.freeze_history(&doc, None, cap - 1, &ctx)).is_err());
    assert_eq!(disk.used_bytes(), 0);
    let first = disk.freeze_history(&doc, None, Spool::restore_charge(&doc), &ctx).unwrap();
    disk.set_limit(disk.used_bytes());
    let next = limited(0, || disk.freeze_history(&doc, Some(&first), cap, &ctx)).unwrap();
    assert_eq!(next.restore_bytes(), cap);
    drop((doc, first));
    check(&next, &disk, &ctx);
}

#[test]
fn discarded_indexes_do_not_skip_read_back_or_publish_a_damaged_write() {
    let dir = tempdir().unwrap();
    let disk = Spool::new(dir.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let prior = disk.store(&[solid(229)], &ctx).unwrap();
    let used = disk.used_bytes();
    let inputs = [solid(127)];
    let mut writer = Writer::new(&disk.disk, &ctx, Weak::new(), &inputs);
    limited(0, || writer.plane(None)).unwrap();
    assert!(writer.index.is_none());
    let block = &writer.directory.planes[0][0].1;
    let key = block.header.key;
    {
        let mut file = lock(&block.segment.file);
        file.seek(SeekFrom::Start(block.offset + HEADER as u64)).unwrap();
        file.write_all(&[0xff]).unwrap();
    }
    assert!(writer.finish().is_err());
    assert!(!lock(&disk.disk.blocks).contains_key(&key));
    assert_eq!(disk.used_bytes(), used);
    assert_eq!(inputs[0].pixel(0, 0)[0], 127);
    assert_eq!(prior.restore(&ctx).unwrap()[0].pixel(0, 0)[0], 229);
}

#[test]
fn linear_search_has_a_hard_page_bound_without_limiting_indexed_archives() {
    let dir = tempdir().unwrap();
    let disk = Spool::new(dir.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(16384, 16384, Depth::Sixteen).unwrap();
    let tile = page(81);
    let n = WriteIndex::SCAN_PAGES;
    let key = |i: usize| [(i % 128) as u32, (i / 128) as u32];
    for i in 0..n { doc.active_mut().pixels.set(key(i), Some(tile.clone())); }
    let cap = BYTES + (n - 1) * 512;
    assert!(limited(0, || Spool::fits_history(&doc, cap)));
    let save = |doc: &Document| disk.store(std::slice::from_ref(doc.current_plane()), &ctx);
    let old = limited(0, || save(&doc)).unwrap();
    let used = disk.used_bytes();
    doc.active_mut().pixels.set(key(n), Some(tile));
    assert!(!limited(0, || Spool::fits_history(&doc, cap + 512)));
    assert!(matches!(limited(0, || save(&doc)), Err(e) if e == NO_MEMORY));
    assert_eq!(disk.used_bytes(), used);
    assert_eq!(old.page_count(), n);
    assert_eq!(old.restore(&ctx).unwrap()[0].pixel(0, 0)[0], 82);
    assert!(Spool::fits_history(&doc, cap + 512));
    assert_eq!(save(&doc).unwrap().page_count(), n + 1);
    assert_eq!(disk.used_bytes(), used);
}

#[test]
fn capture_retries_only_a_scratch_denial_after_real_index_growth() {
    let dir = tempdir().unwrap();
    let disk = Spool::new(dir.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let old = disk.store(&[solid(41)], &ctx).unwrap();
    let used = disk.used_bytes();
    let inputs = [solid(318)];
    let mut selection = Selection::new([128,128], 0);
    selection.row_mut(0, 0)[0] = 1951;
    for kind in [Kind::Rgba, Kind::Selection] {
        for denials in [1, 2] {
            let mut writer = Writer::new(&disk.disk, &ctx, Weak::new(), &inputs)
                .with_selection(Some(&selection));
            let mut empty = 0;
            let first = writer.capture("test", |_| {
                empty += 1;
                Err(SCRATCH_MEMORY.into())
            });
            assert_eq!(first.unwrap_err(), SCRATCH_MEMORY);
            assert_eq!(empty, 1);
            assert!(writer.index.is_some());
            writer.plane(None).unwrap();
            let mut invalid = 0;
            assert!(writer.capture("test", |codec| {
                invalid += 1;
                codec.mask(&[])
            }).is_err());
            assert_eq!(invalid, 1);
            assert!(writer.index.is_some());
            let mut attempts = 0;
            let result = writer.capture("test", |codec| {
                attempts += 1;
                if attempts <= denials { return Err(SCRATCH_MEMORY.into()); }
                match kind {
                    Kind::Rgba => codec.pixels(inputs[0].tile([0,0]).unwrap()),
                    Kind::Selection => codec.mask(selection.page([0,0]).unwrap()),
                }
            });
            assert_eq!(attempts, 2);
            assert!(writer.index.is_none());
            if denials == 1 {
                assert_eq!(result.unwrap().kind, kind);
                writer.selection(&selection).unwrap();
                let archived = writer.finish().unwrap();
                assert_eq!(archived.restore(&ctx).unwrap()[0].pixel(0,0)[0], 318);
            } else {
                assert_eq!(result.unwrap_err(), SCRATCH_MEMORY);
                drop(writer);
            }
            assert_eq!(disk.used_bytes(), used);
            assert_eq!(old.restore(&ctx).unwrap()[0].pixel(0,0)[0], 41);
            assert_eq!(inputs[0].pixel(0,0)[0], 318);
            assert_eq!(selection.value(0,0), 1951);
        }
    }
}

#[test]
fn scratch_retry_counts_future_planes_and_selection_before_discarding_indexes() {
    let dir = tempdir().unwrap();
    let disk = Spool::new(dir.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let tile = page(391);
    let mut plane = Tiles::default();
    for x in 0..64 { plane.set([x, 0], Some(tile.clone())); }
    let inputs = vec![plane; WriteIndex::SCAN_PAGES / 64];
    let mut selection = Selection::new([8192, 128], 0);
    selection.row_mut(0, 0)[0] = 31;
    let mut writer = Writer::new(&disk.disk, &ctx, Weak::new(), &inputs)
        .with_selection(Some(&selection));
    writer.plane(None).unwrap();
    let mut attempts = 0;
    let result = writer.capture("test", |_| {
        attempts += 1;
        Err(SCRATCH_MEMORY.into())
    });
    assert_eq!(result.unwrap_err(), SCRATCH_MEMORY);
    assert_eq!(attempts, 1);
    assert!(writer.index.is_some());
    drop(writer);
    assert_eq!(disk.used_bytes(), 0);
}

#[test]
fn segmented_history_grows_in_small_groups_and_retains_the_same_bounded_scan() {
    let mut doc = Document::new(4096, 4096, Depth::Sixteen).unwrap();
    let key = |i: usize| [(i % 32) as u32, (i / 32) as u32];
    let value = |i: usize| if i.is_multiple_of(11) { 0 } else { (i % 61) as u16 };
    let shared = page(0);
    for i in 0..520usize {
        let p = if i.is_multiple_of(11) { shared.clone() } else { page(value(i)) };
        doc.active_mut().pixels.set(key(i), Some(p));
    }
    let ctx = Context::standalone();
    let cap = Spool::restore_charge(&doc);
    for segmented_failure in [false, true] {
        let dir = tempdir().unwrap();
        let disk = Spool::new(dir.path(), 1 << 20).unwrap();
        let save = || disk.freeze_history(&doc, None, cap, &ctx).unwrap();
        let archive = if segmented_failure { limited(17, save) } else { save() };
        assert_eq!(disk.index_fallbacks(), usize::from(segmented_failure));
        assert_eq!(archive.0.pages.page_count(), 520);
        assert_eq!(disk.used_bytes(), 61 * (HEADER + 8) as u64);
        let next = archive.thaw_with_limit(&ctx, cap).unwrap();
        let tiles = next.current_plane();
        for i in 0..520usize {
            let tile = tiles.tile(key(i)).unwrap();
            assert_eq!(tile.pixel(8297), [value(i) + 1, 405, 1317, 0]);
            if value(i) == 0 { assert!(Arc::ptr_eq(tile, tiles.tile(key(0)).unwrap())); }
        }
        drop((archive, next));
        assert_eq!(disk.used_bytes(), 0);
    }
}

mod pending;
mod borrowed;
mod initial;
