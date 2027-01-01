use super::*;

fn check(raw: &[Color]) -> Box<Ramps> {
    let rows = Rows::pack(raw).unwrap();
    let ramps = Ramps::pack(&rows).unwrap();
    let mut pixels = vec![CLEAR; PIXELS];
    let mut alpha = vec![0; PIXELS];
    for width in [PIXELS, SIDE, SIDE - 3, SIDE * 3 + 17] {
        pixels.fill([91; 4]);
        alpha.fill(91);
        for (i, block) in pixels.chunks_mut(width).enumerate() {
            ramps.fill(i * width, block);
        }
        for (i, block) in alpha.chunks_mut(width).enumerate() {
            ramps.alpha(i * width, block);
        }
        assert!(pixels == raw);
        assert!(alpha.iter().zip(raw).all(|(&a, p)| a == p[3]));
    }
    for (i, &p) in raw.iter().enumerate() {
        assert_eq!(ramps.pixel(i / SIDE, i % SIDE), p);
    }
    ramps
}

fn word(x: usize, y: usize, count: usize) -> Color {
    let band = x * count / SIDE;
    [
        (15_000 * band + y) as u16,
        (65_531 + x * (911 + band) + y * 31_177) as u16,
        (57_000 + band * y * 1951 + x * 37) as u16,
        if band == 0 { 0 } else { (x * 843 + y * 7309) as u16 },
    ]
}

#[test]
fn packed_row_ids_preserve_every_value_at_every_bit_offset() {
    for start in 0..ROW_LIMIT {
        let index = std::array::from_fn(|y| ((start + 37 * y) % ROW_LIMIT) as u8);
        let packed = PackedRows::pack(&index);
        assert_eq!(packed.0[MAP_BYTES - 1], 0);
        for (y, &id) in index.iter().enumerate() {
            assert_eq!(packed.id(y), id, "row {y}, first {start}");
        }
    }
}

#[test]
fn one_box_for_short_steps_preserves_the_original_header_budget_and_last_row() {
    // The previous box held a byte per row plus a tagged slice and width.
    let previous = SIDE + 3 * size_of::<usize>();
    assert_eq!(size_of::<Ramps>(), previous);
    assert_eq!(size_of::<Step>(), 26);
    for count in 1..=4 {
        for unique in [SIDE / 4, SIDE / 2] {
            let raw: Vec<_> = (0..PIXELS).map(|i| {
                let y = i / SIDE;
                let id = if y < unique { y } else if y == SIDE - 1 { unique - 1 }
                    else { (13 * y + 1) % unique };
                word(i % SIDE, id, count)
            }).collect();
            let page = check(&raw);
            assert_eq!(usize::from(page.rows.id(SIDE - 1)), unique - 1);
            assert_eq!(page.rows.steps().unwrap().len(), count);
            if count <= 2 && unique <= ROW_LIMIT {
                assert!(matches!(&page.rows, Segments::Inline(..)));
                assert_eq!(page.bytes(), previous);
            } else {
                assert!(matches!(&page.rows, Segments::Stepped(..)));
                assert_eq!(page.bytes(), previous + count * size_of::<Step>());
            }
        }
    }
}

fn check_sparse_reads(raw: &[Color]) {
    let page = Tile::compact_samples(raw, true).unwrap();
    let bytes = page.buffer_bytes();
    let ys = [127u8, 126, 127, 0, 0, 1, 3, 62, 97, 19, 20, 1, 0];
    let blank = [7319; 4];
    for n in [1usize, 2, 3, 4, 8, 16, 31, 32, 33, 64, 128, 139] {
        let xs: Vec<_> = (0..n).map(|i| match i % 8 {
            0 | 2 => 127,
            1 => 0,
            _ => ((i * 71 + 19) % SIDE) as u8,
        }).collect();
        let stride = n + 5;
        // No trailing guard after the last requested pixel.
        let mut grid = vec![blank; (ys.len() - 1) * stride + n];
        page.copy_grid(&xs, &ys, stride, &mut grid);
        for (&y, values) in ys.iter().zip(grid.chunks(stride)) {
            let mut scratch = [blank; SIDE];
            let sample = page.sample_row(usize::from(y), &xs, &mut scratch);
            for (i, &x) in xs.iter().enumerate() {
                let expected = raw[usize::from(y) * SIDE + usize::from(x)];
                assert_eq!(sample(i), expected);
                assert_eq!(values[i], expected);
            }
            assert!(values[n..].iter().all(|&p| p == blank));
        }
    }
    assert!(page.contiguous_pixels().is_none());
    assert_eq!(page.buffer_bytes(), bytes);
}

#[test]
fn sparse_grid_and_row_reads_preserve_stride_order_repeats_and_word_wrap() {
    for kind in 0..=8 {
        let raw: Vec<_> = (0..PIXELS).map(|i| {
            let (x, y) = (i % SIDE, i / SIDE / 2);
            let count = if kind == 0 { y % 4 + 1 } else { (kind - 1) % 4 + 1 };
            let mut p = word(x, y, count);
            if kind > 4 { p[0] = p[0].wrapping_add((y * y) as u16); }
            p
        }).collect();
        check_sparse_reads(&raw);
    }
}

#[test]
fn small_stepped_grids_project_unsorted_columns_before_byte_and_word_wrapping() {
    let xs = [127u8, 0, 65, 127, 33, 32, 91, 1];
    let ys = [127u8, 0, 127, 3, 45, 45, 97, 31];
    let blank = [7913; 4];
    for count in 0..=4 {
        let raw: Vec<_> = (0..PIXELS).map(|i| {
            let (x, y) = (i % SIDE, i / SIDE / 8);
            if count == 0 {
                [x*107 + y, x*71 + y, x*93 + y, 0].map(|v| (v & 255) as u16 * 257)
            } else {
                word(x, y, count)
            }
        }).collect();
        let ramps = Ramps::pack(&Rows::pack(&raw).unwrap()).unwrap();
        assert_eq!(ramps.rows.steps().unwrap().len(), count.max(1));
        let page = Tile::compact_samples(&raw, true).unwrap();
        for n in 2..=8 {
            for m in 2..=8 {
                let stride = n + 3;
                let mut out = vec![blank; (m - 1) * stride + n];
                page.copy_grid(&xs[..n], &ys[..m], stride, &mut out);
                for (block, &y) in out.chunks(stride).zip(&ys[..m]) {
                    for (i, &x) in xs[..n].iter().enumerate() {
                        assert_eq!(block[i], raw[usize::from(y) * SIDE + usize::from(x)]);
                    }
                    assert!(block[n..].iter().all(|&c| c == blank));
                }
            }
        }
        assert!(page.contiguous_pixels().is_none());
    }
}

#[test]
fn stepped_rows_preserve_hidden_rgb_word_wrap_and_nonconsecutive_repeats() {
    for count in 1..=4 {
        let raw: Vec<_> = (0..PIXELS).map(|i| {
            let y = i / SIDE;
            let row = if y < 16 { y } else { (7 * y + 5) % 16 };
            word(i % SIDE, row, count)
        }).collect();
        let ramps = check(&raw);
        assert_eq!(ramps.rows.steps().unwrap().len(), count);
        let extra = if count <= 2 { 0 } else { count * size_of::<Step>() };
        assert_eq!(ramps.bytes(), size_of::<Ramps>() + extra);
        assert!(ramps.bytes() < 16 * size_of::<Line>());
    }
}

#[test]
fn irregular_rows_retain_only_actual_segments_including_the_last_possible_offset() {
    for kind in 0..=4 {
        let bands = |y: usize| if kind == 0 { y % 4 + 1 } else { kind };
        let raw: Vec<_> = (0..PIXELS).map(|i| {
            let y = i / SIDE / 2;
            let mut pixel = word(i % SIDE, y, bands(y));
            pixel[0] = pixel[0].wrapping_add((y * y) as u16);
            pixel
        }).collect();
        let ramps = check(&raw);
        let count: usize = (0..SIDE / 2).map(bands).sum();
        assert!(matches!(&ramps.rows, Segments::Individual(width, _, v)
            if *width as usize == kind && v.len() == count));
        assert_eq!(ramps.bytes(), size_of::<Ramps>() + count * size_of::<Run>());
        if kind == 4 { assert_eq!(ramps.rows.id(SIDE - 1), 252); }
    }
}

#[test]
fn equal_segment_counts_allow_moving_boundaries_and_one_pixel_tails() {
    let raw: Vec<_> = (0..PIXELS).map(|i| {
        let (x, y) = (i % SIDE, i / SIDE / 2);
        let edge = if y == 63 { SIDE - 1 } else { 2 + (19 * y) % 125 };
        let mut p = word(x, y, 1);
        if x >= edge { p[0] ^= 0x8000; }
        p
    }).collect();
    let ramps = check(&raw);
    assert!(matches!(&ramps.rows, Segments::Individual(2, _, v) if v.len() == 128));
}

#[test]
fn mixed_lengths_cannot_be_inferred_from_a_whole_number_average() {
    let raw: Vec<_> = (0..PIXELS).map(|i| {
        let y = i / SIDE / 2;
        word(i % SIDE, y, [2, 1, 3, 2][y % 4])
    }).collect();
    let ramps = check(&raw);
    assert!(matches!(&ramps.rows, Segments::Individual(0, _, v) if v.len() == 128));
}

#[test]
fn late_hidden_channel_bias_slope_or_boundary_changes_disallow_a_shared_step() {
    for change in 0..3 {
        let raw: Vec<_> = (0..PIXELS).map(|i| {
            let (x, y) = (i % SIDE, i / SIDE / 8);
            let mut pixel = word(x, y, 1);
            if y == 15 {
                let delta = match change { 0 => 1, 1 => x, _ => usize::from(x == SIDE - 1) };
                pixel[2] = pixel[2].wrapping_add(delta as u16);
            }
            pixel
        }).collect();
        let ramps = check(&raw);
        assert!(matches!(&ramps.rows, Segments::Individual(_, _, v)
            if v.len() == 16 + usize::from(change == 2)));
    }
}

#[test]
fn stepped_byte_wrap_checks_high_bytes_even_under_full_transparency() {
    let mut raw: Vec<_> = (0..PIXELS).map(|i| {
        let (x, y) = (i % SIDE, i / SIDE / 8);
        [x * 107 + y, x * 71 + y, x * 93 + y, 0].map(|v| (v & 255) as u16 * 257)
    }).collect();
    let ramps = check(&raw);
    assert!(matches!(ramps.rows.steps(), Some([step]) if step.base.bytes));
    check_sparse_reads(&raw);
    raw[PIXELS - 1][1] ^= 256;
    let rows = Rows::pack(&raw).unwrap();
    assert!(Ramps::pack(&rows).is_none());
    let page = Tile::compact_samples(&raw, true).unwrap();
    assert!(page.matches_pixels(&raw));
}
