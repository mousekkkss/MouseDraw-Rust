use super::*;
use crate::{Coord, Depth, Document, Editor};

type Input = (Coord, usize);
const MIXED: &[usize] = &[1, 13, 1, 1, 9, 2, 1, 14, 1];

fn layout(widths: &[usize]) -> Vec<Input> {
    let mut entries = Vec::new();
    for (row, &width) in widths.iter().enumerate() {
        for col in 0..width {
            entries.push(([3 * col as u32 + 1, 2 * row as u32 + 1], entries.len()));
        }
    }
    entries
}

fn load(entries: &[Input], pages: &[Arc<Tile>]) -> Tiles {
    Tiles::try_load_pages(entries, |&i| Ok::<_, ()>(pages[i % pages.len()].clone()))
        .unwrap().unwrap()
}

fn original(entries: &[Input], pages: &[Arc<Tile>]) -> Tiles {
    let mut plane = Tiles::for_load(entries.len()).unwrap();
    for &(key, i) in entries { plane.set(key, Some(pages[i % pages.len()].clone())); }
    plane
}

fn same_directory(a: &Tiles, b: &Tiles) {
    assert_eq!(a.0.flat, b.0.flat);
    assert_eq!(a.0.rows.len(), b.0.rows.len());
    let identity = |(k, page): (Coord, &Arc<Tile>)| (k, Arc::as_ptr(page));
    assert!(a.iter().map(identity).eq(b.iter().map(identity)));
    for &(key, _) in &layout(MIXED) {
        assert_eq!(a.within(key[0], key[1]), b.within(key[0], key[1]));
        assert!(a.window([2, 3], key).map(identity).eq(b.window([2, 3], key).map(identity)));
    }
}

#[test]
fn ordered_preflight_reserves_before_reading_and_unwinds_on_every_error() {
    let entries = layout(MIXED);
    let common = page(1731);
    for n in [0, 1, SMALL, SMALL + 1, entries.len()] {
        let input = &entries[..n];
        let reserves = if n <= SMALL { usize::from(n != 0) } else {
            1 + input.chunk_by(|a, b| a.0[1] == b.0[1]).filter(|g| g.len() > 1).count()
        };
        for fail in 0..reserves {
            let used = attempts(fail, || {
                let result = Tiles::try_load_pages(input, |_| -> Result<Arc<Tile>, ()> {
                    panic!("decoded before the complete directory was available");
                });
                assert!(matches!(result, Ok(None)));
            });
            assert_eq!(used, fail + 1);
        }
        assert_eq!(attempts(usize::MAX, || {
            let plane = load(input, std::slice::from_ref(&common));
            assert_eq!(plane.len(), n);
            assert_eq!(plane.0.flat, n != 0 && n <= SMALL);
        }), reserves);
        assert_eq!(Arc::strong_count(&common), 1);
        for fail in 0..n {
            let mut next = 0;
            let result = Tiles::try_load_pages(input, |&i| {
                assert_eq!(next, i);
                next += 1;
                if i == fail { Err(i) } else { Ok(common.clone()) }
            });
            assert!(matches!(result, Err(i) if i == fail));
            assert_eq!(next, fail + 1);
            assert_eq!(Arc::strong_count(&common), 1);
        }
    }
}

#[test]
fn mixed_singletons_gaps_and_unsorted_duplicates_keep_the_original_order_and_aliases() {
    let pages = [page(3), page(3111)];
    let sorted = layout(MIXED);
    for n in [0, 1, SMALL, SMALL + 1, sorted.len()] {
        let mut entries = sorted[..n].to_vec();
        same_directory(&load(&entries, &pages), &original(&entries, &pages));
        if n < 3 { continue; }
        entries.swap(0, 2);
        entries.push((entries[0].0, 1));
        let mut order = Vec::new();
        let plane = Tiles::try_load_pages(&entries, |&i| {
            order.push(i);
            Ok::<_, ()>(pages[i % 2].clone())
        }).unwrap().unwrap();
        assert!(order.into_iter().eq(entries.iter().map(|e| e.1)));
        assert!(Arc::ptr_eq(plane.tile(entries[0].0).unwrap(), &pages[1]));
        same_directory(&plane, &original(&entries, &pages));
    }
}

#[test]
fn a_restored_plane_detaches_one_row_and_survives_park_undo_and_redo() {
    let entries = layout(MIXED);
    let pages = [page(517), page(36001)];
    let old = load(&entries, &pages);
    let token = old.token();
    let mut doc = Document::new(64 * EDGE, 24 * EDGE, Depth::Sixteen).unwrap();
    doc.active_mut().pixels = old.clone();
    let mut editor = Editor::new(doc);
    let key = [4, 3];
    let (x, y) = (key[0] * EDGE, key[1] * EDGE);
    let mut edited = old.clone();
    let pixel = [1, 65533, 231, 0];
    edited.row_mut(x, y, 64 * EDGE)[0] = pixel;
    assert!(token.matches(&old) && !token.matches(&edited));
    assert!(!Arc::ptr_eq(row_slots(&old, 3), row_slots(&edited, 3)));
    assert!(Arc::ptr_eq(row_slots(&old, 9), row_slots(&edited, 9)));
    editor.edit_plane("test", edited, BTreeSet::from([key])).unwrap();
    let (id, mut archived) = editor.cold_candidate(0).unwrap();
    assert!(editor.park(id));
    assert_eq!(editor.waiting_for(false), Some(id));
    archived.active_mut().pixels = load(&entries, &pages);
    assert!(editor.resume_history(false, id, archived).unwrap());
    same_directory(editor.doc().current_plane(), &old);
    for _ in 0..2 {
        assert!(editor.redo());
        assert_eq!(editor.doc().current_plane().pixel(x, y), pixel);
        assert!(editor.undo());
        same_directory(editor.doc().current_plane(), &old);
    }
}

// The old incremental insertions are infallible. Count capacity changes
// outside the timed loop, irrespective of whether realloc moved the bytes.
fn incremental_growths(entries: &[Input], page: &Arc<Tile>) -> usize {
    let mut plane = Tiles::for_load(entries.len()).unwrap();
    let mut changes = usize::from(plane.0.rows.capacity() != 0);
    let capacity = |plane: &Tiles, y: u32| {
        if plane.0.flat { return 0; }
        match plane.0.get(&y) {
            Some(Band::Shared(slots)) => slots.capacity(),
            _ => 0,
        }
    };
    for &(key, _) in entries {
        let root = plane.0.rows.capacity();
        let width = capacity(&plane, key[1]);
        plane.set(key, Some(page.clone()));
        changes += usize::from(plane.0.rows.capacity() != root);
        changes += usize::from(capacity(&plane, key[1]) != width);
    }
    changes
}

// Count the retained capacity and Arc headers, excluding shared pixels.
fn footprint(plane: &Tiles) -> (usize, usize) {
    let counters = 2 * size_of::<usize>();
    let mut arcs = 1;
    let mut bytes = size_of::<Directory>() + counters + plane.0.rows.capacity() * size_of::<Entry>();
    for (_, band) in &plane.0.rows {
        if let Band::Shared(slots) = band {
            arcs += 1;
            bytes += size_of::<Vec<Slot>>() + counters + slots.capacity() * size_of::<Slot>();
        }
    }
    (bytes, arcs)
}

#[test]
#[ignore = "paired directory-only comparison with identical decoded page handles"]
fn ordered_load_cost() {
    use std::{hint::black_box, time::Instant};
    let pages = [page(319), page(47711)];
    for (case, widths) in [
        ("flat", &[20][..]), ("singletons", &[1; 96][..]), ("mixed", MIXED),
        ("stroke", &[16; 10][..]), ("uneven", &[17; 12][..]), ("full", &[64; 64][..]),
    ] {
        let input = layout(widths);
        let old = original(&input, &pages);
        let mut new = None;
        let reserves = attempts(usize::MAX, || new = Some(load(&input, &pages)));
        let new = new.unwrap();
        same_directory(&old, &new);
        let growths = incremental_growths(&input, &pages[0]);
        let (old_bytes, arcs) = footprint(&old);
        let (new_bytes, new_arcs) = footprint(&new);
        assert_eq!(arcs, new_arcs);
        assert!(reserves <= growths && new_bytes <= old_bytes);
        let repeats = (8192 / input.len()).max(1);
        let mut times = [[0; 9]; 2];
        for round in 0..10 {
            for arm in [round % 2, 1 - round % 2] {
                let begin = Instant::now();
                for _ in 0..repeats {
                    let entries = black_box(input.as_slice());
                    let result = if arm == 0 { original(entries, &pages) } else { load(entries, &pages) };
                    drop(black_box(result));
                }
                if round != 0 {
                    times[arm][round - 1] = begin.elapsed().as_nanos() / repeats as u128;
                }
            }
        }
        for values in &mut times { values.sort_unstable(); }
        eprintln!("ordered_load case={case} pages={} arcs={arcs} old_vec={growths} new_vec={reserves} old_bytes={old_bytes} new_bytes={new_bytes} old_ns={} new_ns={}",
            input.len(), times[0][4], times[1][4]);
    }
}
