use super::*;
use crate::spool::{Codec, Identity, Resident};
use std::{cell::Cell, sync::{Mutex, Weak}};

thread_local! {
    static REFUSE: Cell<Option<usize>> = const { Cell::new(None) };
}

pub(super) fn fail() -> bool {
    REFUSE.with(|r| match r.get() {
        None => false,
        Some(0) => { r.set(None); true }
        Some(n) => { r.set(Some(n - 1)); false }
    })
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
            REFUSE.with(|r| r.set(Some(stop)));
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
    REFUSE.with(|r| r.set(Some(0)));
    assert!(matches!(spool.store(&[page(7)], &ctx), Err(s) if s == NO_MEMORY));
    assert_eq!(spool.used_bytes(), used);
    assert_eq!(old.restore(&ctx).unwrap()[0].pixel(0, 0), [5,9,41,0]);
    let next = spool.store(&[page(7)], &ctx).unwrap();
    assert_eq!(next.restore(&ctx).unwrap()[0].pixel(0, 0), [7,9,41,0]);
    drop((old, next));
    assert_eq!(spool.used_bytes(), 0);
}
