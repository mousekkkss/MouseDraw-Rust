use super::*;

fn plain() -> Brush {
    Brush {
        size: 8., pressure_size: false, contact: Contact::Legacy,
        tip: Some(Texture::new(1, 1, vec![65535]).unwrap()),
        controls: Controls { ribbon: Some(Ribbon::default()), ..Default::default() },
        ..Default::default()
    }
}

fn images() -> Brush {
    let solid = |pixel| Texture::colored(1, 1, vec![pixel]).unwrap();
    let mut b = plain();
    b.tip = None;
    b.sequence = Some(TipSequence {
        tips: vec![solid([7411, 0, 19, 65535]), solid([23, 0, 53274, 65535])],
        ..Default::default()
    });
    b.controls.ribbon.as_mut().unwrap().aspect = vec![1., 2.];
    b
}

#[test]
fn horizontal_strip_has_one_deposit_per_pixel_and_no_diagonal_or_repeat_seams() {
    for high in [false, true] {
        for span in [1, 17, 83] {
            let mut b = plain();
            b.flow = 0.5;
            b.opacity = 0.5;
            let mut g = Grid::blank(span);
            let mut pen = Stroke::new(b.for_precision(high), Tool::Brush, INK, 16);
            pen.push(point(4., 20.), &mut g);
            pen.push(point(13.5, 20.), &mut g);
            pen.push(point(51., 20.), &mut g);
            pen.finish_at(point(68., 20.), &mut g);
            for y in 0..H {
                for x in 0..W {
                    let visible = (4..68).contains(&x) && (16..24).contains(&y);
                    let expected = if visible { [INK[0], INK[1], INK[2], 16384] } else { [0; 4] };
                    assert_eq!(g.at(x,y), expected, "{x}/{y} high={high} span={span}");
                }
            }
        }
    }
}

#[test]
fn sequence_advances_once_per_whole_image_not_per_pointer_or_repeat_fragment() {
    for span in [3, 80] {
        for split in [false, true] {
            let mut g = Grid::blank(span);
            let mut pen = Stroke::new(images(), Tool::Brush, INK, 13);
            pen.push(point(4., 20.), &mut g);
            if split {
                for x in [4.25, 6.5, 11.5, 12., 22.3, 42., 45.13] {
                    pen.push(point(x,20.), &mut g);
                }
            }
            pen.finish_at(point(68.,20.), &mut g);
            for x in 4..68 {
                let expected = if (x - 4) % 24 < 8 { [7411,0,19,65535] } else { [23,0,53274,65535] };
                assert_eq!(g.at(x,20), expected, "x={x} span={span} split={split}");
            }
        }
    }
}

#[test]
fn isolated_tap_preserves_source_aspect_and_uses_original_contact_width() {
    let mut b = plain();
    b.pressure_size = true;
    b.controls.ribbon.as_mut().unwrap().aspect = vec![2.];
    let mut g = Grid::blank(7);
    let mut pen = Stroke::new(b, Tool::Brush, INK, 12);
    pen.push(point(40.,20.), &mut g);
    assert_eq!(g.writes, 0);
    pen.finish_at(InkPoint::new(40.,20.,0.,9000), &mut g);
    for y in 0..H {
        for x in 0..W {
            let inside = (38..42).contains(&x) && (16..24).contains(&y);
            assert_eq!(g.at(x,y), if inside { INK } else { [0;4] });
        }
    }
}

#[test]
fn image_orientation_and_color_are_preserved_down_to_the_low_word() {
    let colors = [
        [1,2,3,61111], [4,5,6,49271],
        [7,8,9,39872], [10,11,12,33741],
    ];
    let mut b = plain();
    b.tip = Texture::colored(2, 2, colors.to_vec());
    for bits in 0..4 {
        let r = b.controls.ribbon.as_mut().unwrap();
        r.flip_x = bits & 1 != 0;
        r.flip_y = bits & 2 != 0;
        let mut g = Grid::blank(5);
        run(&mut g, Tool::Brush, b.clone(), &[point(40.,4.), point(40.,12.)]);
        for (i, (x,y)) in [(36,4), (43,4), (36,11), (43,11)].into_iter().enumerate() {
            assert_eq!(g.at(x,y), colors[bits ^ i], "flip={bits} corner={i}");
        }
    }
}

#[test]
fn a_gap_keeps_phase_while_selection_symmetry_and_eraser_use_real_planes() {
    let mut g = Grid::blank(11);
    g.mask = Some(vec![32768; W * H]);
    let mut b = images();
    b.flow = 0.5;
    b.symmetry = Symmetry::X;
    let mut pen = Stroke::new(b, Tool::Brush, INK, 991);
    pen.push(point(41.5,1.), &mut g);
    pen.push(point(41.5,6.), &mut g);
    pen.start_segment();
    pen.push(point(41.5,24.), &mut g);
    pen.finish_at(point(41.5,39.), &mut g);
    assert_eq!(g.at(41,4), [7411,0,19,16384]);
    assert_eq!(g.at(41,20), [0;4]);
    assert_eq!(g.at(41,26), [7411,0,19,16384]);
    assert_eq!(g.at(41,27), [23,0,53274,16384]);
    g.mask_paint = true;
    run(&mut g, Tool::Eraser, plain(), &[point(37.,4.), point(49.,4.)]);
    assert_eq!(g.at(41,4)[3], 8192);
}

#[test]
fn replay_after_pressure_turn_and_independent_mask_matches_direct_lift() {
    let points = [
        InkPoint::new(2., 16., 0.4, 0), InkPoint::new(52., 29., 0.95, 4000),
        InkPoint::new(13.2, 15.1, 0.55, 7000), InkPoint::new(34., -1., 0.61, 11000),
        InkPoint::new(79., 11., 0.1, 13000),
    ];
    for high in [false, true] {
        let mut b = images().for_precision(high);
        b.pressure_size = true;
        b.taper_end = 11.;
        b.taper_unit = TaperUnit::Pixels;
        b.dual = Some(DualTip {
            ratio: 1., hardness: 0.65,
            independent: Some(DualStroke { scatter: 0., ..Default::default() }),
            ..Default::default()
        });
        let mut a = Grid::blank(4);
        let mut z = Grid::blank(23);
        run(&mut a, Tool::Brush, b.clone(), &points);
        let mut pen = Stroke::new(b, Tool::Brush, INK, 17);
        for p in &points[..4] { pen.push(*p, &mut z); }
        pen.finish_at(points[4], &mut z);
        assert!(a.pixels == z.pixels);
        assert!(a.pixels.iter().any(|p| p[3] > 0));
    }
}

#[test]
fn coincident_tap_and_crossing_masks_preserve_the_original_colour_without_a_second_coat() {
    let red = [65000, 7, 411, 65535];
    let blue = [23, 71, 61651, 65535];
    for high in [false, true] {
        let mut b = plain().for_precision(high);
        b.tip = Texture::colored(1, 2, vec![red, blue]);
        b.flow = 0.5;
        for mode in [Symmetry::Y, Symmetry::XY, Symmetry::Radial(4)] {
            b.symmetry = mode;
            let mut g = Grid::blank(5);
            run(&mut g, Tool::Brush, b.clone(), &[point(41.5, 21.5)]);
            assert_eq!(g.at(41,18), [65000, 7, 411, 32768]);
            assert_eq!(g.at(41,24), [23, 71, 61651, 32768]);
        }
        b.symmetry = Symmetry::XY;
        b.tip = Texture::new(1, 1, vec![65535]);
        b.dual = Some(DualTip {
            ratio: 1., scale: 1., hardness: 1.,
            independent: Some(DualStroke {
                press: false, flow: 0.5, scatter: 0., ..Default::default()
            }),
            ..Default::default()
        });
        let mut mask = Grid::blank(17);
        mask.mask_paint = true;
        let mut pen = Stroke::new(b, Tool::Brush, [65535;4], 37);
        pen.push(point(41.5,21.5), &mut mask);
        pen.finish(&mut mask);
        assert_eq!(mask.at(41,21)[3], 16384);
    }
}

#[test]
fn asymmetric_image_projects_both_sides_and_retracing_one_direction_still_accumulates() {
    let mut b = plain();
    b.flow = 0.5;
    b.symmetry = Symmetry::X;
    b.tip = Texture::new(2, 1, vec![65535, 0]);
    let mut g = Grid::blank(7);
    run(&mut g, Tool::Brush, b.clone(), &[point(41.5, 4.), point(41.5, 33.)]);
    assert_eq!(g.at(38,16)[3], 32768);
    assert_eq!(g.at(44,16)[3], 32768);
    b.tip = Texture::new(1, 1, vec![65535]);
    let mut pen = Stroke::new(b, Tool::Brush, INK, 17);
    for y in [4., 33., 4.] { pen.push(point(16.,y), &mut g); }
    pen.finish(&mut g);
    assert_eq!(g.at(16,16)[3],49152);
}

#[test]
fn a_pressure_sensitive_tap_selects_its_image_before_the_zero_pressure_release() {
    let mut b = images();
    b.sequence.as_mut().unwrap().mode = SequenceMode::Pressure;
    let mut g = Grid::blank(4);
    let mut s = Stroke::new(b, Tool::Brush, INK, 1);
    s.push(point(40.,20.), &mut g);
    s.finish_at(InkPoint::new(40.,20.,0.,2211), &mut g);
    assert_eq!(g.at(40,20),[23,0,53274,65535]);
}

#[test]
fn continuous_width_ignores_particle_projection_and_preserves_image_seams() {
    for high in [false,true] {
        let mut base = images();
        base.flow = 0.5;
        base.opacity = 0.5;
        let mut b = base.clone();
        b.controls.ribbon.as_mut().unwrap().stable_width = true;
        b.projection = true;
        b.fixed_tilt_x = Some(b.max_tilt);
        b.size_jitter = 1.;
        b.angle_jitter = 2.;
        b.flow_jitter = 0.93;
        b.bleed_spread = 0.9;
        b.bleed_glaze = 0.71;
        b.dryout = 0.87;
        b.scatter = 0.91;
        b.count = 4;
        let stroke = |brush:Brush,seed,span,split| {
            let mut g = Grid::blank(span);
            let mut pen = Stroke::new(brush.for_precision(high),Tool::Brush,INK,seed);
            pen.push(point(4.,20.),&mut g);
            if split {
                for x in [9.,11.,16.,30.,53.] {
                    pen.push(point(x,20.),&mut g);
                }
            }
            pen.finish_at(point(68.,20.),&mut g);
            g
        };
        let reference = stroke(base,17,19,false);
        assert_eq!(reference.at(5,16)[3],16384);
        assert_eq!(reference.at(5,15)[3],0);
        assert_ne!(reference.at(5,20),reference.at(13,20));
        for (seed,span,split) in [(17,3,true),(23,1,false),(11,W,true)] {
            assert!(stroke(b.clone(),seed,span,split).pixels == reference.pixels);
        }
        b.controls.ribbon.as_mut().unwrap().stable_width = false;
        assert!(stroke(b,17,5,false).pixels != reference.pixels);
    }
}

#[test]
fn continuous_width_retains_pressure_tilt_roundness_and_transfer_drivers() {
    for high in [false,true] {
        let mut b = plain();
        b.controls.ribbon.as_mut().unwrap().stable_width = true;
        b.size = 40.;
        b.pressure_size = true;
        b.minimum_size = 0.;
        b.pressure_opacity = true;
        b.flow = 0.8;
        b.tilt = true;
        b.ratio = 0.5;
        b.dynamics.tilt_flow = Curve(vec![[0.,1.],[1.,0.25]]);
        b.controls.roundness.push(Driver { source:InputSource::Pressure, minimum:0.2, ..Default::default() });
        b.controls.opacity.push(Driver { source:InputSource::Tilt, ..Default::default() });
        b.fixed_tilt_x = Some(b.max_tilt);
        let mut g = Grid::blank(7);
        let mut pen = Stroke::new(b.for_precision(high), Tool::Brush, INK, 31);
        let d = pen.push(InkPoint::new(5.,20.,0.5,1),&mut g)[0];
        // Width = 40 * 0.5 * 1.86 * 0.5 * 0.6. Projecting a second
        // time would incorrectly narrow a 11.16 pixel strip to 3.68.
        assert!((2.*d.radius*d.ratio-11.16).abs() < 1.0e-5);
        assert!((d.flow-0.1).abs() < 1.0e-6);
        assert_eq!(d.ceiling,1.);
        pen.finish_at(InkPoint::new(54.,20.,0.5,9001),&mut g);
        assert!(g.at(28,15)[3] > 0);
        assert_eq!(g.at(28,12)[3],0);
    }
}

#[test]
fn continuous_roundness_takes_its_own_roll_without_a_particle_draw() {
    let mut b = plain();
    b.controls.ribbon.as_mut().unwrap().stable_width = true;
    b.controls.roundness.push(Driver { jitter:0.75, ..Default::default() });
    b.size_jitter = 0.9;
    b.angle_jitter = 0.27;
    let mut grid = Grid::blank(4);
    let mut pen = Stroke::new(b,Tool::Brush,INK,0x5ac2_991c);
    let mut marks = pen.push(point(10.,17.),&mut grid);
    marks.extend(pen.push(point(14.,17.),&mut grid));
    assert_eq!(marks.len(),3);
    for (dab,word) in marks.iter().zip([270369u32,67634689,2647435461]) {
        let roll = (f64::from(word)/4294967296.) as f32;
        assert_eq!(dab.ratio,1.-0.75*roll);
        assert_eq!(dab.radius,4.);
    }
}

#[test]
fn older_native_ribbons_round_trip_without_an_added_switch() {
    let mut b = images().normalized();
    let old = serde_json::to_value(&b).unwrap();
    assert!(old["controls"]["ribbon"].get("stable_width").is_none());
    assert_eq!(serde_json::from_value::<Brush>(old.clone()).unwrap(),b);
    b.controls.ribbon.as_mut().unwrap().stable_width = true;
    let stored = serde_json::to_vec(&b.style_only()).unwrap();
    let restored = serde_json::from_slice::<Brush>(&stored).unwrap().with_resources_from(&b);
    assert_eq!(restored,b);
    assert!(!restored.supports_ink6());
    b.controls.ribbon.as_mut().unwrap().stable_width = false;
    assert_eq!(serde_json::to_value(&b).unwrap(),old);
}

#[test]
fn serialized_recipe_is_bounded_and_style_only_never_manufactures_a_source() {
    let b = images().normalized();
    assert!(b.has_ribbon() && !b.supports_ink6());
    let style = b.style_only();
    assert!(!style.has_ribbon());
    let loaded: Brush = serde_json::from_slice(&serde_json::to_vec(&style).unwrap()).unwrap();
    assert_eq!(loaded.with_resources_from(&b), b);
    let bad = serde_json::json!({"aspect":vec![1.;25]});
    assert!(serde_json::from_value::<Ribbon>(bad).is_err());
    for ratio in [-1., 0., 65.] {
        assert!(serde_json::from_value::<Ribbon>(serde_json::json!({"aspect":[ratio]})).is_err());
    }
}
