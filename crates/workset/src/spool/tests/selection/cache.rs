use super::*;

#[test]
fn one_read_per_verified_record_per_request_and_one_capture_per_live_alias() {
    let ctx = Context::standalone();
    for mode in MODES {
        let tmp = tempdir().unwrap();
        let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
        let doc = fixture(SMALL, mode);
        let inputs = physical(&doc);
        let records = distinct(SMALL, mode);
        let charge = Spool::restore_charge(&doc);
        let (first, saved) = count(|| spool.freeze_history(&doc, None, charge, &ctx).unwrap());
        assert_eq!((first.captures, first.reads, first.writes), (inputs, inputs, records), "{mode}");
        let (next, again) = count(|| spool.freeze_history(&doc, Some(&saved), charge, &ctx).unwrap());
        assert_eq!((next.captures, next.reads, next.writes), (inputs, inputs, 0), "{mode}");
        let (live, result) = count(|| again.history_read(&doc).thaw_with_limit(&ctx, charge).unwrap());
        assert_eq!((live.reads, live.read_bytes), (records, saved.disk_bytes()), "{mode}");
        let expected = check(&result, SMALL, mode);
        drop((doc, result, again));
        let (cold, result) = count(|| saved.thaw_with_limit(&ctx, charge).unwrap());
        assert_eq!((cold.reads, cold.read_bytes), (records, saved.disk_bytes()), "{mode}");
        assert_eq!(physical(&result), records);
        assert_eq!(check(&result, SMALL, mode), expected);
    }
}

fn alternating(pages: &[Arc<SelectionPage>]) -> Document {
    let mut doc = Document::new(10 * EDGE, EDGE, Depth::Sixteen).unwrap();
    let mut mask = Selection::new(doc.dimensions(), BASE);
    for x in 0..10 {
        mask.set_shared_page([x, 0], Arc::clone(&pages[x as usize % pages.len()])).unwrap();
    }
    doc.selection = Some(mask);
    doc
}

fn solid_mask(value: u16) -> Arc<SelectionPage> {
    Arc::new(SelectionPage::new(vec![value; PIXELS]).unwrap())
}

#[test]
fn interleaved_same_slot_numbers_from_separate_segments_are_never_equivalent() {
    let ctx = Context::standalone();
    let tmp = tempdir().unwrap();
    let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
    let pages = [solid_mask(0x4210), solid_mask(0x4211)];
    let left = spool.freeze(&alternating(&pages[..1]), &ctx).unwrap();
    let right = spool.freeze(&alternating(&pages[1..]), &ctx).unwrap();
    let (io, mixed) = count(|| spool.freeze(&alternating(&pages), &ctx).unwrap());
    assert_eq!((io.captures, io.reads, io.writes), (2, 2, 0));
    let a = &mixed.0.pages.0.selection[0].1;
    let b = &mixed.0.pages.0.selection[1].1;
    assert_eq!(a.slot, b.slot);
    assert!(!a.same_record(b));
    assert_eq!(left.disk_bytes() + right.disk_bytes(), mixed.disk_bytes());
    drop((left, right, pages));
    let (io, doc) = count(|| mixed.thaw(&ctx).unwrap());
    assert_eq!(io.reads, 2);
    let mask = doc.selection.unwrap();
    for x in 0..10 {
        assert_eq!(mask.value(x * EDGE, 1), 0x4210 + (x % 2) as u16);
    }
    lock(&b.segment.file).set_len(b.offset).unwrap();
    assert!(mixed.thaw(&ctx).is_err());
}

#[test]
fn evicted_mask_slot_is_checked_again_and_equal_words_keep_disk_deduplication() {
    let ctx = Context::standalone();
    let tmp = tempdir().unwrap();
    let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
    let pages = (0..5).map(|x| solid_mask(701 + x)).collect::<Vec<_>>();
    let doc = alternating(&pages);
    let (io, saved) = count(|| spool.freeze(&doc, &ctx).unwrap());
    assert_eq!((io.captures, io.reads, io.writes), (10, 10, 5));
    drop((pages, doc));
    let (io, result) = count(|| saved.thaw(&ctx).unwrap());
    assert_eq!(io.reads, 10);
    assert_eq!(physical(&result), 5);
    for x in 0..10 {
        assert_eq!(result.selection.as_ref().unwrap().value(x * EDGE, 1), 701 + (x % 5) as u16);
    }
}

#[test]
fn selection_alias_does_not_bypass_scan_limit_or_publish_partial_records() {
    let ctx = Context::standalone();
    let tmp = tempdir().unwrap();
    let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
    let mask = alternating(&[solid_mask(777)]).selection.unwrap();
    let mut writer = Writer::new(&spool.disk, &ctx, Weak::new(), &[]).with_selection(Some(&mask));
    writer.directory.pages = WriteIndex::SCAN_PAGES - 1;
    writer.index = None;
    assert_eq!(writer.selection(&mask).unwrap_err(), NO_MEMORY);
    assert_eq!(writer.directory.selection.len(), 1);
    drop(writer);
    assert_eq!(spool.used_bytes(), 0);
    assert!(lock(&spool.disk.blocks).is_empty());
}
