//! Synthetic packet contracts. Numbers below are calculated from packet
//! geometry and tool settings, not captured from a device or saved artwork.
use super::*;

fn packet(x: f32, pressure: f32, ms: u64) -> InkPoint {
    InkPoint::new(x, 20.5, pressure, ms * 1000)
}

#[test]
fn calibrated_one_percent_window_reaches_full_size_and_flow_at_the_authored_limit() {
    let preset = Brush {
        size: 32., minimum_size: 0.25, hardness: 1.,
        pressure_low: 0.5, pressure_high: 0.51, pressure_curve: 2.,
        pressure_opacity: true, contact: Contact::Legacy, sampling: Sampling::Legacy,
        ..Brush::default()
    }.normalized();
    assert_eq!(preset.pressure_high, 0.51);
    assert_eq!(preset.clone().normalized(), preset);
    for high in [false, true] {
        let active = preset.clone().for_precision(high);
        assert_eq!(active.contact, if high { Contact::Fine } else { Contact::Standard });
        for (raw, diameter, alpha) in [(0.5, 8., 0), (0.505, 14., 16384),
            (0.51, 32., 65535), (0.52, 32., 65535)] {
            let mut grid = Grid::blank(3);
            let mut pen = Stroke::new(active.clone(), Tool::Brush, INK, 1);
            let mut live = PreviewSampler::new(active.clone(), Tool::Brush, INK, 1, grid.size());
            let sensor = packet(32.5, raw, 1);
            let up = packet(32.5, raw, 2);
            let mut dabs = pen.push(sensor, &mut grid);
            let mut shown = vec![];
            live.push_into(sensor, &mut shown);
            dabs.extend(pen.finish_at(up, &mut grid));
            live.finish_at_into(up, &mut shown);
            assert_eq!(dabs, shown);
            assert_eq!(grid.at(32,20)[3], alpha);
            assert_eq!(active.size * active.size_response(raw), diameter);
            if alpha == 0 {
                assert!(dabs.is_empty());
            } else {
                assert_eq!(dabs.len(), 1);
                assert_eq!(dabs[0].radius * 2., diameter);
            }
        }
    }
    let minimum = Brush { pressure_low:0., pressure_high:0.001, ..preset.clone() }.normalized();
    assert_eq!(minimum.pressure_high, 0.02);
    let reversed = Brush { pressure_low:0.98, pressure_high:0.7, ..preset }.normalized();
    assert_eq!(reversed.pressure_high, 0.99);
}

#[test]
fn vertical_pressure_edges_keep_both_sides_and_rgba16_pixels() {
    let edge = Curve(vec![[0.,0.25],[0.5,0.25],[0.5,0.75],[1.,0.75]]);
    let mut brush = Brush {
        sampling: Sampling::Legacy, contact: Contact::Legacy,
        size: 32., minimum_size: 0., hardness: 1., ..Brush::default()
    };
    brush.dynamics.size = edge.clone();
    brush.dynamics.flow = edge.clone();
    let preset = brush.normalized();
    assert_eq!(preset.dynamics.size, edge);
    assert_eq!(preset.clone().normalized(), preset);
    for high in [false,true] {
        let active = preset.clone().for_precision(high);
        assert_eq!(active.sampling, if high {Sampling::Native} else {Sampling::Classic});
        for (raw, fraction, alpha) in [(0.25,0.25,16384),(0.5,0.25,16384),
            (0.5_f32.next_up(),0.75,49151),(0.75,0.75,49151)] {
            let mut grid=Grid::blank(9);
            let mut pen=Stroke::new(active.clone(),Tool::Brush,INK,14);
            let mut live=PreviewSampler::new(active.clone(),Tool::Brush,INK,14,grid.size());
            let p=packet(32.5,raw,1);
            let mut preview=Vec::new();
            live.push_into(p,&mut preview);
            let dabs=pen.push(p,&mut grid);
            assert_eq!(dabs,preview);
            assert_eq!(dabs.len(),1);
            assert_eq!(dabs[0].radius,16.*fraction);
            assert_eq!(dabs[0].flow,fraction);
            assert_eq!(grid.at(32,20),[INK[0],INK[1],INK[2],alpha]);
            assert_eq!(grid.at(40,20)[3],if raw>0.5 {alpha} else {0});
        }
    }
}

#[test]
fn tied_channels_and_repaired_invalid_curves_normalize_idempotently() {
    let mut b=Brush::default();
    b.controls.opacity.push(Driver{
        source:InputSource::Pressure,
        curve:Curve(vec![[0.,0.],[0.,0.5],[1.,0.5],[1.,1.]]),
        ..Driver::default()
    });
    b.dynamics.velocity_flow=Curve(vec![[2.,1.],[f32::NAN,1.],[0.4,0.2],
        [0.4,0.8],[0.3,f32::INFINITY],[-1.,0.]]);
    let b=b.normalized();
    assert_eq!(b.dynamics.velocity_flow.0,[[0.,0.],[0.4,0.8],[1.,1.]]);
    let edge=&b.controls.opacity[0].curve;
    assert_eq!(edge.0.len(),4);
    assert_eq!(edge.sample(0.),0.);
    assert_eq!(edge.sample(0.0001),0.5);
    assert_eq!(edge.sample(1.),0.5);
    let bytes=serde_json::to_vec(&b).unwrap();
    let restored=serde_json::from_slice::<Brush>(&bytes).unwrap().normalized();
    assert_eq!(b,restored);
    assert_eq!(bytes,serde_json::to_vec(&restored.normalized()).unwrap());
}

#[test]
fn pressure_plot_and_actual_dab_share_sensor_range_curves_and_multipliers() {
    let mut b = Brush {
        size: 32.,
        pressure_low: 0.25, pressure_high: 0.75, pressure_curve: 2.,
        minimum_size: 0.25, fixed_tilt_x: Some(0.5), max_tilt: 1.,
        ..Brush::default()
    };
    b.dynamics.size=Curve(vec![[0.,0.],[0.25,0.5],[1.,1.]]);
    assert_eq!(b.size_response(0.),0.25);
    assert_eq!(b.size_response(0.5),0.625);
    assert_eq!(b.size_response(1.),1.);
    let tilt=Driver{source:InputSource::Tilt, ..Default::default()};
    b.controls.size=vec![Driver::default(),tilt.clone()];
    assert_eq!(b.size_response(0.5),0.3125);
    b.fixed_pressure=Some(0.5);
    b.controls.size=vec![Driver{source:InputSource::Pressure,minimum:0.5,
        invert:true,..Default::default()},tilt];
    let mut grid=Grid::blank(7);
    for raw in [0.,0.15,0.5,1.] {
        // Pressure 0.5 -> normalized 0.5 -> exponent 0.25 -> inverse
        // 0.75 -> minimum 0.875. The second input halves it.
        assert_eq!(b.size_response(raw),0.4375);
        let mut pen=Stroke::new(b.clone(),Tool::Brush,INK,19);
        let dab=pen.push(packet(22.5,raw,1),&mut grid)[0];
        assert_eq!(dab.radius*2.,b.size*b.size_response(raw));
    }
}

#[test]
fn long_stationary_prefix_keeps_first_mark_and_last_sensors_for_replay() {
    let mut b=Brush {
        size:10., ratio:0.5, follow_direction:true, flow:0.6,
        pressure_opacity:true, size_jitter:0.4, taper_end:7.,
        ..Brush::default()
    };
    b.dynamics.velocity_flow=Curve(vec![[0.,1.],[1.,0.2]]);
    let mut actual=Grid::blank(5);
    let mut reduced=Grid::blank(W);
    let mut live=Stroke::new(b.clone(),Tool::Brush,INK,42);
    let mut reference=Stroke::new(b,Tool::Brush,INK,42).scalar_reference();
    let start=packet(8.5,0.4,1);
    live.push(start,&mut actual);
    reference.push(start,&mut reduced);
    for i in 2..=4097 {
        let stationary=packet(8.5,if i%2==0 {0.12} else {0.94},i);
        assert!(live.push(stationary,&mut actual).is_empty());
        assert_eq!(live.retained_points(),2);
    }
    reference.push(packet(8.5,0.94,4097),&mut reduced);
    let movement=InkPoint::new(30.5,27.5,0.6,4_102_000);
    assert_eq!(live.push(movement,&mut actual),reference.push(movement,&mut reduced));
    assert_eq!(actual.pixels,reduced.pixels);
    let up=packet(49.5,0.32,4110);
    live.finish_at(up,&mut actual);
    reference.finish_at(up,&mut reduced);
    assert_eq!(actual.pixels,reduced.pixels);
}

#[test]
fn timed_pulses_and_continuous_pressure_changes_keep_intermediate_stationary_contacts() {
    for air in [false,true] {
        let b=Brush{size:20.,hardness:1.,follow_direction:true,minimum_size:0.,
            airbrush_hz:if air {100.} else {0.},..Brush::default()};
        assert_eq!(b.continuous(Tool::Brush),!air);
        let mut grid=Grid::blank(5);
        let mut pen=Stroke::new(b,Tool::Brush,INK,17);
        let mut dabs=vec![];
        for (i,p) in [0.2,1.,0.3,0.15].into_iter().enumerate() {
            pen.push_into(packet(15.5,p,1+i as u64*10),&mut grid,&mut dabs);
        }
        assert_eq!(dabs.len(),4);
        assert_eq!(pen.retained_points(),4);
        pen.finish_at(packet(45.5,0.25,40),&mut grid);
        assert_eq!(grid.at(15,27),INK);
    }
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
fn measured_tap_recomputes_only_the_start_of_a_length_profile() {
    let mut b=Brush { size:16., flow:0.5, pressure_size:false, spacing:0.4, hardness:1.,
        contact:Contact::Legacy, sampling:Sampling::Legacy,..Default::default() };
    b.dynamics.stroke_flow=Curve(vec![[0.,0.25],[1.,1.]]);
    b.dynamics.stroke_size=Curve(vec![[0.,0.5],[1.,1.]]);
    let down=packet(32.5,1.,1);
    for high in [false,true] {
        let active=b.clone().for_precision(high);
        assert_eq!(active.sampling,if high {Sampling::Native} else {Sampling::Classic});
        for up in [Some(down),Some(packet(32.5,0.,5)),None] {
            let mut grid=Grid::blank(7);
            let mut pen=Stroke::new(active.clone(),Tool::Brush,INK,77);
            pen.push(down,&mut grid);
            assert_eq!(grid.at(32,20)[3],32768);
            assert_eq!(grid.at(38,20)[3],32768);
            assert_eq!(active.requires_tap_tiles(Tool::Brush,&[down],up),up.is_some());
            if let Some(p)=up {
                assert!(pen.finish_at(p,&mut grid).is_empty());
                assert_eq!(grid.at(32,20)[3],8192);
                assert_eq!(grid.at(38,20),[0;4]);
            } else {
                pen.finish(&mut grid);
                assert_eq!(grid.at(32,20)[3],32768);
                assert_eq!(grid.at(38,20)[3],32768);
            }
        }
    }
}

#[test]
fn stationary_profile_replays_the_original_spray_clock_and_exposes_only_new_pulses() {
    for high in [false,true] {
        let mut b=Brush { size:16., flow:0.5, hardness:1., pressure_size:false,
            pressure_opacity:true, airbrush_hz:100., spray_flow:0.5, contact:Contact::Legacy,
            ..Default::default() }.for_precision(high);
        let mut constant=b.clone();
        b.dynamics.stroke_flow=Curve(vec![[0.,0.5],[1.,1.]]);
        constant.flow*=0.5;
        let draw=|brush:Brush| {
            let mut grid=Grid::blank(3);
            grid.pixels.fill([4901,2567,45671,20511]);
            let mut pen=Stroke::new(brush,Tool::Brush,INK,77);
            pen.push(packet(32.5,0.25,0),&mut grid);
            assert_eq!(pen.push(packet(32.5,0.5,10),&mut grid).len(),1);
            let tail=pen.finish_at(packet(32.5,1.,30),&mut grid);
            (grid.pixels,tail)
        };
        let (actual,tail)=draw(b);
        let (reference,expected)=draw(constant);
        assert_eq!(tail.len(),2);
        assert_eq!(tail.iter().map(|d|d.flow).collect::<Vec<_>>(),[0.09375,0.125]);
        assert_eq!(tail,expected);
        assert_eq!(actual,reference);
    }
}

#[test]
fn percentage_taper_distinguishes_a_tap_a_flick_and_a_return() {
    let b=Brush { size:16., hardness:1., pressure_size:false, taper_unit:TaperUnit::Percent,
        taper_start:100., taper_end:0., taper_minimum:0.25, taper_ease:1.,
        ..Default::default() }.normalized();
    let down=packet(32.5,1.,1);
    let tiny=packet(32.5+1./2048.,1.,2);
    let flick=packet(32.5+1./32.,1.,2);
    let returned=packet(49.5,1.,2);
    let up=packet(32.5,1.,3);
    assert!(b.continuous(Tool::Brush));
    for (at,expected_width,fallback) in [(down,4,true),(tiny,10,true),(flick,16,false),(returned,16,false)] {
        let points = if at==returned {vec![down,at]} else {vec![down]};
        let end = if at==returned {up} else {at};
        assert_eq!(b.requires_tap_tiles(Tool::Brush,&points,Some(end)),fallback);
        let mut grid=Grid::blank(4);
        let mut pen=Stroke::new(b.clone(),Tool::Brush,INK,77);
        for p in points {pen.push(p,&mut grid);}
        pen.finish_at(end,&mut grid);
        let radius=expected_width/2;
        assert_eq!(grid.at(32,20+radius-1),INK);
        assert_eq!(grid.at(32,20+radius+1),[0;4]);
    }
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
