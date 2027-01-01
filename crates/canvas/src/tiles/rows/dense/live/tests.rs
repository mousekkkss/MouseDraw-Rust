use super::*;
use crate::{rgba8, rgba16};

const INK: [u16; 3] = [173, 65535, 49013];
fn pixel(a: u16) -> Color { [INK[0], INK[1], INK[2], a] }
fn page(data: &Tiles) -> &Arc<Tile> { data.tile([0,0]).unwrap() }

fn check_byte_page(tile: &Tile, channels: usize, handle: usize) {
    let Some(Storage::Dense(dense)) = tile.storage() else { panic!("expected byte page") };
    let metadata = match dense.encoded.read().unwrap().as_ref().unwrap() {
        Samples::Alpha8(_, words) if channels == 1 => words.metadata_bytes(),
        Samples::Rgba8(words) if channels == 4 => words.metadata_bytes(),
        _ => panic!("unexpected byte encoding"),
    };
    assert_eq!(metadata, handle);
    let payload = size_of::<Dense>() + channels * PIXELS;
    assert_eq!(tile.restore_payload_bytes(), payload);
    assert_eq!(tile.buffer_bytes(), payload + metadata);
    assert!(metadata <= 512);
}

#[test]
fn cold_byte_reads_keep_the_heap_restore_charge_and_hidden_channels() {
    let handle = RawPage::<u8>::zeroed(true).unwrap().metadata_bytes();
    for channels in [1, 4] {
        let data: Vec<Color> = (0..PIXELS).map(|i| {
            let x = (i % SIDE) as u16;
            let y = (i / SIDE) as u16;
            let a = (x + y) * 257;
            if channels == 1 { [711, 14, 29911, a] } else { [x * 257, y * 257, 257, a] }
        }).collect();
        let heap = Tile::compact_samples(&data, true).unwrap();
        check_byte_page(&heap, channels, 0);
        for restored in [Tile::compact_mapped_samples(&data), Tile::compact_transient_samples(&data)] {
            let tile = restored.unwrap();
            check_byte_page(&tile, channels, handle);
            assert!(tile.same_pixels(&heap) && tile.matches_pixels(&data));
            let mut alpha = [0; SIDE];
            tile.copy_alpha_span(0, &mut alpha);
            assert!(alpha.iter().zip(&data).all(|(&a, p)| a == p[3]));
            assert_eq!(tile.pixel(0), data[0]);
            assert_ne!(tile.pixel(0), CLEAR);
            assert!(tile.contiguous_pixels().is_none());
            let original = Arc::new(tile);
            let mut edited = Tiles::default();
            edited.set([0, 0], Some(original.clone()));
            edited.row_mut(0, 0, EDGE)[0] = CLEAR;
            assert_eq!(edited.pixel(0, 0), CLEAR);
            assert!(original.matches_pixels(&data));
        }
    }
}

#[test]
fn final_byte_planes_follow_the_working_page_without_changing_rounding() {
    let size = [3 * EDGE, EDGE];
    let dirty = BTreeSet::from([[0, 0], [1, 0], [2, 0]]);
    for transient in [false, true] {
        let mut image = Tiles::default();
        let handle = RawPage::<u8>::zeroed(transient).unwrap().metadata_bytes();
        // Only the second pigment mixes clear pixels and hidden rounded RGB.
        for (x, a) in [(0, 129), (EDGE, 128)] {
            assert_eq!(image.deposit_levels(x, 0, INK, &[0, a, 65535], transient), Some(true));
        }
        for y in 0..EDGE {
            let row = image.transient_row(2 * EDGE, y, size[0], CLEAR, transient).unwrap();
            for (x, p) in row.iter_mut().enumerate() {
                *p = std::array::from_fn(|k| ((y as usize * SIDE + x) * 4 + k) as u16);
            }
        }
        let visible = image.clone();
        assert!(!image.quantize_compact(size, &dirty));
        for (key, before) in visible.iter() {
            let final_page = image.tile(key).unwrap();
            check_byte_page(final_page, if key[0] == 0 { 1 } else { 4 }, handle);
            let expected: Vec<_> = before.read_pixels().iter().map(|&p| rgba16(rgba8(p))).collect();
            assert!(final_page.matches_pixels(&expected));
        }
        assert_eq!(visible.pixel(EDGE + 1, 0), pixel(128));
        assert_eq!(image.pixel(EDGE, 0), CLEAR);
        assert_eq!(image.pixel(EDGE + 1, 0), rgba16(rgba8(pixel(128))));
        assert_ne!(image.pixel(EDGE + 1, 0), CLEAR);
    }
}

#[test]
fn pigment_prefix_is_cow_and_full_coverage_is_invalidated() {
    let mut plane = Tiles::default();
    let solid = [pixel(65535); SIDE];
    for y in 0..EDGE { plane.write_pigment(0, y, INK, &solid); }
    let orig = plane.clone();
    let token = Arc::downgrade(page(&orig));
    assert!(page(&orig).is_opaque());
    assert!(page(&plane).buffer_bytes() < BYTES / 3);
    plane.write_pigment(2, 4, INK, &[pixel(34), CLEAR]);
    assert!(!page(&plane).matches_storage(&token));
    assert!(!page(&plane).is_opaque());
    assert_eq!(orig.pixel(2,4), pixel(65535));
    assert_eq!(plane.pixel(3,4), CLEAR);
    assert!(page(&plane).buffer_bytes() < BYTES / 3);
    let weak = Arc::downgrade(page(&plane));
    plane.write_pigment(2, 4, INK, &solid[..2]);
    assert!(weak.upgrade().is_none());
    assert!(page(&plane).is_opaque());
    assert!(page(&plane).same_pixels(page(&orig)));
    // Force legacy promotion and then write as the sole surviving owner.
    assert_eq!(page(&plane).pixels()[2], pixel(65535));
    plane.write_pigment(2, 4, INK, &[pixel(239)]);
    assert_eq!(plane.pixel(2,4), pixel(239));
    assert!(!page(&plane).is_opaque());
    assert_eq!(page(&plane).buffer_bytes(), BYTES);
}

#[test]
fn hidden_word_color_change_and_empty_span_take_lossless_fallback() {
    let mut blank = Tiles::default();
    blank.write_pigment(0, 0, INK, &[pixel(1234)]);
    for (ink, value) in [
        (INK, pixel(0)), (INK, CLEAR), (INK, [32,43,54,12]),
        ([32,43,54], [32,43,54,12]),
    ] {
        let mut plane = blank.clone();
        plane.write_pigment(0, 0, ink, &[value]);
        assert_eq!(plane.pixel(0,0), value);
        assert_eq!(page(&plane).is_empty(), value == CLEAR);
        assert_eq!(page(&plane).buffer_bytes(), BYTES);
        assert_eq!(blank.pixel(0,0), pixel(1234));
    }
    let mut mixed = Tiles::default();
    mixed.write_pigment(0, 0, INK, &[pixel(2), pixel(0), CLEAR]);
    assert_eq!(mixed.pixel(1,0), pixel(0));
    assert_eq!(page(&mixed).buffer_bytes(), BYTES);
}

#[test]
fn live_quantizer_handles_every_alpha_and_two_kinds_of_zero() {
    let mut plane = Tiles::default();
    let mut dirty = BTreeSet::new();
    for x in 0..4 {
        dirty.insert([x,0]);
        for y in 0..EDGE {
            let line: [Color; SIDE] = std::array::from_fn(|i| {
                let a = (x as usize * PIXELS + y as usize * SIDE + i) as u16;
                if a == 0 { CLEAR } else { pixel(a) }
            });
            plane.write_pigment(x*EDGE, y, INK, &line);
        }
    }
    let saved = plane.clone();
    assert!(!plane.quantize_eight([4*EDGE, EDGE], &dirty));
    for (&key, index) in dirty.iter().zip(0..) {
        let before = saved.tile(key).unwrap();
        let after = plane.tile(key).unwrap();
        for (n, (&p,&q)) in before.read_pixels().iter().zip(after.read_pixels().iter()).enumerate() {
            assert_eq!(q, rgba16(rgba8(p)));
            let a = (index*PIXELS+n) as u16;
            assert_eq!(p, if a==0 { CLEAR } else { pixel(a) });
        }
        assert!(after.buffer_bytes() < BYTES * 2 / 3);
    }
    assert_eq!(plane.pixel(0,0), CLEAR);
    assert_eq!(plane.pixel(1,0), rgba16(rgba8(pixel(0))));
    assert_ne!(plane.pixel(1,0), CLEAR);
}

#[test]
fn padding_and_fully_quantized_black_do_not_leave_an_incorrect_tile() {
    let dirty = BTreeSet::from([[0,0]]);
    let mut plane = Tiles::default();
    plane.write_pigment(1,0,INK,&[pixel(1), pixel(378)]);
    plane.write_pigment(0,1,INK,&[pixel(127)]);
    let mut partial = plane.clone();
    assert!(!partial.quantize_eight([2,1], &dirty));
    assert_eq!(partial.pixel(1,0), rgba16(rgba8(pixel(1))));
    assert_eq!(partial.pixel(2,0), pixel(378));
    assert_eq!(partial.pixel(0,1), pixel(127));
    assert!(!plane.quantize_eight([3,2], &dirty));
    assert_eq!(plane.pixel(2,0), rgba16(rgba8(pixel(378))));
    assert!(page(&plane).buffer_bytes() < BYTES);
    let mut black = Tiles::default();
    black.write_pigment(1,2,[4;3],&[[4,4,4,128]]);
    assert!(!black.quantize_eight([EDGE;2], &dirty));
    black.prune(&dirty);
    assert!(black.is_empty());
}

#[test]
fn new_levels_skip_identical_writes_and_do_not_share_after_first_change() {
    let mut tiles = Tiles::default();
    assert_eq!(tiles.write_levels(3,5,INK,&[0;6]), Some(false));
    assert!(tiles.is_empty());
    assert_eq!(tiles.write_levels(3,5,INK,&[5, 0, 1]), Some(true));
    let snapshot = tiles.clone();
    assert_eq!(tiles.write_levels(3,5,INK,&[5, 0, 1]), Some(false));
    assert!(snapshot.same(&tiles));
    assert_eq!(tiles.write_levels(3,5,[123;3],&[8]), None);
    assert_eq!(tiles.write_levels(3,5,INK,&[0,0,0]), None);
    assert!(snapshot.same(&tiles));
    assert_eq!(tiles.write_levels(3,5,INK,&[9, 1, 2]), Some(true));
    assert_eq!(snapshot.pixel(4,5), CLEAR);
    assert_eq!(tiles.pixel(4,5), pixel(1));
    let _ = page(&tiles).pixels();
    assert_eq!(tiles.write_levels(3,5,INK,&[12]), None);
}

#[test]
fn colored_prefix_keeps_every_channel_bin_and_preserves_historical_padding() {
    let mut plane = Tiles::default();
    let mut raw: Vec<Color> = (0..PIXELS).map(|i| std::array::from_fn(|k| (i*4+k) as u16)).collect();
    raw[77] = [353, 64464, 65535, 0];
    let s = raw.clone();
    plane.set([0,0], Some(Arc::new(Tile::from_pixels(raw).unwrap())));
    let snapshot = plane.clone();
    let mut partial = plane.clone();
    let dirty = BTreeSet::from([[0,0]]);
    assert!(!plane.quantize_compact([EDGE; 2], &dirty));
    assert!(!partial.quantize_compact([EDGE-2, EDGE-3], &dirty));
    assert!(page(&plane).buffer_bytes() < BYTES * 2/3);
    assert!(page(&snapshot).matches_pixels(&s));
    assert!(!page(&plane).is_opaque());
    let target = page(&plane).read_pixels();
    let cropped = page(&partial).read_pixels();
    for (i,&original) in s.iter().enumerate() {
        let expected = rgba16(rgba8(original));
        assert_eq!(target[i], expected);
        assert_eq!(cropped[i], if i / SIDE < SIDE-3 && i % SIDE < SIDE-2 { expected } else { original });
    }
}

#[test]
fn temporary_alpha_and_two_word_buffers_preserve_published_spans() {
    for transient in [false, true] {
        let mut tiles = Tiles::default();
        let color = [141, 963, 5001];
        let second = [141, 773, 5001];
        assert_eq!(tiles.deposit_levels(0, 0, color, &[0, 7, 123], transient), Some(true));
        let alpha = tiles.clone();
        assert!(tiles.deposit_pigment(1, 0, second, &[[141, 112, 5001, 5599]], transient));
        let mixed = tiles.clone();
        assert!(tiles.deposit_pigment(2, 0, second, &[[141, 812, 5001, 65535]], transient));
        assert_eq!(alpha.pixel(1, 0), [141, 963, 5001, 7]);
        assert_eq!(mixed.pixel(1, 0), [141, 112, 5001, 5599]);
        assert_eq!(mixed.pixel(2, 0), [141, 963, 5001, 123]);
        assert_eq!(tiles.pixel(2, 0), [141, 812, 5001, 65535]);
        assert_eq!(tiles.pixel(0, 0), CLEAR);
        assert_eq!(tiles.pixel(EDGE - 1, EDGE - 1), CLEAR);
    }
}

#[test]
fn mixed_spans_keep_the_requested_backing_and_preserve_visible_prefixes() {
    let can_map = RawPage::<Color>::zeroed(true).unwrap().metadata_bytes() > 0;
    for transient in [false, true] {
        let mut image = Tiles::default();
        let values = [pixel(42), [890, 45003, 1111, 0], [451, 7, 11, 1743]];
        assert!(image.deposit_pigment(0, 0, INK, &values, transient));
        let check = |sheet: &Tiles| {
            let Storage::Raw(raw) = page(sheet).storage().unwrap() else { panic!("expected RGBA"); };
            if can_map { assert_eq!(raw.metadata_bytes() != 0, transient); }
            assert_eq!(raw[..3], values);
        };
        check(&image);
        let visible = image.clone();
        assert!(image.deposit_pigment(1, 1, INK, &[pixel(8912)], transient));
        check(&image);
        assert_eq!(visible.pixel(1,1), CLEAR);
        assert_eq!(image.pixel(1,1), pixel(8912));
        let mut mono = Tiles::default();
        assert!(mono.deposit_pigment(48, 1, INK, &[pixel(100)], transient));
        let old = mono.clone();
        assert!(mono.deposit_pigment(0, 0, INK, &values, transient));
        check(&mono);
        assert_eq!(mono.pixel(48, 1), pixel(100));
        assert_eq!(old.pixel(0,0), CLEAR);
    }
}
