use super::*;
use crate::dynamics::{Signals,Streams};

fn relief(high:bool, source:PaperKind) -> Brush {
    let mut b = Brush {
        size:64., pressure_size:false, hardness:1., opacity:0.73, spacing:0.117,
        texture_strength:0.8, contact: Contact::Legacy, ..Default::default()
    };
    b.controls.paper_recipe = Some(PaperRecipe {
        source:Some(source), per_tip:true, noise:0.81, ..Default::default()
    });
    b.for_precision(high)
}

#[test]
fn pigment_relief_keeps_its_local_orientation_under_translation_and_reflection() {
    for high in [false,true] {
        for kind in [PaperKind::TipNoise,PaperKind::Graphite] {
            let first = relief(high,kind);
            let draw = |b:Brush, x:usize| {
                let mut g = Grid::blank(7);
                run(&mut g,Tool::Brush,b,&[point(x as f32 + 0.5,21.5)]);
                g
            };
            let a = draw(first.clone(),22);
            let b = draw(first.clone(),56);
            let mut flipped = first.clone();
            flipped.controls.paper_recipe.as_mut().unwrap().flip_x = true;
            let c = draw(flipped,56);
            let mut turned = first.clone();
            turned.fixed_angle = Some(std::f32::consts::FRAC_PI_2);
            let d = draw(turned,22);
            let mut sym = first.clone();
            sym.symmetry = Symmetry::X;
            let e = draw(sym,41);
            let mut row = Vec::new();
            for i in 0..=10 {
                let px = a.at(22+i,21);
                assert_eq!(px,b.at(56+i,21));
                assert_eq!(px,c.at(56-i,21));
                assert!(px[3].abs_diff(d.at(22,21+i)[3]) <= 1);
                let cap = px[3].max(a.at(22-i,21)[3]);
                assert_eq!(e.at(41+i,21)[3],cap);
                assert_eq!(e.at(41-i,21)[3],cap);
                row.push(px[3]);
            }
            assert!(row.windows(2).any(|v|v[0]!=v[1]));
        }
    }
}

#[test]
fn depth_uses_the_unprojected_sensor_and_an_independent_per_particle_stream() {
    let seed = 0x17e3_2aee;
    let mut b = relief(true,PaperKind::TipNoise);
    b.max_tilt = 1.;
    b.size_jitter = 0.13;
    b.angle_jitter = 0.45;
    b.scatter = 0.27;
    b.hue_jitter = 0.31;
    b.controls.paper_recipe.as_mut().unwrap().depth = vec![
        Driver {source: InputSource::Pressure, minimum:0.25, ..Default::default()},
        Driver {source: InputSource::Tilt, ..Default::default()},
        Driver {source: InputSource::Speed, ..Default::default()}
    ];
    let signal = || Signals {
        point: InkPoint{tilt_x:0.5, ..InkPoint::new(35.,20.,0.5,0)},
        continuous:false, distance:0., total:None, speed:0.75,
        direction:0., initial:None, spray:false,
    };
    let mut ordinary = Streams::new(seed);
    let mut varying = Streams::new(seed);
    let mut varied = b.clone();
    varied.controls.paper_recipe.as_mut().unwrap().depth[0].jitter = 0.72;
    let p = b.frame(signal(),seed,&mut ordinary);
    let q = varied.frame(signal(),seed,&mut varying);
    for word in [270369_u32,67634689,2647435461,307599695] {
        let control = p.mark(&b,seed,&mut ordinary,INK).dab;
        let mut actual = q.mark(&varied,seed,&mut varying,INK).dab;
        assert!((control.texture-0.1875).abs()<1e-6);
        let expected = 0.1875 * (1. - 0.72 * (word as f32 / 4294967296.));
        assert!((actual.texture-expected).abs()<1e-6);
        actual.texture = control.texture;
        assert_eq!(actual,control);
    }
}

#[test]
fn fast_and_general_paths_sample_the_same_relief_through_pressure_turns_and_lift() {
    for high in [false,true] {
        for image in [false,true] {
            for opacity in [0.51,1.] {
                let mut b = relief(high,PaperKind::TipNoise);
                if image {
                    b.tip = Texture::colored(2,1,vec![[479,35137,6631,21776],[42576,5517,15,63271]]);
                    b.fixed_angle=Some(0.48);
                    b.ratio=0.71;
                }
                b.opacity = opacity;
                b.pressure_size = true;
                b.flow = 0.26;
                b.controls.paper_recipe.as_mut().unwrap().depth = vec![
                    Driver {source:InputSource::Progress,minimum:0.42,..Default::default()},
                    Driver {source:InputSource::Pressure,minimum:0.1,..Default::default()}
                ];
                assert!(b.needs_length() && !b.supports_ink6());
                let render = |n,mode| {
                    let mut g = Grid::blank(n);
                    let mut pen = Stroke::new(b.clone(),Tool::Brush,INK,17)
                        .round_strategy(false,mode==1);
                    if mode==2 {pen=pen.scalar_reference();}
                    let mut dabs=Vec::new();
                    for p in [
                        InkPoint::new(14.2,10.5,1.,1),
                        InkPoint::new(67.5,32.4,0.48,1184),
                        InkPoint::new(41.1,9.2,0.76,2336)
                    ] {
                        pen.push_into(p,&mut g,&mut dabs);
                    }
                    pen.finish_at_into(InkPoint::new(9.9,24.1,0.,7602),&mut g,&mut dabs);
                    (dabs,g.pixels)
                };
                let expected=render(41,2);
                assert!(expected.1.iter().any(|p|p[3]!=0));
                assert_eq!(render(3,0),expected);
                assert_eq!(render(13,1),expected);
            }
        }
    }
}

#[test]
fn native_noise_geometry_uses_nominal_diameter_and_image_stamp_resolution() {
    let mut b = relief(true,PaperKind::TipNoise);
    for (size,expected) in [(8.,64),(48.4,97),(256.,512),(1200.,512)] {
        b.size = size;
        let mut copy=b.clone();
        assert!(copy.procedural_bytes() >= 8 * expected as usize * expected as usize);
        copy.prepare_recipe();
        let stored = serde_json::to_value(&copy).unwrap();
        assert!(stored["texture"].is_null());
        assert_eq!(stored["controls"]["paper_recipe"]["source"],"TipNoise");
        let tex=copy.texture.unwrap();
        assert!(tex.is_generated());
        assert_eq!((tex.width(),tex.height()),(expected,expected));
    }
    b.size=12.;
    b.tip=Texture::new(3,1,vec![1,7,8]);
    b.prepare_recipe();
    assert_eq!(b.texture.unwrap().width(),512);
}
