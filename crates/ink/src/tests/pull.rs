//! Analytical transport examples, all pixels and timestamps synthetic.
use super::*;

#[test]
fn dense_soft_head_takes_one_pickup_for_the_first_short_segment() {
    let b = Brush {
        pressure_size: false,
        smudge_strength: 1.,
        ..Brush::studio_default(Tool::Smudge)
    };
    let mut grid = Grid::blank(3);
    for (i, p) in grid.pixels.iter_mut().enumerate() {
        *p = if i % W < 36 {
            [100, 2001, 3, 65535]
        } else {
            [50100, 12001, 30003, 65535]
        };
    }
    let mut pen = Stroke::new(b, Tool::Smudge, INK, 41);
    pen.push(point(35.5, 20.5), &mut grid);
    assert_eq!(grid.writes, 0);
    let group = pen.finish_at(point(39.5, 20.5), &mut grid);
    assert_eq!(group.len(), 5);
    assert_eq!(group.iter().filter_map(|d| d.pickup).collect::<Vec<_>>(),
        [Pickup { source: [-4., 0.], count: 5 }]);
    // Four subpixel resamplings cannot preserve a sharp edge this way.
    for x in 36..=39 {
        assert_eq!(grid.at(x, 20), [8600, 3701, 5103, 65535]);
    }
    assert_eq!(grid.at(40, 20), [50100, 12001, 30003, 65535]);
}

#[test]
fn coverage_knee_and_word_rounding_match_an_independent_full_image_integral() {
    let b = Brush {
        size: 32.,
        spacing: 1. / 32.,
        pressure_size: false,
        hardness: 0.5,
        smudge_strength: 1.,
        ..Brush::studio_default(Tool::Smudge)
    };
    let mut grid = Grid::blank(7);
    for (i, p) in grid.pixels.iter_mut().enumerate() {
        *p = [i as u16 * 5, i as u16 * 17, (i * 63129) as u16, 65535];
    }
    let before = grid.pixels.clone();
    let mut pen = Stroke::new(b, Tool::Smudge, INK, 384);
    pen.push(point(39.5, 20.5), &mut grid);
    let contacts = pen.finish_at(point(42.5, 20.5), &mut grid);
    assert_eq!(contacts.len(), 4);
    assert_eq!(contacts[3].pickup.unwrap().count, 4);
    for y in 0..H {
        for x in 0..W {
            let mut mask = 0.;
            for center in 39..=42 {
                let radius = (x as f64 - f64::from(center)).hypot(y as f64 - 20.);
                let edge = ((radius - 8.) / 8.).clamp(0., 1.);
                let level = if edge < 0.48 {
                    255. - 124. * edge / 0.48
                } else {
                    131. * (1. - edge) / 0.52
                };
                mask = (mask + (65535. - mask) * (level / 255.)).round();
            }
            let from = before[y * W + x.saturating_sub(3)];
            let mut expected = before[y * W + x];
            let wet = mask / 65535. * 0.83;
            for k in 0..3 {
                expected[k] = ((1. - wet) * f64::from(expected[k]) + wet * f64::from(from[k])).round() as u16;
            }
            assert_eq!(grid.at(x, y), expected, "at {x},{y} with coverage {mask}");
        }
    }
}

#[test]
fn sparse_contact_accumulates_motion_across_a_corner_without_a_spurious_lift() {
    let b = Brush {
        size: 16.,
        spacing: 0.25,
        pressure_size: false,
        ..Brush::studio_default(Tool::Smudge)
    };
    let mut grid = Grid::blank(3);
    let mut pen = Stroke::new(b.clone(), Tool::Smudge, INK, 9);
    let mut sampler = PreviewSampler::new(b, Tool::Smudge, INK, 9, grid.size());
    let mut marks = vec![];
    let mut live = vec![];
    for p in [
        point(20.5, 20.5),
        point(21.5, 20.5),
        point(22.5, 20.5),
        point(22.5, 22.5),
    ] {
        pen.push_into(p, &mut grid, &mut marks);
        sampler.push_into(p, &mut live);
    }
    let end = point(22.5, 23.5);
    assert!(pen.finish_at(end, &mut grid).is_empty());
    sampler.finish_at_into(end, &mut live);
    assert_eq!(marks, live);
    let offsets: Vec<_> = marks.iter().filter_map(|d| d.pickup.map(|p| p.source)).collect();
    assert_eq!(offsets, [[-1., 0.], [-1., -2.]]);
}

#[test]
fn diagonal_blur_reversals_and_selection_holes_match_the_scalar_reference() {
    for (blur, mask_mode, locked) in [
        (0., false, false),
        (0.8, false, true),
        (1., true, false),
    ] {
        let mut field = Grid::blank(1);
        for (i, p) in field.pixels.iter_mut().enumerate() {
            *p = [(i * 937) as u16, (i * 217) as u16, 4357, (i * 997) as u16];
        }
        field.mask_paint = mask_mode;
        field.locked = locked;
        field.mask = Some((0..W*H).map(|i| if i % 13 == 0 { 0 } else { 33171 }).collect());
        let before = field.pixels.clone();
        let mut slow = field.clone();
        slow.span = W;
        let b = Brush {
            smudge_blur: blur,
            pressure_curve: 1.3,
            ..Brush::studio_default(Tool::Smudge)
        };
        let mut fast = Stroke::new(b.clone(), Tool::Smudge, INK, 9);
        let mut reference = Stroke::new(b, Tool::Smudge, INK, 9).scalar_reference();
        for p in [
            InkPoint::new(-5.5, -2.5, 0.35, 0),
            InkPoint::new(23.75, 16.75, 0.99, 8000),
            InkPoint::new(39.5, 12.125, 0.13, 9000),
            InkPoint::new(8.125, 41.5, 0.8, 11000),
        ] {
            assert_eq!(fast.push(p, &mut field), reference.push(p, &mut slow));
        }
        let end = point(85.5, 30.25);
        assert_eq!(fast.finish_at(end, &mut field), reference.finish_at(end, &mut slow));
        assert_eq!(field.pixels, slow.pixels);
        assert_ne!(field.pixels, before);
        for (i, p) in field.pixels.iter().enumerate() {
            if locked {
                assert_eq!(p[3], before[i][3]);
            }
            if mask_mode {
                assert_eq!(&p[..3], &before[i][..3]);
            }
            if i % 13 == 0 {
                assert_eq!(*p, before[i]);
            }
        }
    }
}
