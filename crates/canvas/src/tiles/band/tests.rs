use super::*;
use std::collections::BTreeMap;
use crate::tiles::{PIXELS, EDGE};

fn page(n: u16) -> Arc<Tile> {
    Arc::new(Tile::from_pixels(vec![[n; 4]; PIXELS]).unwrap())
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
