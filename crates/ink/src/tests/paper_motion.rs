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

fn graded() -> Brush {
    let mut b = recipe(PaperMapping::Fixed);
    b.texture = Texture::new(1, 1, vec![65535]);
    b.size = 32.;
    b.tilt = true;
    b.max_tilt = 1.;
    b.fixed_angle = Some(0.);
    b.dynamics.tilt_size = Curve(vec![[0.,0.],[1.,0.]]);
    b.controls.paper_gradation = Some(1.);
    b
}

#[test]
fn a_procedural_sheet_matches_its_sampled_a16_plane_and_does_not_capture_dormant_images() {
    for high in [false,true] {
        for mapping in [PaperMapping::Fixed, PaperMapping::Rotate, PaperMapping::Warp] {
            let mut b = recipe(mapping);
            let imported = b.texture.clone();
            b.controls.paper_recipe = Some(PaperRecipe {
                source: Some(PaperKind::Rock), noise: 0.12,
                profile: Curve(vec![[0.,0.15],[0.6,0.45],[1.,0.97]]),
                mode: PaperBlend::Contrast, ..Default::default()
            });
            b.controls.paper_surface = Some(PaperSurface {
                softness: 0.41, structure: 0.27, invert: true,
            });
            b.taper_end = 6.;
            let b = b.for_precision(high);
            let plain = b.style_only();
            assert!(plain.texture.is_none() && plain.paper_enabled());
            assert!(plain.prepared_paper_required() && !plain.supports_ink6());
            assert_eq!(plain.clone().with_resources_from(&b), b);
            let mut sampled = plain.clone();
            sampled.prepare_recipe();
            assert!(sampled.texture.as_ref().unwrap().is_generated());
            sampled.controls.paper_recipe = None;
            let apply = |brush, span| {
                let mut g = Grid::blank(span);
                let dabs = run(&mut g,Tool::Brush,brush,&[
                    point(25.,13.),point(57.,31.),point(21.,30.)
                ]);
                (g.pixels,dabs)
            };
            let expected = apply(sampled,43);
            assert!(expected.0.iter().any(|v|v[3]>0));
            assert_eq!(apply(plain,1),expected);
            assert_eq!(apply(b.clone(),7),expected);
            assert_eq!(b.texture,imported);
        }
    }
}

#[test]
fn closed_paper_and_plain_tips_share_the_same_repeat_origin() {
    let mut paper = Brush {
        texture_strength: 1., texture_scale: 0.5, size: 16., hardness: 1.,
        pressure_size: false, ..Default::default()
    };
    paper.controls.paper_recipe = Some(PaperRecipe {
        source: Some(PaperKind::Metal), ..Default::default()
    });
    let mut closed = paper.clone();
    closed.controls.closed_fill = true;
    let mut g = Grid::blank(1);
    run(&mut g,Tool::Brush,closed,&[
        point(1.,1.), point(80.,1.), point(80.,40.), point(1.,40.), point(1.,1.)
    ]);
    let mut ordinary = Grid::blank(7);
    run(&mut ordinary,Tool::Brush,paper,&[point(32.5,20.5)]);
    for x in 30..36 {
        assert_eq!(g.at(x,20),ordinary.at(x,20));
        assert_ne!(g.at(x,20)[3],0);
    }
}

#[test]
fn graded_paper_uses_sensor_direction_diameter_and_the_actual_short_axis() {
    for high in [false,true] {
        let b = graded().for_precision(high);
        let draw = |b: Brush, tilt_x, tilt_y| {
            let mut g = Grid::blank(7);
            let p = InkPoint { tilt_x, tilt_y, ..point(41.5,20.5) };
            run(&mut g, Tool::Brush, b, &[p]);
            g
        };
        let along = |g: &Grid| [33,41,49].map(|x| g.at(x,20)[3]);
        assert_eq!(along(&draw(b.clone(),1.,0.)), [49151,32768,16384]);
        assert_eq!(along(&draw(b.clone(),-1.,0.)), [16384,32768,49151]);
        assert_eq!(along(&draw(b.clone(),0.5,0.)), [57343,49151,40959]);
        assert_eq!(along(&draw(b.clone(),0.,0.)), [65535;3]);
        let vertical = draw(b.clone(),0.,1.);
        let h = 32. * (1. - 0.67);
        assert_eq!(vertical.at(41,23)[3], crate::color::unit(0.5 - 3. / h));
        assert_eq!(vertical.at(41,17)[3], crate::color::unit(0.5 + 3. / h));
        let mut turned = b.clone();
        turned.fixed_angle = Some(std::f32::consts::FRAC_PI_2);
        let rotated = draw(turned,0.,1.);
        assert_eq!([12,20,28].map(|y|rotated.at(41,y)[3]), [49151,32768,16384]);
        let mut both = b.clone();
        both.symmetry = Symmetry::X;
        assert_eq!(along(&draw(both.clone(),1.,0.)), [49151,32768,49151]);
        // A slight tilt keeps the classic profile round, but its material
        // is already asymmetric and still needs both mirrored axes.
        both.sampling = Sampling::Classic;
        let [l,m,r] = along(&draw(both,0.125,0.));
        assert!(l > m && l == r);
        let mut off = b.clone();
        off.tilt = false;
        assert_eq!(along(&draw(off,1.,0.)), [65535;3]);
        let mut cached = b.clone();
        cached.fixed_tilt_x = Some(-1.);
        cached.fixed_tilt_y = Some(0.);
        assert_eq!(along(&draw(cached,1.,0.)), [16384,32768,49151]);
    }
}

#[test]
fn rotating_tilt_does_not_poison_the_fixed_sheet_or_the_lift_replay() {
    for high in [false,true] {
        for mapping in [PaperMapping::Fixed, PaperMapping::Rotate, PaperMapping::Warp] {
            let mut b = recipe(mapping).for_precision(high);
            b.controls.paper_gradation = Some(0.78);
            b.tip = Texture::colored(2,1,vec![[1,193,19715,65535],[179,40320,35,16003]]);
            b.tilt = true;
            b.taper_end = 5.;
            b.spacing = 0.072;
            b.fixed_angle = Some(0.48);
            let sample = |i: u64, x, tilt_x, tilt_y| {
                InkPoint { tilt_x,tilt_y, ..InkPoint::new(x,20.5,0.83,i*8217) }
            };
            let raw = [sample(0,7.2,0.7,0.),sample(1,34.9,-0.62,0.8),
                sample(2,73.4,-0.2,-0.63),sample(3,14.9,0.41,0.24)];
            let draw = |span, mode| {
                let mut g = Grid::blank(span);
                let mut pen = Stroke::new(b.clone(),Tool::Brush,INK,27)
                    .round_strategy(false, mode == 1);
                if mode == 2 { pen = pen.scalar_reference(); }
                let mut marks = Vec::new();
                for p in &raw[..3] { pen.push_into(*p,&mut g,&mut marks); }
                pen.finish_at_into(raw[3],&mut g,&mut marks);
                (g.pixels, marks)
            };
            let expected = draw(31,2);
            assert!(expected.0.iter().any(|p| p[3] != 0));
            assert_eq!(draw(3,0), expected);
            assert_eq!(draw(37,1), expected);
        }
    }
}

#[test]
fn graded_paper_retains_its_recipe_without_changing_contact_or_wire_layout() {
    let mut b = graded().normalized();
    assert!(b.tilted_paper() && !b.supports_ink6());
    assert!(std::mem::size_of::<Mark>() <= 112 && std::mem::size_of::<Dab>() <= 96);
    let saved = b.style_only();
    assert!(!saved.tilted_paper());
    let bytes = serde_json::to_vec(&saved).unwrap();
    assert_eq!(serde_json::from_slice::<Brush>(&bytes).unwrap().with_resources_from(&b),b);
    b.controls.paper_gradation = Some(f32::NAN);
    let plain = b.normalized();
    assert!(plain.controls.paper_gradation.is_none());
    assert!(serde_json::to_value(&plain).unwrap()["controls"].get("paper_gradation").is_none());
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

fn material(w: u32, h: u32, pixels: Vec<u16>, surface: PaperSurface) -> Brush {
    let mut b = recipe(PaperMapping::Fixed);
    b.texture = Texture::new(w, h, pixels);
    b.controls.paper_surface = Some(surface);
    b.normalized()
}

#[test]
fn wrap_blur_and_left_minus_below_relief_cross_the_repeat_seam() {
    let relief = PaperSurface { structure: 0.5, ..Default::default() };
    let mut original = vec![0; 256*256];
    original[255] = 65535;
    original[256*256 - 1] = 65535;
    let mut b = material(256, 256, original, relief);
    b.prepare_surface();
    let plane = b.texture.as_ref().unwrap().coverage();
    assert_eq!(plane[0], 32768);
    assert_eq!(plane[255], 65535);
    assert_eq!(plane[256*256 - 1], 32768);

    // The first of 257 source texels contributes exactly 256/257 of
    // a full white value. A half-strength relief divides it equally.
    let mut wide = vec![0; 257];
    wide[0] = 65535;
    let mut b = material(257, 1, wide, relief);
    b.prepare_surface();
    let plane = b.texture.as_ref().unwrap().coverage();
    for row in plane.chunks_exact(256) {
        assert_eq!(&row[..2], &[32640, 32640]);
        assert!(row[2..].iter().all(|&v| v == 0));
    }

    let mut bar = vec![0; 256];
    bar[0] = 65535;
    let mut b = material(256, 1, bar, PaperSurface { softness: 0.2, ..Default::default() });
    b.prepare_surface();
    let plane = b.texture.as_ref().unwrap().coverage();
    let expected = (65535. / (1. + 2. * (-2_f64).exp())).round() as u16;
    assert_eq!(plane[0], expected);
    assert_eq!(plane[1], plane[255]);
    assert!(plane[1] > 0 && plane[2] == 0);
    assert_eq!(plane[0], plane[256*255]);
}

#[test]
fn direct_inversion_keeps_the_native_plane_and_filtered_depth_is_applied_once() {
    let mut b = material(1, 1, vec![0], PaperSurface { invert: true, ..Default::default() });
    b.paper.as_mut().unwrap().depth = 0.75;
    assert!(b.prepared_paper_required() && !b.moving_paper() && !b.supports_ink6());
    let key = b.texture.as_ref().unwrap().preview_key();
    b.prepare_surface();
    assert_eq!(b.texture.as_ref().unwrap().preview_key(), key);
    let pos = point(36.5, 17.5);
    for high in [false, true] {
        for invert in [false, true] {
            let mut pen = b.clone().for_precision(high);
            pen.controls.paper_surface.as_mut().unwrap().invert = invert;
            let mut g = Grid::blank(23);
            run(&mut g, Tool::Brush, pen, &[pos]);
            assert_eq!(g.at(36,17)[3], if invert { 65535 } else { 32768 });
        }
        let mut b = material(1, 1, vec![16384],
            PaperSurface { structure: 0.25, ..Default::default() }).for_precision(high);
        b.paper.as_mut().unwrap().depth = 0.75;
        let value = (16384. / 65535. - 0.23 * 0.75) / (1. - 0.57 * 0.75);
        let expected = (65535_f64 * (0.5 + 0.5 * value)).round() as u16;
        let mut g = Grid::blank(5);
        run(&mut g, Tool::Brush, b, &[pos]);
        assert!(g.at(36,17)[3].abs_diff(expected) <= 1);
    }
}

#[test]
fn one_cached_sheet_follows_source_depth_and_controls_without_retaining_the_source() {
    let mut surface = PaperSurface { softness: 0.2, structure: 0.3, invert: false };
    let b = material(1, 2, vec![0, 47291], surface);
    let witness = b.texture.as_ref().unwrap().preview_owner();
    let mut first = b.clone();
    first.prepare_surface();
    let key = first.texture.as_ref().unwrap().preview_key();
    let mut again = b.clone();
    again.texture_scale = 0.72;
    again.prepare_surface();
    assert_eq!(again.texture.as_ref().unwrap().preview_key(), key);
    let mut depth = b.clone();
    depth.paper.as_mut().unwrap().depth = 0.75;
    depth.prepare_surface();
    assert_ne!(depth.texture.as_ref().unwrap().coverage(), first.texture.as_ref().unwrap().coverage());
    surface.invert = true;
    let mut inverted = b.clone();
    inverted.controls.paper_surface = Some(surface);
    inverted.paper.as_mut().unwrap().depth = 0.75;
    inverted.prepare_surface();
    assert_ne!(depth.texture.as_ref().unwrap().coverage(), inverted.texture.as_ref().unwrap().coverage());
    assert_eq!(b.texture.as_ref().unwrap().coverage(), &[0, 47291]);
    let style: Brush = serde_json::from_slice(&serde_json::to_vec(&b.style_only()).unwrap()).unwrap();
    assert_eq!(style.with_resources_from(&b), b);
    drop(b);
    assert!(witness.upgrade().is_none());
    let mut new = material(1, 2, vec![65535;2], surface);
    new.paper.as_mut().unwrap().depth = 0.75;
    new.prepare_surface();
    assert!(new.texture.as_ref().unwrap().coverage().iter().all(|&v| v == 0));
}
