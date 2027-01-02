//! Sparse A16 edits. Compare every stored word, including clipped page
//! padding. A distinct but equal input page is valid, as is a COW alias.
use super::*;
use mousedraw_canvas::SelectionPage;
use std::sync::{Arc, atomic::AtomicBool};

#[cfg(target_os = "linux")]
mod cost;

const OPS: [Mode; 4] = [Mode::Replace, Mode::Add, Mode::Subtract, Mode::Intersect];

fn scalar(op: Mode, a: u16, b: u16) -> u16 {
    let product = |x: u16, y: u16| ((u64::from(x) * u64::from(y) + 32767) / 65535) as u16;
    match op {
        Mode::Replace => b,
        Mode::Add => !product(!a, !b),
        Mode::Subtract => product(a, !b),
        Mode::Intersect => product(a, b),
    }
}

fn check(a: &Selection, b: &Selection, op: Mode, out: &Selection) {
    assert_eq!(a.size(), b.size());
    assert_eq!(a.size(), out.size());
    let base = scalar(op, a.base(), b.base());
    assert_eq!(out.base(), base);
    let [cols, rows] = out.size().map(|v| v.div_ceil(EDGE));
    let mut stored = 0;
    for x in 0..cols {
        for y in 0..rows {
            let key = [x, y];
            let (left, right, actual) = (a.page(key), b.page(key), out.page(key));
            if left.is_none() && right.is_none() {
                assert!(actual.is_none());
                continue;
            }
            let mut changed = false;
            for i in 0..PIXELS {
                let value = scalar(op, left.map_or(a.base(), |p| p[i]), right.map_or(b.base(), |p| p[i]));
                changed |= value != base;
                assert_eq!(actual.map_or(base, |p| p[i]), value, "{op:?} at {key:?}, word {i}");
            }
            let present = if op == Mode::Replace { right.is_some() } else { changed };
            assert_eq!(actual.is_some(), present, "{op:?} at {key:?}");
            stored += usize::from(present);
        }
    }
    assert_eq!(out.bytes(), stored * PAGE_BYTES);
}

fn patterned(base: u16, right: bool) -> Selection {
    let samples = [0, 1, 255, 256, 257, 19_121, 32_768, 65_534, FULL];
    let make = || {
        let words = (0..PIXELS).map(|i| samples[(i + usize::from(right)) % samples.len()]).collect();
        Arc::new(SelectionPage::new(words).unwrap())
    };
    let mut mask = Selection::new([2 * EDGE + 7, EDGE + 3], base);
    let x = if right { 2 } else { 0 };
    let page = make();
    mask.set_shared_page([x, 0], Arc::clone(&page)).unwrap();
    mask.set_shared_page([x, 1], if right { make() } else { page }).unwrap();
    mask.set_shared_page([1, 0], make()).unwrap();
    // A touched but unchanged page must disappear on arithmetic output.
    mask.row_mut(EDGE, EDGE)[0] = base;
    mask
}

#[test]
fn full_zero_and_partial_defaults_match_scalar_on_each_side_of_clipped_pages() {
    let ctx = Context::standalone();
    for left in [0, 1901, FULL] {
        let a = patterned(left, false);
        for right in [0, 33_817, FULL] {
            let b = patterned(right, true);
            for op in OPS {
                let result = combine(Some(&a), &b, op, Work::new(&ctx, 6 * PAGE_BYTES)).unwrap();
                check(&a, &b, op, &result);
                let bytes = result.bytes();
                assert!(combine(Some(&a), &b, op, Work::new(&ctx, bytes)).is_ok());
                if bytes > 0 && op != Mode::Replace {
                    assert!(matches!(combine(Some(&a), &b, op, Work::new(&ctx, bytes - 1)),
                        Err(e) if e == LIMITED));
                }
            }
        }
    }
}

#[test]
fn implicit_background_and_explicit_default_pages_can_need_zero_budget() {
    let ctx = Context::standalone();
    for fill in [0, 129, FULL] {
        let mut a = Selection::new([EDGE * 2, EDGE], fill);
        a.row_mut(0, 0)[0] = fill;
        for other in [0, 2301, FULL] {
            let mut b = Selection::new(a.size(), other);
            b.row_mut(EDGE, 0)[0] = other;
            for op in [Mode::Add, Mode::Subtract, Mode::Intersect] {
                let out = combine(Some(&a), &b, op, Work::new(&ctx, 0)).unwrap();
                check(&a, &b, op, &out);
                assert_eq!(out.bytes(), 0);
            }
        }
    }
}

#[test]
fn cancellation_refusal_and_subsequent_edits_preserve_both_inputs_and_aliases() {
    let ctx = Context::standalone();
    let stopped = Context::from_stop(Arc::new(AtomicBool::new(true)));
    let a = patterned(0, false);
    let b = patterned(0, true);
    let left = a.token();
    let right = b.token();
    for op in OPS {
        assert!(matches!(combine(Some(&a), &b, op, Work::new(&stopped, 0)), Err(e) if e != LIMITED));
    }
    assert!(matches!(combine(Some(&a), &b, Mode::Add, Work::new(&ctx, 4 * PAGE_BYTES)),
        Err(e) if e == LIMITED));
    let mut result = combine(Some(&a), &b, Mode::Add, Work::new(&ctx, 5 * PAGE_BYTES)).unwrap();
    check(&a, &b, Mode::Add, &result);
    let old = result.clone();
    for x in [0, 2 * EDGE] {
        result.row_mut(x, 0)[0] ^= 1;
        assert_eq!(old.value(x, 0) ^ 1, result.value(x, 0));
        assert_eq!(old.value(x, EDGE), result.value(x, EDGE));
    }
    assert!(left.matches(&a) && right.matches(&b));
    check(&a, &b, Mode::Add, &old);
}
