//! Analytic packet-level tests. The two walkers differ in pose, speed,
//! orientation and interpolation, independently of the random sequence.
use super::*;

fn near(value: f32, expected: f32) {
    assert!((value - expected).abs() < 2e-5, "expected {expected}, got {value}");
}

#[test]
fn automatic_random_streams_freeze_at_contact_and_manual_choices_stay_explicit() {
    let mut preset = Brush {
        sampling: Sampling::Legacy, contact: Contact::Legacy,
        size: 10., pressure_size: false, count: 2, spacing: 0.25,
        opacity: 0.79, flow: 0.17, hardness: 0.65, ratio: 0.67,
        angle_jitter: 1., scatter: 0.5, size_jitter: 0.4, hue_jitter: 0.8,
        ..Default::default()
    };
    preset.controls.match_sampler_random = true;
    assert!(!preset.supports_ink6());
    let stored = serde_json::to_vec(&preset).unwrap();
    let restored: Brush = serde_json::from_slice(&stored).unwrap();
    assert_eq!(restored, preset);
    let draw = |b: Brush| {
        let mut grid = Grid::blank(3);
        let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 1);
        let mut preview = PreviewSampler::new(b, Tool::Brush, INK, 1, grid.size());
        let (mut marks, mut shown) = (Vec::new(), Vec::new());
        for sample in [point(31.5,20.5), point(39.5,21.5), point(42.5,24.5)] {
            pen.push_into(sample,&mut grid,&mut marks);
            preview.push_into(sample,&mut shown);
        }
        let up = point(45.5,21.5);
        pen.finish_at_into(up,&mut grid,&mut marks);
        preview.finish_at_into(up,&mut shown);
        assert_eq!(marks,shown);
        (marks,grid.pixels)
    };
    for high in [false,true] {
        let resolved = restored.clone().for_precision(high);
        assert_eq!(resolved.sampling, if high {Sampling::Native} else {Sampling::Classic});
        assert_eq!(resolved.classic_random, !high);
        assert!(!resolved.controls.match_sampler_random && resolved.supports_ink6());
        assert_eq!(resolved.clone().for_precision(!high),resolved);
        let expected = draw(resolved);
        if !high {
            let first = expected.0[0];
            let roll = |n: u32| (n as f64 / 4294967296.0) as f32;
            near(first.radius, 5. * (1. - 0.4 * roll(270369)));
            near(first.x, 31.5 + 5. * (2. * roll(67634689) - 1.));
            near(first.y, 20.5 + 5. * (2. * roll(2647435461) - 1.));
            near(first.angle, 2. * roll(307599695) - 1.);
        }
        for choice in [false,true] {
            let mut manual = restored.clone();
            manual.set_classic_random(choice);
            let value = serde_json::to_value(&manual).unwrap();
            assert!(value["controls"].get("match_sampler_random").is_none());
            let saved = serde_json::from_value::<Brush>(value).unwrap().for_precision(high);
            assert_eq!(saved.classic_random,choice);
            let actual = draw(saved);
            assert_eq!(actual.0 == expected.0, choice != high);
            assert_eq!(actual.1 == expected.1, choice != high);
        }
    }
}

#[test]
fn ink6_checks_actual_pitch_and_aspect_bounds_without_disabling_common_tools(){
    for tool in [Tool::Brush,Tool::Eraser,Tool::Smudge] {
        for high in [false,true] {
            assert!(Brush::studio_default(tool).for_precision(high).supports_ink6());
        }
    }
    let mut b=Brush{sampling:Sampling::Legacy,size:512.,spacing:1./128.,flow:0.5,
        ..Brush::default()};
    assert!(!b.clone().for_precision(false).supports_ink6());
    assert!(b.clone().for_precision(true).supports_ink6());
    b.sampling=Sampling::Classic;
    b.size=128.;
    assert!(b.supports_ink6());
    b.count=4;
    b.symmetry=Symmetry::XY;
    assert!(!b.supports_ink6());
    b.spacing=0.075;
    assert!(b.supports_ink6());
    b.controls.spacing.push(Driver{source:InputSource::Pressure,minimum:0.1,..Driver::default()});
    assert!(!b.supports_ink6());
    let mut b=Brush{pressure_low:0.5,pressure_high:0.51,..Brush::default()};
    assert!(!b.supports_ink6());
    b.pressure_high=0.52;
    assert!(b.supports_ink6());
    b.controls.roundness.push(Driver{source:InputSource::Pressure,minimum:0.1,..Driver::default()});
    b.projection=true;
    assert!(b.supports_ink6());
    b.ratio=0.25;
    assert!(!b.supports_ink6());
    b.controls.roundness.clear();
    b.tilt=true;
    b.tilt_offset=0.25;
    assert!(!b.supports_ink6());
    b.fixed_tilt_y=Some(0.01);
    assert!(b.supports_ink6());
}

#[test]
fn ink6_rejects_steps_in_every_dynamic_or_controller_but_accepts_smooth_profiles(){
    let edge=Curve(vec![[0.,0.25],[0.5,0.25],[0.5,0.75],[1.,0.75]]);
    let linear=Curve(vec![[0.,0.25],[0.5,0.5],[1.,0.75]]);
    for index in 0..21 {
        let mut b=Brush::default();
        let d=&mut b.dynamics;
        let entries=[
            &mut d.size, &mut d.flow, &mut d.tilt_size, &mut d.tilt_flow, &mut d.tilt_scatter,
            &mut d.velocity_flow, &mut d.texture, &mut d.velocity_texture, &mut d.tilt_texture,
            &mut d.stroke_size, &mut d.stroke_flow, &mut d.velocity_size, &mut d.pressure_scatter,
            &mut d.velocity_scatter, &mut d.dilution, &mut d.tilt_dilution, &mut d.velocity_dilution,
            &mut d.head_depth, &mut d.tilt_head_depth, &mut d.velocity_head_depth,
        ];
        for (i,entry) in entries.into_iter().enumerate(){
            *entry=if i==index {edge.clone()} else {linear.clone()};
        }
        assert_eq!(b.normalized().supports_ink6(),index==20);
    }
    for index in 0..=8 {
        let mut b=Brush::default();
        let c=&mut b.controls;
        let fields=[&mut c.count,&mut c.scatter,&mut c.background,&mut c.spacing,
            &mut c.roundness,&mut c.size,&mut c.flow,&mut c.opacity];
        for (i,terms) in fields.into_iter().enumerate(){
            for j in 0..=1 {
                terms.push(Driver{source:InputSource::Pressure,minimum:0.6,
                    curve:if i==index&&j==1 {edge.clone()} else {linear.clone()},..Driver::default()});
            }
        }
        assert_eq!(b.normalized().supports_ink6(),index==8);
    }
}

#[test]
fn classic_wet_colour_uses_the_unpainted_centre_once_per_scattered_cluster() {
    for high in [false, true] {
        let (ink, pigment) = if high {
            ([100, 1, 40103, 65535], [50100, 20001, 103, 65535])
        } else {
            ([257, 514, 51657, 65535], [51657, 26214, 257, 65535])
        };
        let mut expected = [ink; 3];
        // 50% wetness at the first and last opaque centres. The hidden
        // green of the transparent middle pixel has zero influence.
        for (color, amount) in expected.iter_mut().zip([0.19, 0.1178, 0.263036]) {
            for i in 0..3 {
                let source = f64::from(pigment[i]);
                let initial = f64::from(ink[i]);
                color[i] = (initial + amount * (source - initial)).round() as u16;
            }
        }
        if high {
            assert_eq!(expected, [
                [9600, 3801, 32503, 65535],
                [5990, 2357, 35391, 65535],
                [13252, 5262, 29582, 65535],
            ]);
        }
        for (count, scatter) in [(1, 0.), (3, 0.75)] {
            let preset = Brush {
                sampling: Sampling::Legacy,
                contact: Contact::Legacy,
                size: 8.,
                pressure_size: false,
                spacing: 1.,
                wetness: 0.5,
                pickup_blur: 1.,
                count,
                scatter,
                ..Brush::default()
            };
            let b = preset.clone().for_precision(high);
            assert_eq!(b.sampling, Sampling::Classic);
            assert!(!b.supports_ink6());
            let mut grid = Grid::blank(3);
            grid.pixels.fill([0, 65535, 0, 0]);
            grid.pixels[20 * W + 20] = pigment;
            let baseline = grid.clone();
            let mut pen = Stroke::new(b.clone(), Tool::Brush, ink, 78);
            let mut preview = PreviewSampler::new(b, Tool::Brush, ink, 78, grid.size());
            let (mut committed, mut live) = (Vec::new(), Vec::new());
            for d in [InkPoint::new(20.5, 20.5, 1., 1), InkPoint::new(28.5, 20.5, 1., 6001)] {
                pen.push_into(d, &mut grid, &mut committed);
                preview.push_into(d, &mut live);
            }
            let end = InkPoint::new(20.5, 20.5, 1., 12001);
            pen.finish_at_into(end, &mut grid, &mut committed);
            preview.finish_at_into(end, &mut live);
            assert_eq!(committed.len(), count as usize * 3);
            assert_eq!(live.len(), committed.len());
            for (cluster, color) in committed.chunks_exact(count as usize).zip(expected) {
                assert!(cluster.iter().all(|d| d.color == color && d.pickup.is_none()));
            }
            if count == 1 {
                assert_eq!(grid.at(20, 20), expected[2]);
                assert_eq!(grid.at(28, 20), expected[1]);
            }
            // Any split between confirmed and pending is valid, including
            // mid-cluster. Speculative mixing must leave live state intact.
            for split in 0..=live.len() {
                let mut liquid = PreviewLiquid::new();
                let mut reads = Vec::new();
                let mut resolved = Vec::new();
                for part in [&live[..split], &live[split..]] {
                    for &d in part {
                        let mut predicted = liquid;
                        let guess = predicted.mix(&preset, d, |x, y| baseline.at(x as usize, y as usize), grid.size());
                        let actual = liquid.mix(&preset, d, |x, y| {
                            reads.push([x, y]);
                            baseline.at(x as usize, y as usize)
                        }, grid.size());
                        assert_eq!(guess, actual);
                        resolved.push(actual);
                    }
                }
                assert_eq!(reads, [[20, 20], [28, 20], [20, 20]]);
                assert_eq!(resolved, committed);
            }
        }
    }
}

#[test]
fn classic_wet_probe_can_pick_up_without_deposit_and_does_not_change_native_paint() {
    let brush = Brush {
        size: 8.,
        pressure_size: false,
        pressure_opacity: true,
        spacing: 1.,
        wetness: 0.5,
        sampling: Sampling::Classic,
        ..Brush::default()
    };
    let mut grid = Grid::blank(5);
    grid.pixels[20 * W + 20] = [50100, 20001, 103, 65535];
    let mut pen = Stroke::new(brush.clone(), Tool::Brush, [100, 1, 40103, 65535], 41);
    let probe = pen.push(InkPoint::new(20.5, 20.5, 0., 1), &mut grid);
    assert_eq!(probe.len(), 1);
    assert_eq!(probe[0].opacity, 0.);
    assert_eq!(grid.writes, 0);
    pen.finish_at(InkPoint::new(28.5, 20.5, 1., 9001), &mut grid);
    assert_eq!(grid.at(28, 20), [5990, 2357, 35391, 65535]);
    for native in [
        Brush { sampling: Sampling::Native, ..brush.clone() },
        Brush { dilution: 0.25, ..brush.clone() },
        Brush { color_pickup: 0.25, ..brush },
    ] {
        assert!(!native.classic_wash());
        assert!(native.supports_ink6());
    }
}

#[test]
fn wet_sampler_uses_the_resolved_depth_even_when_the_source_preset_is_shared() {
    let source = Brush {
        sampling: Sampling::LegacyPainter,
        contact: Contact::Legacy,
        pressure_size: false,
        size: 8.,
        spacing: 1.,
        wetness: 0.5,
        pickup_blur: 0.,
        ..Brush::default()
    };
    let ink = [100, 1, 40103, 65535];
    let substrate = [50100, 20001, 103, 65535];
    for high in [false, true, false] {
        let brush = source.clone().for_precision(high);
        assert_eq!(brush.supports_ink6(), high);
        let expected = if high { [25100, 10001, 20103, 65535] } else { [9600, 3801, 32503, 65535] };
        let mut grid = Grid::blank(2);
        grid.pixels.fill(substrate);
        let mut preview = PreviewSampler::new(brush.clone(), Tool::Brush, ink, 4, grid.size());
        let mut pen = Stroke::new(brush, Tool::Brush, ink, 4);
        let mut dabs = Vec::new();
        let p = point(20.5, 20.5);
        preview.push_into(p, &mut dabs);
        assert_eq!(dabs[0].pickup.is_some(), !high);
        let display = PreviewLiquid::new().mix(&source, dabs[0], |_, _| substrate, grid.size());
        assert_eq!(display.color, expected);
        assert_eq!(pen.push(p, &mut grid), [display]);
        assert_eq!(grid.at(20, 20), expected);
    }
    assert!(source.sampling.is_legacy_painter());
}

#[test]
fn wet_mask_keeps_luminance_and_classic_hue_jitter_bypasses_pickup() {
    let wet = Brush {
        sampling: Sampling::LegacyPainter,
        contact: Contact::Legacy,
        size: 8.,
        spacing: 1.,
        pressure_size: false,
        hardness: 1.,
        wetness: 0.75,
        ..Brush::default()
    };
    for high in [false, true] {
        let mut grid = Grid::blank(3);
        grid.mask_paint = true;
        let substrate = [51111, 31317, 19001, 35033];
        grid.pixels.fill(substrate);
        grid.mask = Some(vec![u16::MAX; W * H]);
        grid.mask.as_mut().unwrap()[20 * W + 21] = 0;
        let brush = wet.clone().for_precision(high);
        let ink = [100, 200, 300, 65535];
        let mut pen = Stroke::new(brush, Tool::Brush, ink, 12);
        let committed = pen.push(point(20.5, 20.5), &mut grid);
        assert_eq!(committed[0].color, ink);
        assert!(committed[0].pickup.is_none());
        assert_eq!(grid.at(20, 20), [51111, 31317, 19001, 181]);
        assert_eq!(grid.at(21, 20), substrate);
    }
    let b = Brush {
        sampling: Sampling::Classic,
        classic_random: true,
        hue_jitter: std::f32::consts::FRAC_PI_2,
        count: 3,
        scatter: 0.4,
        ..wet
    };
    let mut grid = Grid::blank(7);
    grid.pixels.fill([65535, 0, 0, 65535]);
    let mut dry = grid.clone();
    let path = [point(20.5, 20.5), point(28.5, 20.5)];
    let expected = run(&mut dry, Tool::Brush, Brush { wetness: 0., ..b.clone() }, &path);
    let actual = run(&mut grid, Tool::Brush, b.clone(), &path);
    assert_eq!(expected, actual);
    assert_eq!(dry.pixels, grid.pixels);
    let mut preview = PreviewSampler::new(b.clone(), Tool::Brush, INK, 17, grid.size());
    let mut dabs = Vec::new();
    for p in path {
        preview.push_into(p, &mut dabs);
    }
    preview.finish_into(&mut dabs);
    let mut liquid = PreviewLiquid::new();
    for d in &mut dabs {
        *d = liquid.mix(&b, *d, |_, _| panic!("hue jitter must not read the substrate"), grid.size());
    }
    assert_eq!(dabs, actual);
}

#[test]
fn off_canvas_wet_centres_do_not_dilute_or_refresh_the_previous_colour() {
    let b = Brush {
        sampling: Sampling::Classic,
        wetness: 0.5,
        pressure_size: false,
        size: 8.,
        spacing: 1.,
        ..Brush::default()
    };
    let ink = [100, 1, 40103, 65535];
    let substrate = [50100, 20001, 103, 65535];
    for (outside, inside) in [(-0.5, 7.5), (W as f32, W as f32 - 8.)] {
        let mut grid = Grid::blank(4);
        grid.pixels.fill(substrate);
        let mut sampler = PreviewSampler::new(b.clone(), Tool::Brush, ink, 8, grid.size());
        let mut pen = Stroke::new(b.clone(), Tool::Brush, ink, 8);
        let mut liquid = PreviewLiquid::new();
        let mut reads = 0;
        for (x, color) in [
            (outside, ink),
            (inside, [9600, 3801, 32503, 65535]),
            (outside, ink),
            (inside, [15490, 6157, 27791, 65535]),
        ] {
            let p = point(x, 20.5);
            let mut dabs = Vec::new();
            sampler.push_into(p, &mut dabs);
            let shown = liquid.mix(&b, dabs[0], |u, v| {
                assert_eq!([u, v], [inside as u32, 20]);
                reads += 1;
                substrate
            }, grid.size());
            assert_eq!(shown.color, color);
            assert_eq!(pen.push(p, &mut grid), [shown]);
        }
        assert_eq!(reads, 2);
    }
}

#[test]
fn stationary_spray_advances_wet_colour_on_each_period_including_release() {
    for sampling in [Sampling::Classic, Sampling::Native] {
        let b = Brush {
            sampling,
            wetness: 0.5,
            pickup_blur: 0.,
            pressure_size: false,
            size: 8.,
            spacing: 1.,
            airbrush_hz: 20.,
            spray_flow: 0.25,
            ..Brush::default()
        };
        let ink = [100, 1, 40103, 65535];
        let substrate = [50100, 20001, 103, 65535];
        let mut final_pixels = None;
        for split in [false, true] {
            let mut grid = Grid::blank(5);
            grid.pixels.fill(substrate);
            let mut preview = PreviewSampler::new(b.clone(), Tool::Brush, ink, 42, grid.size());
            let mut pen = Stroke::new(b.clone(), Tool::Brush, ink, 42);
            let (mut shown, mut actual) = (Vec::new(), Vec::new());
            let times: &[u64] = if split { &[1, 25001, 50001, 100001, 149999] } else { &[1] };
            for &time in times {
                let p = InkPoint::new(24.5, 20.5, 1., time);
                pen.push_into(p, &mut grid, &mut actual);
                preview.push_into(p, &mut shown);
            }
            let end = InkPoint::new(24.5, 20.5, 1., 150001);
            pen.finish_at_into(end, &mut grid, &mut actual);
            preview.finish_at_into(end, &mut shown);
            assert_eq!(actual.len(), 4);
            let mut liquid = PreviewLiquid::new();
            for (index, d) in shown.iter_mut().enumerate() {
                *d = liquid.mix(&b, *d, |_, _| substrate, grid.size());
                assert_eq!(d.flow, if index == 0 { 1. } else { 0.25 });
                let fraction = if b.classic() { 1. - 0.62_f64.powi(index as i32 + 1) } else { 1. };
                assert_eq!(d.color[0], (100. + 25000. * fraction).round() as u16);
            }
            assert_eq!(shown, actual);
            if let Some(pixels) = &final_pixels {
                assert_eq!(pixels, &grid.pixels);
            } else {
                final_pixels = Some(grid.pixels);
            }
        }
    }
}

#[test]
fn dense_legacy_marker_preserves_classic_spacing_and_native_work_limit() {
    let preset = Brush {
        size: 512.,
        spacing: 1. / 128.,
        flow: 0.5,
        hardness: 1.,
        pressure_size: false,
        sampling: Sampling::Legacy,
        contact: Contact::Legacy,
        ..Brush::default()
    };
    // In 8-bit legacy mode the authored step is 4 px. Low flow in 16-bit
    // selects the advanced path, whose floor here is 512² × 0.000024.
    for (high, expected, pitch, count, alpha) in [
        (false, Sampling::Classic, 4., 7, 65024),
        (true, Sampling::Native, 6.291456, 4, 61440),
    ] {
        let brush = preset.clone().for_precision(high);
        assert_eq!(brush.sampling, expected);
        for split in [false, true] {
            let mut grid = Grid::blank(if split {3} else {W});
            let mut pen = Stroke::new(brush.clone(), Tool::Brush, INK, 17);
            let mut live = PreviewSampler::new(brush.clone(), Tool::Brush, INK, 17, grid.size());
            let (mut dabs,mut shown) = (Vec::new(), Vec::new());
            let xs: &[f32] = if split { &[8.5, 12., 13., 20., 22., 28.] } else { &[8.5] };
            for &x in xs {
                let p = InkPoint::new(x, 20.5, 1., (1000. * x) as u64);
                pen.push_into(p, &mut grid, &mut dabs);
                live.push_into(p, &mut shown);
            }
            let up = InkPoint::new(32.5, 20.5, 1., 32500);
            pen.finish_at_into(up, &mut grid, &mut dabs);
            live.finish_at_into(up, &mut shown);
            assert_eq!(dabs, shown);
            assert_eq!(dabs.len(), count);
            for (i,d) in dabs.iter().enumerate() {
                near(d.x, 8.5 + pitch * i as f32);
                near(d.radius, 256.);
            }
            // Working surface is RGBA16 at either target depth. The 8-bit
            // conversion happens later in the document's commit operation.
            assert_eq!(grid.at(20,20), [INK[0], INK[1], INK[2], alpha]);
        }
    }
}

#[test]
fn ordinary_presets_resolve_per_document_without_rewriting_the_original() {
    for (tool, high) in [
        (Tool::Brush, Sampling::Classic),
        (Tool::Eraser, Sampling::Native),
        (Tool::Smudge, Sampling::Native),
    ] {
        let preset = Brush::studio_default(tool);
        assert_eq!(preset.sampling, Sampling::Legacy);
        let modern = preset.clone().for_precision(true);
        let classic = preset.clone().for_precision(false);
        assert_eq!(modern.sampling, high);
        assert_eq!(classic.sampling, Sampling::Classic);
        assert_eq!(classic.clone().for_precision(true), classic);
        assert_eq!(modern.clone().for_precision(false), modern);
        assert_eq!(preset.clone().normalized(), preset);
        assert_eq!(serde_json::from_slice::<Brush>(&serde_json::to_vec(&preset).unwrap()).unwrap(), preset);
        let mut advanced = preset;
        advanced.controls.size.push(Driver {
            source: InputSource::Tilt,
            ..Driver::default()
        });
        assert_eq!(advanced.for_precision(false).sampling, Sampling::Native);
    }
    let rust: Brush = serde_json::from_str(r#"{"size":13.0,"classic_random":true}"#).unwrap();
    assert_eq!(rust.sampling, Sampling::Native);
    assert!(rust.classic_random);
}

#[test]
fn classic_pose_is_segment_terminal_while_pressure_is_interpolated() {
    for classic_random in [false, true] {
        let mut b = Brush {
            size: 8.,
            spacing: 0.25,
            pressure_size: false,
            pressure_opacity: true,
            ratio: 0.8,
            tilt: true,
            sampling: Sampling::Classic,
            classic_random,
            speed_damping: 0.5,
            speed_limit: 1.,
            ..Brush::default()
        };
        b.dynamics.tilt_size = Curve(vec![[0., 0.], [1., 0.]]);
        b.dynamics.velocity_flow = Curve(vec![[0., 1.], [1., 0.]]);
        let mut grid = Grid::blank(4);
        let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 21);
        let mut preview = PreviewSampler::new(b, Tool::Brush, INK, 21, grid.size());
        let p = |x, pressure, time_us, tilt: f32| InkPoint {
            tilt_y: tilt.to_radians(),
            ..InkPoint::new(x, 18.5, pressure, time_us)
        };
        let mut expected = Vec::new();
        let mut shown = Vec::new();
        for point in [
            p(10.5, 0.25, 0, 0.),
            p(14.5, 0.75, 6000, 65.),
            p(18.5, 0.75, 6000, 5.),
        ] {
            pen.push_into(point, &mut grid, &mut expected);
            preview.push_into(point, &mut shown);
        }
        let up = p(22.5, 0.75, 12000, 130.);
        // Device tilt components are clamped to 90 degrees before use.
        pen.finish_at_into(up, &mut grid, &mut expected);
        preview.finish_at_into(up, &mut shown);
        assert_eq!(expected, shown);
        assert_eq!(shown.len(), 7);
        for (i, dab) in shown.iter().enumerate() {
            near(dab.x, 10.5 + i as f32 * 2.);
            near(dab.radius, 4.);
            near(dab.ratio, [0.8, 0.4, 0.4, 0.8, 0.8, 0.8 * 40. / 130., 0.8 * 40. / 130.][i]);
            // No initial timestamp, then a repeated timestamp, then 4px in
            // 6ms. Only the final interval changes velocity to one third.
            near(dab.flow, [0.25, 0.5, 0.75, 0.75, 0.75, 0.5, 0.5][i]);
            let rotated = matches!(i, 1 | 2 | 5 | 6);
            near(dab.angle, if rotated { std::f32::consts::FRAC_PI_2 } else { 0. });
        }
    }
}

#[test]
fn classic_first_contact_has_base_heading_and_professional_uses_initial_tangent() {
    let render = |sampling| {
        let mut grid = Grid::blank(2);
        let mut pen = Stroke::new(Brush {
            sampling,
            size: 20.,
            ratio: 0.2,
            spacing: 1.,
            hardness: 1.,
            pressure_size: false,
            follow_direction: true,
            ..Brush::default()
        }, Tool::Brush, INK, 3);
        pen.push(point(20.5, 10.5), &mut grid);
        pen.finish_at(point(20.5, 30.5), &mut grid);
        grid
    };
    let classic = render(Sampling::Classic);
    let modern = render(Sampling::Native);
    assert_eq!(classic.at(28, 10), INK);
    assert_eq!(modern.at(28, 10), [0; 4]);
    assert_eq!(classic.at(20, 3), [0; 4]);
    assert_eq!(modern.at(20, 3), INK);
    assert_eq!(classic.at(20, 30), INK);
    assert_eq!(modern.at(20, 30), INK);
}

#[test]
fn directional_eraser_revises_only_its_first_stamp_and_preserves_the_next_pressures() {
    for high in [false,true] {
        for lift in [false,true] {
            let b=Brush {
                size:20.,hardness:1.,ratio:0.2,spacing:1.,pressure_size:false,
                opacity:0.79,follow_direction:true,sampling:Sampling::Native,
                contact:Contact::Legacy,..Default::default()
            }.at_contact(Tool::Eraser,high);
            let mut sheet=Grid::blank(5);
            sheet.pixels.fill(INK);
            let mut pen=Stroke::new(b.clone(),Tool::Eraser,INK,81);
            let mut sampler=PreviewSampler::new(b,Tool::Eraser,INK,81,sheet.size());
            let down=InkPoint::new(20.5,10.5,0.9,1000);
            let p=InkPoint::new(20.5,10.5,0.3,1250);
            let end=InkPoint::new(20.5,30.5,0.7,1750);
            let mut shown=Vec::new();
            assert!(sampler.needs_opening_direction());
            sampler.push_into(down,&mut shown);
            assert_eq!(pen.push(down,&mut sheet),shown);
            assert!(sheet.at(28,10)[3]<65535);
            assert_eq!(sheet.at(20,3),INK);
            assert_eq!(sampler.orient_opening(down,p,false,&mut shown),Some(false));
            sampler.push_into(p,&mut shown);
            assert!(pen.push(p,&mut sheet).is_empty());
            assert_eq!(sampler.orient_opening(down,end,lift,&mut shown),Some(true));
            assert_eq!(shown.len(),1);
            near(shown[0].angle,std::f32::consts::FRAC_PI_2);
            let new=if lift {
                assert!(sampler.try_finish_into(Some(end),&mut shown,16));
                pen.finish_at(end,&mut sheet)
            } else {
                assert!(sampler.try_push_into(end,&mut shown,16));
                pen.push(end,&mut sheet)
            };
            assert_eq!(new.len(),1);
            assert_eq!(&shown[1..],new.as_slice());
            assert_eq!(sheet.at(28,10),INK);
            assert!(sheet.at(20,3)[3]<65535);
        }
    }
}

#[test]
fn opening_correction_keeps_seed_tilt_pressure_and_high_rate_samples_in_step() {
    for high in [false,true] {
        let b=Brush {
            size:12.,ratio:0.51,spacing:0.17,stabilization:0.53,pressure_smoothing:0.31,
            count:5,flow:0.67,opacity:0.79,pressure_size:true,pressure_opacity:true,
            size_jitter:0.3,angle_jitter:0.6,scatter:0.45,scatter_both:false,
            follow_initial:true,tilt:true,contact:Contact::Legacy,
            tip:Texture::new(3,2,vec![1717,49120,0,2371,59143,314]),..Default::default()
        }.at_contact(Tool::Eraser,high);
        let mut grid=Grid::blank(8);
        grid.pixels.fill(INK);
        let mut pen=Stroke::new(b.clone(),Tool::Eraser,INK,7);
        let mut sampler=PreviewSampler::new(b,Tool::Eraser,INK,7,grid.size());
        let mut shown=Vec::new();
        let pose=|x,y,p,time_us|InkPoint {tilt_x:0.4*p,tilt_y:-0.38*p,
            ..InkPoint::new(x,y,p,time_us)};
        let first=pose(12.,10.,0.65,1000);
        pen.push(first,&mut grid);
        sampler.push_into(first,&mut shown);
        for p in [pose(12.,10.,0.77,1125),pose(12.,10.,0.92,1125)] {
            assert_eq!(sampler.orient_opening(first,p,false,&mut shown),Some(false));
            sampler.push_into(p,&mut shown);
            pen.push(p,&mut grid);
        }
        let turn=pose(26.,21.,0.71,1375);
        assert_eq!(sampler.orient_opening(first,turn,false,&mut shown),Some(true));
        assert_eq!(shown.len(),5);
        for p in [turn,pose(31.,16.,0.37,1500),pose(54.,32.,0.8,1500)] {
            let start=shown.len();
            assert!(sampler.try_push_into(p,&mut shown,4096));
            let actual=pen.push(p,&mut grid);
            assert!(!actual.is_empty());
            assert_eq!(&shown[start..],actual.as_slice());
        }
    }
}

#[test]
fn sequence_switch_alone_changes_neither_tip_floor_nor_shape_driver() {
    for (sampling, radius) in [(Sampling::Native, 0.18), (Sampling::Classic, 0.19)] {
        for classic_random in [true, false] {
            let mut b = Brush {
                sampling,
                classic_random,
                minimum_size: 0.,
                ..Brush::default()
            };
            b.controls.roundness.push(Driver {
                source: InputSource::Pressure,
                minimum: 0.5,
                ..Driver::default()
            });
            let mut pen = Stroke::new(b, Tool::Brush, INK, 9);
            let mut grid = Grid::blank(3);
            let d = pen.push(InkPoint::new(14.5, 21.5, 0., 12), &mut grid)[0];
            near(d.radius, radius);
            near(d.ratio, 0.5);
        }
    }
}

#[test]
fn stationary_explicit_tilt_can_expand_a_continuous_tip_without_a_pressure_change() {
    let mut b = Brush {
        size: 20.,
        pressure_size: false,
        stabilization: 0.,
        ..Brush::studio_default(Tool::Brush)
    };
    b.controls.size.push(Driver {
        source: InputSource::Tilt,
        minimum: 0.2,
        ..Driver::default()
    });
    let mut pen = Stroke::new(b, Tool::Brush, INK, 5);
    let mut grid = Grid::blank(2);
    let p = point(30.5, 20.5);
    let before = pen.push(p, &mut grid);
    near(before[0].radius, 2.);
    assert_eq!(grid.at(30, 25), [0; 4]);
    let after = pen.push(InkPoint { tilt_x: 70_f32.to_radians(), ..p }, &mut grid);
    near(after[0].radius, 10.);
    assert_eq!(grid.at(30, 25), INK);
}

fn speed_disc() -> Brush {
    let mut b = Brush {
        size:16., hardness:1., pressure_size:false, opacity:0.79,
        speed_limit:1., speed_damping:0.5, stabilization:0.,
        contact:Contact::Legacy, sampling:Sampling::Legacy,
        ..Default::default()
    };
    b.controls.size.push(Driver {source:InputSource::Speed, invert:true, ..Default::default()});
    b
}

#[test]
fn held_reports_and_lift_update_speed_radius_without_darkening_the_stroke() {
    let down = InkPoint::new(8.5,20.5,1.,1000);
    let line = InkPoint::new(40.5,20.5,1.,1250);
    let held = InkPoint {time_us:1500,..line};
    let held_again = InkPoint {time_us:1750,..line};
    let up = InkPoint {time_us:2000,..line};
    for high in [false,true] {
        for tool in [Tool::Brush,Tool::Eraser] {
            for extra in [false,true] {
                let mut b = speed_disc();
                if extra {
                    b.controls.size.insert(0,Driver {source:InputSource::Pressure,..Default::default()});
                }
                let b = b.at_contact(tool,high);
                assert_eq!(b.sampling,Sampling::Native);
                assert!(b.continuous(tool));
                assert!(b.requires_speed_tiles(tool,&[down,line],Some(held)));
                let mut grid = Grid::blank(3);
                let base = if tool == Tool::Eraser { INK } else { [0;4] };
                grid.pixels.fill(base);
                let mut pen = Stroke::new(b.clone(),tool,INK,5);
                let mut view = PreviewSampler::new(b,tool,INK,5,grid.size());
                let (mut marks,mut shown) = (Vec::new(),Vec::new());
                for p in [down,line] {
                    pen.push_into(p,&mut grid,&mut marks);
                    view.push_into(p,&mut shown);
                    assert_eq!(marks,shown);
                }
                near(marks[0].radius,8.);
                near(marks.last().unwrap().radius,4.);
                let center = grid.at(40,20);
                assert_ne!(center,base);
                assert_eq!(grid.at(40,25),base);
                for (p,r,n) in [(held,6.,1),(held,6.,0),(held_again,7.,1)] {
                    let count = marks.len();
                    pen.push_into(p,&mut grid,&mut marks);
                    view.push_into(p,&mut shown);
                    assert_eq!(marks,shown);
                    assert_eq!(marks.len(),count+n);
                    near(marks.last().unwrap().radius,r);
                    assert_eq!(marks.last().unwrap().distance,32.);
                    assert_eq!(grid.at(40,20),center);
                    assert_eq!(grid.at(40,25),center);
                }
                let count = marks.len();
                pen.finish_at_into(up,&mut grid,&mut marks);
                view.finish_at_into(up,&mut shown);
                assert_eq!(marks,shown);
                assert_eq!(marks.len(),count+1);
                near(marks.last().unwrap().radius,7.5);
                assert_eq!(grid.at(40,20),center);
            }
        }
    }
}

#[test]
fn speed_holds_do_not_add_redundant_or_classic_stamps() {
    let down = InkPoint::new(8.5,20.5,1.,1000);
    let line = InkPoint::new(40.5,20.5,1.,1250);
    let hold = InkPoint {time_us:1500,..line};
    let b = speed_disc().for_precision(false);
    for p in [line, InkPoint{pressure:0.75,..hold}, InkPoint{tilt_x:0.1,..hold}] {
        assert!(!b.requires_speed_tiles(Tool::Brush,&[down,line],Some(p)));
    }
    assert!(!b.requires_speed_tiles(Tool::Brush,&[down],Some(InkPoint{time_us:1250,..down})));
    for i in 0..5 {
        let mut b = b.clone();
        match i {
            0 => b.controls.size[0].curve = Curve(vec![[0.,0.7],[1.,0.7]]),
            1 => b.controls.size[0].minimum = 1.,
            2 => b.controls.size.clear(),
            3 => b.sampling = Sampling::Classic,
            _ => b.flow = 0.45,
        }
        assert!(!b.requires_speed_tiles(Tool::Brush,&[down,line],Some(hold)));
        let mut grid = Grid::blank(5);
        let mut pen = Stroke::new(b,Tool::Brush,INK,3);
        let _ = pen.push(down,&mut grid);
        let _ = pen.push(line,&mut grid);
        assert!(pen.push(hold,&mut grid).is_empty());
    }
}
