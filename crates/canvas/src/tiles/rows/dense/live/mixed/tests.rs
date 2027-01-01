use super::*;

#[test]
fn two_pigments_share_exact_channels_through_cow_and_cold_reload() {
    let first = [234, 53527, 12];
    for lane in 0..3 {
        let mut second = first;
        second[lane] = 45433;
        let rgb = |a| [first[0], first[1], first[2], a];
        let mut plane = Tiles::default();
        let mut expected = vec![CLEAR; PIXELS];
        for y in 0..EDGE {
            let k = y as usize * SIDE;
            for x in 0..SIDE { expected[k+x] = rgb(65535); }
            assert!(plane.write_pigment(0, y, first, &expected[k..k+SIDE]));
        }
        let original = plane.clone();
        assert!(original.tile([0,0]).unwrap().is_opaque());
        for y in 0..EDGE {
            let k = y as usize * SIDE;
            for i in k..k + SIDE {
                if i % 11 == 1 {
                    expected[i] = CLEAR;
                } else if i % 5 != 0 {
                    let mut p = rgb((i as u16).wrapping_mul(1241) | 1);
                    p[lane] = (i as u16).wrapping_mul(9777);
                    expected[i] = p;
                }
            }
            assert!(plane.write_pigment(0, y, second, &expected[k..k+SIDE]));
        }
        let old = plane.clone();
        let tile = old.tile([0, 0]).unwrap();
        let footprint = tile.buffer_bytes();
        assert_eq!(footprint, PIXELS * 4 + size_of::<Dense>());
        assert!(!tile.is_opaque());
        assert_eq!(tile.pixel(1), CLEAR);
        assert!(tile.matches_pixels(&expected));
        assert!(original.tile([0,0]).unwrap().is_opaque());
        let loaded = Tile::compact_samples(&expected, true).unwrap();
        assert!(loaded.buffer_bytes() <= footprint + 512);
        for page in [tile.as_ref(), &loaded] {
            let mut colors = vec![CLEAR; PIXELS];
            page.copy_pixels(&mut colors);
            assert_eq!(colors, expected);
            let mut values = [0; SIDE + 8];
            let (first, next) = values.split_at_mut(SIDE - 9);
            page.copy_alpha_span(9, first);
            page.copy_alpha_span(SIDE, next);
            assert!(values.iter().zip(&expected[9..]).all(|(&a,p)| a == p[3]));
            assert!(page.contiguous_pixels().is_none());
        }

        // Retain a previously published prefix while changing one row.
        assert!(plane.write_pigment(0, 0, first, &[rgb(1), rgb(12000)]));
        assert_eq!(plane.pixel(1,0), rgb(12000));
        assert_eq!(plane.tile([0,0]).unwrap().buffer_bytes(), footprint);
        // Mixed RGB at zero alpha can never be inferred as transparent black.
        assert!(plane.write_pigment(1, 0, first, &[rgb(0), rgb(12000)]));
        assert_eq!(plane.tile([0,0]).unwrap().buffer_bytes(), BYTES);
        assert_eq!(plane.pixel(1,0), rgb(0));
        assert!(tile.matches_pixels(&expected));

        let mut alternate = old.clone();
        let mut different = rgb(3901);
        different[(lane + 1) % 3] ^= 1;
        assert!(alternate.write_pigment(1, 0, second, &[different]));
        assert_eq!(alternate.tile([0,0]).unwrap().buffer_bytes(), BYTES);
        assert_eq!(alternate.pixel(1,0), different);
        assert_eq!(tile.pixel(1), CLEAR);
        // A fully transparent overwrite uses the ordinary pruning check.
        let mut erased = old.clone();
        for y in 0..EDGE {
            assert!(erased.write_pigment(0, y, second, &[CLEAR; SIDE]));
        }
        assert!(erased.tile([0,0]).unwrap().is_empty());
        assert_eq!(&*tile.read_pixels(), expected);
        for i in [0,1,SIDE + 11, PIXELS-1] {
            let mut hidden = expected.clone();
            hidden[i] = rgb(0);
            assert!(duo::Order::identify(&hidden).is_none());
        }
    }
}
