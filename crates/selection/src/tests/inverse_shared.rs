use super::*;
use std::{cell::Cell, sync::atomic::AtomicBool};

fn input(period: usize) -> Selection {
    // One clipped final tile and an explicit all-background page. The
    // first two slots have identical words in independent allocations.
    let mut s = Selection::new([2 * period as u32 * EDGE - 3, EDGE + 1], 1327);
    let pages: Vec<_> = (0..period).map(|tag| {
        let mut samples: Vec<_> = (0..PIXELS)
            .map(|i| (i * 911 + tag.max(1) * 313 + 7919) as u16).collect();
        samples[0] = 0;
        samples[1] = FULL;
        samples[PIXELS - 1] = 1;
        Arc::new(SelectionPage::new(samples).unwrap())
    }).collect();
    for x in 0..2 * period {
        s.set_shared_page([x as u32, 0], Arc::clone(&pages[x % period])).unwrap();
    }
    s.row_mut(0, EDGE)[0] = 1327;
    s
}

fn page(s: &Selection, x: usize) -> &Arc<SelectionPage> {
    s.shared_pages().find(|(k, _)| *k == [x as u32, 0]).unwrap().1
}

fn check(old: &Selection, new: &Selection, period: usize, desktop: bool) {
    assert_eq!(new.size(), old.size());
    assert_eq!(new.base(), !old.base());
    assert_eq!(new.bytes(), (2 * period + usize::from(desktop)) * PAGE_BYTES);
    assert_eq!(new.page([0, 1]).is_some(), desktop);
    assert_eq!(new.value(0, EDGE), !1327);
    if desktop {
        assert!(new.page([0, 1]).unwrap().iter().all(|&v| v == !1327));
    }
    for x in 0..2 * period {
        let (a, b) = (page(old, x), page(new, x));
        assert!(!Arc::ptr_eq(a, b));
        assert!(a.values().iter().zip(b.values()).all(|(&u, &v)| u == !v));
        if period <= 16 {
            assert!(Arc::ptr_eq(page(new, x % period), b));
        }
    }
    if period >= 2 {
        assert_eq!(page(new, 0).values(), page(new, 1).values());
        assert!(!Arc::ptr_eq(page(new, 0), page(new, 1)));
    }
}

#[test]
fn both_controls_preserve_aliases_default_semantics_and_words_through_eviction() {
    let ctx = Context::standalone();
    for period in [1, 4, 16, 17] {
        let old = input(period);
        let token = old.token();
        let mut desktop = old.clone();
        desktop.invert();
        check(&old, &desktop, period, true);
        let cap = period * 2 * PAGE_BYTES;
        let mut floating = inverted(&old, Work::new(&ctx, cap)).unwrap();
        check(&old, &floating, period, false);
        for result in [&mut desktop, &mut floating] {
            let repeated = period as u32 * EDGE + 2;
            let common = Arc::downgrade(page(result, 0));
            result.row_mut(2, 0)[0] ^= 1;
            assert_eq!(result.value(2, 0) ^ 1, result.value(repeated, 0));
            assert_eq!(result.value(repeated, 0), !old.value(2, 0));
            if period <= 16 { assert!(common.upgrade().is_some()); }
            assert!(token.matches(&old));
        }
        let retained = Arc::downgrade(page(&desktop, period));
        drop(desktop);
        assert!(retained.upgrade().is_none());
    }
}

#[test]
fn unique_owner_keeps_storage_and_disassociates_weak_page_and_root() {
    let mut mask = Selection::new([EDGE; 2], 19);
    mask.row_mut(0, 0)[0] = 29_237;
    let old = mask.token();
    let samples = page(&mask, 0).values().as_ptr();
    let handle = Arc::as_ptr(page(&mask, 0));
    mask.invert();
    assert_eq!(mask.value(0, 0), !29_237);
    assert_eq!(Arc::as_ptr(page(&mask, 0)), handle);
    let stale = Arc::downgrade(page(&mask, 0));
    mask.invert();
    assert_eq!(mask.value(0, 0), 29_237);
    assert_eq!(page(&mask, 0).values().as_ptr(), samples);
    assert!(stale.upgrade().is_none());
    assert!(!old.matches(&mask));
    let reader = Arc::clone(page(&mask, 0));
    mask.invert();
    assert_eq!(reader.values()[0], 29_237);
    assert_eq!(mask.value(0, 0), !29_237);
    assert!(!Arc::ptr_eq(&reader, page(&mask, 0)));
}

#[test]
fn checked_inverse_keeps_logical_budget_and_cancellation_and_remap_still_visits_all_words() {
    let ctx = Context::standalone();
    let old = input(4);
    let cap = 8 * PAGE_BYTES;
    let token = old.token();
    assert!(matches!(inverted(&old, Work::new(&ctx, cap - 1)), Err(e) if e == LIMITED));
    let stop = Context::from_stop(Arc::new(AtomicBool::new(true)));
    assert!(matches!(inverted(&old, Work::new(&stop, 0)), Err(e) if e != LIMITED));
    assert!(token.matches(&old));
    let work = Work::new(&ctx, cap);
    let new = inverted(&old, work).unwrap();
    let calls = Cell::new(0usize);
    let mapped = remap(&old, |v| { calls.set(calls.get() + 1); !v }, work).unwrap();
    assert_eq!(calls.get(), 1 + 9 * PIXELS);
    assert_eq!(mapped.base(), new.base());
    assert!(mapped.iter().eq(new.iter()));
    let mut empty = Selection::new([EDGE; 2], 0);
    empty.row_mut(0, 0)[0] = 0;
    let full = inverted(&empty, Work::new(&ctx, 0)).unwrap();
    assert_eq!((full.base(), full.bytes()), (FULL, 0));
}
