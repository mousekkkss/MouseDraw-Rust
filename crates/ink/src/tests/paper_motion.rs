use super::*;
use crate::dynamics::{Mark, Signals, Streams};
use crate::symmetry::Arm;

fn recipe(mapping: PaperMapping) -> Brush {
    let mut b = Brush {
        size: 64., pressure_size: false, hardness: 1., spacing: 0.5,
        paper: Some(Paper { depth: 0., stretch: 1. }),
        texture: Texture::new(4, 1, vec![0, 65535, 0, 65535]),
        texture_strength: 1., texture_scale: 0.5,
        contact: Contact::Legacy, ..Default::default()
    };
    b.controls.paper_motion = Some(PaperMotion { mapping, ..Default::default() });
    b
}

fn signal(distance: f64, direction: f32) -> Signals {
    Signals {
        point: point(16., 24.), continuous: false, distance, total: None, speed: 0.,
        direction, initial: None, spray: false,
    }
}

fn project(b: &Brush, mark: Mark) -> crate::paper::Plane {
    b.controls.paper_motion.unwrap().project(
        b, b.texture.as_ref().unwrap(), mark, Arm::Original, [W as u32, H as u32],
    )
}

fn close(x: f32, target: f32) {
    assert!((x-target).abs() < 1e-6, "{x} expected {target}");
}

#[test]
fn coordinates_use_actual_arc_length_and_diameter_independently_of_tip_angle() {
    use std::f32::consts::FRAC_PI_2;
    let mut b = recipe(PaperMapping::Rotate);
    b.fixed_angle = Some(0.719);
    let m = b.evaluate(signal(128., FRAC_PI_2), 13, &mut Streams::new(13), INK).0;
    let p = project(&b, m);
    close(p.anchor[2], 24. / 256.);
    close(p.anchor[3], 1. - 16. / 256.);
    close(p.basis[1], 1. / 256.);
    close(p.basis[2], -1. / 256.);
    b.controls.paper_motion.as_mut().unwrap().mapping = PaperMapping::Warp;
    let p = project(&b, m);
    close(p.anchor[2], 0.5);
    close(p.anchor[3].min(1. - p.anchor[3]), 0.);
    b.controls.paper_motion.as_mut().unwrap().relative = true;
    b.size = 32.;
    let m = b.evaluate(signal(1_000_000.25, 0.), 1, &mut Streams::new(1), INK).0;
    let p = project(&b, m);
    close(p.anchor[2], 64.25 / 128.);
    close(p.basis[0], 1. / 128.);
    close(p.level, 32.);
    b.paper.as_mut().unwrap().stretch = 4.;
    let p = project(&b, m);
    close(p.basis[0], 1. / 512.);
    close(p.basis[3], 1. / 128.);
}

#[test]
fn material_follows_the_first_real_tangent_with_a_locked_tip_and_no_extra_end_dab() {
    for high in [false, true] {
        let mut b = recipe(PaperMapping::Warp).for_precision(high);
        b.fixed_angle = Some(0.);
        let mut stroke = Stroke::new(b, Tool::Brush, INK, 1);
        let mut grid = Grid::blank(11);
        let p = point(40.5, 20.5);
        assert_eq!(stroke.push(p, &mut grid).len(), 1);
        // The centre is exactly halfway across the last/first texel
        // boundary. Sixteen pixels right it has one quarter white.
        // The 8% barrier leaves 96% and 94% effective opacity.
        assert_eq!(grid.at(40,20)[3], 62914);
        assert_eq!(grid.at(56,20)[3], 61603);
        assert_eq!(grid.at(40,36)[3], 62914);
        let up = InkPoint::new(40.5, 21.5, 0., 8000);
        assert!(stroke.finish_at(up, &mut grid).is_empty());
        assert_eq!(grid.at(40,20)[3], 62914);
        assert_eq!(grid.at(56,20)[3], 62914);
        assert_eq!(grid.at(40,36)[3], 61603);
    }
}

#[test]
fn paper_variation_uses_its_own_stream_and_phase_is_constant_across_the_stroke() {
    let mut b = recipe(PaperMapping::Warp);
    let seed = 0x17e3_2aee;
    let mut rnd = Streams::new(seed);
    let mut plain = Streams::new(seed);
    b.size_jitter = 0.22;
    b.angle_jitter = 0.4;
    b.scatter = 0.34;
    b.hue_jitter = 0.6;
    let fixed = b.clone();
    let motion = b.controls.paper_motion.as_mut().unwrap();
    motion.scale = 1.;
    motion.offset = 1.;
    motion.angle = 1.;
    for state in [1, 307_599_695] {
        let m = b.evaluate(signal(0., 0.), seed, &mut rnd, INK).0;
        assert_eq!(m.paper_cursor.unwrap().get(), state);
        assert_eq!(m.dab, fixed.evaluate(signal(0., 0.), seed, &mut plain, INK).0.dab);
        if state == 1 {
            let p = project(&b, m);
            close(p.anchor[2], (67_634_689_f64 / 4294967296.) as f32);
            close(p.anchor[3], (2_647_435_461_f64 / 4294967296.) as f32);
            let width = 256. * (2.0_f64 * 270369. / 4294967296. - 1.).exp2();
            let theta = (2. * 307599695. / 4294967296. - 1.) * std::f64::consts::PI;
            close(p.basis[0], (theta.cos() / width) as f32);
            close(p.basis[1], (theta.sin() / width) as f32);
        }
    }
    let mut b = recipe(PaperMapping::Warp);
    b.controls.paper_motion.as_mut().unwrap().phase = 1.;
    let mut stream = Streams::new(1);
    for _ in 0..2 {
        let m = b.evaluate(signal(0., 0.), 1, &mut stream, INK).0;
        let p = project(&b, m);
        close(p.anchor[2], f64::from(0x853a_e93b_u32) as f32 / 4294967296.);
        close(p.anchor[3], f64::from(0x9e37_79b9_u32) as f32 / 4294967296.);
    }
}

#[test]
fn replay_matches_a_fresh_stroke_on_irregular_rows_and_mirrored_arms() {
    let path: Vec<_> = (0..24).map(|i| {
        InkPoint::new(18.5, 5.5 + i as f32, 0.2 + (i % 5) as f32 * 0.18, 4200 * i)
    }).collect();
    let up = InkPoint::new(18.5, 31.8, 0., 111000);
    for high in [false, true] {
        for mapping in [PaperMapping::Fixed, PaperMapping::Rotate, PaperMapping::Warp] {
            let mut b = recipe(mapping);
            b.size = 17.;
            b.spacing = 0.1;
            b.pressure_size = true;
            b.taper_end = 4.;
            b.taper_unit = TaperUnit::Pixels;
            b.symmetry = Symmetry::X;
            b.controls.paper_motion = Some(PaperMotion {
                mapping, phase: 0.24, offset: 0.43, angle: 0.61, scale: 0.75, relative: true,
            });
            let b = b.for_precision(high);
            let mut g = Grid::blank(3);
            let mut gold = Grid::blank(31);
            let mut s = Stroke::new(b.clone(), Tool::Brush, INK, 101);
            let mut r = Stroke::new(b, Tool::Brush, INK, 101).scalar_reference();
            for &p in &path { s.push(p, &mut g); }
            s.finish_at(up, &mut g);
            for &p in &path { r.push(p, &mut gold); }
            r.finish_at(up, &mut gold);
            assert!(g.pixels == gold.pixels);
            assert!(g.pixels.iter().any(|p| p[3] > 0));
            for y in 0..H {
                for x in 0..W/2 {
                    assert_eq!(g.at(x,y), g.at(W-1-x,y), "arm {mapping:?} at {x},{y}");
                }
            }
        }
    }
}

#[test]
fn fixed_paper_has_its_original_layout_and_motion_survives_detaching_resources() {
    assert!(std::mem::size_of::<Mark>() <= 112);
    let old: Brush = serde_json::from_str(r#"{"controls":{},"texture_strength":0.7}"#).unwrap();
    assert!(!old.moving_paper() && old.controls.paper_motion.is_none());
    let plain = recipe(PaperMapping::Fixed).normalized();
    assert!(plain.controls.paper_motion.is_none());
    let json = serde_json::to_value(&plain).unwrap();
    assert!(json["controls"].get("paper_motion").is_none());
    let mut b = recipe(PaperMapping::Rotate);
    let p = b.controls.paper_motion.as_mut().unwrap();
    p.scale = f32::NAN;
    p.phase = 2.;
    p.angle = -1.;
    let b = b.normalized();
    assert_eq!(b.controls.paper_motion, Some(PaperMotion {
        mapping: PaperMapping::Rotate, phase: 1., ..Default::default()
    }));
    assert!(b.moving_paper() && !b.supports_ink6());
    assert_eq!(b.clone().normalized(), b);
    let style = b.style_only();
    assert!(!style.moving_paper());
    let encoded = serde_json::to_vec(&style).unwrap();
    let loaded: Brush = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(loaded.with_resources_from(&b), b);
}
