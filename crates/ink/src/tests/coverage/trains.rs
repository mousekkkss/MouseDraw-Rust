use super::*;
use crate::{DualMode, DualStroke, DualTip, PaintMode, Paper, Symmetry, Texture, blend::Blend};

#[test]
fn ribbon_origins_match_at_each_crossing_even_with_shorter_baseline_spans() {
    for mode in 0..8 {
        let mut seed = Grid::blank(7);
        for (j, p) in seed.pixels.iter_mut().enumerate() {
            *p = if j % 4 == 0 { [217, 33333, 7133, 0] } else { pigment(j * 31) };
        }
        seed.mask = Some((0..W * H).map(|j| pigment(11 * j)[3]).collect());
        seed.locked = mode == 1;
        seed.mask_paint = mode == 2;
        let mut b = super::super::round::brush(33., true);
        b.controls.ribbon = Some(crate::Ribbon::default());
        b.tip = Texture::colored(17, 13, (0..17 * 13).map(pigment).collect());
        b.opacity = 0.79;
        b.flow = 0.57;
        b.stabilization = 0.;
        b.symmetry = if mode < 4 { Symmetry::X } else { Symmetry::Radial(3) };
        if mode == 4 { b.taper_end = 22.; }
        if mode == 5 { b.paint_mode = PaintMode::Color(Blend::Multiply); }
        if mode >= 6 { b.dual = Some(DualTip::default()); }
        if mode == 7 {
            b.controls.wet_edges = Some(crate::WetEdges { strength: 0.9, width: 0.1 });
        }
        let tool = if mode == 3 { Tool::Eraser } else { Tool::Brush };
        let mut gold = seed.clone();
        let mut act = Painting { original: &seed, current: seed.clone(), immutable: true };
        act.current.span = 41;
        let mut reference = Stroke::new(b.clone(), tool, INK, 61);
        let mut stroke = Stroke::new(b, tool, INK, 61);
        for (n, (x, y)) in [(5., 9.), (61., 39.), (83., 16.), (6., 40.), (71., 13.)]
            .into_iter().enumerate()
        {
            let p = InkPoint::new(x, y, 0.48 + n as f32 * 0.11, n as u64 * 4000);
            if n == 3 { reference.start_segment(); stroke.start_segment(); }
            assert_eq!(reference.push(p, &mut gold), stroke.push(p, &mut act));
            assert!(gold.pixels == act.current.pixels, "ribbon {mode} after {n}");
        }
        let up = InkPoint::new(41., 25., 0., 24001);
        assert_eq!(reference.finish_at(up, &mut gold), stroke.finish_at(up, &mut act));
        assert!(gold.pixels == act.current.pixels, "ribbon {mode} at release");
        assert_ne!(gold.writes, 0);
    }
}

#[test]
fn independent_coverage_matches_full_originals_at_every_contact_and_lift() {
    let path: Vec<_> = (0..16).map(|i| {
        let a = i as f32 * 1.13;
        InkPoint::new(39.5 + a.cos() * 37., 19.75 + (a * 1.6).sin() * 22.,
            if i == 15 { 0. } else { 0.12 + 0.85 * (i * 7 % 13) as f32 / 12. },
            i * 4167)
    }).collect();
    let (up, points) = path.split_last().unwrap();
    for (i, mode) in [DualMode::Multiply, DualMode::Minimum, DualMode::Burn, DualMode::Subtract,
        DualMode::Overlay, DualMode::Hard, DualMode::Screen, DualMode::Mix].into_iter().enumerate()
    {
        for fine in [false, true] {
            for masked in [false, true] {
                let mut seed = Grid::blank(11);
                for (j, p) in seed.pixels.iter_mut().enumerate() {
                    *p = if j % 4 == 0 { [217, 33333, 7133, 0] } else { pigment(j * 31) };
                }
                if masked {
                    seed.mask = Some((0..W * H).map(|j| pigment(11 * j)[3]).collect());
                }
                let mut b = super::super::round::brush(if i == 5 { 4096. } else { 171. }, true);
                b.dual = Some(DualTip {
                    mode, strength: if i % 2 == 0 { 1. } else { 0.83 },
                    independent: Some(DualStroke {
                        spacing: 0.12, flow: 0.59, scatter: 0.06, ..Default::default()
                    }), ..Default::default()
                });
                b.stabilization = 0.;
                b.spacing = 0.071;
                b.opacity = 0.79;
                b.flow = if i == 1 { 0.0037 } else { 0.52 };
                b.pressure_opacity = true;
                if masked { b.symmetry = Symmetry::X; }
                if i >= 3 {
                    b.tip = Texture::colored(17, 13, (0..17 * 13).map(pigment).collect());
                    b.paint_mode = PaintMode::Color(Blend::Multiply);
                } else {
                    b.paper = Some(Paper { depth: 0.6, stretch: 1.27 });
                }
                if i == 2 || i == 6 { b.controls.pigment_jitter = [0.24, 0.14]; }
                let mut gold = seed.clone();
                let mut act = Painting { original: &seed, current: seed.clone(), immutable: true };
                act.current.span = 41;
                let b = b.for_precision(fine);
                assert!(b.independent_dual());
                let mut reference = Stroke::new(b.clone(), Tool::Brush, INK, 51).scalar_reference();
                let mut stroke = Stroke::new(b, Tool::Brush, INK, 51);
                for (k, &p) in points.iter().enumerate() {
                    if k == 8 { reference.start_segment(); stroke.start_segment(); }
                    assert_eq!(reference.push(p, &mut gold), stroke.push(p, &mut act));
                    assert!(gold.pixels == act.current.pixels, "{mode:?} {fine} {masked} at {k}");
                }
                assert_eq!(reference.finish_at(*up, &mut gold), stroke.finish_at(*up, &mut act));
                assert!(gold.pixels == act.current.pixels, "{mode:?} {fine} {masked} on lift");
            }
        }
    }
}
