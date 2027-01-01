use super::*;
use std::cell::Cell;

thread_local! {
    static DROPS: Cell<usize> = const { Cell::new(0) };
}

impl Drop for Views {
    fn drop(&mut self) {
        let _ = DROPS.try_with(|n| n.set(n.get() + 1));
    }
}

fn gradient(id: u16) -> Vec<Color> {
    (0..PIXELS).map(|i| {
        let x = i % SIDE;
        let y = (i / SIDE) % 16;
        [id.wrapping_add(y as u16), (65521 + x * 719 + y * 6371) as u16,
            (x * 43 + y * 59) as u16, if x < 5 { 0 } else { (x * 131 + y * 19) as u16 }]
    }).collect()
}

#[test]
fn separate_groups_charge_all_reserved_slots_once_and_never_change_restore_cost() {
    let mut batch = ColdBatch::default();
    assert!(batch.compact(&[CLEAR], true).is_none());
    let (ordinary, cost) = batch.compact(&gradient(123), false).unwrap();
    assert!(matches!(ordinary.storage(), Some(Storage::Rows(_))));
    assert_eq!(ordinary.buffer_bytes(), cost);
    let mut loaded = Vec::new();
    let mut charge = 0;
    for i in 0..=SOLIDS {
        let solid = vec![[i as u16, 92, 7, 0]; PIXELS];
        let (page, bytes) = batch.compact(&solid, true).unwrap();
        assert_eq!(bytes != 0, i % SOLIDS == 0);
        assert!(bytes < 4096 - 64);
        assert_eq!(page.restore_payload_bytes(), size_of::<Solid>());
        assert_eq!(page.packed_solid(), Some(solid[0]));
        assert!(!page.is_empty());
        charge += bytes;
        loaded.push(page);
        if i <= RAMPS {
            let (page, bytes) = batch.compact(&gradient(i as u16), true).unwrap();
            assert_eq!(bytes != 0, i % RAMPS == 0);
            assert!(bytes < 4096 - 64);
            assert_eq!(page.restore_payload_bytes(), size_of::<Ramp>());
            charge += bytes;
            loaded.push(page);
        }
    }
    let resident: usize = loaded.iter().map(Tile::buffer_bytes).sum();
    assert!((charge..charge + loaded.len()).contains(&resident));
    let first = loaded.remove(0);
    let share = first.buffer_bytes();
    drop(loaded);
    assert!(first.buffer_bytes() > share);
    assert_eq!(first.restore_payload_bytes(), size_of::<Solid>());
    drop(first);
    let (next, bytes) = batch.compact(&vec![CLEAR; PIXELS], true).unwrap();
    assert!(next.is_empty() && bytes > 0);
}

#[test]
fn scans_copy_grid_and_cow_match_standalone_without_promoting() {
    let mut batch = ColdBatch::default();
    for raw in [gradient(814), vec![[914, 63, 4001, 65535]; PIXELS], vec![[1, 3, 7, 0]; PIXELS]] {
        let (page, _) = batch.compact(&raw, true).unwrap();
        let plain = Tile::compact_samples(&raw, true).unwrap();
        let bytes = page.buffer_bytes();
        assert!(page.same_pixels(&plain) && plain.same_pixels(&page));
        assert_eq!(page.is_opaque(), plain.is_opaque());
        assert_eq!(page.is_empty(), plain.is_empty());
        assert_eq!(page.packed_solid(), plain.packed_solid());
        let mut copy = vec![CLEAR; PIXELS];
        page.copy_pixels(&mut copy);
        assert_eq!(raw, copy);
        let mut rect = Vec::new();
        assert_eq!(page.rectangle(13..108, 81..82, &mut rect), &raw[81 * SIDE + 13..81 * SIDE + 108]);
        let cols = [127, 0, 16, 2, 127];
        let ys = [7, 96, 12, 0];
        let mut out = [CLEAR; 31];
        page.copy_grid(&cols, &ys, 8, &mut out);
        for (row, y) in ys.into_iter().enumerate() {
            let mut samples = [CLEAR; SIDE];
            let at = y as usize * SIDE;
            let get = page.sample_row(y as usize, &cols, &mut samples);
            let mut alpha = [0; SIDE];
            page.copy_alpha_span(at, &mut alpha);
            for (k, x) in cols.into_iter().enumerate() {
                assert_eq!(get(k), raw[at + x as usize]);
                assert_eq!(out[row * 8 + k], get(k));
                assert_eq!(alpha[x as usize], get(k)[3]);
            }
        }
        assert!(page.contiguous_pixels().is_none());
        assert_eq!(page.buffer_bytes(), bytes);
        let old = Arc::new(page);
        let token = Arc::downgrade(&old);
        let mut image = Tiles::default();
        image.set([0, 0], Some(old.clone()));
        image.transient_row(3, 5, EDGE, CLEAR, false).unwrap()[0] = [70; 4];
        assert!(!image.tile([0, 0]).unwrap().matches_storage(&token));
        assert!(old.matches_pixels(&raw) && old.contiguous_pixels().is_none());
        assert_eq!(image.pixel(3, 5), [70; 4]);
    }
}

#[test]
fn concurrent_full_views_are_unique_and_drop_before_the_last_group_member() {
    for raw in [gradient(14), vec![[15, 7, 94, 0]; PIXELS]] {
        let mut batch = ColdBatch::default();
        let (one, _) = batch.compact(&raw, true).unwrap();
        let first = Arc::new(one);
        let (second, paid) = batch.compact(&raw, true).unwrap();
        assert_eq!(paid, 0);
        let token = Arc::downgrade(&first);
        std::thread::scope(|s| {
            let reader = s.spawn(|| first.pixels());
            let full = first.pixels();
            assert!(std::ptr::eq(full, reader.join().unwrap()));
            assert_eq!(full, raw.as_slice());
        });
        assert!(first.buffer_bytes() >= BYTES);
        assert!(second.contiguous_pixels().is_none());
        let count = DROPS.get();
        drop(first);
        assert_eq!(DROPS.get(), count + 1);
        assert!(token.upgrade().is_none());
        assert!(second.matches_pixels(&raw) && second.buffer_bytes() < 4096);
    }
}
