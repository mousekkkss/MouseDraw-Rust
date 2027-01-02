use super::*;
use mousedraw_ink::CoatBlock;

fn publish(image: &mut Tiles, base: &Tiles, key: Coord) {
    let colors = (0..1024).map(|i| {
        let v = i as u16 + 17;
        [v, v * 3, !v, 38219]
    }).collect::<Vec<Color>>();
    let block = CoatBlock::new(colors.into_boxed_slice(), Some(vec![43671; 1024].into_boxed_slice()), 51377).unwrap();
    assert!(image.publish_coat(base, key, std::array::from_fn(|_| Some(block.clone()))));
}

fn snapshot(image: &Tiles, key: Coord) -> Vec<Color> {
    let mut out = vec![CLEAR; PIXELS];
    image.tile(key).unwrap().copy_pixels(&mut out);
    out
}

#[test]
fn ordered_intervals_skip_old_ink_and_complete_gaps_across_columns_and_short_bands() {
    let keys = [[64, 2], [65, 2], [70, 2], [64, 3]];
    let mut base = Tiles::default();
    let varying = (0..PIXELS).map(|i| {
        let v = (i % (3 * SIDE)) as u16;
        [v, !v, v.rotate_left(7), if v % 3 == 0 { 0 } else { 33119 }]
    }).collect();
    base.set(keys[0], Some(Arc::new(Tile::from_pixels(varying).unwrap().compact_rows().unwrap())));
    base.set(keys[2], Some(Arc::new(Tile::compact_samples(&vec![[117, 90, 301, 0]; PIXELS], true).unwrap())));
    let mut image = base.clone();
    for key in keys { publish(&mut image, &base, key); }
    let held = image.clone();
    let before = keys.map(|key| snapshot(&held, key));
    let mut expected = before.clone();
    let mut tail = CoatTail::default();
    assert_eq!(tail.slots.capacity(), 0);
    let mut table = None;
    for (k, left, y, n) in [
        (0, 7, 1, 36), (0, 53, 1, 31), (1, 0, 1, 128), (2, 39, 1, 89),
        (0, 0, 2, 128), (1, 32, 6, 44), (2, 0, 17, 1), (0, 6, 91, 91),
        (1, 31, 127, 97), (3, 100, 0, 14), (3, 31, 4, 39),
    ] {
        if k == 3 && y == 0 {
            tail.finish(&mut image);
            assert!(tail.slots.is_empty());
            for i in 0..3 { assert!(image.tile(keys[i]).unwrap().matches_pixels(&expected[i])); }
        }
        let x = keys[k][0] * EDGE + left;
        let y = keys[k][1] * EDGE + y;
        let row = tail.project(&mut image, &base, x, y, n).unwrap();
        assert_eq!(row.len(), n);
        for (i, pixel) in row.iter_mut().enumerate() {
            assert_eq!(*pixel, base.pixel(x + i as u32, y));
            let v = (offset(x, y) + i) as u16;
            *pixel = [v, !v, 4099, if i % 5 == 0 { 0 } else { 39817 }];
            expected[k][offset(x, y) + i] = *pixel;
        }
        if let Some(ptr) = table { assert_eq!(tail.slots.as_ptr(), ptr); }
        else {
            table = Some(tail.slots.as_ptr());
            // Future old pixels are deliberately absent until the gap
            // is reached; no eager decode or throwaway full-tile copy.
            assert_ne!(before[0][PIXELS - 1], CLEAR);
            assert_eq!(image.tile(keys[0]).unwrap().pixel(PIXELS - 1), CLEAR);
        }
    }
    tail.finish(&mut image);
    tail.finish(&mut image);
    for (i, key) in keys.into_iter().enumerate() {
        assert!(image.tile(key).unwrap().matches_pixels(&expected[i]));
        assert!(held.tile(key).unwrap().matches_pixels(&before[i]));
        assert!(held.tile(key).unwrap().has_coat());
    }
}

#[test]
fn rejected_table_or_raw_reservation_keeps_original_identity_and_fallback_available() {
    let key = [0, 0];
    let base = Tiles::default();
    let mut old = base.clone();
    publish(&mut old, &base, key);
    let expected = snapshot(&old, key);
    for fail in [0, 1] {
        let mut image = old.clone();
        let mut tail = CoatTail::default();
        let token = image.token();
        Tile::with_fragmented_ink(fail, || {
            assert!(tail.project(&mut image, &base, 17, 31, 18).is_none());
            tail.finish(&mut image);
        });
        assert!(token.matches(&image));
        assert!(Arc::ptr_eq(image.tile(key).unwrap(), old.tile(key).unwrap()));
        assert!(image.tile(key).unwrap().matches_pixels(&expected));
        Tile::with_fragmented_ink(usize::MAX, || {
            image.transient_row(17, 31, EDGE, CLEAR, true).unwrap()[0] = [817; 4];
        });
        assert!(image.tile(key).unwrap().has_ink_strips());
        assert_eq!(image.pixel(17, 31), [817; 4]);
        assert!(old.tile(key).unwrap().matches_pixels(&expected));
    }
    let mut tail = CoatTail::default();
    let mut expanded = old.clone();
    assert_eq!(expanded.tile(key).unwrap().pixels(), expected.as_slice());
    assert!(tail.project(&mut expanded, &base, 4, 6, 15).is_none());
    assert!(tail.project(&mut expanded, &base, EDGE, 6, 15).is_none());
    assert_eq!(tail.slots.capacity(), 0);
}

#[test]
fn refused_page_row_or_root_owner_cannot_publish_a_partial_colour_tail() {
    let base = Tiles::default();
    let mut old = base.clone();
    let key = [0, 0];
    publish(&mut old, &base, key);
    publish(&mut old, &base, [1, 0]);
    let expected = snapshot(&old, key);
    let expected_next = snapshot(&old, [1, 0]);
    // The original frame forces a page replacement, band COW and
    // directory COW. Deny each last small allocation independently.
    for after in 0..3 {
        let mut image = old.clone();
        let token = image.token();
        let mut tail = CoatTail::default();
        DENY_INK_OWNER.set(Some(after));
        assert!(tail.project(&mut image, &base, 17, 31, 18).is_none());
        assert_eq!(DENY_INK_OWNER.replace(None), None, "owner {after}");
        tail.finish(&mut image);
        assert!(token.matches(&image));
        assert!(Arc::ptr_eq(image.tile(key).unwrap(), old.tile(key).unwrap()));
        assert_eq!(snapshot(&image, key), expected);
        let span = tail.project(&mut image, &base, 17, 31, 18).unwrap();
        span.fill([711, 401, 19, 0]);
        tail.finish(&mut image);
        let mut next = expected.clone();
        let start = offset(17, 31);
        next[start..start + 18].fill([711, 401, 19, 0]);
        assert_eq!(snapshot(&image, key), next);
        assert_eq!(snapshot(&image, [1, 0]), expected_next);
        assert_eq!(snapshot(&old, key), expected);
        assert!(!token.matches(&image));
    }
}

#[test]
fn held_preview_can_promote_while_later_rows_and_finish_cannot_allocate() {
    let key = [0, 0];
    let base = Tiles::default();
    let mut image = base.clone();
    publish(&mut image, &base, key);
    let held = image.clone();
    let old = snapshot(&held, key);
    let mut expected = old.clone();
    let mut tail = CoatTail::default();
    tail.project(&mut image, &base, 1, 0, 1).unwrap()[0] = [119; 4];
    expected[1] = [119; 4];
    std::thread::scope(|scope| {
        scope.spawn(|| assert_eq!(held.tile(key).unwrap().pixels(), old.as_slice()));
        Tile::with_fragmented_ink(0, || {
            for y in (3..111).step_by(3) {
                let row = tail.project(&mut image, &base, 17, y, 71).unwrap();
                assert!(row.iter().all(|c| *c == CLEAR));
                row.fill([y as u16; 4]);
                expected[offset(17, y)..][..71].copy_from_slice(row);
            }
            tail.finish(&mut image);
        });
    });
    assert!(image.tile(key).unwrap().matches_pixels(&expected));
    assert!(held.tile(key).unwrap().matches_pixels(&old));
}
