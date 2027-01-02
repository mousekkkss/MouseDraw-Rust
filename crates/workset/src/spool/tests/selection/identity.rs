use super::*;

fn mask(doc: &Document) -> &Selection { doc.selection.as_ref().unwrap() }

#[test]
fn history_reuses_only_the_verified_live_root_and_still_charges_every_page() {
    let ctx = Context::standalone();
    for mode in ["repeat", "four", "unique", "pixel"] {
        let tmp = tempdir().unwrap();
        let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
        let doc = fixture(SMALL, mode);
        let token = mask(&doc).token();
        let charge = mask(&doc).bytes();
        let archived = spool.freeze_history(&doc, None, charge, &ctx).unwrap();
        let read = archived.history_read(&doc);
        assert_eq!(read.restore_bytes(), charge);
        assert!(matches!(spool.restore_history(read, &ctx, charge - 1), Err(e) if e == NO_MEMORY));
        let mut current = doc;
        for _ in 0..3 {
            let (io, next) = count(|| {
                spool.restore_history(archived.history_read(&current), &ctx, charge).unwrap()
            });
            assert_eq!((io.reads, io.read_bytes), (distinct(SMALL, mode), archived.disk_bytes()));
            assert!(token.matches(mask(&next)), "{mode}");
            assert!(mask(&current).same(mask(&next)));
            current = next;
        }
        let mut copy = archived.thaw(&ctx).unwrap();
        assert!(!mask(&copy).same(mask(&current)));
        assert_eq!(check(&copy, SMALL, mode), check(&current, SMALL, mode));
        // An ordinary thaw retains its own directory. Rejoining identical
        // page handles later must not defeat COW on either branch.
        assert!(copy.selection.as_mut().unwrap().reuse_identical_directory(&token));
        copy.selection.as_mut().unwrap().row_mut(EDGE + 1, EDGE)[0] ^= 1;
        assert!(!token.matches(mask(&copy)));
        assert_eq!(mask(&copy).value(EDGE + 1, EDGE) ^ 1, mask(&current).value(EDGE + 1, EDGE));
        assert!(token.matches(mask(&current)));
    }
}

#[test]
fn equal_words_neither_rebind_independent_allocations_nor_expand_cold_aliases() {
    let tmp = tempdir().unwrap();
    let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let doc = fixture(SMALL, "repeat");
    let same_words = fixture(SMALL, "repeat");
    let charge = mask(&doc).bytes();
    let saved = spool.freeze_history(&doc, None, charge, &ctx).unwrap();
    let restored = saved.history_read(&same_words).thaw_with_limit(&ctx, charge).unwrap();
    assert_eq!(check(&restored, SMALL, "repeat"), check(&same_words, SMALL, "repeat"));
    assert!(!mask(&restored).same(mask(&same_words)));
    for mode in ["split", "invert"] {
        let expanded = fixture(SMALL, mode);
        assert_eq!(physical(&expanded), pages(SMALL));
        let old = spool.freeze_history(&expanded, Some(&saved), charge, &ctx).unwrap();
        let back = old.history_read(&expanded).thaw_with_limit(&ctx, charge).unwrap();
        assert!(!mask(&expanded).same(mask(&back)));
        assert_eq!(physical(&back), 1);
        assert_eq!(check(&back, SMALL, mode), check(&expanded, SMALL, mode));
    }
}

#[test]
fn moved_page_changed_background_and_default_normalization_prevent_rebinding() {
    let tmp = tempdir().unwrap();
    let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = fixture(SMALL, "repeat");
    let charge = mask(&doc).bytes();
    let saved = spool.freeze_history(&doc, None, charge, &ctx).unwrap();
    for (size, base) in [(SMALL, BASE), (SMALL + 1, BASE), (SMALL, !BASE)] {
        let mut other = Document::new(size, size, Depth::Sixteen).unwrap();
        let mut candidate = Selection::new(other.dimensions(), base);
        for (coord, page) in mask(&doc).shared_pages() {
            let to = if coord == [1, 1] && size == SMALL && base == BASE { [0, 0] } else { coord };
            candidate.set_shared_page(to, Arc::clone(page)).unwrap();
        }
        assert_eq!(candidate.bytes(), charge);
        other.selection = Some(candidate);
        let mut restored = saved.history_read(&other).thaw_with_limit(&ctx, charge).unwrap();
        assert!(!restored.selection.as_mut().unwrap().reuse_identical_directory(&mask(&other).token()));
        assert!(!mask(&restored).same(mask(&other)));
        check(&restored, SMALL, "repeat");
    }
    doc.selection.as_mut().unwrap().row_mut(0, 0)[0] = BASE;
    let with_default = spool.freeze(&doc, &ctx).unwrap();
    let clean = with_default.history_read(&doc).thaw_with_limit(&ctx, mask(&doc).bytes()).unwrap();
    assert_eq!(mask(&clean).bytes(), charge);
    assert!(!mask(&clean).same(mask(&doc)));
}

#[test]
fn a_queued_weak_root_neither_pins_pages_nor_survives_a_later_edit() {
    let tmp = tempdir().unwrap();
    let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let mut doc = fixture(SMALL, "four");
    let charge = mask(&doc).bytes();
    let saved = spool.freeze_history(&doc, None, charge, &ctx).unwrap();
    let pending = saved.history_read(&doc);
    assert!(pending.selection.is_some());
    let old = mask(&doc).token();
    doc.selection.as_mut().unwrap().row_mut(EDGE + 1, EDGE)[0] ^= 1;
    assert!(!old.matches(mask(&doc)));
    let back = pending.thaw_with_limit(&ctx, charge).unwrap();
    assert!(!mask(&back).same(mask(&doc)));
    check(&back, SMALL, "four");
    drop(doc);
    let weak = Arc::downgrade(mask(&back).shared_pages().next().unwrap().1);
    let pending = saved.history_read(&back);
    assert!(pending.selection.is_some());
    drop(back);
    assert!(weak.upgrade().is_none());
    let cold = pending.thaw_with_limit(&ctx, charge).unwrap();
    check(&cold, SMALL, "four");
}

#[test]
fn a_rejoined_live_directory_cannot_conceal_later_file_damage_or_cancellation() {
    let tmp = tempdir().unwrap();
    let spool = Spool::new(tmp.path(), 1 << 20).unwrap();
    let ctx = Context::standalone();
    let doc = fixture(SMALL, "repeat");
    let charge = mask(&doc).bytes();
    let saved = spool.freeze_history(&doc, None, charge, &ctx).unwrap();
    let back = saved.history_read(&doc).thaw_with_limit(&ctx, charge).unwrap();
    assert!(mask(&back).same(mask(&doc)));
    let cancel = stop_on_first_io();
    assert!(saved.history_read(&back).thaw_with_limit(&cancel, charge).is_err());
    assert!(cancel.cancelled());
    let retry = saved.history_read(&back).thaw_with_limit(&ctx, charge).unwrap();
    assert!(mask(&retry).same(mask(&back)));
    let pending = saved.history_read(&retry);
    let block = &saved.0.pages.0.selection[0].1;
    lock(&block.segment.file).set_len(block.offset + HEADER as u64).unwrap();
    assert!(spool.restore_history(pending, &ctx, charge).is_err());
    assert!(saved.history_read(&back).thaw_with_limit(&ctx, charge).is_err());
    assert_eq!(check(&doc, SMALL, "repeat"), check(&back, SMALL, "repeat"));
}
