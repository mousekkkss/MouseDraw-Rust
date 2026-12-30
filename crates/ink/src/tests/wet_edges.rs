use super::*;

const PAINT: Color = [30000,45000,60000,65535];

fn square(high: bool) -> Brush {
    let mut b = Brush {
        shape: TipShape::Rectangle, size: 8., hardness: 1., pressure_size: false,
        spacing: 0.5, contact: Contact::Legacy, ..Default::default()
    };
    b.controls.wet_edges = Some(WetEdges { strength: 1., width: 0.375 });
    b.for_precision(high)
}

fn tap(grid: &mut Grid, b: Brush, tool: Tool, ink: Color) {
    let mut pen = Stroke::new(b, tool, ink, 11);
    pen.push(point(31.,20.),grid);
    pen.finish_at(InkPoint::new(31.,20.,0.,8100),grid);
}

#[test]
fn three_rings_darkening_and_alpha_falloff_follow_the_actual_deposit() {
    for high in [false,true] {
        let b = square(high);
        assert!(!b.continuous(Tool::Brush) && !b.stable_transfer() && !b.supports_ink6());
        assert!(b.has_wet_edges(Tool::Eraser) && !b.has_wet_edges(Tool::Smudge));
        let mut g = Grid::blank(5);
        tap(&mut g,b,Tool::Brush,PAINT);
        // A square is eight pixels wide. In these four columns exactly
        // zero, one, two, then all three rings meet bare paper.
        assert_eq!(g.at(31,20),[30000,45000,60000,38010]);
        assert_eq!(g.at(32,20),[25300,37950,50600,47185]);
        assert_eq!(g.at(33,20),[20600,30900,41200,56360]);
        assert_eq!(g.at(34,20),[15900,23850,31800,65535]);
        assert_eq!(g.at(35,20),[0;4]);
    }
}

#[test]
fn a_new_column_across_a_page_seam_can_relight_the_previous_edge() {
    for high in [false,true] {
        for span in [1,5,32,83] {
            let mut g = Grid::blank(span);
            let mut pen = Stroke::new(square(high), Tool::Brush, PAINT, 7);
            pen.push(point(28.,20.),&mut g);
            assert_eq!(g.at(31,20),[15900,23850,31800,65535]);
            pen.push(point(32.,20.),&mut g);
            assert_eq!(g.at(31,20),[30000,45000,60000,38010]);
            let saved = g.pixels.clone();
            pen.push(point(28.,20.),&mut g);
            pen.finish_at(InkPoint::new(28.,20.,0.,8100),&mut g);
            assert_eq!(saved,g.pixels);
        }
    }
}

#[test]
fn edges_precede_selection_glaze_and_destination_blending() {
    for high in [false,true] {
        let mut b = square(high);
        let mut g = Grid::blank(1);
        let hidden = [11,771,65534,0];
        g.pixels.fill(hidden);
        let mut selection = vec![0; W*H];
        selection[W*20+31] = 32768;
        g.mask = Some(selection);
        tap(&mut g,b.clone(),Tool::Brush,PAINT);
        assert_eq!(g.at(31,20),[30000,45000,60000,19005]);
        assert_eq!(g.at(32,20),hidden);
        g.mask = None;
        g.pixels.fill([65535;4]);
        tap(&mut g,b.clone(),Tool::Eraser,PAINT);
        assert_eq!(g.at(31,20),[65535,65535,65535,27525]);
        assert_eq!(g.at(34,20),[0;4]);
        g.pixels.fill([0;4]);
        g.mask_paint = true;
        tap(&mut g,b.clone(),Tool::Brush,[65535;4]);
        assert_eq!(g.at(31,20),[0,0,0,38010]);
        g.mask_paint = false;
        b.controls.deposition = Some(Deposition { adhesion: 0., glaze: 1. });
        b.opacity = 0.5;
        let base = [412,31,197,16384];
        g.pixels.fill(base);
        tap(&mut g,b,Tool::Brush,PAINT);
        // Post-transfer glazing allows the whole 58% centre and clamps
        // the fully opaque edge. Applying it before the halo would not.
        assert_eq!(g.at(31,20),crate::color::over(base,PAINT,19005,false));
        assert_eq!(g.at(34,20)[3],32768);
    }
}

// Independent, full-frame oracle for a stroke over blank paper. It reads
// the dry layer one pixel at a time without sparse pages or a working halo.
fn reference(g: &Grid, b: &Brush) -> Vec<Color> {
    let settings = b.controls.wet_edges.unwrap();
    let r = (settings.width * b.size).round().clamp(1.,18.);
    let strength = f64::from(settings.strength);
    let alpha = |x: i32, y: i32| {
        if (0..W as i32).contains(&x) && (0..H as i32).contains(&y) {
            g.at(x as usize,y as usize)[3]
        } else { 0 }
    };
    let mut result = g.pixels.clone();
    for (i,p) in result.iter_mut().enumerate() {
        if p[3] == 0 { continue; }
        let (x,y) = ((i%W) as i32,(i/W) as i32);
        let mut contrast = 0.;
        for ring in 1..=3 {
            let d = (r * ring as f32 / 3.).round().max(1.) as i32;
            let q = (d as f32 * 0.707).round().max(1.) as i32;
            let samples = [(d,0),(-d,0),(0,d),(0,-d),(q,q),(-q,q),(q,-q),(-q,-q)];
            let low = samples.into_iter().map(|(dx,dy)|alpha(x+dx,y+dy)).min().unwrap();
            contrast += (1. - f64::from(low) / f64::from(p[3])).max(0.);
        }
        let edge = contrast / 3.;
        p[3] = (f64::from(p[3]) * (1. - strength * (1. - edge) * 0.42)).round() as u16;
        for c in &mut p[..3] {
            *c = (f64::from(*c) * (1. - strength * edge * 0.47)).round() as u16;
        }
    }
    result
}

#[test]
fn mixed_pigment_masks_match_a_dense_read_at_each_submission_and_real_lift() {
    for high in [false,true] {
        for mode in 0..=4 {
            let mut wet = square(high);
            wet.shape = TipShape::Round;
            wet.size = if mode == 0 { 42. } else { 15. };
            wet.hardness = 0.53;
            wet.flow = 0.65;
            wet.spacing = 0.153;
            wet.taper_end = 17.;
            wet.hue_jitter = 0.19;
            wet.controls.wet_edges = Some(WetEdges { strength: 0.83, width: 0.45 });
            wet.controls.deposition = Some(Deposition { adhesion: 0.071, glaze: 0. });
            if mode == 0 {
                wet.paper = Some(Paper::default());
                wet.texture = Texture::new(2,2,vec![18461,24813,56513,317]);
                wet.texture_strength = 0.58;
                wet.symmetry = Symmetry::X;
            }
            if mode == 1 || mode == 2 || mode == 4 {
                wet.dual = Some(DualTip {
                    scale: 0.86, hardness: 0.42, strength: 0.72,
                    mode: if mode == 2 { DualMode::Subtract } else { DualMode::Multiply },
                    independent: (mode != 1).then(|| DualStroke {
                        spacing: 0.135, flow: 0.72, scatter: 0., press: false, ..Default::default()
                    }), ..Default::default()
                });
            }
            if mode >= 3 {
                wet.controls.ribbon = Some(Ribbon::default());
                wet.tip = Texture::colored(2,1,vec![[473,52149,19837,51542],[7131,352,17527,16875]]);
            }
            let mut dry = wet.clone();
            dry.controls.wet_edges = None;
            let (mut raw, mut g) = (Grid::blank(31),Grid::blank(7));
            let mut control = Stroke::new(dry,Tool::Brush,PAINT,5023);
            let mut pen = Stroke::new(wet.clone(),Tool::Brush,PAINT,5023);
            for (i,(x,y)) in [(1.3,3.25),(39.13,39.1),(81.7,24.13),(26.33,19.7)].into_iter().enumerate() {
                let p = InkPoint::new(x,y,0.87,i as u64 * 7305);
                assert_eq!(control.push(p,&mut raw),pen.push(p,&mut g));
                assert_eq!(g.pixels,reference(&raw,&wet),"high {high}, mode {mode}, input {i}");
            }
            let up = InkPoint::new(3.6,37.,0.,31057);
            assert_eq!(control.finish_at(up,&mut raw),pen.finish_at(up,&mut g));
            assert!(raw.pixels.iter().any(|p|p[3]>0));
            assert_eq!(g.pixels,reference(&raw,&wet),"high {high}, mode {mode}, lift");
        }
    }
}

#[test]
fn invalid_or_inactive_edges_do_not_change_a_plain_recipe() {
    let mut b = Brush::default();
    assert!(b.supports_ink6());
    let plain = serde_json::to_value(&b).unwrap();
    assert!(plain["controls"].get("wet_edges").is_none());
    for strength in [0., -0.2, f32::NAN, f32::INFINITY] {
        b.controls.wet_edges = Some(WetEdges { strength, width: f32::NAN });
        assert!(b.clone().normalized().controls.wet_edges.is_none());
    }
    b.controls.wet_edges = Some(WetEdges { strength: 2., width: f32::NAN });
    let normalized = b.normalized();
    assert_eq!(normalized.controls.wet_edges, Some(WetEdges { strength: 1., width: 0.12 }));
    assert_eq!(normalized.clone().normalized(), normalized);
    let saved = serde_json::to_vec(&normalized).unwrap();
    let mut restored: Brush = serde_json::from_slice(&saved).unwrap();
    assert_eq!(restored.controls.wet_edges, normalized.controls.wet_edges);
    restored.controls.closed_fill = true;
    assert!(!restored.has_wet_edges(Tool::Brush));
}
