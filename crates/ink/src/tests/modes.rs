use super::*;
use crate::blend::{Blend, blend, blend_at};

fn configured(mode:Blend,strength:f32) -> Brush {
    let mut b=Brush { size:14.,stabilization:0.,pressure_size:false,hardness:1.,
        contact:Contact::Legacy,..Default::default() };
    b.controls.pigment=Some(Pigment { mode,strength,..Default::default() });
    b
}

#[test]
fn partial_pigment_intersects_once_without_scaling_the_deposit_alpha() {
    let mut b=configured(Blend::Multiply,0.5);
    let white=[65535;4];
    assert_eq!(b.lay_ink([0,0,0,65535],white,65535,false,0,0),[32768,32768,32768,65535]);
    assert_eq!(b.lay_ink([0,0,0,26214],white,65535,false,0,0),[52428,52428,52428,65535]);
    assert_eq!(b.lay_ink([0,0,0,26214],white,65535,true,0,0),[32768,32768,32768,26214]);
    assert_eq!(b.lay_ink([7,21,13,0],white,11733,true,0,0),[7,21,13,0]);
    assert_eq!(b.lay_ink([7,21,13,0],white,11733,false,0,0),[65535,65535,65535,11733]);
    b.opacity=0.67;
    let base = [19407,137,49609,33789];
    let cap=crate::color::mul(crate::color::unit(b.opacity),33197);
    let alpha=f64::from(cap)/65535.;
    let dst=f64::from(base[3])/65535.;
    let cov=alpha+dst*(1.-alpha);
    let mut expected=[0;4];
    for k in 0..3 {
        let d=f64::from(base[k]);
        let s=f64::from(INK[k]);
        let top=s*(1.-0.5*dst)+0.5*dst*d*s/65535.;
        expected[k]=((top*alpha+d*dst*(1.-alpha))/cov).round() as u16;
    }
    expected[3]=(cov*65535.).round() as u16;
    for high in [false,true] {
        for span in [1,23,W] {
            let mut grid=Grid::blank(span);
            grid.pixels.fill(base);
            grid.mask=Some(vec![33197;W*H]);
            let path=[point(8.,16.5),point(65.,16.5),point(8.,16.5),point(65.,16.5)];
            run(&mut grid,Tool::Brush,b.clone().for_precision(high),&path);
            for x in 10..62 {
                assert_eq!(grid.at(x,16),expected,"{x} / {span} / {high}");
            }
        }
    }
}

#[test]
fn pigment_toolbar_priority_disabled_settings_and_legacy_storage() {
    let old=Brush::default();
    let plain=serde_json::to_value(&old).unwrap();
    assert!(plain["controls"].get("pigment").is_none());
    assert_eq!(serde_json::from_value::<Brush>(plain).unwrap(),old);
    let previous=[33761,45679,11015,27098];
    for &mode in &Blend::ALL[2..] {
        let mut b=configured(mode,1.);
        assert_eq!(b.ink_mode(),PaintMode::Color(mode));
        assert!(!b.supports_ink6());
        let stored=serde_json::to_vec(&b).unwrap();
        assert_eq!(serde_json::from_slice::<Brush>(&stored).unwrap(),b);
        assert_eq!(b.lay_ink(previous,INK,24219,false,2,3),
            blend_at(previous,INK,24219,mode,2,3));
        b.controls.pigment.as_mut().unwrap().strength=0.37;
        let normal=blend(previous,INK,24219,Blend::Normal);
        assert_eq!(b.lay_ink(previous,INK,24219,false,2,3)[3],normal[3]);
        for toolbar in PaintMode::all().filter(|v|*v!=PaintMode::default()) {
            b.paint_mode=toolbar;
            assert_eq!(b.ink_mode(),toolbar);
            assert_eq!(b.pigment_strength(),1.);
            let stripped=b.clone().for_precision(true);
            assert!(stripped.controls.pigment.is_none() && stripped.supports_ink6());
            assert_eq!(b.lay_ink(previous,INK,24219,false,2,3),
                stripped.lay_ink(previous,INK,24219,false,2,3));
        }
        b.paint_mode=PaintMode::default();
        assert_eq!(b.pigment_strength(),0.37);
        b.controls.pigment.as_mut().unwrap().strength=0.;
        assert_eq!(b.ink_mode(),PaintMode::default());
        assert_eq!(b.lay_ink(previous,INK,24219,false,2,3),normal);
    }
    let b=configured(Blend::Dissolve,f32::NAN).normalized();
    assert_eq!(b.ink_mode(),PaintMode::default());
    assert_eq!(b.clone().normalized(),b);
}

#[test]
fn pigment_applies_to_all_painting_planes_but_not_erasers_or_masks() {
    let previous=[13211,22673,4548,39017];
    for group in 0..5 {
        let mut b=configured(Blend::Multiply,0.43);
        b.opacity=0.71;
        match group {
            0 => b.controls.closed_fill=true,
            1 => {
                b.tip=Texture::new(1,1,vec![65535]);
                b.controls.ribbon=Some(Ribbon::default());
            }
            2 => {
                b.dual=Some(DualTip {
                    strength:1.,scale:1.,hardness:1.,ratio:1.,
                    independent:Some(DualStroke { spacing:0.11,..Default::default() }),
                    ..Default::default()
                });
            }
            3 => b.controls.wet_edges=Some(WetEdges { strength:0.83,width:0.25 }),
            _=>{}
        }
        let mut plain=b.clone();
        plain.controls.pigment=None;
        for high in [false,true] {
            for (tool,gray) in [(Tool::Brush,false),(Tool::Brush,true),(Tool::Eraser,false)] {
                let draw=|brush:Brush|{
                    let mut grid=Grid::blank(5);
                    grid.mask_paint=gray;
                    grid.pixels.fill(previous);
                    run(&mut grid,tool,brush.for_precision(high),
                        &[point(6.,12.),point(50.,12.),point(50.,32.),point(6.,32.),point(6.,12.)]);
                    grid.pixels
                };
                let active=draw(b.clone());
                let reference=draw(plain.clone());
                if tool==Tool::Brush && !gray {
                    assert!(active!=reference,"group {group}, high {high}");
                    assert!(active.iter().zip(reference).all(|(a,c)|a[3]==c[3]));
                }else{
                    assert!(active==reference,"group {group} / {tool:?} / mask {gray}");
                }
            }
        }
    }
}

#[test]
fn all_pen_modes_hold_the_original_for_the_whole_deposit() {
    let previous = [13457, 53042, 22822, 31763];
    for (index, mode) in PaintMode::all().enumerate() {
        assert_eq!(mode.index(), index as u32);
        for opacity in [1., 0.5] {
            let brush = Brush {
                size: 12.,
                stabilization: 0.,
                paint_mode: mode,
                opacity,
                ..Brush::studio_default(Tool::Brush)
            };
            let mut g = Grid::blank(5);
            g.pixels.fill(previous);
            let points = [
                point(6.5, 16.5),
                point(73.5, 16.5),
                point(9.5, 16.5),
                point(62.5, 16.5),
            ];
            run(&mut g, Tool::Brush, brush.clone(), &points);
            let weight = crate::color::unit(opacity);
            for x in 14..57 {
                let expected = match mode {
                    PaintMode::Color(op) => blend_at(previous, INK, weight, op, x, 16),
                    PaintMode::Behind => blend(
                        [INK[0], INK[1], INK[2], weight],
                        previous,
                        65535,
                        Blend::Normal,
                    ),
                    PaintMode::Clear => crate::color::erase(previous, weight),
                };
                assert_eq!(
                    g.at(x as usize, 16),
                    expected,
                    "{mode:?} opacity={opacity} x={x}"
                );
            }
            assert_eq!(g.at(71, 38), previous);
        }
    }
}

#[test]
fn custom_ink_obeys_alpha_lock_and_a_fractional_selection() {
    let prior = [15704, 35219, 4241, 3452];
    for mode in PaintMode::all() {
        let mut g = Grid::blank(7);
        g.locked = true;
        g.mask = Some(vec![13070; W * H]);
        g.pixels[15 * W + 8] = prior;
        let b = Brush {
            paint_mode: mode,
            ..Brush::studio_default(Tool::Brush)
        };
        run(&mut g, Tool::Brush, b, &[point(8.5, 15.5)]);
        let c = g.at(8, 15);
        assert_eq!(c[3], prior[3]);
        assert_eq!(g.at(9, 15), [0; 4]);
        if let PaintMode::Color(op) = mode {
            let e = blend_at([prior[0], prior[1], prior[2], 65535], INK, 13070, op, 8, 15);
            assert_eq!(c[..3], e[..3], "{mode:?}");
        } else {
            assert_eq!(c, prior);
        }
    }
}
