//! Legacy page masks and per-impression native textures have deliberately
//! different behaviour where two opaque contacts overlap.
use super::*;
use crate::dynamics::{Signals, Streams};

fn sheet() -> Brush {
    let mut b = Brush {
        size: 32., hardness: 1., pressure_size: false, spacing: 1. / 32.,
        texture: Texture::new(1,1,vec![0]), texture_strength: 0.5,
        contact: Contact::Legacy, sampling: Sampling::Legacy,
        ..Default::default()
    };
    b.controls.paper_recipe = Some(PaperRecipe { after_stroke: true, ..Default::default() });
    b
}

#[test]
fn opaque_contacts_share_one_page_mask_in_legacy_mode_only() {
    for high in [false,true] {
        let mut b = sheet();
        b.count = 10;
        assert!(b.fixed_overlay() && b.dynamic_ceiling() && !b.paper_enabled());
        let page = b.clone().for_precision(high);
        assert_eq!(page.sampling, if high {Sampling::Native} else {Sampling::Classic});
        b.controls.paper_recipe = Some(PaperRecipe { stretch: 1.25, ..Default::default() });
        let old = serde_json::to_value(&b).unwrap();
        assert!(old["controls"]["paper_recipe"].get("after_stroke").is_none());
        let native = serde_json::from_value::<Brush>(old).unwrap().normalized().for_precision(high);
        assert!(!native.fixed_overlay() && !native.dynamic_ceiling());
        for (brush, expected) in [(page,32768u16),(native,65472u16)] {
            let mut image = Grid::blank(3);
            let marks = run(&mut image, Tool::Brush, brush.clone(), &[point(31.5,20.5)]);
            assert_eq!(marks.len(),10);
            assert_eq!(image.at(31,20),[INK[0],INK[1],INK[2],expected]);
            let mut erase = Grid::blank(7);
            erase.pixels.fill(INK);
            run(&mut erase,Tool::Eraser,brush,&[point(31.5,20.5)]);
            assert_eq!(erase.at(31,20)[3],u16::MAX - expected);
        }
    }
}

#[test]
fn page_pressure_changes_the_deposit_before_the_fixed_mask() {
    for high in [false,true] {
        let mut b = sheet().for_precision(high);
        b.dynamics.texture = Curve(vec![[0.,0.],[1.,1.]]);
        for (pressure, flow, alpha) in [(0.,0.45,14746),(0.5,0.725,23757),(1.,1.,32768)] {
            let mut g = Grid::blank(17);
            let p = InkPoint::new(31.5,20.5,pressure,1000);
            let mut stroke = Stroke::new(b.clone(),Tool::Brush,INK,31);
            let d = stroke.push(p,&mut g);
            assert_eq!(d.len(),1);
            assert!((d[0].flow-flow).abs()<1e-6);
            assert_eq!(d[0].texture,0.5);
            assert_eq!(g.at(31,20)[3],alpha);
        }
        b.max_tilt = 1.;
        b.tilt = true;
        b.dynamics.tilt_texture = b.dynamics.texture.clone();
        b.dynamics.velocity_texture = b.dynamics.texture.clone();
        let s = Signals {
            point: InkPoint {tilt_x:0.5,..InkPoint::new(31.5,20.5,0.5,1000)},
            continuous:false, distance:0., total:None, speed:0.5,
            direction:0., initial:None, spray:false,
        };
        let sample = |b: &Brush| b.evaluate(s,88,&mut Streams::new(88),INK).0.dab;
        let d = sample(&b);
        assert!((d.flow-0.51875).abs()<1e-6 && d.texture==0.5);
        b.controls.paper_recipe.as_mut().unwrap().per_tip = true;
        let local = sample(&b);
        assert_eq!((local.flow,local.texture),(1.,0.0625));
        b.controls.paper_recipe.as_mut().unwrap().per_tip = false;
        b.paper = Some(Paper {depth:0.5,stretch:1.});
        let material = sample(&b);
        assert!(!b.fixed_overlay());
        assert_eq!(material.flow,1.);
        assert!((material.texture-0.551875).abs()<1e-6);
    }
}

#[test]
fn page_relief_attenuates_a_scattered_pickup_only_once() {
    for high in [false,true] {
        let mut b = sheet().for_precision(high);
        b.count = 5;
        b.scatter = 0.05;
        b.smudge_strength = 1.;
        let mut g = Grid::blank(3);
        for (i,p) in g.pixels.iter_mut().enumerate() {
            *p = [if i%W<32 {100} else {50100}, 973, 345, 65535];
        }
        let mut stroke = Stroke::new(b,Tool::Smudge,INK,72);
        stroke.push(point(31.5,20.5),&mut g);
        stroke.finish_at(point(34.5,20.5),&mut g);
        // 0.83 * 32768/65535 * 50000 is approximately 20750.317.
        for x in 32..=34 { assert_eq!(g.at(x,20),[29350,973,345,65535]); }
    }
}

#[test]
fn page_mask_matches_general_raster_on_reversals_at_either_depth() {
    for high in [false,true] {
        for imaged in [false,true] {
            let mut b = sheet();
            b.size = 70.;
            b.spacing = 0.083;
            b.flow = 0.18;
            b.texture_strength = 0.79;
            b.texture = Texture::new(3,1,vec![401,13891,64233]);
            b.texture_angle = 1.3;
            b.texture_scale = 0.35;
            b.dynamics.texture = Curve(vec![[0.,0.],[1.,0.93]]);
            if imaged {
                b.tip = Texture::colored(2,2,vec![
                    [1501,135,1009,65002],[61230,411,32769,37251],
                    [592,231,4037,3102],[6187,299,57004,48002],
                ]);
            }
            let b = b.for_precision(high);
            let mut a = Grid::blank(9);
            let mut r = Grid::blank(1);
            let mut fast = Stroke::new(b.clone(),Tool::Brush,INK,84);
            let mut reference = Stroke::new(b,Tool::Brush,INK,84).scalar_reference();
            for (x,p) in [(4.5,0.2),(58.5,0.92),(19.5,0.38),(70.5,0.7)] {
                let v = InkPoint::new(x,21.,p,0);
                assert_eq!(fast.push(v,&mut a),reference.push(v,&mut r));
                assert!(a.pixels == r.pixels,"high={high} image={imaged} x={x}");
            }
            let up = point(35.,20.);
            assert_eq!(fast.finish_at(up,&mut a),reference.finish_at(up,&mut r));
            assert_eq!(a.pixels,r.pixels);
        }
    }
}
