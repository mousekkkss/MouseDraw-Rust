use super::*;
use crate::dynamics::{Signals, Streams};

fn pair() -> Brush {
    Brush {
        size: 8., hardness: 1., pressure_size: false, spacing: 0.5, contact: Contact::Legacy,
        flow: 0.5,
        dual: Some(DualTip {
            scale: 1., ratio: 1., hardness: 1.,
            independent: Some(DualStroke {
                flow: 0.25, spacing: 0.25, scatter: 0., press: false,
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn second(b: &mut Brush) -> &mut DualStroke {
    b.dual.as_mut().unwrap().independent.as_mut().unwrap()
}

#[test]
fn a_late_secondary_mark_changes_old_pigment_without_repeating_primary_flow() {
    // A = 1/2 every 4 px, B = 1/4 every 2 px. At x=32.5 their hit
    // counts are (1,1), (1,2), (2,3). The middle sample has no A dab.
    for high in [false, true] {
        let b = pair().for_precision(high);
        let mut grid = Grid::blank(3);
        let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 7);
        let mut preview = PreviewSampler::new(b, Tool::Brush, INK, 7, grid.size());
        for (x, count, alpha) in [(30.5, 1, 8192), (32.5, 0, 14336), (34.5, 1, 28416)] {
            let p = point(x, 20.5);
            let visible = pen.push(p, &mut grid);
            let mut path = vec![];
            preview.push_into(p, &mut path);
            assert_eq!(path, visible);
            assert_eq!(visible.len(), count);
            assert_eq!(grid.at(32, 20), [INK[0], INK[1], INK[2], alpha]);
        }
        assert!(pen.finish_at(point(35.5, 20.5), &mut grid).is_empty());
        assert_eq!(grid.at(32, 20)[3], 28416);
    }
}

#[test]
fn b_only_tiles_survive_until_a_arrives_and_subtraction_can_restore_the_base() {
    for high in [false, true] {
        let mut b = pair().for_precision(high);
        b.size = 6.;
        b.spacing = 1.5;
        second(&mut b).spacing = 1.;
        let mut grid = Grid::blank(7);
        let mut pen = Stroke::new(b, Tool::Brush, INK, 13);
        pen.push(point(27.5, 20.5), &mut grid);
        assert!(pen.push(point(33.5, 20.5), &mut grid).is_empty());
        assert_eq!(grid.at(34, 20), [0; 4]);
        pen.finish_at(point(36.5, 20.5), &mut grid);
        assert_eq!(grid.at(34, 20)[3], 8192);

        let mut b = pair().for_precision(high);
        b.dual.as_mut().unwrap().mode = DualMode::Subtract;
        second(&mut b).flow = 0.375;
        let original = [13, 28001, 55009, 49713];
        for (tool, mask) in [(Tool::Brush, false), (Tool::Eraser, false), (Tool::Eraser, true)] {
            grid.pixels.fill(original);
            grid.mask_paint = mask;
            let mut pen = Stroke::new(b.clone(), tool, INK, 17);
            pen.push(point(30.5, 20.5), &mut grid);
            assert_ne!(grid.at(32, 20), original);
            assert!(pen.push(point(32.5, 20.5), &mut grid).is_empty());
            assert_eq!(grid.at(32, 20), original);
        }
    }
}

#[test]
fn an_airbrush_pulse_accumulates_the_second_mask_even_on_a_stationary_release() {
    for high in [false, true] {
        let mut b = pair().for_precision(high);
        b.airbrush_hz = 10.;
        b.spray_flow = 1.;
        let mut grid = Grid::blank(3);
        let mut pen = Stroke::new(b, Tool::Brush, INK, 7);
        pen.push(InkPoint::new(32.5, 20.5, 1., 1), &mut grid);
        assert_eq!(grid.at(32, 20)[3], 8192);
        pen.finish_at(InkPoint::new(32.5, 20.5, 1., 150_001), &mut grid);
        // (1 - 0.5²) * (1 - 0.75²) of full density.
        assert_eq!(grid.at(32, 20)[3], 21504);
    }
}

#[test]
fn paired_head_uses_selection_and_peak_ceiling_only_once_after_mask_intersection() {
    for high in [false, true] {
        let mut b = pair().for_precision(high);
        b.opacity = 0.5;
        b.controls.opacity = vec![Driver { source: InputSource::Pressure, ..Default::default() }];
        let mut grid = Grid::blank(5);
        let mut mask = vec![32768; W * H];
        mask[20 * W + 31] = 0;
        grid.mask = Some(mask);
        grid.mask_paint = true;
        let mut pen = Stroke::new(b, Tool::Brush, [65535; 4], 7);
        pen.push(InkPoint::new(32.5, 20.5, 0.5, 1), &mut grid);
        assert_eq!(grid.at(31, 20), [0; 4]);
        assert_eq!(grid.at(32, 20), [0, 0, 0, 1024]);
        pen.finish_at(InkPoint::new(36.5, 20.5, 1., 9_001), &mut grid);
        assert_eq!(grid.at(34, 20)[3], 7104);
    }
}

#[test]
fn secondary_tangent_rewinds_down_and_the_unconfirmed_tip_leaves_no_ghost() {
    for high in [false, true] {
        let mut b = pair().for_precision(high);
        b.dual.as_mut().unwrap().ratio = 0.25;
        b.fixed_angle = Some(0.);
        second(&mut b).follow = true;
        let mut grid = Grid::blank(3);
        let mut pen = Stroke::new(b, Tool::Brush, INK, 7);
        pen.push(point(32.5, 20.5), &mut grid);
        assert_eq!(grid.at(35, 20)[3], 8192);
        assert_eq!(grid.at(32, 23)[3], 0);
        pen.finish_at(point(32.5, 21.5), &mut grid);
        assert_eq!(grid.at(35, 20)[3], 0);
        assert_eq!(grid.at(32, 23)[3], 8192);
    }
}

#[test]
fn secondary_sensor_drivers_have_a_separate_fade_counter_and_random_stream() {
    let term = |source| Driver { source, ..Default::default() };
    let mut b = pair();
    b.fade_steps = 4;
    b.minimum_size = 0.;
    b.size = 64.;
    let head = second(&mut b);
    head.press = true;
    head.count = 8;
    head.diameter = vec![term(InputSource::Off), term(InputSource::Tilt), term(InputSource::Speed)];
    head.amount = vec![term(InputSource::Fade), term(InputSource::Progress)];
    head.spread = vec![term(InputSource::Pressure)];
    head.scatter = 1.;
    head.both = false;
    let signal = Signals {
        point: InkPoint { tilt_y: b.max_tilt * 0.5, ..InkPoint::new(20., 18., 0.5, 1) },
        distance: 5., total: Some(10.), direction: 0., initial: None, speed: 0.5,
        continuous: false, spray: false,
    };
    let b = b.normalized();
    let mut streams = Streams::new(5);
    for n in [4, 3, 2, 1] {
        let mut contacts = vec![];
        let pitch = b.secondary_marks(signal, 5, &mut streams, |m| contacts.push(m));
        assert_eq!(pitch, 2.);
        assert_eq!(contacts.len(), n);
        for mark in contacts {
            assert!(mark.secondary());
            assert_eq!(mark.dab.radius, 4.);
            assert_eq!(mark.dab.x, 20.);
            assert!((14.0..=22.).contains(&mark.dab.y));
        }
    }
    let mut b = b;
    b.hue_jitter = 0.6;
    b.controls.flow = vec![term(InputSource::Fade)];
    b.scatter = 0.25;
    let first = b.evaluate(signal, 5, &mut streams, INK).0.dab;
    let reference = b.evaluate(signal, 5, &mut Streams::new(5), INK).0.dab;
    assert_eq!(first, reference);
}

#[test]
fn two_mask_smudge_waits_for_motion_and_mirrors_the_pickup_direction() {
    for high in [false, true] {
        let mut b = pair().for_precision(high);
        b.flow = 1.;
        second(&mut b).flow = 1.;
        b.smudge_strength = 1.;
        b.drag = 0.5;
        b.symmetry = Symmetry::X;
        let mut grid = Grid::blank(3);
        grid.pixels.fill([0, 0, 0, 65535]);
        for x in [31, W - 32] {
            grid.pixels[20 * W + x] = [65535, 0, 0, 65535];
        }
        let mut pen = Stroke::new(b, Tool::Smudge, INK, 7);
        pen.push(point(31.5, 20.5), &mut grid);
        assert_eq!(grid.writes, 0);
        pen.finish_at(point(32.5, 20.5), &mut grid);
        for x in [32, W - 33] {
            assert_eq!(grid.at(x, 20), [54394, 0, 0, 65535]);
        }
    }
}

#[test]
fn two_a16_masks_do_not_round_up_to_a_false_half_integer() {
    for high in [false, true] {
        let mut b = pair().for_precision(high);
        b.flow = 65534. / 65535.;
        second(&mut b).flow = 32768. / 65535.;
        let mut grid = Grid::blank(5);
        run(&mut grid, Tool::Brush, b, &[point(31.5, 20.5)]);
        // 65534 * 32768 / 65535 = 32767.49999...
        assert_eq!(grid.at(31, 20), [INK[0], INK[1], INK[2], 32767]);
    }
}

#[test]
fn empty_secondary_overlap_cannot_erase_a_previous_smudge_arm() {
    for high in [false, true] {
        for mask in [false, true] {
            let mut b = pair().for_precision(high);
            b.size = 12.;
            b.flow = 1.;
            b.dual.as_mut().unwrap().scale = 0.25;
            second(&mut b).flow = 1.;
            second(&mut b).spacing = 1.;
            b.smudge_strength = 1.;
            b.drag = 0.5;
            b.symmetry = Symmetry::X;
            let mut grid = Grid::blank(5);
            grid.mask_paint = mask;
            grid.pixels.fill([0, 0, 0, if mask { 0 } else { 65535 }]);
            for x in [39, W - 40] {
                grid.pixels[20 * W + x] = [65535, 0, 0, 65535];
            }
            let mut pen = Stroke::new(b, Tool::Smudge, INK, 7);
            pen.push(point(39.5, 20.5), &mut grid);
            pen.finish_at(point(40.5, 20.5), &mut grid);
            let channel = if mask { 3 } else { 0 };
            // Both 12 px primary heads overlap, but only one of the
            // 3 px secondary heads can contribute on each side.
            for x in [40, W - 41] { assert_eq!(grid.at(x, 20)[channel], 54394); }
        }
    }
}

#[test]
fn three_term_drivers_normalize_once_and_old_named_duals_stay_unextended() {
    let mut b = pair();
    let head = second(&mut b);
    head.spacing = f32::NAN;
    head.scatter = 99.;
    head.count = 400;
    head.flow = -1.;
    head.spread = vec![Driver { source: InputSource::Speed, ..Default::default() }; 18];
    let b = b.normalized();
    assert_eq!(b.clone().normalized(), b);
    let head = b.second().unwrap().1;
    assert_eq!((head.spacing, head.scatter, head.count, head.flow), (0.23, 5., 12, 0.));
    assert_eq!(head.spread.len(), 3);
    let json = serde_json::to_vec(&b).unwrap();
    assert_eq!(serde_json::from_slice::<Brush>(&json).unwrap(), b);
    assert!(!b.supports_ink6());
    let mut old = b;
    old.dual.as_mut().unwrap().strength = 0.;
    assert!(!old.independent_dual() && !old.supports_ink6());
    old.dual.as_mut().unwrap().independent = None;
    assert!(old.supports_ink6());
    let value = serde_json::to_value(&old).unwrap();
    assert!(value["dual"].get("independent").is_none());
    assert_eq!(serde_json::from_value::<Brush>(value).unwrap(), old);
    let sparse: DualTip = serde_json::from_str(r#"{"ratio":0.5}"#).unwrap();
    assert_eq!(sparse, DualTip { ratio: 0.5, ..Default::default() });
}
