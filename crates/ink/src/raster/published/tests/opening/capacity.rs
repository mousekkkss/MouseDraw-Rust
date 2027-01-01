use super::*;
use crate::raster::DENY_PAGE_GROWTH;

// Keep the same immutable RGBA16 and pressure planes behind every key.
// This exercises a realistically sized directory without a large bitmap.
fn full(request: usize, tracked: bool) -> (Raster, Frozen) {
    let mut r = Raster::default();
    if tracked { r.track_memory(); }
    let mut page = populated();
    let held = page.freeze(&r.memory, CAP).unwrap();
    r.pages.reserve(request);
    let cap = r.pages.capacity();
    for x in 0..cap {
        r.pages.insert((x as u32, 0), page.clone());
    }
    assert_eq!((r.pages.len(), r.pages.capacity()), (cap, cap));
    (r, held)
}

fn deny_growth(exercise: impl FnOnce()) {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) { DENY_PAGE_GROWTH.set(false); }
    }
    let _reset = Reset;
    assert!(!DENY_PAGE_GROWTH.replace(true));
    exercise();
}

#[test]
fn full_table_hits_thaw_once_without_growing_and_new_keys_still_grow() {
    for request in [1, 4096] {
        // Control: reserving a slot before the lookup, as in the previous writer.
        let (mut control, _) = full(request, true);
        let cap = control.pages.capacity();
        assert!(control.memory.room(control.pages.bucket_mut(KEY)));
        let reserved = control.pages.capacity();
        assert!(reserved > cap);
        drop(control);

        for tracked in [false, true] {
            let (mut r, held) = full(request, tracked);
            assert_eq!(r.pages.capacity(), cap);
            let count = copies(0, || {
                let page = Page::prepare(&mut r.pages, KEY, &r.memory, true, true, None).unwrap();
                assert_eq!(page.pigment[3], sample(3).0);
                page.pigment[3] = NEW;
                for _ in 0..SIDE {
                    let hit = Page::prepare(&mut r.pages, KEY, &r.memory, true, true, None).unwrap();
                    assert_eq!(hit.pigment[3], NEW);
                    assert_eq!(hit.peaks.as_ref().unwrap()[3], sample(3).1);
                }
            });
            assert_eq!(count, [1, 0]);
            assert_eq!((r.pages.len(), r.pages.capacity()), (cap, cap));
            eprintln!("page_hits tracked={tracked} previous={reserved} current={cap}");
            let next = (cap as u32, 0);
            assert!(Page::prepare(&mut r.pages, next, &r.memory, true, true, None).is_some());
            assert_eq!(r.pages.len(), cap + 1);
            assert!(r.pages.capacity() > cap);
            assert_eq!(r.pages[&KEY].pigment[3], NEW);
            assert!(!r.memory.refused());
            verify(&held, sample);
        }
    }
}

#[test]
fn full_table_refusals_keep_the_original_and_remain_sticky() {
    for fail_copy in [false, true] {
        let (mut r, held) = full(3, true);
        let cap = r.pages.capacity();
        let target = if fail_copy { KEY } else { (cap as u32, 0) };
        deny_growth(|| {
            let count = copies(1, || {
                assert!(Page::prepare(&mut r.pages, target, &r.memory, true, true, None).is_none());
            });
            assert_eq!(count, [usize::from(fail_copy), 0]);
            // A thaw failure must not even try to grow the table.
            assert_eq!(DENY_PAGE_GROWTH.get(), fail_copy);
            assert!(r.memory.refused());
            assert!(Page::prepare(&mut r.pages, KEY, &r.memory, true, true, None).is_none());
        });
        assert_eq!((r.pages.len(), r.pages.capacity()), (cap, cap));
        let Some(Stored::Pixels(old)) = &r.pages[&KEY].frozen else { panic!("lost frame") };
        assert!(Arc::ptr_eq(&old.0, &held.0));
        verify(&held, sample);
    }
}

#[test]
fn deferred_hits_match_only_the_same_stamp_and_expand_without_growing() {
    let (_, sheet) = start(material(), down());
    let (_, other) = start(material(), down());
    let block = sheet.table.iter().flatten().next().unwrap();
    let second = other.table.iter().flatten().next().unwrap();
    let DisplayBlock::First { opening, key, .. } = &block.0 else { unreachable!() };
    let DisplayBlock::First { opening: different, .. } = &second.0 else { unreachable!() };
    let at = (u32::from(key[0]), u32::from(key[1]));
    let mut r = Raster::default();
    r.track_memory();
    assert!(r.defer_new(at, opening));
    let expected = r.pages[&at].frozen.as_ref().unwrap().expand(&r.memory).unwrap();
    r.pages.reserve(2);
    let cap = r.pages.capacity();
    for x in 1..cap {
        r.pages.insert((x as u32, 100), populated());
    }
    assert_eq!(r.pages.len(), cap);
    deny_growth(|| {
        assert!(r.defer_new(at, opening));
        assert!(!r.defer_new(at, different));
        assert!(!r.defer_new((1, 100), opening));
        let page = Page::prepare(&mut r.pages, at, &r.memory, true, true, None).unwrap();
        assert_eq!(page.channels(), expected.channels());
        assert!(!r.defer_new(at, opening));
        assert!(DENY_PAGE_GROWTH.get());
        assert!(!r.memory.refused());
        assert_eq!(r.pages.capacity(), cap);
        // A failed first assignment stops normal painting of that key.
        assert!(r.defer_new((90, 90), opening));
        assert!(!DENY_PAGE_GROWTH.get());
        assert!(r.memory.refused());
        assert!(!r.pages.contains_key(&(90, 90)));
        assert!(r.defer_new(at, different));
        assert!(Page::prepare(&mut r.pages, at, &r.memory, true, true, None).is_none());
        assert_eq!(r.pages[&at].channels(), expected.channels());
        assert_eq!((r.pages.len(), r.pages.capacity()), (cap, cap));
    });
}
