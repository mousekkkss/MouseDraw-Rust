use super::*;
use super::pressure::{extend, implicit, raster, stamp};
use crate::{Dab, color::unit};

fn deny(slot: usize, work: impl FnOnce()) {
    struct Reset;
    impl Drop for Reset { fn drop(&mut self) { DENY_HEADER.set(None); } }
    let _reset = Reset;
    DENY_HEADER.set(Some(slot));
    work();
    assert!(DENY_HEADER.get().is_none(), "missing allocation {slot}");
}

fn center() -> Dab {
    Dab { x: 62.25, y: 61.25, ceiling: 0.51, ..stamp() }
}

#[test]
fn recover_a_failed_header_only_from_the_exact_first_or_second_impression() {
    let brush = material();
    let down = center();
    let motion = Dab { x: 82., y: 52., angle: 0.52, ceiling: 0.86, flow: 0.74, ..down };
    for (on_move, slot) in [(false, 0), (false, 1), (false, 31), (true, 0), (true, 15)] {
        let mut reference = raster();
        let mut restricted = raster();
        let mut expected = Sheet::new();
        let mut actual = Sheet::new();
        reference.coated_packet(&mut expected, &brush, INK, 157, &[down], false);
        if on_move {
            restricted.coated_packet(&mut actual, &brush, INK, 157, &[down], false);
            reference.coated_packet(&mut expected, &brush, INK, 157, &[motion], false);
            deny(slot, || extend(&mut restricted, &mut actual, motion));
        } else {
            deny(slot, || restricted.coated_packet(&mut actual, &brush, INK, 157, &[down], false));
        }
        assert!(!restricted.memory.refused());
        assert_eq!(restricted.pages.len(), 16);
        assert!(restricted.pages.values().all(implicit));
        assert!(actual.pixels == expected.pixels);
        for (key, page) in restricted.pages.iter() {
            let mut thawed = page.snapshot().unwrap();
            thawed.thaw(&restricted.memory).unwrap();
            assert!(thawed.channels() == reference.pages[key].channels());
        }
        let table = actual.table.clone();
        let old = expected.pixels.clone();
        if !on_move {
            extend(&mut restricted, &mut actual, motion);
            reference.coated_packet(&mut expected, &brush, INK, 157, &[motion], false);
            assert!(actual.pixels == expected.pixels);
        }
        let lift = Dab { x: 107.125, y: 82., flow: 0.03, angle: 1.4, ..down };
        for (r, sheet) in [(&mut reference, &mut expected), (&mut restricted, &mut actual)] {
            r.coated_packet(sheet, &brush, INK, 157, &[lift], true);
            assert!(!r.memory.refused());
        }
        assert!(actual.pixels == expected.pixels);
        drop(restricted);
        assert!(render(&actual.original, &table) == old);
    }
}

#[test]
fn never_publish_a_partial_tile_or_guess_at_missing_registers() {
    let brush = material();
    let down = center();
    let mut r = raster();
    r.opening_replay = false;
    let mut sheet = Sheet::new();
    deny(0, || r.coated_packet(&mut sheet, &brush, INK, 157, &[down], false));
    assert!(r.memory.refused() && sheet.table.iter().all(Option::is_none));
    assert!(sheet.original == sheet.pixels);
    let cap = mul(unit(brush.opacity), INK[3]);
    for wrong_cap in [true, false] {
        let mut r = raster();
        let mut sheet = Sheet::new();
        r.coated_packet(&mut sheet, &brush, INK, 157, &[down], false);
        let old = sheet.pixels.clone();
        let opening = r.opening_live.clone().unwrap();
        let page = r.pages.get_mut(&KEY).unwrap();
        page.thaw(&r.memory).unwrap();
        if !wrong_cap { page.pigment[0][0] ^= 1; }
        let opacity = if wrong_cap { cap ^ 1 } else { cap };
        deny(0, || assert!(!r.guarded_publish(&mut sheet, 0, 0, opacity, Some(&opening), None)));
        assert!(render(&sheet.original, &sheet.table) == old);
    }
    let mut r = raster();
    Page::prepare(&mut r.pages, KEY, &r.memory, true, true, Some(INK)).unwrap();
    deny(1, || assert!(!r.guarded_publish(&mut sheet, 0, 0, cap, None, None)));
    assert!(sheet.table.iter().all(Option::is_none));
    assert!(r.guarded_publish(&mut sheet, 0, 0, cap, None, None));
    assert!(sheet.table[0].is_some());
}
