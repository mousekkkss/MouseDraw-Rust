use super::*;

thread_local! {
    pub(super) static REFUSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

const RGB: [u16; 3] = [117, 32821, 65535];

fn reference(before: Color, weight: u16) -> Color {
    blend(before, [RGB[0], RGB[1], RGB[2], weight], u16::MAX, Blend::Multiply)
}

#[test]
fn restored_projection_matches_the_finished_pixel_for_every_weight() {
    assert_eq!(size_of::<WeightTable>(), size_of::<usize>());
    for start in (0..=usize::from(u16::MAX)).step_by(PIXELS) {
        let original: Vec<_> = (0..PIXELS).map(|i| {
            let n = (i as u16).wrapping_mul(39857);
            let alpha = match i % 9 {
                0 => 0, 1 => 1, 2 => 65534, 3 => 65535, 4 => 32768, _ => n,
            };
            [n.rotate_right(3), !n, n.rotate_left(6), alpha]
        }).collect();
        let output: Vec<_> = original.iter().enumerate()
            .map(|(i, &p)| reference(p, (start + i) as u16)).collect();
        let base = Arc::new(Tile::from_pixels(original).unwrap());
        let restored = Tile::from_multiply_against(&base, RGB, &output).unwrap();
        assert_eq!(restored.multiply_tint(), Some(RGB));
        assert!(restored.contiguous_pixels().is_none());
        assert!(restored.matches_pixels(&output));
        assert!((BYTES + 2 * PIXELS..BYTES + 2 * PIXELS + 512).contains(&restored.buffer_bytes()));
        assert!(restored.restore_payload_bytes() >= BYTES);
        for (y, row) in output.chunks_exact(SIDE).enumerate() {
            let mut alpha = [0; SIDE];
            restored.copy_alpha_span(y * SIDE, &mut alpha);
            for (x, &expected) in row.iter().enumerate() {
                assert_eq!(alpha[x], expected[3]);
                assert_eq!(restored.pixel(y * SIDE + x), expected);
            }
        }
        let ptr = base.contiguous_pixels().unwrap().as_ptr();
        drop(base);
        assert_eq!(restored.pixels().as_ptr(), ptr);
        assert_eq!(restored.pixels(), output);
        assert_eq!(restored.multiply_tint(), None);
    }
}

#[test]
fn cold_byte_and_range_bases_stay_independent_on_edit_and_promotion() {
    for byte in [true, false] {
        let input: Vec<Color> = (0..PIXELS).map(|i| {
            let n = (i as u16).wrapping_mul(19493);
            if byte {
                [n, n >> 8, n >> 3, n >> 5].map(|v| (v & 255) * 257)
            } else {
                [11001 + (n & 15), 15000 + (n & 255), 8192 + (n & 4095), n]
            }
        }).collect();
        let base = Arc::new(Tile::compact_transient_samples(&input).unwrap());
        let Some(Storage::Dense(page)) = base.storage() else { panic!("expected dense page") };
        {
            let encoded = page.encoded.read().unwrap();
            assert!(matches!((byte, &*encoded),
                (true, Some(Samples::Rgba8(_))) | (false, Some(Samples::Ranges(_)))));
        }
        let mut output = input.clone();
        for i in [0, 1, SIDE - 1, SIDE, PIXELS - 1] {
            output[i] = reference(input[i], 29311);
        }
        let saved = Arc::new(Tile::from_multiply_against(&base, RGB, &output).unwrap());
        assert!(saved.matches_pixels(&output));
        let mut nested = output.clone();
        nested[0] = reference(output[0], 26021);
        assert!(Tile::from_multiply_against(&saved, RGB, &nested).is_none());
        let mut image = Tiles::default();
        image.set([0, 0], Some(saved.clone()));
        image.row_mut(0, 0, EDGE)[0] = [1, 3, 5, 7];
        assert_eq!(image.pixel(0, 0), [1, 3, 5, 7]);
        assert_eq!(saved.multiply_tint(), Some(RGB));
        assert_eq!(saved.pixels(), output);
        assert_eq!(saved.multiply_tint(), None);
        assert!(base.matches_pixels(&input));
        assert!(base.contiguous_pixels().is_none());
    }
}

#[test]
fn invalid_or_refused_candidates_preserve_hidden_words_and_release_the_base() {
    let hidden = [17, 191, 65535, 0];
    let mut output = vec![hidden; PIXELS];
    output[1] = [123, 654, 0, 65535];
    let base = Arc::new(Tile::from_pixels(output.clone()).unwrap());
    assert!(Tile::from_multiply_against(&base, RGB, &output).is_none());
    output[0] = reference(hidden, 1);
    assert!(Tile::from_multiply_against(&base, RGB, &output[1..]).is_none());
    assert!(Tile::from_multiply_against(&base, [0; 3], &output).is_none());
    output[1][3] -= 1;
    assert!(Tile::from_multiply_against(&base, RGB, &output).is_none());
    output[1][3] += 1;
    output[PIXELS - 1][1] ^= 1;
    assert!(Tile::from_multiply_against(&base, RGB, &output).is_none());
    output[PIXELS - 1] = hidden;
    REFUSE.set(true);
    assert!(Tile::from_multiply_against(&base, RGB, &output).is_none());
    assert!(!REFUSE.get());
    assert_eq!(Arc::strong_count(&base), 1);
    assert_eq!(base.pixel(0), hidden);
    assert_eq!(base.multiply_tint(), None);
    let page = Tile::from_multiply_against(&base, RGB, &output).unwrap();
    assert!(page.matches_pixels(&output));
    let Some(Storage::Dense(data)) = page.storage() else { panic!("expected weights") };
    assert!(!data.absorb_multiply());
    let busy = data.encoded.write().unwrap();
    assert_eq!(page.multiply_tint(), None);
    drop(busy);
    assert_eq!(page.multiply_tint(), Some(RGB));
    assert_eq!(page.pixels(), output);
    assert_eq!(Arc::strong_count(&base), 1);
}
