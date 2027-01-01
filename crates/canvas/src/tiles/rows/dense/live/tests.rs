use super::*;
use crate::{rgba8, rgba16};

const INK: [u16; 3] = [173, 65535, 49013];
fn pixel(a: u16) -> Color { [INK[0], INK[1], INK[2], a] }
fn page(data: &Tiles) -> &Arc<Tile> { data.tile([0,0]).unwrap() }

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
