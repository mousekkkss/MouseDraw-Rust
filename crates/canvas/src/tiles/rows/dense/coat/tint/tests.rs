use super::*;

const FIRST: [u16; 3] = [1777, 34031, 65000];
const KEY: Coord = [0; 2];
fn solid(c: [u16; 3], a: u16) -> Color { [c[0], c[1], c[2], a] }

fn base() -> Tiles {
    let mut b = Tiles::default();
    assert!(b.write_pigment(4, 7, FIRST, &[solid(FIRST, 62301); 93]));
    b
}

fn check(image: &Tiles, expected: &[Color], pair: bool) {
    let tile = image.tile(KEY).unwrap();
    assert!(tile.matches_pixels(expected));
    let Some(Storage::Dense(page)) = tile.storage() else { panic!("dense"); };
    assert_eq!(page.opaque, None);
    assert!(page.full.get().is_none());
    let data = page.encoded.read().unwrap();
    if pair {
        assert!(matches!(&*data, Some(Samples::Pair(order, _, _)) if order.channel().is_some()));
    } else {
        assert!(matches!(&*data, Some(Samples::Alpha(t, _)) if t.clear_zero));
    }
}

#[test]
fn shared_prefix_and_finished_band_keep_an_editable_exact_plane() {
    for lane in 0..5 {
        let mut rgb = FIRST;
        if lane < 3 { rgb[lane] = 42861; }
        let basis = if lane == 4 { Tiles::default() } else { base() };
        let mut image = basis.clone();
        let colors = (0..1024).map(|i| solid(rgb, (i as u16).wrapping_mul(863)))
            .collect::<Vec<_>>().into_boxed_slice();
        let peaks = (0..1024).map(|i| (i as u16).wrapping_mul(1703))
            .collect::<Vec<_>>().into_boxed_slice();
        let block = CoatBlock::new(colors, Some(peaks), 65377).unwrap();
        let blocks = std::array::from_fn(|i| (i % 3 != 2 && i < 12).then(|| block.clone()));
        assert!(image.publish_coat(&basis, KEY, blocks));
        let old = image.clone();
        let mut expected = vec![CLEAR; PIXELS];
        image.tile(KEY).unwrap().copy_pixels(&mut expected);
        let dirty = (0..48).map(|x| [x, 0]).collect();
        let size = [48 * EDGE, EDGE];
        let mut band = Tiles::default();
        let mut data = RawPage::blank(CLEAR, true).unwrap();
        data.copy_from_slice(&expected);
        band.set(KEY, Some(Arc::new(Tile::new(Storage::Raw(data)))));
        band.seal_finished_bands(&mut None, 1, size, &dirty, Some((&basis, rgb)));
        check(&band, &expected, lane < 3);
        assert!(image.resolve_display(&dirty, Some(size), Some(rgb)));
        check(&image, &expected, lane < 3);
        check(&old, &expected, lane < 3);
        // A second fork over the newly installed data cannot modify an
        // older full-frame snapshot. Exercise both A16 and all pair axes.
        assert!(image.write_pigment(5, 103, rgb, &[solid(rgb, 127)]));
        check(&old, &expected, lane < 3);
        expected[103 * SIDE + 5] = solid(rgb, 127);
        check(&image, &expected, lane < 3);
        let tile = image.tile(KEY).unwrap();
        assert!(tile.fit_ink(Some(tile), rgb).is_some());
    }
}

#[test]
fn late_hidden_colour_empty_page_or_third_channel_declines_without_mutation() {
    let basis = base();
    for ink in [FIRST, [3000, FIRST[1], FIRST[2]]] {
        for last in [CLEAR, [0, 4, 0, 0], [ink[0], ink[1], ink[2], 0], [2, 3, 4, 5]] {
            let mut raw = RawPage::blank(CLEAR, true).unwrap();
            if last != CLEAR { raw[19] = solid(ink, 1); }
            raw[PIXELS - 1] = last;
            let mut tile = Tile::new(Storage::Raw(raw));
            tile.pack_finished_ink(basis.tile(KEY).map(AsRef::as_ref), ink);
            assert!(matches!(tile.storage(), Some(Storage::Raw(_))));
            assert_eq!(tile.pixel(PIXELS - 1), last);
        }
    }
}

#[test]
fn refused_full_page_and_first_fragment_can_patch_an_exact_live_plane() {
    for (lane, rgb) in [FIRST, [31896, FIRST[1], FIRST[2]], [FIRST[0], 19, FIRST[2]],
                         [FIRST[0], FIRST[1], 257]].into_iter().enumerate() {
        let basis = base();
        let mut image = basis.clone();
        let block = CoatBlock::new(vec![solid(rgb, 53911); 1024].into_boxed_slice(),
            Some(vec![41513; 1024].into_boxed_slice()), 59813).unwrap();
        let blocks = std::array::from_fn(|i| (i == 0 || i == 6).then(|| block.clone()));
        assert!(image.publish_coat(&basis, KEY, blocks));
        let held = image.clone();
        let mut prior = vec![CLEAR; PIXELS];
        held.tile(KEY).unwrap().copy_pixels(&mut prior);
        // The current projection also contains the old pigment.
        let mut dst = prior[7 * SIDE + 13..7 * SIDE + 24].to_vec();
        dst[2] = solid(rgb, 29413);
        dst[5] = CLEAR;
        let mut expected = prior.clone();
        expected[7 * SIDE + 13..7 * SIDE + 24].copy_from_slice(&dst);
        Tile::with_fragmented_ink(0, || {
            assert!(image.deposit_pigment(13, 7, rgb, &dst, true), "lane {lane}");
        });
        check(&image, &expected, lane != 0);
        assert!(held.tile(KEY).unwrap().matches_pixels(&prior));
        // Neither an incompatible colour nor hidden RGB may be clamped
        // into a two-channel slot when the full fallback was declined.
        for p in [[8, 7, 6, 1], [8, 7, 6, 0], CLEAR] {
            let mut invalid = held.clone();
            Tile::with_fragmented_ink(0, || {
                assert!(!invalid.deposit_pigment(1, 7, rgb, &[p], true));
            });
            assert!(invalid.tile(KEY).unwrap().matches_pixels(&prior));
        }
    }
}
