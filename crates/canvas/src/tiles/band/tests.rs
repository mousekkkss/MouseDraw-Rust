use super::*;
use std::collections::{BTreeMap, BTreeSet};
use crate::tiles::{PIXELS, EDGE};

mod ordered;

thread_local! {
    static RESERVATIONS: std::cell::Cell<Option<(usize, usize)>> = const { std::cell::Cell::new(None) };
}

pub(super) fn reserve() -> Option<()> {
    let Some((n, fail)) = RESERVATIONS.get() else { return Some(()); };
    RESERVATIONS.set(Some((n + 1, fail)));
    (n != fail).then_some(())
}

fn attempts(fail: usize, edit: impl FnOnce()) -> usize {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) { RESERVATIONS.set(None); }
    }
    let _reset = Reset;
    RESERVATIONS.set(Some((0, fail)));
    edit();
    RESERVATIONS.get().unwrap().0
}

fn page(n: u16) -> Arc<Tile> {
    Arc::new(Tile::from_pixels(vec![[n; 4]; PIXELS]).unwrap())
}

fn wide() -> Tiles {
    let mut image = Tiles::default();
    for xy in [[2, 1], [6, 1], [4, 7], [19, 7]] {
        image.set(xy, Some(page(xy[0] as u16)));
    }
    image
}

fn row_slots(image: &Tiles, y: u32) -> &Arc<Vec<Slot>> {
    let Band::Shared(v) = image.0.get(&y).unwrap() else { panic!("expected multiple columns") };
    v
}

#[test]
fn detached_write_stages_the_entire_directory_and_only_one_row_before_publish() {
    let source = wide();
    let token = source.token();
    let ink = page(317);
    for (x, y, count) in [(2, 1, 2), (3, 1, 2), (9, 4, 1)] {
        let existed = source.tile([x, y]).is_some();
        let mut edit = source.clone();
        let new = || {
            assert!(!existed, "existing page must not be remade");
            Some(ink.clone())
        };
        for fail in 0..count {
            assert_eq!(attempts(fail, || assert!(edit.page_or_new(x, y, new).is_none())), fail + 1);
            assert!(edit.same(&source) && token.matches(&edit));
            assert!(Arc::ptr_eq(row_slots(&source, 1), row_slots(&edit, 1)));
        }
        if !existed {
            assert!(edit.page_or_new(x, y, || None).is_none());
            assert!(edit.same(&source) && token.matches(&edit));
        }
        let used = attempts(usize::MAX, || {
            let slot = edit.page_or_new(x, y, new).unwrap();
            if existed { *slot = ink.clone(); }
        });
        assert_eq!(used, count);
        assert!(token.matches(&source) && !token.matches(&edit));
        assert!(Arc::ptr_eq(edit.tile([x, y]).unwrap(), &ink));
        assert!(Arc::ptr_eq(row_slots(&source, 7), row_slots(&edit, 7)));
        assert_eq!(edit.len(), source.len() + usize::from(!existed));
        assert_eq!(source.pixel(2 * EDGE, EDGE), [2; 4]);
        assert_eq!(attempts(0, || {
            for _ in 0..32 {
                assert!(edit.page_or_new(x, y, || panic!("already present")).is_some());
            }
        }), 0);
    }
}

#[test]
fn a_private_root_with_a_shared_row_or_weak_token_detaches_only_after_success() {
    let old = wide();
    let mut edit = old.clone();
    edit.set([2, 9], Some(page(8)));
    let root = Arc::as_ptr(&edit.0);
    assert!(Arc::ptr_eq(row_slots(&edit, 1), row_slots(&old, 1)));
    let p = page(999);
    assert_eq!(attempts(0, || {
        assert!(edit.page_or_new(4, 1, || Some(p.clone())).is_none());
    }), 1);
    assert!(edit.page_or_new(4, 1, || None).is_none());
    assert_eq!(root, Arc::as_ptr(&edit.0));
    assert!(Arc::ptr_eq(row_slots(&edit, 1), row_slots(&old, 1)));
    assert_eq!(attempts(usize::MAX, || {
        edit.page_or_new(4, 1, || Some(p.clone())).unwrap();
    }), 1);
    assert_eq!(root, Arc::as_ptr(&edit.0));
    assert!(old.tile([4, 1]).is_none());
    let row_token = Arc::downgrade(row_slots(&edit, 1));
    assert_eq!(attempts(0, || assert!(edit.page_or_new(4, 1, || None).is_none())), 1);
    assert!(row_token.upgrade().is_some());
    edit.page_or_new(4, 1, || None).unwrap();
    assert!(row_token.upgrade().is_none());
    let token = edit.token();
    for fail in 0..2 {
        attempts(fail, || assert!(edit.page_or_new(4, 1, || None).is_none()));
        assert!(token.matches(&edit));
    }
    *edit.page_or_new(4, 1, || None).unwrap() = page(22);
    assert!(!token.matches(&edit));
    assert_eq!(edit.pixel(4 * EDGE, EDGE), [22; 4]);
}

#[test]
fn singleton_pair_and_private_growth_reject_without_exposing_a_fresh_page() {
    let mut image = Tiles::default();
    let p = page(120);
    let make = || Some(p.clone());
    for (x, expected) in [(9, 0), (1, 1), (4, 2)] {
        let before = Arc::strong_count(&p);
        assert_eq!(attempts(0, || assert!(image.page_or_new(x, 0, make).is_none())), 1);
        assert_eq!(Arc::strong_count(&p), before);
        assert!(image.tile([x, 0]).is_none());
        assert_eq!(image.len(), expected);
        assert_eq!(attempts(usize::MAX, || {
            image.page_or_new(x, 0, make).unwrap();
        }), 1);
    }
    assert_eq!(image.iter().map(|(k, _)| k[0]).collect::<Vec<_>>(), [1, 4, 9]);
}

#[test]
fn every_flat_conversion_reservation_is_atomic_including_the_destination_column() {
    let common = page(88);
    for shared in [false, true] {
        let mut image = Tiles::for_load(SMALL).unwrap();
        for y in 0..4 {
            for x in 0..8 { image.set([x, y], Some(common.clone())); }
        }
        let held = shared.then(|| image.clone());
        let root = Arc::as_ptr(&image.0);
        let make = || Some(common.clone());
        assert!(image.page_or_new(8, 2, || None).is_none());
        for fail in 0..5 {
            let used = attempts(fail, || assert!(image.page_or_new(8, 2, make).is_none()));
            assert_eq!(used, fail + 1);
            assert_eq!(root, Arc::as_ptr(&image.0));
            assert!(image.0.flat && image.within(8, 4));
            assert_eq!(image.len(), SMALL);
            assert_eq!(image.iter().filter(|(_, p)| Arc::ptr_eq(p, &common)).count(), SMALL);
        }
        assert_eq!(attempts(usize::MAX, || {
            image.page_or_new(8, 2, make).unwrap();
        }), 5);
        assert!(!image.0.flat && !image.within(8, 4));
        assert_eq!(image.len(), SMALL + 1);
        assert!(held.is_none_or(|old| old.0.flat && old.len() == SMALL));
    }
}

#[test]
fn singleton_promotions_preserve_tokens_and_snapshot_pages() {
    let mut t = Tiles::default();
    assert!(t.page_or_new(2, 4, || None).is_none());
    assert!(t.is_empty());
    let original = page(127);
    t.set([3, 4], Some(original.clone()));
    assert!(matches!(t.0.get(&4), Some(Band::One((3, _)))));
    assert!(t.page_or_new(7, 4, || None).is_none());
    assert!(matches!(t.0.get(&4), Some(Band::One((3, _)))));
    let token = t.token();
    let before = t.clone();
    t.row_mut(EDGE * 3, EDGE * 4, EDGE * 16)[0] = [7; 4];
    assert!(token.matches(&before));
    assert!(!token.matches(&t));
    let single = t.clone();
    t.row_mut(EDGE * 8, EDGE * 4, EDGE * 16)[0] = [8; 4];
    assert!(matches!(t.0.get(&4), Some(Band::Shared(_))));
    assert!(Arc::ptr_eq(single.tile([3, 4]).unwrap(), t.tile([3, 4]).unwrap()));
    let both = t.clone();
    t.set([4, 4], None);
    assert_eq!(t.len(), 2);
    t.set([3, 4], None);
    assert!(matches!(t.0.get(&4), Some(Band::One((8, _)))));
    t.set([3, 4], None);
    assert_eq!(t.len(), 1);
    t.set([8, 4], None);
    assert!(t.is_empty());
    assert!(Arc::ptr_eq(before.tile([3, 4]).unwrap(), &original));
    assert_eq!(before.pixel(EDGE * 3, EDGE * 4), [127; 4]);
    assert_eq!(single.pixel(EDGE * 3, EDGE * 4), [7; 4]);
    assert_eq!(both.pixel(EDGE * 8, EDGE * 4), [8; 4]);
    assert_eq!(both.len(), 2);
}

#[test]
fn mixed_rows_preserve_order_inclusive_exclusive_edges_and_missing_keys() {
    let values = [page(21), page(32), page(90)];
    let mut t = Tiles::default();
    let mut reference = BTreeMap::new();
    let mut seed = 9127u32;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed >> 16
    };
    for step in 0..2048 {
        let y = next() % 27;
        let x = next() % [1, 2, 4, 32][(y % 4) as usize];
        let n = next() % 5;
        let item = values.get(n as usize).cloned();
        if let Some(p) = &item { reference.insert((y, x), p.clone()); }
        else { reference.remove(&(y,x)); }
        t.set([x, y], item);
        if step % 11 != 0 { continue; }
        let listed: Vec<_> = reference.iter().map(|(&(y, x), p)| ([x, y], Arc::as_ptr(p))).collect();
        let key = |(c, p): ([u32; 2], &Arc<Tile>)| (c, Arc::as_ptr(p));
        assert_eq!(listed.len(), t.len());
        assert_eq!(listed, t.iter().map(key).collect::<Vec<_>>());
        let [a,b,c,d] = [next() % 7, next() % 23, next() % 32, next() % 27];
        assert_eq!(t.within(c,d), listed.iter().all(|([x,y],_)| *x < c && *y < d));
        let clipped = |one: bool| listed.iter().copied().filter(|([x,y],_)| {
            *x >= a && *y >= b && *x < c + u32::from(one) && *y < d + u32::from(one)
        }).collect::<Vec<_>>();
        assert_eq!(clipped(true), t.window([a,b], [c,d]).map(key).collect::<Vec<_>>());
        assert_eq!(clipped(false), t.iter_rect([a,b], [c,d]).map(key).collect::<Vec<_>>());
    }
}

#[test]
fn shifted_dense_runs_holes_and_max_column_use_the_same_ordered_bounds() {
    let first = u32::MAX - 511;
    let mut t = Tiles::default();
    let common = page(88);
    for i in 0..512 { t.set([first + ((i * 23) % 512), 8], Some(common.clone())); }
    let copy = t.clone();
    assert_eq!(t.window([first, 8], [u32::MAX, 8]).count(), 512);
    assert_eq!(t.iter_rect([first, 8], [u32::MAX, 9]).count(), 511);
    for x in (first..=u32::MAX).step_by(3) { t.set([x, 8], None); }
    for x in first..=u32::MAX {
        let want = (x - first) % 3 != 0;
        assert_eq!(t.tile([x, 8]).is_some(), want);
        assert_eq!(t.window([x, 8], [x, 8]).count(), usize::from(want));
        assert!(Arc::ptr_eq(copy.tile([x, 8]).unwrap(), &common));
    }
    assert_eq!(t.window([u32::MAX, 8], [u32::MAX, 8]).count(), 1);
    assert_eq!(t.iter_rect([u32::MAX, 8], [u32::MAX, 9]).count(), 0);
}

#[test]
fn window_limits_work_at_the_far_row_and_empty_intervals() {
    let mut t = Tiles::default();
    let common = page(773);
    for (x, y) in [(17, u32::MAX - 2), (1, u32::MAX), (2, u32::MAX), (0, 4)] {
        t.set([x, y], Some(common.clone()));
    }
    let snapshot = t.clone();
    let last = u32::MAX;
    assert_eq!(t.window([1, last], [2, last]).count(), 2);
    assert_eq!(t.window([2, last], [1, last]).count(), 0);
    assert_eq!(t.window([0, last], [20, last - 2]).count(), 0);
    assert_eq!(t.iter_rect([0, 0], [18, last]).count(), 2);
    for (key, _) in snapshot.iter() { t.set(key, None); }
    assert!(t.is_empty() && t.within(0, 0));
    assert_eq!(snapshot.len(), 4);
    assert!(!snapshot.within(18, last));
}

#[test]
fn loaded_singletons_keep_repeated_rows_holes_and_the_last_column_distinct() {
    let ends = u32::MAX;
    for keys in [
        [[1, 3], [8, 0], [1, 2], [3, 0]],
        [[17, ends - 2], [1, ends], [ends, ends], [0, 4]],
    ] {
        let mut flat = Tiles::for_load(keys.len()).unwrap();
        let mut regular = Tiles::default();
        for (i, key) in keys.into_iter().enumerate() {
            let value = page(i as u16 + 1);
            flat.set(key, Some(value.clone()));
            regular.set(key, Some(value));
        }
        assert!(flat.0.flat && !regular.0.flat);
        let id = |(k, p): ([u32; 2], &Arc<Tile>)| (k, Arc::as_ptr(p));
        assert!(flat.iter().map(id).eq(regular.iter().map(id)));
        for a in keys.into_iter().chain([[0, 1], [4, 0], [1, 4], [0, 0]]) {
            assert_eq!(flat.tile(a).map(Arc::as_ptr), regular.tile(a).map(Arc::as_ptr));
            assert_eq!(flat.within(a[0], a[1]), regular.within(a[0], a[1]));
            for b in keys.into_iter().chain([[0, 1], [4, 0], [1, 4], [ends, ends]]) {
                assert!(flat.window(a, b).map(id).eq(regular.window(a, b).map(id)));
                assert!(flat.iter_rect(a, b).map(id).eq(regular.iter_rect(a, b).map(id)));
            }
        }
        let old = flat.clone();
        for k in keys { flat.set(k, None); }
        assert!(flat.is_empty() && old.iter().map(id).eq(regular.iter().map(id)));
    }
}

#[test]
fn loaded_plane_bounds_follow_edits_shared_columns_and_the_last_removal() {
    let mut plane = Tiles::for_load(5).unwrap();
    let p = page(51);
    for xy in [[7, 5], [7, 3], [0, 3], [1, 6]] {
        plane.set(xy, Some(p.clone()));
    }
    let first = plane.clone();
    for xy in [[7, 5], [7, 5]] {
        plane.set(xy, None);
        assert!(!plane.within(7, 8));
        assert!(plane.tile([7, 3]).is_some());
    }
    plane.set([7, 3], None);
    assert!(plane.within(2, 7));
    assert!(!plane.within(1, 7));
    assert!(!plane.within(2, 6));
    assert!(first.tile([7, 5]).is_some() && !first.within(7, 7));
    assert!(plane.page_or_new(u32::MAX, 0, || None).is_none());
    assert!(plane.within(2, 7));
    plane.page_or_new(u32::MAX, 0, || Some(p.clone())).unwrap();
    assert!(Arc::ptr_eq(plane.tile([u32::MAX, 0]).unwrap(), &p));
    assert!(!plane.within(u32::MAX, 7));
    for xy in [[u32::MAX, 0], [1, 6], [0, 3]] { plane.set(xy, None); }
    assert!(plane.within(0, 0));
    plane.set([0, 0], Some(p));
    assert!(plane.within(1, 1) && !plane.within(0, 1));
}

#[test]
fn small_plane_edits_detach_only_the_written_page_and_grow_back_to_rows() {
    let mut t = Tiles::for_load(SMALL).unwrap();
    let common = page(1101);
    for x in (0..8).rev() {
        for y in (0..4).rev() {
            t.set([x, y], Some(common.clone()));
        }
    }
    assert_eq!(t.len(), SMALL);
    let before = t.clone();
    let token = t.token();
    let edit = [3, 1];
    t.ink_row(3 * EDGE, EDGE, 16 * EDGE, [0; 4]).unwrap()[0] = [1232; 4];
    assert!(!token.matches(&t) && token.matches(&before));
    assert!(t.0.flat);
    assert_eq!(before.pixel(3 * EDGE, EDGE), [1101; 4]);
    assert_eq!(t.pixel(3 * EDGE, EDGE), [1232; 4]);
    for (key, old) in before.iter() {
        assert_eq!(Arc::ptr_eq(t.tile(key).unwrap(), old), key != edit);
    }
    let dirty = BTreeSet::from([edit, [11, 0]]);
    assert!(t.quantize_compact([16 * EDGE; 2], &dirty));
    assert_eq!(t.pixel(3 * EDGE, EDGE), [1285; 4]);
    let root = Arc::get_mut(&mut t.0).unwrap();
    let row = root.get_mut(&2).unwrap();
    assert_eq!(row.unique_before(5).unwrap().map(|(&x, _)| x).collect::<Vec<_>>(), [0,1,2,3,4]);
    assert_eq!(root.get_mut(&2).unwrap().iter_mut().count(), 8);
    assert!(root.get_mut(&5).is_none());
    assert!(root.get_mut(&2).unwrap().unique_page(9).is_none());
    let mut inserted = t.clone();
    inserted.set([7, 11], Some(common.clone()));
    assert!(!inserted.0.flat);
    assert!(t.0.flat);
    t.page_or_new(7, 11, || Some(common)).unwrap();
    assert!(!t.0.flat);
    assert_eq!(t.len(), SMALL + 1);
    for (key, tile) in t.iter() {
        assert!(Arc::ptr_eq(tile, inserted.tile(key).unwrap()));
    }
    assert_eq!(before.len(), SMALL);
    assert!(before.tile([7, 11]).is_none());
}

#[test]
fn resuming_an_idle_pack_mid_row_never_pins_superseded_pages() {
    let mut source = Tiles::for_load(6).unwrap();
    let mut ids = Vec::new();
    for x in 0..6 {
        let p = page(4500 + x as u16);
        ids.push(Arc::downgrade(&p));
        source.set([x, 3], Some(p));
    }
    let (resume, packed, saved) = source.compact_portion([2, 3], || Ok(())).unwrap();
    let packed = packed.unwrap();
    assert!(resume.is_none() && saved > 0);
    for (key, p) in source.iter() {
        let compact = packed.tile(key).unwrap();
        assert_eq!(Arc::ptr_eq(p, compact), key[0] < 2);
        assert!(compact.matches_storage(&ids[key[0] as usize]));
        assert!(compact.same_pixels(p));
    }
    drop(source);
    for (i, weak) in ids.iter().enumerate() {
        assert_eq!(weak.upgrade().is_some(), i < 2);
    }
    assert_eq!(packed.pixel(5 * EDGE, 3 * EDGE), [4505; 4]);
}

#[test]
#[ignore = "isolated directory load, lookup and first edit on Linux"]
fn cold_directory_cost() {
    use std::{hint::black_box, time::Instant};
    let layout = std::env::var("MD_COLD_LAYOUT").unwrap();
    let grid: u32 = std::env::var("MD_COLD_GRID").unwrap().parse().unwrap();
    assert!(matches!(grid, 32 | 64 | 128));
    assert!(matches!(layout.as_str(), "rows" | "flat"));
    let flat = layout == "flat";
    let rss = || {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        status.lines().find_map(|s| s.strip_prefix("VmRSS:")).unwrap()
            .split_whitespace().next().unwrap().parse::<usize>().unwrap()
    };
    const N: usize = 512;
    // Use the sparse layered fixture's exact 20-coordinate stride. Only
    // the directory is measured, using a fixed pair of shared payloads.
    let keys: Vec<[[u32; 2]; 20]> = (0..N as u32).map(|z| {
        let mut ordered = std::array::from_fn(|i| {
            let k = (7 * z + 17 * i as u32) % (grid * grid);
            [k % grid, k / grid]
        });
        ordered.sort_unstable_by_key(|&[x, y]| [y, x]);
        ordered
    }).collect();
    let pages = [page(9), page(21)];
    let mut planes = Vec::with_capacity(N);
    let before = rss();
    let now = Instant::now();
    for positions in &keys {
        let mut plane = if flat { Tiles::for_load(positions.len()).unwrap() }
            else { Tiles::default() };
        for (i, &key) in positions.iter().enumerate() {
            plane.set(key, Some(pages[i % 2].clone()));
        }
        planes.push(plane);
    }
    let build = now.elapsed().as_nanos();
    let kib = rss().saturating_sub(before);
    // Exact live directory allocations only, excluding the two payloads
    // and test vectors. Both Arc<Directory> and its slots occupy a block.
    let mut blocks = 2 * N;
    for plane in &planes {
        assert_eq!(plane.len(), 20);
        assert_eq!(plane.0.flat, flat);
        blocks += 2 * plane.0.rows.iter().filter(|e| matches!(e.1, Band::Shared(_))).count();
    }
    let now = Instant::now();
    let mut hits = 0usize;
    for _ in 0..32 {
        for (plane, positions) in planes.iter().zip(&keys) {
            let plane = black_box(plane);
            for &[x, y] in positions {
                let hit = plane.tile([x, y]).unwrap();
                hits += 1 + usize::from(Arc::ptr_eq(hit, &pages[0]));
                hits += usize::from(plane.tile([x + grid, y]).is_some());
            }
        }
    }
    let lookup = now.elapsed().as_nanos();
    assert_eq!(hits, 32 * N * 30);
    let lo = [grid / 8, grid / 4];
    let hi = [grid * 3 / 4, grid / 2];
    let now = Instant::now();
    let mut visible = 0usize;
    for _ in 0..24 {
        for plane in &planes {
            for ([x, y], _) in black_box(plane).window(lo, hi) {
                visible += (y * grid + x + 1) as usize;
            }
        }
    }
    let scan = now.elapsed().as_nanos();
    let sum: usize = keys.iter().flatten().filter_map(|&[x, y]| {
        (lo[0] <= x && x <= hi[0] && lo[1] <= y && y <= hi[1])
            .then_some((y * grid + x + 1) as usize)
    }).sum();
    assert_eq!(visible, 24 * sum);
    let now = Instant::now();
    for i in 0..4096 {
        let plane = &planes[i % N];
        let key = keys[i % N][2 * (i % 10)];
        let mut next = plane.clone();
        next.set(key, Some(pages[1].clone()));
        assert!(Arc::ptr_eq(black_box(&next).tile(key).unwrap(), &pages[1]));
        assert!(Arc::ptr_eq(plane.tile(key).unwrap(), &pages[0]));
    }
    let edit = now.elapsed().as_nanos();
    eprintln!("cold_case layout={layout} grid={grid} blocks={blocks} kib={kib} build={build} lookup={lookup} scan={scan} edit={edit} check={hits}-{visible}");
}
