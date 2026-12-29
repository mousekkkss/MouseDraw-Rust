//! Synthetic behavioral probes for the 0.10.18 brush contracts. No external
//! files, personal preset values or recorded user strokes are needed.
use super::*;
use crate::dynamics::Signals;
use crate::motion::Motion;

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 1.0e-4, "{a} diverged from {b}");
}

#[test]
fn curve_honors_normalized_knots_turns_and_flats() {
    let response = Curve(vec![[0., 0.], [0.2, 0.7], [0.5, 0.7], [1., 0.2]]);
    near(response.sample(0.1), 0.4375);
    near(response.sample(0.36), 0.7);
    near(response.sample(0.75), 0.5125);
    near(response.sample(2.0), 0.2);
    let mut brush = Brush::default();
    brush.dynamics.size = Curve(vec![[1., 1.], [0., 0.], [0.3, 0.2], [0.3, 0.4]]);
    let b = brush.normalized();
    assert_eq!(b.dynamics.size.0.len(), 3);
    near(b.dynamics.size.sample(0.3), 0.4);
}

#[test]
fn eight_ms_pressure_and_velocity_follow_screen_space_response() {
    for scale in [1.0, 4.0, 20.0] {
        let b = Brush {
            stabilization: 0.5,
            document_per_pixel: scale,
            ..Brush::default()
        };
        let start = InkPoint::new(10.0 * scale, 0., 0.3, 0);
        let slow = InkPoint::new(11.0 * scale, 0., 0.9, 8000);
        let fast = InkPoint::new(111.0 * scale, 0., 0.9, 16000);
        let mut motion = Motion::default();
        motion.filter(&b, Tool::Brush, None, start);
        let at = motion.filter(&b, Tool::Brush, Some(start), slow);
        near(at.x / scale, 10.545);
        near(at.pressure, 0.627);
        let accelerated = motion.filter(&b, Tool::Brush, Some(at), fast);
        near(accelerated.x / scale, 110.79);
        let mut smudge = Motion::default();
        smudge.filter(&b, Tool::Smudge, None, start);
        near(
            smudge.filter(&b, Tool::Smudge, Some(start), slow).pressure,
            0.9,
        );
    }
}

#[test]
fn old_spacing_floor_and_wide_tip_cost_limit() {
    for (size, expected) in [(1., 0.42), (512., 6.291456)] {
        let mut grid = Grid::blank(32);
        let b = Brush {
            size,
            spacing: 0.005,
            ..Brush::default()
        };
        let dabs = run(
            &mut grid,
            Tool::Brush,
            b,
            &[point(2., 10.), point(14., 10.)],
        );
        near(dabs[1].x - dabs[0].x, expected);
    }
}

#[test]
fn pressure_tilt_speed_and_physical_profile_span() {
    let tilt = Brush {
        tilt: true,
        size: 20.0,
        ..Brush::default()
    };
    let mut grid = Grid::blank(16);
    let mut p = point(25.0, 21.0);
    p.tilt_y = 70.0_f32.to_radians();
    let dab = run(&mut grid, Tool::Brush, tilt, &[p])[0];
    near(dab.radius, 18.6);
    near(dab.ratio, 0.33);
    near(dab.angle, std::f32::consts::FRAC_PI_2);

    let mut brush = Brush {
        size: 10.0,
        profile_span: 3.0,
        ..Brush::default()
    };
    brush.dynamics.stroke_size = Curve(vec![[0., 0.], [1., 1.]]);
    brush.dynamics.velocity_flow = Curve(vec![[0., 1.], [1., 0.]]);
    let sample = |distance, total| {
        let s = Signals {
            continuous: false,
            point: p,
            distance,
            total,
            speed: 0.32,
            direction: 0.0,
            initial: None,
            spray: false,
        };
        brush
            .evaluate(s, 0, &mut crate::dynamics::Streams::new(0), INK)
            .0
            .dab
    };
    near(sample(15., None).radius, 5.0 / 6.0);
    near(sample(15., Some(180.)).radius, 5.0 / 6.0);
    near(sample(90., Some(180.)).radius, 2.5);
    near(sample(165., Some(180.)).radius, 25. / 6.);
    near(sample(15., Some(30.)).radius, 2.5);
    near(sample(15., None).opacity, 0.68);
}

struct Snapshot {
    grid: Grid,
    before: Grid,
    resets: usize,
}

impl Surface for Snapshot {
    fn size(&self) -> [u32; 2] {
        self.grid.size()
    }
    fn row(&self, x: u32, y: u32) -> &[Color] {
        self.grid.row(x, y)
    }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        self.grid.row_mut(x, y)
    }
    fn has_baseline(&self) -> bool {
        true
    }
    fn baseline_row(&self, x: u32, y: u32) -> Option<&[Color]> {
        Some(self.before.row(x, y))
    }
    fn reset_to_baseline(&mut self) {
        self.resets += 1;
        self.grid = self.before.clone();
    }
}

#[test]
fn pressure_taper_replaces_preview_and_matches_snapshot_and_row_journal() {
    let mut grid = Grid::blank(7);
    let mut saved = Snapshot {
        grid: grid.clone(),
        before: grid.clone(),
        resets: 0,
    };
    let b = Brush {
        size: 12.,
        taper_start: 12.,
        taper_end: 24.,
        taper_minimum: 0.05,
        opacity: 0.8,
        hardness: 1.0,
        ..Brush::default()
    };
    let points = [point(6.5, 25.5), point(38.5, 25.5), point(70.5, 25.5)];
    run(&mut grid, Tool::Brush, b.clone(), &points);
    let mut stroke = Stroke::new(b, Tool::Brush, INK, 17);
    for p in points {
        stroke.push(p, &mut saved);
    }
    assert!(saved.grid.at(68, 29)[3] > 0);
    stroke.finish(&mut saved);
    assert_eq!(saved.resets, 1);
    assert_eq!(saved.grid.at(68, 29)[3], 0);
    assert!(saved.grid.at(37, 29)[3] > 0);
    assert_eq!(grid.pixels, saved.grid.pixels);
}

#[test]
fn first_impression_tracks_the_first_measured_tangent() {
    let b = Brush {
        size: 16.,
        ratio: 0.25,
        follow_direction: true,
        shape: TipShape::Rectangle,
        hardness: 1.0,
        ..Brush::default()
    };
    let mut grid = Grid::blank(5);
    let mut stroke = Stroke::new(b, Tool::Brush, INK, 11);
    stroke.push(point(25.5, 11.5), &mut grid);
    assert_eq!(grid.at(31, 11), INK);
    stroke.push(point(25.5, 31.5), &mut grid);
    stroke.finish(&mut grid);
    assert_eq!(grid.at(31, 11), [0; 4]);
    assert_eq!(grid.at(25, 5), INK);
}

#[test]
fn half_pixel_smudge_associates_alpha_only_once() {
    let mut grid = Grid::blank(1);
    grid.pixels[17 * W + 29] = [65535, 0, 0, 65535];
    grid.pixels[17 * W + 30] = [0, 0, 65535, 32768];
    let b = Brush {
        smudge_strength: 1.0,
        ..Brush::default()
    };
    run(
        &mut grid,
        Tool::Smudge,
        b,
        &[point(30., 17.5), point(30.5, 17.5)],
    );
    // 41.5% red and 58.5% blue before division by the blended alpha.
    assert_eq!(grid.at(30, 17), [38441, 0, 27094, 46366]);
}

#[test]
fn transparent_wetness_and_mixed_pigment_retain_low_words() {
    let mut grid = Grid::blank(7);
    let mut b = Brush {
        dilution: 0.5,
        wet_alpha: true,
        wetness: 1.0,
        pickup_blur: 0.0,
        ..Brush::default()
    };
    run(&mut grid, Tool::Brush, b.clone(), &[point(10.5, 14.5)]);
    assert_eq!(grid.at(10, 14)[3], 34406);
    let color = [133, 257, 50001, 65535];
    grid.pixels[14 * W + 50] = color;
    run(&mut grid, Tool::Brush, b.clone(), &[point(50.5, 14.5)]);
    assert_eq!(grid.at(50, 14), color);
    b.pigment_load = 0.0;
    run(&mut grid, Tool::Brush, b, &[point(75.5, 14.5)]);
    assert_eq!(grid.at(75, 14), [0; 4]);
}

#[test]
fn non_square_bitmaps_store_mips_separately_and_preserve_16_bit_coverage() {
    assert!(Texture::new(0, 2, Vec::new()).is_none());
    assert!(Texture::new(4, 1, vec![1, 2]).is_none());
    let tex = Texture::new(3, 1, vec![0, 17, 65535]).unwrap();
    let encoded = serde_json::to_vec(&tex).unwrap();
    tex.prepare();
    assert_eq!(encoded, serde_json::to_vec(&tex).unwrap());
    let b = Brush {
        tip: Some(tex),
        size: 3.0,
        ..Brush::default()
    };
    let copy: Brush = serde_json::from_slice(&serde_json::to_vec(&b).unwrap()).unwrap();
    assert_eq!(copy, b);
    let mut grid = Grid::blank(5);
    run(&mut grid, Tool::Brush, copy, &[point(10.5, 10.5)]);
    assert_eq!(grid.at(9, 10)[3], 0);
    assert_eq!(grid.at(10, 10)[3], 17);
    assert_eq!(grid.at(11, 10)[3], 65535);
    assert_eq!(grid.at(11, 11)[3], 0);
}

#[test]
fn shrinking_odd_coverage_planes_does_not_brighten_the_last_column() {
    let tex = Texture::new(3, 1, vec![0, 0, 65535]).unwrap();
    let average = tex
        .view(0.25)
        .sample(0.5, 0.5, crate::texture::Address::Clamp);
    near(average, 1.0 / 3.0);
    let even = Texture::new(2, 2, vec![0, 0, 65535, 65535]).unwrap();
    near(
        even.view(0.5)
            .sample(0.5, 0.5, crate::texture::Address::Clamp),
        32768.0 / 65535.0,
    );
}

#[test]
fn repeating_paper_and_secondary_head_limit_only_their_own_coverage() {
    let mut grid = Grid::blank(7);
    let b = Brush {
        size: 20.0,
        hardness: 1.0,
        texture: Texture::new(2, 1, vec![65535, 0]),
        texture_strength: 1.0,
        dual: Some(DualTip {
            scale: 0.5,
            ratio: 1.0,
            ..DualTip::default()
        }),
        ..Brush::default()
    };
    run(&mut grid, Tool::Brush, b, &[point(20.5, 15.5)]);
    assert_eq!(grid.at(20, 15), INK);
    assert_eq!(grid.at(21, 15), [0; 4]);
    assert_eq!(grid.at(22, 15), INK);
    assert_eq!(grid.at(26, 15), [0; 4]);
}

#[test]
fn seeded_scatter_replays_across_tiling_and_color_changes_do_not_move_geometry() {
    let mut b = Brush {
        shape: TipShape::Diamond,
        scatter: 0.45,
        size_jitter: 0.6,
        flow_jitter: 0.45,
        angle_jitter: 2.0,
        grain: 0.3,
        hue_jitter: 1.2,
        opacity: 0.8,
        ..Brush::default()
    };
    let points = [point(3.1, 8.3), point(43.4, 30.2), point(75.8, 12.1)];
    let mut first = Grid::blank(5);
    let mut second = Grid::blank(32);
    let dabs = run(&mut first, Tool::Brush, b.clone(), &points);
    assert_eq!(dabs, run(&mut second, Tool::Brush, b.clone(), &points));
    assert_eq!(first.pixels, second.pixels);
    b.hue_jitter = 0.;
    let plain = run(&mut Grid::blank(8), Tool::Brush, b, &points);
    assert_eq!(dabs.len(), plain.len());
    assert!(dabs.iter().any(|m| m.color != INK));
    for (a, b) in dabs.iter().zip(plain) {
        assert_eq!([a.x, a.y, a.radius, a.angle], [b.x, b.y, b.radius, b.angle]);
    }
}

#[test]
fn timed_spray_is_independent_of_frame_callback_cadence() {
    let mut a = Grid::blank(9);
    let mut b = Grid::blank(2);
    let brush = Brush {
        airbrush_hz: 20.0,
        flow: 0.1,
        spray_flow: 0.25,
        ..Brush::default()
    };
    let p = |t| InkPoint::new(17.5, 23.5, 1., t);
    let dabs = run(&mut a, Tool::Brush, brush.clone(), &[p(0), p(250_000)]);
    assert_eq!(dabs.len(), 6);
    run(
        &mut b,
        Tool::Brush,
        brush,
        &[p(0), p(70_000), p(135_000), p(250_000)],
    );
    assert_eq!(a.pixels, b.pixels);
}

#[test]
fn bad_texture_lengths_cannot_enter_a_stroke_from_json() {
    let invalid = r#"{"width":4,"height":7,"coverage":[1]}"#;
    assert!(serde_json::from_str::<Texture>(invalid).is_err());
}

#[test]
fn classic_random_uses_the_historical_four_draws_in_order() {
    let b = Brush {
        size: 10.,
        angle_jitter: 1.,
        scatter: 0.5,
        size_jitter: 0.4,
        classic_random: true,
        ..Brush::default()
    };
    let mut grid = Grid::blank(16);
    let mut pen = Stroke::new(b, Tool::Brush, INK, 1);
    let first = pen.push(point(31.5, 20.5), &mut grid)[0];
    let roll = |n: u32| (n as f64 / 4294967296.0) as f32;
    near(first.radius, 5.0 * (1.0 - 0.4 * roll(270369)));
    near(first.x, 31.5 + 5.0 * (2.0 * roll(67634689) - 1.0));
    near(first.y, 20.5 + 5.0 * (2.0 * roll(2647435461) - 1.0));
    near(first.angle, 2.0 * roll(307599695) - 1.0);
}

#[test]
fn independent_realtime_sampler_matches_canonical_dabs_without_replaying_points() {
    let mut b = Brush {
        shape: TipShape::Rectangle,
        stabilization: 0.57,
        angle_jitter: 0.34,
        size_jitter: 0.4,
        hue_jitter: 0.48,
        pressure_opacity: true,
        flow_jitter: 0.5,
        ratio: 0.43,
        opacity: 0.77,
        tilt: true,
        ..Brush::default()
    };
    b.dynamics.size = Curve(vec![[0., 0.1], [0.44, 0.5], [1., 1.]]);
    let mut raster = Stroke::new(b.clone(), Tool::Brush, INK, 836);
    let mut grid = Grid::blank(7);
    let mut preview = PreviewSampler::new(b, Tool::Brush, INK, 836, grid.size());
    let mut visible = Vec::new();
    let mut expected = Vec::new();
    for i in 0..16 {
        let mut p = InkPoint::new(4. + i as f32 * 4., 18.5, 0.2 + i as f32 * 0.045, i * 8200);
        p.tilt_y = 0.42;
        raster.push_into(p, &mut grid, &mut expected);
        preview.push_into(p, &mut visible);
        assert_eq!(visible, expected);
        let mut once = Vec::new();
        let mut again = Vec::new();
        preview.predict_into(7000, &mut once);
        preview.predict_into(7000, &mut again);
        assert_eq!(once, again);
        if i != 0 {
            assert!(!once.is_empty());
        }
    }
    preview.finish_into(&mut visible);
    expected.extend(raster.finish(&mut grid));
    assert_eq!(visible, expected);
}

#[test]
fn studio_tool_defaults_remain_independent_when_one_changes() {
    let mut brush = Brush::studio_default(Tool::Brush);
    let eraser = Brush::studio_default(Tool::Eraser);
    let smudge = Brush::studio_default(Tool::Smudge);
    assert_eq!(
        [brush.size, brush.stabilization, brush.minimum_size],
        [14., 0.32, 0.06]
    );
    brush.size *= 3.;
    assert_ne!(brush.size, eraser.size);
    assert_eq!(
        [eraser.size, eraser.hardness, eraser.minimum_size],
        [52., 0.95, 0.18]
    );
    assert_eq!(
        [smudge.size, smudge.spacing, smudge.smudge_strength],
        [68., 0.012, 0.55]
    );
}

#[test]
fn style_preferences_never_embed_personal_image_planes() {
    let tex = Texture::colored(1, 1, vec![[172, 195, 313, 2525]]).unwrap();
    let b = Brush {
        tip: Some(tex.clone()),
        texture: Some(tex.clone()),
        dual: Some(DualTip {
            tip: Some(tex.clone()),
            ..DualTip::default()
        }),
        sequence: Some(TipSequence {
            tips: vec![tex.clone(), tex],
            mode: SequenceMode::Bounce,
            repeat: 3,
        }),
        ..Brush::default()
    };
    let encoded = serde_json::to_string(&b).unwrap();
    assert_eq!(serde_json::from_str::<Brush>(&encoded).unwrap(), b);
    let mut clean = b.style_only();
    let plain = serde_json::to_string(&clean).unwrap();
    assert!(!plain.contains("coverage") && !plain.contains("rgb"));
    assert!(clean.tip.is_none() && clean.texture.is_none());
    assert!(clean.dual.as_ref().unwrap().tip.is_none());
    assert!(clean.sequence.as_ref().unwrap().tips.is_empty());
    assert_eq!(clean.clone().with_resources_from(&b), b);
    clean.size = 20.;
    assert_eq!(clean.with_resources_from(&b).size, 20.);
}

#[test]
fn reduced_and_bilinear_color_samples_exclude_hidden_transparent_rgb() {
    let tex = Texture::colored(2, 1, vec![[123, 456, 789, 65535], [65535, 1, 0, 0]]).unwrap();
    assert_eq!(tex.mip(1).0, 2);
    assert_eq!(tex.view(1.).color(0.5, 0.5), Some([123, 456, 789]));
    tex.prepare();
    let (w, h, alpha, rgb) = tex.mip(1);
    assert_eq!((w, h), (1, 1));
    assert_eq!(alpha, &[32768]);
    assert_eq!(rgb.unwrap(), &[[123, 456, 789]]);
}

#[test]
fn color_tip_sequence_tracks_spacing_and_repeat_count() {
    let tips: Vec<_> = (1..=3)
        .map(|i| Texture::colored(1, 1, vec![[111 * i, 333 * i, 777 * i, 65535]]).unwrap())
        .collect();
    let b = Brush {
        size: 3.0,
        spacing: 2.0,
        pressure_size: false,
        sequence: Some(TipSequence {
            tips,
            mode: SequenceMode::Bounce,
            repeat: 2,
        }),
        ..Brush::default()
    };
    let mut grid = Grid::blank(7);
    let dabs = run(
        &mut grid,
        Tool::Brush,
        b,
        &[point(2.5, 10.5), point(56.5, 10.5)],
    );
    let expected = [0, 0, 1, 1, 2, 2, 1, 1, 0, 0];
    assert_eq!(dabs.len(), expected.len());
    for (i, (&index, dab)) in expected.iter().zip(&dabs).enumerate() {
        assert_eq!(dab.tip_index, index);
        assert_eq!(grid.at(2 + 6 * i, 10)[0], 111 * (index + 1) as u16);
    }
}

#[test]
fn shuffle_visits_every_tip_once_and_avoids_repeating_at_cycle_boundaries() {
    use crate::sequence::Picker;
    let seq = TipSequence {
        tips: vec![Texture::new(1, 1, vec![65535]).unwrap(); 24],
        mode: SequenceMode::Shuffle,
        repeat: 1,
    };
    let mut picker = Picker::default();
    let mut previous = None;
    for _ in 0..20 {
        let mut seen = [false; 24];
        for _ in 0..24 {
            let i = picker.choose(&seq, 101, 1., 0., 0.);
            assert!(!seen[i]);
            assert_ne!(previous, Some(i));
            seen[i] = true;
            previous = Some(i);
        }
    }
}

struct Layered {
    active: Grid,
    lower: Grid,
}

impl Surface for Layered {
    fn size(&self) -> [u32; 2] {
        self.active.size()
    }
    fn row(&self, x: u32, y: u32) -> &[Color] {
        self.active.row(x, y)
    }
    fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
        self.active.row_mut(x, y)
    }
    fn lower_row(&self, x: u32, y: u32) -> Option<&[Color]> {
        Some(self.lower.row(x, y))
    }
    fn mask_paint(&self) -> bool {
        self.active.mask_paint
    }
}

#[test]
fn substrate_is_composited_for_pickup_only() {
    let mut layers = Layered {
        active: Grid::blank(11),
        lower: Grid::blank(3),
    };
    layers.lower.pixels[21 * W + 10] = [65535, 0, 0, 65535];
    layers.active.pixels[21 * W + 10] = [0, 0, 65535, 32768];
    let background = layers.lower.pixels.clone();
    let b = Brush {
        spacing: 0.25,
        sample_lower: true,
        smudge_strength: 1.,
        ..Brush::default()
    };
    let mut pen = Stroke::new(b, Tool::Smudge, INK, 17);
    pen.push(point(10.5, 21.5), &mut layers);
    pen.push(point(12.5, 21.5), &mut layers);
    pen.finish(&mut layers);
    assert_eq!(layers.active.at(12, 21), [32767, 0, 32768, 54394]);
    assert_eq!(layers.lower.pixels, background);
}

#[test]
fn diffusion_samples_an_immutable_cross_in_both_directions() {
    let b = Brush {
        smudge_strength: 1.,
        smudge_blur: 1.,
        spacing: 0.5,
        ..Brush::default()
    };
    for offset in [-1., 1.] {
        let mut grid = Grid::blank(2);
        grid.pixels.fill([0, 0, 0, 65535]);
        let x = (25. + offset) as usize;
        grid.pixels[20 * W + x] = [65535, 50000, 20, 65535];
        run(
            &mut grid,
            Tool::Smudge,
            b.clone(),
            &[point(25.5 + offset, 21.5), point(25.5, 21.5)],
        );
        assert_eq!(grid.at(25, 21), [10879, 8300, 3, 65535]);
    }
}

#[test]
fn rolling_tail_equals_full_replay_including_color_and_random_state() {
    for count in [7, 8, 11, 12] {
        let mut grid = Grid::blank(7);
        grid.pixels.fill([124, 871, 1975, 32000]);
        let mut local = Snapshot {
            grid: grid.clone(),
            before: grid.clone(),
            resets: 0,
        };
        let mut b = Brush {
            opacity: 0.61,
            flow: 0.77,
            taper_end: 31.,
            size: 13.,
            scatter: 0.35,
            size_jitter: 0.16,
            angle_jitter: 0.41,
            hue_jitter: 0.7,
            color_pickup: 0.6,
            wetness: 0.3,
            follow_direction: true,
            ..Brush::default()
        };
        let mut local_pen = Stroke::new(b.clone(), Tool::Brush, INK, 17);
        let points: Vec<_> = (0..=count)
            .map(|i| InkPoint::new(if i % 2 == 0 { 8.5 } else { 72.5 }, 20.5, 0.85, i * 15000))
            .collect();
        for p in &points {
            local_pen.push(*p, &mut local);
        }
        let before = local.resets;
        local_pen.finish(&mut local);
        assert_eq!(local.resets, before, "full document reset on a short tail");
        // A constant full-length opacity curve forces the slow reference.
        b.dynamics.stroke_flow = Curve(vec![[0., 1.], [1., 1.]]);
        run(&mut grid, Tool::Brush, b, &points);
        assert_eq!(local.grid.pixels, grid.pixels);
    }
}

#[test]
fn hard_round_uses_two_tapered_discs_without_spacing_holes() {
    let b = Brush {
        size: 10.,
        stabilization: 0.,
        minimum_size: 0.,
        ..Brush::studio_default(Tool::Brush)
    };
    assert!(b.continuous(Tool::Brush));
    assert!(!b.continuous(Tool::Smudge));
    let points = [
        InkPoint::new(8.5, 15.5, 0.2, 0),
        InkPoint::new(70.5, 15.5, 1., 8000),
    ];
    let mut grid = Grid::blank(7);
    let dabs = run(&mut grid, Tool::Brush, b.clone(), &points);
    assert_eq!(dabs.len(), 2);
    assert_eq!((dabs[0].radius, dabs[1].radius), (1., 5.));
    for x in 8..=70 {
        assert_eq!(grid.at(x, 15), INK);
    }
    assert_eq!(grid.at(15, 18), [0; 4]);
    assert_eq!(grid.at(61, 18), INK);
    let mut preview = PreviewSampler::new(b, Tool::Brush, INK, 17, grid.size());
    let mut actual = vec![];
    for p in points {
        preview.push_into(p, &mut actual);
    }
    preview.finish_into(&mut actual);
    assert_eq!(actual, dabs);
}

#[test]
fn clipped_diagonal_contour_survives_contained_endpoints_and_tiling() {
    let b = Brush {
        size: 18.,
        minimum_size: 0.,
        hardness: 1.,
        opacity: 0.65,
        ..Brush::default()
    };
    let points = [
        InkPoint::new(-45.5, -24.5, 0.35, 0),
        InkPoint::new(35.5, 19.5, 0.04, 1000),
        InkPoint::new(36.5, 20.5, 1., 2000),
        InkPoint::new(121.5, 71.5, 0.2, 3000),
    ];
    let mut narrow = Grid::blank(1);
    let mut wide = Grid::blank(W);
    run(&mut narrow, Tool::Brush, b.clone(), &points);
    run(&mut wide, Tool::Brush, b, &points);
    assert_eq!(wide.pixels, narrow.pixels);
    assert_eq!(narrow.at(36, 27)[3], crate::color::unit(0.65));
    assert_eq!(narrow.at(55, 8)[3], 0);
    assert_ne!(narrow.at(0, 0)[3], 0);
}

#[test]
fn normalized_fixed_sensors_and_independent_pressure_filter() {
    let b = Brush {
        pressure_low: 0.2,
        pressure_high: 0.8,
        pressure_curve: 2.,
        fixed_pressure: Some(0.5),
        fixed_angle: Some(0.7),
        follow_direction: true,
        minimum_size: 0.,
        size: 20.,
        ..Brush::default()
    };
    let mut p = PreviewSampler::new(b, Tool::Brush, INK, 27, [100, 100]);
    let mut dabs = Vec::new();
    p.push_into(InkPoint::new(15., 10., 0., 0), &mut dabs);
    p.push_into(InkPoint::new(15., 60., 1., 8000), &mut dabs);
    p.finish_into(&mut dabs);
    assert!(dabs.len() > 2);
    for d in dabs {
        near(d.radius, 2.5);
        near(d.angle, 0.7);
    }
    let b = Brush {
        pressure_smoothing: 0.75,
        ..Brush::default()
    };
    let mut m = Motion::default();
    let a = m.filter(&b, Tool::Brush, None, InkPoint::new(5., 5., 0.2, 0));
    let next = m.filter(&b, Tool::Brush, Some(a), InkPoint::new(6., 5., 1., 8000));
    near(next.pressure, 0.4);
    near(next.x, 6.);
}

#[test]
fn dual_head_blending_keeps_non_overlapping_masks_empty() {
    use DualMode::*;
    for (mode, expected) in [
        (Multiply, 0.1875),
        (Minimum, 0.25),
        (Burn, 0.),
        (Subtract, 0.5),
        (Overlay, 0.328125),
        (Hard, 0.09375),
        (Screen, 0.375),
        (Mix, 0.75),
    ] {
        near(mode.combine(0.75, 0.25), expected);
        near(mode.combine(0., 0.25), 0.);
        near(mode.combine(0.75, 0.), 0.);
    }
}

#[test]
fn percentage_taper_tracks_final_length_and_absolute_fade_is_incremental() {
    let mut b = Brush {
        taper_unit: TaperUnit::Percent,
        taper_start: 20.,
        taper_end: 10.,
        size: 20.,
        minimum_size: 0.,
        ..Brush::default()
    };
    let radius = |brush: &Brush, distance, total| {
        let s = Signals {
            continuous: false,
            point: point(5., 5.),
            distance,
            total,
            speed: 0.,
            direction: 0.,
            initial: None,
            spray: false,
        };
        brush
            .evaluate(s, 0, &mut crate::dynamics::Streams::new(0), INK)
            .0
            .dab
            .radius
    };
    assert!(b.needs_length());
    near(radius(&b, 10., Some(100.)), 5.);
    near(radius(&b, 10., Some(200.)), 2.5);
    near(radius(&b, 95., Some(100.)), 5.);
    b.taper_unit = TaperUnit::Fade;
    b.keep_point = true;
    assert!(!b.needs_length());
    near(radius(&b, 5., None), 5.);
    near(radius(&b, 11., None), 0.5);
}

#[test]
fn initial_direction_stays_fixed_after_a_turn() {
    let b = Brush {
        shape: TipShape::Rectangle,
        follow_initial: true,
        ratio: 0.35,
        ..Brush::default()
    };
    let points = [point(9.5, 5.5), point(9.5, 20.5), point(70.5, 20.5)];
    let dabs = run(&mut Grid::blank(2), Tool::Brush, b, &points);
    assert!(dabs.len() > 2);
    for d in dabs.iter().skip(1) {
        near(d.angle, std::f32::consts::FRAC_PI_2);
    }
}

#[test]
fn splitting_or_retracing_a_continuous_path_cannot_darkly_band_its_edge() {
    for tool in [Tool::Brush, Tool::Eraser] {
        for opacity in [1., 0.58] {
            let b = Brush {
                size: 10.5,
                hardness: 1.,
                opacity,
                ..Brush::default()
            };
            let mut sparse = Grid::blank(9);
            sparse.pixels.fill([316, 40007, 60010, 45024]);
            let mut dense = sparse.clone();
            let at = |x| point(x, 20.5);
            let path = [at(5.5), at(70.5)];
            let segmented = [at(5.5), at(16.5), at(33.5), at(70.5), at(5.5), at(70.5)];
            run(&mut sparse, tool, b.clone(), &path);
            run(&mut dense, tool, b, &segmented);
            assert_eq!(sparse.pixels, dense.pixels);
        }
    }
}

#[test]
fn subpixel_contact_area_and_motion_coverage_are_distinct() {
    let brush = Brush {
        size: 0.5,
        hardness: 1.,
        ..Brush::default()
    };
    let mut grid = Grid::blank(3);
    let mut pen = Stroke::new(brush, Tool::Brush, INK, 0);
    pen.push(point(14.5, 20.5), &mut grid);
    assert_eq!(grid.at(14, 20)[3], 16384);
    pen.push(point(45.5, 20.5), &mut grid);
    pen.finish(&mut grid);
    for x in 14..=45 {
        assert_eq!(grid.at(x, 20)[3], 32768);
    }
}

#[test]
fn wet_preview_uses_identical_immutable_pickup_and_reservoir_state() {
    let mut original = Grid::blank(7);
    for (i, pixel) in original.pixels.iter_mut().enumerate() {
        *pixel = [111, (37 * i) as u16, (119 * i) as u16, (73 * i) as u16];
    }
    let mut b = Brush {
        wetness: 0.4,
        color_pickup: 0.52,
        drag: 0.78,
        wet_alpha: true,
        dilution: 0.65,
        pigment_load: 0.78,
        opacity: 0.86,
        flow: 0.5,
        scatter: 0.18,
        pressure_opacity: true,
        stabilization: 0.57,
        ..Brush::default()
    };
    b.dynamics.dilution = Curve(vec![[0., 0.1], [0.45, 0.72], [1., 1.]]);
    let path = [
        InkPoint::new(0.5, 1.5, 0.26, 0),
        InkPoint::new(41.5, 22.5, 0.8, 8100),
        InkPoint::new(81.5, 39.5, 0.57, 16000),
        InkPoint::new(8.5, 5.5, 0.75, 24000),
    ];
    let expected = run(&mut original.clone(), Tool::Brush, b.clone(), &path);
    let mut sampler = PreviewSampler::new(b.clone(), Tool::Brush, INK, 17, original.size());
    let mut live = Vec::new();
    for p in path {
        sampler.push_into(p, &mut live);
    }
    sampler.finish_into(&mut live);
    let mut pigment = PreviewLiquid::new();
    let at = |x: u32, y: u32| original.at(x as usize, y as usize);
    for item in &mut live {
        let mut speculative = pigment;
        let predicted = speculative.mix(&b, *item, at, original.size());
        *item = pigment.mix(&b, *item, at, original.size());
        assert_eq!(predicted, *item);
    }
    assert_eq!(expected, live);
}

#[test]
fn particle_count_and_normal_scatter_preserve_cluster_pitch() {
    let b = Brush {
        count: 3,
        scatter: 0.5,
        scatter_both: false,
        size: 10.,
        spacing: 0.5,
        ..Brush::default()
    };
    let path = [point(5.5, 20.5), point(30.5, 20.5)];
    let dabs = run(&mut Grid::blank(3), Tool::Brush, b.clone(), &path);
    assert_eq!(dabs.len(), 18);
    for (i, chunk) in dabs.chunks_exact(3).enumerate() {
        assert_ne!(chunk[0].y, chunk[1].y);
        for tip in chunk {
            near(tip.x, 5.5 + i as f32 * 5.);
            assert!((15.5..=25.5).contains(&tip.y));
            near(tip.distance as f32, i as f32 * 5.);
        }
    }
    let mut sampler = PreviewSampler::new(b, Tool::Brush, INK, 17, [W as u32, H as u32]);
    let mut live = vec![];
    for p in path {
        sampler.push_into(p, &mut live);
    }
    sampler.finish_into(&mut live);
    assert_eq!(dabs, live);
}

#[test]
fn multiple_sensors_drive_count_roundness_and_spacing_once_per_cluster() {
    let press = Driver {
        source: InputSource::Pressure,
        ..Driver::default()
    };
    let tilt = Driver {
        source: InputSource::Tilt,
        ..Driver::default()
    };
    let controls = Controls {
        count: vec![press.clone(), tilt],
        roundness: vec![press.clone()],
        spacing: vec![press],
        ..Controls::default()
    };
    let b = Brush {
        size: 10.,
        spacing: 0.5,
        count: 8,
        pressure_size: false,
        controls,
        ..Brush::default()
    };
    let at = |x| InkPoint {
        tilt_y: 35.0_f32.to_radians(),
        ..InkPoint::new(x, 8.5, 0.5, 0)
    };
    let dabs = run(&mut Grid::blank(7), Tool::Brush, b, &[at(10.5), at(20.5)]);
    assert_eq!(dabs.len(), 10);
    for (i, dab) in dabs.iter().enumerate() {
        near(dab.ratio, 0.5);
        near(dab.x, 10.5 + (i / 2) as f32 * 2.5);
    }
}

#[test]
fn foreground_background_mix_and_temperature_preserve_alpha_and_low_bits() {
    let b = Brush {
        background: [30001, 50002, 60003],
        background_mix: 0.5,
        temperature: 0.5,
        controls: Controls {
            background: vec![Driver {
                source: InputSource::Pressure,
                ..Driver::default()
            }],
            ..Controls::default()
        },
        ..Brush::default()
    };
    let mut pen = Stroke::new(b, Tool::Brush, [10001, 20002, 40003, 21233], 17);
    let dab = pen.push(InkPoint::new(4.5, 7.5, 0.5, 0), &mut Grid::blank(1))[0];
    assert_eq!(dab.color, [23739, 27502, 36265, 21233]);
}

#[test]
fn per_stroke_random_color_stays_fixed_and_repeatable() {
    let mut b = Brush {
        size: 9.,
        count: 3,
        hue_jitter: 1.25,
        color_per_tip: false,
        start_hue_jitter: 1.15,
        start_value_jitter: 0.08,
        start_angle_jitter: 0.8,
        ..Brush::default()
    };
    let path = [point(12.5, 9.5), point(60.5, 11.5)];
    let a = run(&mut Grid::blank(4), Tool::Brush, b.clone(), &path);
    let b_dabs = run(&mut Grid::blank(23), Tool::Brush, b.clone(), &path);
    assert_eq!(a, b_dabs);
    assert!(
        a.iter()
            .all(|d| d.color == a[0].color && d.angle == a[0].angle)
    );
    b.color_per_tip = true;
    let varied = run(&mut Grid::blank(4), Tool::Brush, b, &path);
    assert!(varied.iter().any(|d| d.color != a[0].color));
}

#[test]
fn signed_rotation_and_projected_tilt_offset_follow_the_current_tangent() {
    let b = Brush {
        size: 20.,
        tilt: true,
        tilt_offset: 0.5,
        rotation: -0.5,
        spacing: 0.25,
        ..Brush::default()
    };
    let at = |y| InkPoint {
        tilt_x: 70_f32.to_radians(),
        ..point(10.5, y)
    };
    let dabs = run(&mut Grid::blank(3), Tool::Brush, b, &[at(6.5), at(35.5)]);
    for dab in &dabs[1..] {
        near(dab.x, 14.8);
        near(dab.angle, -std::f32::consts::FRAC_PI_4);
        near(dab.ratio, 0.33);
    }
    assert!(dabs.len() > 2);
}

#[test]
fn fade_drivers_count_spacing_events_and_bleed_depends_on_travel() {
    let b = Brush {
        size: 10.,
        spacing: 1.,
        count: 2,
        fade_steps: 2,
        dryout: 1.,
        bleed_spread: 1.,
        bleed_glaze: 0.5,
        controls: Controls {
            angle: InputSource::Fade,
            ..Controls::default()
        },
        ..Brush::default()
    };
    let dabs = run(
        &mut Grid::blank(6),
        Tool::Brush,
        b,
        &[point(4.5, 10.5), point(24.5, 10.5)],
    );
    assert_eq!(dabs.len(), 6);
    near(dabs[1].angle, std::f32::consts::PI);
    near(dabs[3].angle, std::f32::consts::FRAC_PI_2);
    near(dabs[5].angle, 0.);
    near(dabs[5].radius, 6.75);
    near(dabs[5].flow, 0.625 / std::f32::consts::E);
}

#[test]
fn mask_paint_uses_straight_luminance_and_keeps_selection_and_rgb() {
    let mut grid = Grid::blank(5);
    grid.mask_paint = true;
    grid.locked = true;
    let mut selection = vec![65535; W * H];
    selection[14 * W + 11] = 32768;
    selection[14 * W + 12] = 0;
    grid.mask = Some(selection);
    grid.pixels.fill([11, 22, 33, 0]);
    grid.pixels[14 * W + 11][3] = 50001;
    let b = Brush {
        wetness: 1.,
        opacity: 1.,
        ..Brush::default()
    };
    let mut brush = Stroke::new(b, Tool::Brush, [12345, 21000, 50001, 65535], 17);
    brush.push(point(10.5, 14.5), &mut grid);
    brush.finish(&mut grid);
    assert_eq!(grid.at(10, 14), [11, 22, 33, 21594]);
    let expected = (50001.0_f64 + (21593.61 - 50001.) * (32768. / 65535.)).round() as u16;
    assert_eq!(grid.at(11, 14), [11, 22, 33, expected]);
    assert_eq!(grid.at(12, 14), [11, 22, 33, 0]);
}

#[test]
fn mask_eraser_black_and_white_restore_use_independent_stroke_ceilings() {
    let mut grid = Grid::blank(8);
    grid.mask_paint = true;
    grid.pixels.fill([0, 0, 0, 65535]);
    let b = Brush {
        opacity: 0.25,
        hardness: 1.,
        size: 8.,
        ..Brush::default()
    };
    let a = point(11.5, 12.5);
    let z = point(59.5, 12.5);
    run(&mut grid, Tool::Eraser, b, &[a, z, a, z]);
    assert_eq!(grid.at(30, 12)[3], 49151);
    let mut black = Stroke::new(Brush::default(), Tool::Brush, [0, 0, 0, 65535], 5);
    black.push(point(30.5, 12.5), &mut grid);
    black.finish(&mut grid);
    assert_eq!(grid.at(30, 12)[3], 0);
    let mut white = Stroke::new(Brush::default(), Tool::Brush, [65535; 4], 5);
    white.push(point(30.5, 12.5), &mut grid);
    white.finish(&mut grid);
    assert_eq!(grid.at(30, 12)[3], 65535);
}

#[test]
fn mask_smudge_drags_only_unassociated_16_bit_values() {
    let mut layers = Layered {
        active: Grid::blank(3),
        lower: Grid::blank(1),
    };
    layers.active.mask_paint = true;
    layers.lower.pixels.fill([65535; 4]);
    layers.active.pixels[11 * W + 16] = [415, 221, 11, 7];
    layers.active.pixels[11 * W + 17] = [515, 411, 33, 50003];
    let brush = Brush {
        smudge_strength: 1.,
        sample_lower: true,
        ..Brush::default()
    };
    let mut pen = Stroke::new(brush, Tool::Smudge, INK, 95);
    pen.push(point(17., 11.5), &mut layers);
    pen.push(point(17.5, 11.5), &mut layers);
    pen.finish(&mut layers);
    assert_eq!(layers.active.at(17, 11), [515, 411, 33, 29255]);
}

#[test]
fn mask_taper_restores_untouched_virtual_white_at_lift() {
    let mut grid = Grid::blank(4);
    grid.mask_paint = true;
    grid.pixels.fill([0, 0, 0, 65535]);
    let b = Brush {
        taper_end: 24.,
        hardness: 1.,
        stabilization: 0.5,
        ..Brush::default()
    };
    let mut pen = Stroke::new(b, Tool::Brush, [0, 0, 0, 65535], 0);
    pen.push(InkPoint::new(6.5, 21.5, 1., 0), &mut grid);
    pen.push(InkPoint::new(70.5, 21.5, 1., 9000), &mut grid);
    assert_eq!(grid.at(68, 25)[3], 0);
    pen.finish(&mut grid);
    assert_eq!(grid.at(68, 25)[3], 65535);
    assert_eq!(grid.at(28, 25)[3], 0);
}

#[test]
fn shared_integer_divisor_matches_scalar_source_over_for_every_weight() {
    use crate::color::{over, over_span};
    for w in 0..=u16::MAX {
        let dst = [w.wrapping_mul(79), 65535 - w, 65535, w.wrapping_mul(131)];
        let src = [w.wrapping_mul(163), w, 65535, 65535];
        assert_eq!(over_span(dst, src, w), over(dst, src, w, false));
    }
    for a in [1, 2, 7, 255, 257, 32767, 32768, 65533, 65534] {
        for w in [1, 2, 3, 255, 256, 32767, 32768, 65533, 65534] {
            let dst = [65535, 1, 65534, a];
            let ink = [65535, 65534, 1, 65535];
            assert_eq!(over_span(dst, ink, w), over(dst, ink, w, false));
        }
    }
}

#[test]
fn round_spans_equal_the_scalar_reference_for_thin_thick_and_reversed_drags() {
    let mut initial = Grid::blank(11);
    for (i, pixel) in initial.pixels.iter_mut().enumerate() {
        let alpha = match i % 7 {
            0 => 0,
            1 => 1,
            2 => 65535,
            _ => (i * 331) as u16,
        };
        *pixel = [(i * 19) as u16, (i * 37) as u16, (i * 991) as u16, alpha];
    }
    let points = [
        InkPoint::new(-1.25, 0.125, 0.29, 0),
        InkPoint::new(10.375, 16.875, 0.99, 4100),
        InkPoint::new(51.625, 32.25, 0.81, 8200),
        InkPoint::new(12.125, 8.5, 0.59, 12300),
        InkPoint::new(83.125, 42.75, 0.75, 16400),
    ];
    for tool in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
        for (size, hardness, blur) in [
            (0.49, 1., 0.),
            (1.75, 0., 0.),
            (8.67, 0.78, 0.),
            (47.38, 0.2, 0.4),
            (512., 0.81, 0.),
        ] {
            let brush = Brush {
                size,
                hardness,
                smudge_blur: blur,
                spacing: 0.22,
                pressure_opacity: true,
                flow: 0.74,
                smudge_strength: 0.62,
                ..Brush::default()
            };
            let mut fast = initial.clone();
            let actual = run(&mut fast, tool, brush.clone(), &points);
            let mut general = initial.clone();
            general.span = 5;
            let mut pen = Stroke::new(brush, tool, INK, 17).scalar_reference();
            let mut reference = vec![];
            for point in points {
                pen.push_into(point, &mut general, &mut reference);
            }
            reference.extend(pen.finish(&mut general));
            assert_eq!(actual, reference);
            assert_eq!(fast.pixels, general.pixels, "{tool:?} size {size}");
        }
    }
}

#[test]
fn wide_continuous_pen_skips_saturated_interior_without_losing_new_edges() {
    struct Counted {
        grid: Grid,
        reads: std::cell::Cell<usize>,
    }
    impl Surface for Counted {
        fn size(&self) -> [u32; 2] {
            self.grid.size()
        }
        fn row(&self, x: u32, y: u32) -> &[Color] {
            self.reads.set(self.reads.get() + 1);
            self.grid.row(x, y)
        }
        fn row_mut(&mut self, x: u32, y: u32) -> &mut [Color] {
            self.grid.row_mut(x, y)
        }
        fn mask(&self, x: u32, y: u32) -> Option<&[u16]> {
            self.grid.mask(x, y)
        }
    }
    for (size, selected) in [(512., false), (62., true)] {
        let render = |scalar: bool| {
            let mut grid = Grid::blank(9);
            grid.pixels.fill([1501, 4552, 65003, 15987]);
            if selected {
                grid.mask = Some((0..W * H).map(|i| (i * 1113) as u16).collect());
            }
            let mut out = Counted {
                grid,
                reads: std::cell::Cell::new(0),
            };
            let b = Brush {
                size,
                hardness: 1.,
                opacity: if selected { 0.67 } else { 1.0 },
                ..Brush::default()
            };
            let mut pen = Stroke::new(b, Tool::Brush, INK, 17);
            if scalar {
                pen = pen.scalar_reference();
            }
            let mut dabs = vec![];
            for i in 0..24 {
                let t = i as f32 / 23.;
                let p = InkPoint::new(
                    5.5 + t * 70.,
                    22.125 + (t * 9.).sin() * 7.,
                    0.8 + 0.2 * (t * 6.).cos(),
                    i * 4100,
                );
                pen.push_into(p, &mut out, &mut dabs);
            }
            pen.finish(&mut out);
            out
        };
        let reference = render(true);
        let fast = render(false);
        assert_eq!(fast.grid.pixels, reference.grid.pixels);
        assert!(fast.reads.get() < reference.reads.get());
        if size == 512. {
            assert!(fast.reads.get() * 8 < reference.reads.get());
        }
    }
}
