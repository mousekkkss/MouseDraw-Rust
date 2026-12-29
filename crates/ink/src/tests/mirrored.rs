use super::*;

#[test]
fn older_profiles_are_plain_and_arm_counts_are_bounded() {
    let mut b = serde_json::from_str::<Brush>("{}").unwrap();
    assert_eq!(b.symmetry, Symmetry::None);
    assert_eq!(b.symmetry_center,None);
    assert_eq!(b.symmetry_angle,0.);
    for (raw, n) in [(0, 2), (1, 2), (6, 6), (24, 24), (255, 24)] {
        b.symmetry = Symmetry::Radial(raw);
        b = b.normalized();
        assert_eq!(b.symmetry, Symmetry::Radial(n));
        let data = serde_json::to_vec(&b).unwrap();
        assert_eq!(
            serde_json::from_slice::<Brush>(&data).unwrap().symmetry,
            b.symmetry
        );
    }
}

#[test]
fn custom_axes_move_marks_and_deduplicate_low_flow_on_a_slanted_mirror(){
    let pivot=[16.5,18.5];
    let mut ink=Brush{size:3.,symmetry_center:Some(pivot),..Default::default()};
    for (mode,angle,expected) in [
        (Symmetry::X,0.,[9,20]),
        (Symmetry::X,std::f32::consts::FRAC_PI_2,[23,16]),
        (Symmetry::X,std::f32::consts::FRAC_PI_4,[14,11]),
        (Symmetry::Y,std::f32::consts::FRAC_PI_4,[18,25]),
        (Symmetry::Radial(4),0.7,[14,25]),
    ]{
        ink.symmetry=mode;ink.symmetry_angle=angle;
        let preset=serde_json::to_vec(&ink).unwrap();
        let brush:Brush=serde_json::from_slice(&preset).unwrap();
        assert_eq!(brush.symmetry_center,Some(pivot));
        let mut g=Grid::blank(12);
        run(&mut g,Tool::Brush,brush,&[point(23.5,20.5)]);
        assert_eq!(g.at(23,20),INK);
        assert_eq!(g.at(expected[0],expected[1]),INK,"{mode:?} {angle}");
    }
    let points=[point(22.5,12.5),point(9.5,25.5)];
    let mut a=Grid::blank(6);
    let mut b=Grid::blank(6);
    ink.symmetry_angle=std::f32::consts::FRAC_PI_4;
    ink.flow=0.35;ink.opacity=0.79;
    ink.symmetry=Symmetry::X;
    run(&mut a,Tool::Brush,ink.clone(),&points);
    ink.symmetry=Symmetry::None;
    run(&mut b,Tool::Brush,ink,&points);
    assert_eq!(a.pixels,b.pixels);
}

#[test]
fn center_does_not_recharge_flow_and_axis_motion_is_one_pen() {
    let pen = Brush {
        size: 7.,
        flow: 0.27,
        opacity: 0.75,
        ..Brush::default()
    };
    let center = point(41.5, 21.5);
    let mut plain = Grid::blank(8);
    run(&mut plain, Tool::Brush, pen.clone(), &[center]);
    assert!(plain.at(41, 21)[3] > 0);
    for symmetry in [Symmetry::X, Symmetry::Y, Symmetry::XY, Symmetry::Radial(24)] {
        let mut mirrored = Grid::blank(8);
        let brush = Brush {
            symmetry,
            ..pen.clone()
        };
        let dabs = run(&mut mirrored, Tool::Brush, brush, &[center]);
        assert_eq!(dabs.len(), 1);
        assert_eq!(plain.pixels, mirrored.pixels);
        assert_eq!(plain.writes, mirrored.writes);
    }
    let mut a = Grid::blank(11);
    let mut b = Grid::blank(11);
    let path = [point(41.5, 2.5), point(41.5, 38.5)];
    run(&mut a, Tool::Brush, pen.clone(), &path);
    run(
        &mut b,
        Tool::Brush,
        Brush {
            symmetry: Symmetry::X,
            ..pen
        },
        &path,
    );
    assert_eq!(a.pixels, b.pixels);
}

#[test]
fn quarter_turns_use_the_document_center_even_when_the_source_is_outside() {
    let pen = Brush {
        size: 4.,
        symmetry: Symmetry::Radial(4),
        ..Brush::default()
    };
    let mut grid = Grid::blank(3);
    run(&mut grid, Tool::Brush, pen.clone(), &[point(51.5, 21.5)]);
    for (x, y) in [(51, 21), (41, 31), (31, 21), (41, 11)] {
        assert_eq!(grid.at(x, y), INK);
    }
    assert_eq!(grid.at(41, 21), [0; 4]);
    let mut clipped = Grid::blank(2);
    run(&mut clipped, Tool::Brush, pen, &[point(41.5, -8.5)]);
    assert_eq!(clipped.at(71, 21), INK);
    assert_eq!(clipped.at(11, 21), INK);
    assert_eq!(clipped.at(41, 21), [0; 4]);
}

#[test]
fn mirrored_tips_reverse_color_coordinates_orientation_and_secondary_offset() {
    let pixels = (1..=12_u16)
        .map(|i| [i * 4100, 61023 - i * 3600, i, i * 4900])
        .collect();
    let tip = Texture::colored(4, 3, pixels).unwrap();
    for dual in [
        None,
        Some(DualTip {
            offset_x: 0.25,
            offset_y: -0.125,
            angle: 0.45,
            ..DualTip::default()
        }),
    ] {
        let pen = Brush {
            size: 16.,
            angle: if dual.is_some() { 0. } else { 0.39 },
            ratio: 0.74,
            tip: Some(tip.clone()),
            dual,
            symmetry: Symmetry::XY,
            ..Brush::default()
        };
        let mut grid = Grid::blank(5);
        run(&mut grid, Tool::Brush, pen, &[point(17.5, 10.5)]);
        assert!(grid.writes > 0);
        for y in 0..H {
            for x in 0..W {
                assert_eq!(grid.at(x, y), grid.at(W - 1 - x, y));
                assert_eq!(grid.at(x, y), grid.at(x, H - 1 - y));
            }
        }
    }
}

#[test]
fn axis_aligned_colored_ties_have_no_order_bias_or_extra_alpha() {
    let tip = Texture::colored(2, 1, vec![[65535, 0, 0, 65535], [0, 0, 65535, 65535]]).unwrap();
    let pen = Brush {
        size: 14.,
        flow: 0.25,
        symmetry: Symmetry::X,
        tip: Some(tip),
        ..Brush::default()
    };
    let mut grid = Grid::blank(3);
    run(&mut grid, Tool::Brush, pen, &[point(41.5, 16.5)]);
    let pixel = grid.at(39, 16);
    assert!(pixel[0] > 0 && pixel[2] > 0);
    assert!(pixel[0].abs_diff(pixel[2]) <= 1);
    assert_eq!(pixel[3], 16384);
    for x in 0..W {
        assert_eq!(grid.at(x, 16), grid.at(W - 1 - x, 16));
    }
}

#[test]
fn each_smudge_arm_drags_its_own_source_in_its_own_direction() {
    for mask_paint in [false, true] {
        let mut grid = Grid::blank(3);
        grid.mask_paint = mask_paint;
        for (i, px) in grid.pixels.iter_mut().enumerate() {
            let x = (i % W) as u16;
            *px = [x, 320, 2481, if mask_paint { x * 600 } else { 65535 }];
        }
        let brush = Brush {
            size: 12.,
            spacing: 0.25,
            smudge_strength: 1.,
            hardness: 1.,
            symmetry: Symmetry::X,
            ..Brush::default()
        };
        run(
            &mut grid,
            Tool::Smudge,
            brush,
            &[point(19.5, 21.5), point(22.5, 21.5)],
        );
        let left = grid.at(22, 21);
        let right = grid.at(W - 1 - 22, 21);
        if mask_paint {
            assert_eq!(left[3], 19 * 600);
            assert_eq!(right[3], (W as u16 - 1 - 19) * 600);
        } else {
            assert_eq!(left, [19, 320, 2481, 65535]);
            assert_eq!(right, [W as u16 - 1 - 19, 320, 2481, 65535]);
        }
    }
}

#[test]
fn every_eraser_arm_respects_the_local_selection_on_pixels_and_masks() {
    let pen = Brush {
        size: 6.,
        symmetry: Symmetry::XY,
        ..Brush::default()
    };
    for mask_paint in [false, true] {
        let mut grid = Grid::blank(5);
        grid.mask_paint = mask_paint;
        grid.pixels.fill(INK);
        grid.mask = Some(
            (0..W * H)
                .map(|i| if i % W > W / 2 { 65535 } else { 0 })
                .collect(),
        );
        run(&mut grid, Tool::Eraser, pen.clone(), &[point(12.5, 10.5)]);
        for y in [10, H - 1 - 10] {
            assert_eq!(grid.at(12, y), INK);
            assert_eq!(grid.at(W - 1 - 12, y)[3], 0);
        }
    }
    let mut clear = Grid::blank(5);
    run(&mut clear, Tool::Eraser, pen, &[point(12.5, 10.5)]);
    assert_eq!(clear.writes, 0);
}

#[test]
fn mirrored_pressure_and_real_lift_match_the_scalar_reference_across_spans() {
    let moving = [
        InkPoint::new(7.2, 7.4, 0.28, 1000),
        InkPoint::new(37.3, 17.1, 0.93, 15000),
        InkPoint::new(41.5, 21.5, 0.54, 22000),
        InkPoint::new(64.8, 18.4, 0.81, 32000),
    ];
    let up = InkPoint::new(72.3, 27.2, 0., 35000);
    for pen in [
        Brush {
            size: 21.,
            hardness: 1.,
            symmetry: Symmetry::XY,
            ..Brush::default()
        },
        Brush {
            size:13.,opacity:0.79,hardness:0.66,ratio:0.63,
            symmetry:Symmetry::XY,
            symmetry_center:Some([24.3,20.6]),
            symmetry_angle:0.83,
            ..Brush::default()
        },
        Brush {
            size: 9.25,
            shape: TipShape::Rectangle,
            ratio: 0.52,
            follow_direction: true,
            scatter: 0.16,
            angle_jitter: 0.15,
            pressure_smoothing: 0.38,
            symmetry: Symmetry::Radial(7),
            ..Brush::default()
        },
    ] {
        let pen = Brush {
            taper_end: 12.,
            ..pen
        };
        let mut fast = Stroke::new(pen.clone(), Tool::Brush, INK, 71);
        let mut slow = Stroke::new(pen, Tool::Brush, INK, 71).scalar_reference();
        let mut a = Grid::blank(5);
        let mut b = Grid::blank(W);
        let mut out = Vec::new();
        for p in moving {
            fast.push_into(p, &mut a, &mut out);
            slow.push_into(p, &mut b, &mut Vec::new());
        }
        fast.finish_at(up, &mut a);
        slow.finish_at(up, &mut b);
        assert!(a.writes > 0);
        assert_eq!(a.pixels, b.pixels);
    }
}
