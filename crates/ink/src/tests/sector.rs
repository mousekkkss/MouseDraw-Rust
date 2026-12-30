use super::*;

#[test]
fn ordinary_symmetry_settings_remain_unchanged_and_extensions_roundtrip(){
    assert_eq!(Symmetry::fan(6,1.,false,false),Symmetry::Radial(6));
    for m in [Symmetry::X,Symmetry::Y,Symmetry::XY,Symmetry::Radial(5)]{
        assert_eq!(m.clipped(true).clipped(false),m);
        assert_eq!(m.clipped(true).base(),m);
        assert!(m.clipped(true).detail().3);
    }
    let fan=Symmetry::fan(255,0.65,true,true);
    assert_eq!(fan.count(),24);
    assert_eq!(fan.detail(),(12,0.65,true,true));
    assert_eq!(fan.base(),Symmetry::Radial(12));
    let old:Symmetry=serde_json::from_str(r#"{"Radial":4}"#).unwrap();
    assert_eq!(old,Symmetry::Radial(4));
    let b=Brush{symmetry:fan,..Default::default()};
    let data=serde_json::to_vec(&b).unwrap();
    assert_eq!(serde_json::from_slice::<Brush>(&data).unwrap().normalized().symmetry,fan);
}

#[test]
fn kaleidoscope_mirrors_each_sector_instead_of_rotating_the_tip_twice(){
    for clip in [false,true]{
        let b=Brush{size:2.,symmetry:Symmetry::fan(2,1.,true,clip),..Default::default()};
        let mut g=Grid::blank(7);
        run(&mut g,Tool::Brush,b,&[point(51.5,26.5)]);
        for (x,y) in [(51,26),(31,26),(31,16),(51,16)]{assert_eq!(g.at(x,y),INK);}
        for (x,y) in [(36,31),(46,11),(41,21)]{assert_eq!(g.at(x,y),[0;4]);}
    }
}

#[test]
fn coverage_and_clipping_bound_the_swept_footprint_even_at_a_rotated_origin(){
    let mut b=Brush{size:3.,hardness:1.,symmetry:Symmetry::fan(2,0.5,false,true),
        symmetry_center:Some([22.5,19.5]),..Default::default()};
    let mut g=Grid::blank(11);
    run(&mut g,Tool::Brush,b.clone(),&[point(32.5,22.5),point(34.5,27.5)]);
    for (x,y) in [(32,22),(19,29),(34,27),(14,31)]{assert_eq!(g.at(x,y),INK);}
    assert!(g.pixels[..19*W].iter().all(|&c|c==[0;4]));
    b.symmetry=Symmetry::X.clipped(true);
    b.symmetry_angle=std::f32::consts::FRAC_PI_2;
    let mut hidden=Grid::blank(17);
    run(&mut hidden,Tool::Brush,b.clone(),&[point(24.5,9.5)]);
    assert_eq!(hidden.writes,0);
    run(&mut hidden,Tool::Brush,b,&[point(24.5,29.5)]);
    assert_eq!(hidden.at(24,9),INK);
    assert_eq!(hidden.at(24,29),INK);
}

#[test]
fn a_full_set_of_clipped_sectors_has_no_cracks_or_repeated_ink(){
    let b=Brush{size:35.,hardness:0.97,flow:0.19,opacity:0.79,..Default::default()};
    let p=point(41.5,21.5);
    let mut plain=Grid::blank(11);
    run(&mut plain,Tool::Brush,b.clone(),&[p]);
    for mode in [
        Symmetry::X.clipped(true),Symmetry::Y.clipped(true),Symmetry::XY.clipped(true),
        Symmetry::fan(2,1.,false,true),Symmetry::fan(3,1.,false,true),
        Symmetry::fan(6,1.,true,true),Symmetry::fan(12,1.,true,true),
    ]{
        for angle in [0.,0.327]{
            let mut covered=Grid::blank(5);
            let brush=Brush{symmetry:mode,symmetry_angle:angle,..b.clone()};
            run(&mut covered,Tool::Brush,brush,&[p]);
            assert!(plain.pixels.iter().zip(covered.pixels).all(|(a,b)|*a==b),"{mode:?}, {angle}");
        }
    }
}
