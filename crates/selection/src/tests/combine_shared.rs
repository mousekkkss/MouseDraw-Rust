//! Pointer identity is an additional check here. The separate sparse
//! baseline checks all words and accounting without assuming any sharing.
use super::*;

fn sample() -> Arc<SelectionPage> {
    let mut words = vec![19_121; PIXELS];
    words[0] = 0;
    words[1] = FULL;
    words[PIXELS - 1] = 1;
    Arc::new(SelectionPage::new(words).unwrap())
}

fn source() -> Selection {
    let mut mask = Selection::new([4 * EDGE + 1, EDGE + 3], 771);
    let common = sample();
    for x in [0, 1, 3] {
        mask.set_shared_page([x, 0], Arc::clone(&common)).unwrap();
    }
    mask.set_shared_page([2, 0], sample()).unwrap();
    mask.row_mut(4 * EDGE, 0)[0] = 771;
    mask
}

fn page(mask: &Selection, x: u32) -> &Arc<SelectionPage> {
    mask.shared_pages().find(|(key, _)| *key == [x, 0]).unwrap().1
}

#[test]
fn neutral_missing_operand_borrows_only_the_unchanged_logical_pages() {
    let ctx = Context::standalone();
    let large = source();
    let charge = 4 * PAGE_BYTES;
    assert_eq!(large.bytes(), charge + PAGE_BYTES);
    for (mode, fill, reverse) in [
        (Mode::Add, 0, false),
        (Mode::Subtract, 0, false),
        (Mode::Intersect, FULL, false),
        (Mode::Add, 0, true),
        (Mode::Intersect, FULL, true),
    ] {
        let mut stroke = Selection::new(large.size(), fill);
        stroke.row_mut(3 * EDGE + 2, 0)[0] = 32_771;
        let (a, b) = if reverse { (&stroke, &large) } else { (&large, &stroke) };
        assert!(matches!(combine(Some(a), b, mode, Work::new(&ctx, charge - 1)),
            Err(e) if e == LIMITED));
        let out = combine(Some(a), b, mode, Work::new(&ctx, charge)).unwrap();
        assert_eq!(out.base(), large.base());
        assert_eq!(out.bytes(), charge);
        assert!(out.page([4, 0]).is_none());
        for x in 0..3 {
            assert!(Arc::ptr_eq(page(&large, x), page(&out, x)), "{mode:?} reverse={reverse}");
        }
        assert!(Arc::ptr_eq(page(&out, 0), page(&out, 1)));
        assert!(!Arc::ptr_eq(page(&out, 0), page(&out, 2)));
        assert!(!Arc::ptr_eq(page(&out, 3), page(&large, 3)));
        assert!(!Arc::ptr_eq(page(&out, 3), page(&stroke, 3)));
        assert_eq!(out.value(3 * EDGE + 2, 0), mode.apply(a.value(3 * EDGE + 2, 0), b.value(3 * EDGE + 2, 0)));
    }
}

#[test]
fn non_neutral_missing_operand_still_applies_full_precision_math() {
    let ctx = Context::standalone();
    let large = source();
    for (mode, fill, reverse) in [
        (Mode::Add, 22_004, false),
        (Mode::Subtract, 1099, false),
        (Mode::Intersect, 65_534, false),
        (Mode::Add, 1, true),
        (Mode::Subtract, FULL, true),
        (Mode::Intersect, 49_151, true),
    ] {
        let other = Selection::new(large.size(), fill);
        let (a, b) = if reverse { (&other, &large) } else { (&large, &other) };
        let out = combine(Some(a), b, mode, Work::new(&ctx, large.bytes())).unwrap();
        assert!(!Arc::ptr_eq(page(&out, 0), page(&large, 0)));
        for x in 0..EDGE {
            assert_eq!(out.value(x, 0), mode.apply(a.value(x, 0), b.value(x, 0)));
        }
    }
}

#[test]
fn editing_either_side_detaches_one_page_and_dropping_both_releases_it() {
    let ctx = Context::standalone();
    let mut old = source();
    let empty = Selection::new(old.size(), 0);
    let mut new = combine(Some(&old), &empty, Mode::Subtract, Work::new(&ctx, old.bytes())).unwrap();
    let shared = Arc::downgrade(page(&old, 0));
    old.row_mut(2, 0)[0] ^= 1;
    assert_eq!(new.value(2, 0), 19_121);
    assert!(!Arc::ptr_eq(page(&old, 0), page(&new, 0)));
    new.row_mut(EDGE + 2, 0)[0] ^= 2;
    assert_eq!(old.value(EDGE + 2, 0), 19_121);
    assert_eq!(new.value(2, 0), 19_121);
    assert!(Arc::ptr_eq(page(&old, 3), page(&new, 3)));
    drop(old);
    assert!(shared.upgrade().is_some());
    drop(new);
    assert!(shared.upgrade().is_none());
}
