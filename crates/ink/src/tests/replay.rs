//! Synthetic probes derived from the published slider semantics of the
//! 0.10.18 stage filter, advanced pen and direction inputs. These are
//! independent numerical expectations, with no captured pointer events.

use super::*;
use crate::{
    dynamics::{Signals, Streams},
    motion::Motion,
};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

fn close(value: f32, expected: f32) {
    assert!((value - expected).abs() < 0.0001, "{value} vs {expected}");
}

#[test]
fn stage_and_brush_pressure_keep_distinct_history_at_every_zoom() {
    // At 50% stabilization the 8 ms stage pressure retains 0.455. A second
    // 50% brush filter then operates on 0.636, 0.50738 and 0.7213579.
    // The velocity estimates on the first two moves are 0.05 and 0.08.
    let expected_x = [10., 10.545, 12. - 1.455 * 0.455 / 1.0327, 111.79, 12.21];
    for zoom in [5, 10, 15, 25, 50, 100, 200] {
        let scale = 100.0 / zoom as f32;
        let b = Brush {
            stabilization: 0.5,
            pressure_smoothing: 0.5,
            pressure_low: 0.2,
            pressure_high: 0.8,
            pressure_curve: 2.,
            minimum_size: 0.1,
            size: 20.,
            document_per_pixel: scale,
            ..Brush::default()
        };
        let mut m = Motion::default();
        let mut prior = None;
        for (i, (x, pressure, tilt)) in [
            (10., 0.2, 0_f32),
            (11., 1., 70.),
            (12., 0.4, 35.),
            (112., 0.9, 70.),
            (12., 0.3, 8.),
        ]
        .into_iter()
        .enumerate()
        {
            let p = InkPoint {
                tilt_x: tilt.to_radians(),
                ..InkPoint::new(x * scale, 6. * scale, pressure, i as u64 * 8000)
            };
            let out = m.filter(&b, Tool::Brush, prior, p);
            close(out.x / scale, expected_x[i]);
            close(out.y / scale, 6.);
            if i < 4 {
                close(out.pressure, [0.2, 0.418, 0.46269, 0.59202395][i]);
            }
            if i == 1 {
                close(out.tilt_x.to_degrees(), 38.15);
                let at = Signals {
                    continuous: false,
                    point: out,
                    distance: 0.,
                    total: None,
                    speed: 0.,
                    direction: 0.,
                    initial: None,
                    spray: false,
                };
                let radius = b.evaluate(at, 0, &mut Streams::new(0), INK).0.dab.radius;
                // r = 1 + 9 ((0.418 - 0.2) / 0.6)^2.
                close(radius, 2.1881);
            }
            if i == 2 {
                close(out.tilt_x.to_degrees(), 36.43325);
            }
            prior = Some(out);
        }
    }
}

#[test]
fn dropped_clock_restarts_the_velocity_estimator_and_fixed_mode_keeps_its_lag_cap() {
    let origin = InkPoint::new(4., 8., 0.3, 1000);
    for time in [0, 78000] {
        let b = Brush {
            stabilization: 0.5,
            ..Brush::default()
        };
        let mut motion = Motion::default();
        motion.filter(&b, Tool::Brush, None, origin);
        let fast = motion.filter(
            &b,
            Tool::Brush,
            Some(origin),
            InkPoint::new(104., 8., 1., time),
        );
        close(fast.x, 102.5);
        assert!(motion.predict(&b, 8000).is_none());
        let still = motion.filter(
            &b,
            Tool::Brush,
            Some(fast),
            InkPoint::new(104., 8., 1., time + 8000),
        );
        close(still.x, 104. - 1.5 * 0.455);
    }
    let b = Brush {
        adaptive_stabilization: false,
        stabilization: 0.5,
        ..Brush::default()
    };
    let mut motion = Motion::default();
    motion.filter(&b, Tool::Smudge, None, origin);
    let v = motion.filter(
        &b,
        Tool::Smudge,
        Some(origin),
        InkPoint::new(104., 8., 0.97, 9000),
    );
    close(v.x, 102.5);
    close(v.pressure, 0.97);
}

#[test]
fn tilt_threshold_initial_azimuth_and_fixed_angle_have_distinct_priorities() {
    let mut b = Brush {
        rotation: 0.5,
        projection: true,
        ..Brush::default()
    };
    let angle = |b: &Brush, degrees: f32| {
        let point = InkPoint {
            tilt_y: degrees.to_radians(),
            azimuth: 0.37,
            ..point(4., 8.)
        };
        let at = Signals {
            continuous: false,
            point,
            distance: 5.,
            total: None,
            speed: 0.,
            direction: FRAC_PI_2,
            initial: Some(0.85),
            spray: false,
        };
        b.evaluate(at, 0, &mut Streams::new(0), INK).0.dab.angle
    };
    close(angle(&b, 8.), FRAC_PI_4);
    close(angle(&b, 8.01), FRAC_PI_2 + FRAC_PI_4);
    b.follow_initial = true;
    close(angle(&b, 20.), 0.85);
    b.follow_azimuth = true;
    close(angle(&b, 20.), 0.37);
    b.fixed_angle = Some(PI);
    close(angle(&b, 20.), PI);
}

#[test]
fn real_lift_bypasses_both_position_and_pressure_filters_once() {
    let b = Brush {
        size: 20.,
        minimum_size: 0.1,
        hardness: 1.,
        stabilization: 1.,
        pressure_smoothing: 0.5,
        ..Brush::default()
    };
    let mut grid = Grid::blank(7);
    let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 17);
    let mut live = PreviewSampler::new(b, Tool::Brush, INK, 17, grid.size());
    let mut dabs = vec![];
    for p in [
        InkPoint::new(8.5, 10.5, 1., 0),
        InkPoint::new(9.5, 10.5, 0.6, 8000),
    ] {
        pen.push(p, &mut grid);
        live.push_into(p, &mut dabs);
    }
    assert_eq!(dabs.len(), 2);
    close(dabs[1].x, 8.59);
    close(dabs[1].radius, 9.838);
    let raw = InkPoint::new(43.5, 10.5, 0.1, 16000);
    let finish = pen.finish_at(raw, &mut grid);
    live.finish_at_into(raw, &mut dabs);
    assert_eq!(finish.len(), 1);
    assert_eq!(finish, dabs[2..]);
    close(finish[0].x, 43.5);
    close(finish[0].radius, 1.9);
    assert_eq!(grid.at(43, 10), INK);
    assert_eq!(grid.at(43, 15), [0; 4]);
}

#[test]
fn invalid_up_falls_back_to_last_contact_and_empty_up_never_creates_a_dot() {
    let b = Brush::studio_default(Tool::Brush);
    let p = point(25., 15.);
    let invalid = point(f32::NAN, 0.);
    let mut grid = Grid::blank(7);
    let mut output = vec![];
    PreviewSampler::new(b.clone(), Tool::Brush, INK, 17, grid.size())
        .finish_at_into(p, &mut output);
    assert!(output.is_empty());
    assert!(
        Stroke::new(b.clone(), Tool::Brush, INK, 17)
            .finish_at(p, &mut grid)
            .is_empty()
    );
    assert_eq!(grid.writes, 0);
    let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 17);
    pen.push(p, &mut grid);
    pen.finish_at(invalid, &mut grid);
    let mut ordinary = Grid::blank(9);
    run(&mut ordinary, Tool::Brush, b, &[p]);
    assert_eq!(ordinary.pixels, grid.pixels);
}

#[test]
fn tilted_markers_and_rotated_texture_seams_match_unclipped_scalar_rows() {
    let tex = Texture::new(8, 4, (0..32).map(|i| (i * 5171) as u16).collect()).unwrap();
    let view = tex.view(1.);
    for u in [-8.125, -0.50001, -0.125, 0., 0.125, 0.99999, 1., 17.375] {
        for v in [-6.75, -0.01, 0., 1.5] {
            assert_eq!(
                view.sample(u, v, view.repeat_mode(false)),
                view.sample(u, v, view.repeat_mode(true))
            );
        }
    }
    let path = [
        point(-4.5, 10.),
        point(11.625, 6.5),
        point(67.125, 40.25),
        point(6.25, 9.5),
    ];
    for angle in [0.001, 0.47, FRAC_PI_4, FRAC_PI_2, PI + 0.5] {
        for (ratio, textured) in [(0.015, false), (0.38, false), (0.8, true)] {
            let b = Brush {
                shape: TipShape::Rectangle,
                size: 126.,
                ratio,
                angle,
                opacity: 0.71,
                hardness: 0.91,
                spacing: 0.1,
                tip: textured.then(|| tex.clone()),
                texture: textured.then(|| tex.clone()),
                texture_scale: 0.51,
                texture_angle: PI + 0.22,
                texture_strength: 0.8,
                ..Brush::default()
            };
            let mut original = Grid::blank(11);
            for (i, pixel) in original.pixels.iter_mut().enumerate() {
                *pixel = [
                    (i * 511) as u16,
                    (i * 17) as u16,
                    (i * 541) as u16,
                    (i * 59) as u16,
                ];
            }
            let mut active = original.clone();
            run(&mut active, Tool::Brush, b.clone(), &path);
            let mut general = Stroke::new(b, Tool::Brush, INK, 17).scalar_reference();
            for p in path {
                general.push(p, &mut original);
            }
            general.finish(&mut original);
            assert_eq!(
                original.pixels, active.pixels,
                "ratio {ratio}, angle {angle}"
            );
        }
    }
}
