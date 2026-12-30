use super::*;

fn recipe(adhesion: f32, glaze: f32, high: bool) -> Brush {
    let mut brush = Brush {
        size: 8., hardness: 1., pressure_size: false, spacing: 0.25, contact: Contact::Legacy,
        ..Default::default()
    };
    brush.controls.deposition = Some(Deposition { adhesion, glaze });
    brush.for_precision(high)
}

fn tap(grid: &mut Grid, brush: Brush, tool: Tool, color: Color) {
    let mut pen = Stroke::new(brush, tool, color, 7);
    pen.push(point(31.5, 20.5), grid);
    pen.finish_at(InkPoint::new(31.5, 20.5, 0., 8000), grid);
}

#[test]
fn adhesion_retains_hidden_contacts_and_crosses_threshold_within_one_stroke() {
    for high in [false, true] {
        let mut b = recipe(1., 0., high);
        b.flow = 0.5;
        let mut grid = Grid::blank(5);
        let hidden = [13, 17761, 93, 0];
        grid.pixels.fill(hidden);
        let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 7);
        // Pixel (31,20) receives half a deposit from each of three
        // impressions. Raw words are 32768, 49152 and 57344.
        for x in [29.5, 31.5] {
            assert_eq!(pen.push(point(x, 20.5), &mut grid).len(), 1);
            assert_eq!(grid.at(31,20), hidden);
        }
        pen.push(point(33.5, 20.5), &mut grid);
        assert_eq!(grid.at(31,20), [INK[0], INK[1], INK[2], 22424]);
        let mut separate = Grid::blank(19);
        for _ in 0..3 { tap(&mut separate, b.clone(), Tool::Brush, INK); }
        assert_eq!(separate.at(31,20), [0;4]);
        assert!(!b.continuous(Tool::Brush));
        assert!(!b.stable_transfer());
    }
}

#[test]
fn glaze_reads_the_pre_stroke_alpha_and_keeps_opaque_substrates_paintable() {
    for high in [false, true] {
        let mut b = recipe(0., 1., high);
        b.opacity = 0.5;
        for (alpha, expected) in [(0,32768), (16384,32768), (32768,32768), (41777,41777), (65535,65535)] {
            let mut grid = Grid::blank(7);
            let original = [79, 16383, 65531, alpha];
            grid.pixels.fill(original);
            // Many hits in the same stroke always refer to the same base.
            run(&mut grid, Tool::Brush, b.clone(), &[point(29.5,20.5), point(33.5,20.5)]);
            let actual = grid.at(31,20);
            assert_eq!(actual[3], expected);
            if (32768..65535).contains(&alpha) { assert_eq!(actual, original); }
            if alpha == 65535 { assert_eq!(actual, crate::color::over(original, INK, 32768, false)); }
        }
        let mut grid = Grid::blank(1);
        tap(&mut grid, b.clone(), Tool::Brush, INK);
        let before = grid.at(31,20);
        tap(&mut grid, b.clone(), Tool::Brush, [0, 65535, 17, 65535]);
        assert_eq!(grid.at(31,20), before);
        b.controls.deposition.as_mut().unwrap().glaze = 0.5;
        tap(&mut grid, b, Tool::Brush, INK);
        assert_eq!(grid.at(31,20)[3], 40960);
    }
}

#[test]
fn adhesion_precedes_the_local_peak_then_selection_and_mask_luminance() {
    for high in [false, true] {
        let mut b = recipe(0.5, 1., high);
        b.flow = 0.5;
        let mut grid = Grid::blank(13);
        tap(&mut grid, b.clone(), Tool::Brush, INK);
        assert_eq!(grid.at(31,20)[3], 10464);
        b.controls.opacity = vec![Driver { source: InputSource::Pressure, ..Default::default() }];
        grid.pixels.fill([0;4]);
        grid.mask = Some(vec![32768; W*H]);
        let mut pen = Stroke::new(b, Tool::Brush, INK, 7);
        pen.push(InkPoint::new(31.5,20.5,0.5,1), &mut grid);
        assert_eq!(grid.at(31,20)[3], 2616);

        let mut b = recipe(0.,1.,high);
        b.opacity = 0.5;
        grid.mask = None;
        grid.mask_paint = true;
        grid.pixels.fill([0,0,0,32768]);
        tap(&mut grid, b.clone(), Tool::Brush, [65535;4]);
        assert_eq!(grid.at(31,20), [0,0,0,49152]);
        grid.mask_paint = false;
        grid.pixels.fill([0,0,0,32768]);
        tap(&mut grid, b.clone(), Tool::Eraser, INK);
        assert_eq!(grid.at(31,20)[3], 16384);
        assert!(!b.has_deposition(Tool::Smudge));
    }
}

#[test]
fn threshold_applies_after_independent_masks_and_across_ribbon_segments() {
    for high in [false, true] {
        let mut b = recipe(0.5, 0., high);
        b.flow = 0.5;
        b.spacing = 0.5;
        b.dual = Some(DualTip {
            scale: 1., ratio: 1., hardness: 1.,
            independent: Some(DualStroke {
                flow: 0.25, spacing: 0.25, scatter: 0., press: false, ..Default::default()
            }), ..Default::default()
        });
        let mut grid = Grid::blank(3);
        let mut pen = Stroke::new(b.clone(), Tool::Brush, INK, 11);
        for x in [30.5, 32.5] {
            pen.push(point(x,20.5), &mut grid);
            assert_eq!(grid.at(32,20), [0;4]);
        }
        pen.push(point(34.5,20.5), &mut grid);
        // The independent masks now combine to 28416 before adhesion.
        assert_eq!(grid.at(32,20)[3], 3150);
        b.dual = None;
        b.tip = Texture::new(1,1,vec![65535]);
        b.controls.ribbon = Some(Ribbon::default());
        let mut strip = Grid::blank(7);
        run(&mut strip, Tool::Brush, b, &[point(4.,20.), point(66.,20.)]);
        assert_eq!(strip.at(31,20)[3], 10464);
    }
}

#[test]
fn named_deposition_defaults_are_idempotent_and_never_expand_the_old_binary_tuple() {
    let old = serde_json::from_str::<Brush>(r#"{"controls":{"count":[]}}"#).unwrap();
    assert!(old.controls.deposition.is_none());
    assert!(serde_json::to_value(&old).unwrap()["controls"].get("deposition").is_none());
    let mut b = old.clone();
    b.controls.deposition = Some(Deposition { adhesion: f32::NAN, glaze: -3. });
    assert_eq!(b.normalized(), old.clone().normalized());
    let b = recipe(2.,0.125,true).normalized();
    assert_eq!(b.controls.deposition, Some(Deposition { adhesion: 1., glaze: 0.125 }));
    assert!(!b.supports_ink6());
    let json = serde_json::to_vec(&b.style_only()).unwrap();
    let loaded: Brush = serde_json::from_slice(&json).unwrap();
    assert_eq!(loaded.clone().normalized(), b);
    assert_eq!(loaded.with_resources_from(&old), b);
}
