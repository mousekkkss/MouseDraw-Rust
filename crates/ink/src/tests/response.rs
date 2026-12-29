//! Synthetic packet contracts. Numbers below are calculated from packet
//! geometry and tool settings, not captured from a device or saved artwork.
use super::*;

fn packet(x: f32, pressure: f32, ms: u64) -> InkPoint {
    InkPoint::new(x, 20.5, pressure, ms * 1000)
}

#[test]
fn fixed_sensor_duplicates_never_advance_position_or_velocity() {
    let b = Brush {
        fixed_pressure: Some(0.75),
        fixed_tilt_x: Some(0.),
        fixed_tilt_y: Some(0.4),
        follow_azimuth: true,
        stabilization: 0.65,
        ..Brush::studio_default(Tool::Brush)
    };
    let mut field = Grid::blank(5);
    let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 31);
    let mut sampler = PreviewSampler::new(b, Tool::Brush, INK, 31, field.size());
    let mut actual = vec![];
    let mut preview = vec![];
    for p in [packet(7.5, 0.16, 0), packet(8.5, 0.84, 8)] {
        pen.push_into(p, &mut field, &mut actual);
        sampler.push_into(p, &mut preview);
    }
    let predicted = pen.predict(4000).unwrap();
    let writes = field.writes;
    for p in [packet(8.5, 0.84, 8), packet(8.5, 0.12, 8)] {
        pen.push_into(p, &mut field, &mut actual);
        sampler.push_into(p, &mut preview);
    }
    assert_eq!(actual.len(), 2);
    assert_eq!(field.writes, writes);
    assert_eq!(pen.predict(4000), Some(predicted));
    assert_eq!(sampler.predict(4000), Some(predicted));
    assert_eq!(actual, preview);
    assert_eq!(predicted.pressure, 0.75);
    assert!((predicted.azimuth - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
}

#[test]
fn speed_uses_the_measured_segment_clock_not_the_number_of_dabs() {
    let mut b = Brush {
        size: 8.,
        spacing: 0.25,
        pressure_size: false,
        speed_limit: 1.,
        speed_damping: 0.5,
        ..Brush::default()
    };
    b.dynamics.velocity_flow = Curve(vec![[0., 1.], [1., 0.]]);
    let mut grid = Grid::blank(9);
    let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 17);
    let mut sampler = PreviewSampler::new(b, Tool::Brush, INK, 17, grid.size());
    let mut dabs = Vec::new();
    let mut preview = Vec::new();
    for p in [
        packet(5.5, 1., 0),
        packet(8.5, 1., 6),
        packet(12.5, 1., 8),
        packet(16.5, 1., 8),
    ] {
        pen.push_into(p, &mut grid, &mut dabs);
        sampler.push_into(p, &mut preview);
    }
    // 3/6 -> 0.25 after damping, then saturating 4/2 -> 0.625.
    // Repeated timestamp with a new location uses the 8.3333ms fallback.
    let up = packet(17.25, 1., 9);
    assert_eq!(pen.finish_at_into(up, &mut grid, &mut dabs), Some(up));
    assert_eq!(sampler.finish_sample_into(up, &mut preview), Some(up));
    assert_eq!(dabs, preview);
    let transfer = [1., 0.75, 0.375, 0.375, 0.447499, 0.447499];
    assert_eq!(dabs.len(), transfer.len());
    for (i, (dab, expected)) in dabs.iter().zip(transfer).enumerate() {
        assert_eq!(dab.x, 5.5 + i as f32 * 2.);
        assert!((dab.flow - expected).abs() < 2e-6);
    }
}

#[test]
fn pressure_noise_and_sub_spacing_up_do_not_deposit_a_second_low_flow_dot() {
    let b = Brush {
        size: 10.,
        spacing: 0.5,
        flow: 0.125,
        pressure_size: false,
        pressure_opacity: true,
        ..Brush::default()
    };
    let mut grid = Grid::blank(7);
    let mut pen = Stroke::new(b, Tool::Brush, INK, 17);
    pen.push(packet(32.5, 0.5, 0), &mut grid);
    let before = grid.pixels.clone();
    assert!(pen.push(packet(32.5, 1., 4), &mut grid).is_empty());
    assert!(pen.finish_at(packet(33.5, 1., 8), &mut grid).is_empty());
    assert_eq!(grid.at(32, 20)[3], 4096);
    assert_eq!(grid.pixels, before);
}

#[test]
fn stationary_airbrush_emits_the_scheduled_lift_even_with_a_length_profile() {
    let b = Brush {
        pressure_opacity: true,
        pressure_size: false,
        airbrush_hz: 100.,
        spray_flow: 0.5,
        taper_end: 5.,
        ..Brush::default()
    };
    let mut grid = Grid::blank(4);
    let mut pen = Stroke::new(b, Tool::Brush, INK, 17);
    let mut dabs = pen.push(packet(32.5, 0.25, 0), &mut grid);
    pen.push_into(packet(32.5, 0.5, 10), &mut grid, &mut dabs);
    dabs.extend(pen.finish_at(packet(32.5, 0.75, 20), &mut grid));
    assert_eq!(dabs.iter().map(|d| d.flow).collect::<Vec<_>>(), [0.25, 0.25, 0.375]);
}

#[test]
fn measured_lift_with_pixel_taper_matches_hand_sampled_radii_at_every_pixel() {
    let b = Brush {
        size: 10.,
        minimum_size: 0.,
        stabilization: 0.,
        taper_start: 8.,
        taper_end: 8.,
        taper_minimum: 0.25,
        ..Brush::studio_default(Tool::Brush)
    };
    let mut actual = Grid::blank(3);
    let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 17);
    pen.push(packet(10.5, 1., 0), &mut actual);
    pen.finish_at(packet(50.5, 1., 40), &mut actual);

    // A 10px pen evaluates a nonlinear envelope every 4px. Replace the
    // taper by known pressure values on an otherwise plain hard round pen.
    let points: Vec<_> = [0.25, 0.625, 1., 1., 1., 1., 1., 1., 1., 0.625, 0.25]
        .into_iter()
        .enumerate()
        .map(|(i, p)| packet(10.5 + 4. * i as f32, p, 4 * i as u64))
        .collect();
    let plain = Brush { taper_start: 0., taper_end: 0., ..b };
    let mut reference = Grid::blank(W);
    let mut slow = Stroke::new(plain, Tool::Brush, INK, 17).scalar_reference();
    for p in points {
        slow.push(p, &mut reference);
    }
    slow.finish(&mut reference);
    assert_eq!(reference.pixels, actual.pixels);
    assert_eq!(actual.at(10, 24), [0; 4]);
    assert_eq!(actual.at(30, 24), INK);
    assert_eq!(actual.at(50, 24), [0; 4]);
}
