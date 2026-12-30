use super::*;
use crate::color::{mul,unit};

fn fill() -> Brush {
    let mut b = Brush {
        size: 91., stabilization: 0., pressure_size: true, pressure_opacity: true,
        flow: 0.37, opacity: 0.79, ..Default::default()
    };
    b.controls.closed_fill = true;
    b
}

fn box_path(x:f32) -> [InkPoint;5] {
    [point(x,5.),point(x+26.,5.),point(x+26.,34.),point(x,34.),point(x,5.)]
}

#[test]
fn live_triangle_retracts_against_the_original_and_resume_never_bridges() {
    let mut g = Grid::blank(9);
    let base = [47321,117,3534,21845];
    g.pixels.fill(base);
    let b = fill();
    let max = mul(unit(b.flow),unit(b.opacity));
    let mut s = Stroke::new(b.clone(),Tool::Brush,INK,17);
    let [a,b,c,_,_] = box_path(4.);
    for p in [a,b,c] { assert!(s.push(p,&mut g).is_empty()); }
    assert_eq!(g.at(24,10),crate::color::over(base,INK,max,false));
    assert_eq!(g.at(11,24),base);
    // Traverse the previous edge in reverse. The triangle disappears,
    // retaining the actual rim but no diagonal from the closure.
    s.push(b,&mut g);
    assert_eq!(g.at(24,10),base);
    assert_eq!(g.at(17,19),base);
    assert_ne!(g.at(29,18),base);
    s.start_segment();
    for p in box_path(48.) { s.push(p,&mut g); }
    let before = g.pixels.clone();
    assert!(s.finish_at(point(48.,5.),&mut g).is_empty());
    assert_eq!(g.pixels,before);
    assert_eq!(g.at(40,5),base);
    assert_eq!(g.at(60,19),crate::color::over(base,INK,max,false));
}

#[test]
fn disconnected_repeated_closed_shapes_cover_once_even_on_a_reflection_axis() {
    let mut b = fill();
    b.symmetry = Symmetry::X;
    let mut g = Grid::blank(5);
    g.mask = Some(vec![38271;W*H]);
    let mut stroke = Stroke::new(b.clone(),Tool::Brush,INK,33);
    for _ in 0..3 {
        for mut p in box_path(29.) {
            p.pressure = 0.012;
            stroke.push(p,&mut g);
        }
        stroke.start_segment();
    }
    stroke.finish(&mut g);
    let max = mul(mul(unit(b.flow),unit(b.opacity)),38271);
    assert_eq!(g.at(41,21)[3],max);
    assert!(g.pixels.iter().all(|p|p[3]<=max));
    assert_eq!(g.at(25,21)[3],0);
    for y in 6..33 { for x in 0..W { assert_eq!(g.at(x,y),g.at(W-1-x,y)); } }
}

#[test]
fn a_self_crossing_preserves_both_lobes_but_a_second_loop_opens_the_hole() {
    let mut g = Grid::blank(17);
    let mut s = Stroke::new(fill(),Tool::Brush,INK,17);
    let [a,b,c,d,_] = box_path(9.);
    for p in [a,c,b,d,a] { s.push(p,&mut g); }
    assert!(g.at(13,17)[3]>0 && g.at(30,17)[3]>0);
    assert_eq!(g.at(22,9),[0;4]);
    for p in [c,b,d,a] { s.push(p,&mut g); }
    assert_eq!(g.at(13,17),[0;4]);
    assert_eq!(g.at(30,17),[0;4]);
    assert_ne!(g.at(9,18),[0;4]);
}

#[test]
fn tapered_paper_stays_registered_on_independently_tiled_masks_and_a_true_lift() {
    let mut b = fill();
    b.texture = Some(Texture::new(3,2,vec![55,58017,20113,200,55401,32011]).unwrap());
    b.texture_strength = 0.86;
    b.grain = 0.31;
    b.taper_end = 0.9;
    b.symmetry = Symmetry::fan(4,1.,true,true);
    let mut a = Grid::blank(3);
    a.mask = Some((0..W*H).map(|i|(i*997)as u16).collect());
    let mut z = a.clone();
    z.span = W;
    // The original sector runs clockwise from the positive X ray.
    // A path entirely to the left should stay invisible in every arm.
    let mut outside = Grid::blank(11);
    run(&mut outside,Tool::Brush,b.clone(),
        &[point(-2.,13.75),point(38.,0.),point(40.,18.7),point(3.,29.)]);
    assert_eq!(outside.writes,0);
    let points = [point(39.,19.75),point(86.,22.75),point(72.,39.7),point(45.,33.)];
    let mut s = Stroke::new(b.clone(),Tool::Brush,INK,17);
    for &p in &points[..3] { s.push(p,&mut a); }
    assert!(s.finish_at(points[3], &mut a).is_empty());
    run(&mut z,Tool::Brush,b,&points);
    assert_eq!(a.pixels,z.pixels);
    assert!(a.pixels.iter().any(|p|p[3]%257 != 0));
}

#[test]
fn tap_and_geometry_handle_lock_eraser_and_mask_without_a_round_placeholder() {
    let b = fill();
    let mut g = Grid::blank(5);
    let path = box_path(3.);
    let mut preview = PreviewSampler::new(b.clone(),Tool::Brush,INK,29,g.size());
    let mut out = Vec::new();
    for &p in &path { preview.push_into(p,&mut out); }
    assert!(preview.predict(1500).is_none());
    preview.finish_into(&mut out);
    assert!(out.is_empty());
    run(&mut g,Tool::Brush,b.clone(),&[point(12.5,12.5)]);
    let alpha = mul(unit(b.opacity),unit(b.flow));
    assert_eq!(g.at(12,12)[3],alpha);
    assert!(g.pixels.iter().filter(|p|p[3]!=0).count()<=9);
    g.locked=true;
    g.pixels.fill(INK);
    run(&mut g,Tool::Eraser,b.clone(),&path);
    assert!(g.pixels.iter().all(|p|*p==INK));
    g.locked=false;
    run(&mut g,Tool::Eraser,b.clone(),&path);
    assert_eq!(g.at(14,14)[3],65535-alpha);
    g.mask_paint=true;
    g.locked=true;
    g.pixels.fill([0,0,0,65535]);
    run(&mut g,Tool::Eraser,b.clone(),&path);
    assert_eq!(g.at(14,14),[0,0,0,65535-alpha]);
    assert!(!b.path_geometry(Tool::Smudge));
    assert!(!b.supports_ink6());
}

// Independent point-in-polygon reference. Probe points well away from
// real edges so there is no need to share the scan converter's AA rule.
#[test]
fn parity_agrees_with_ray_crossing_during_every_frame_of_a_concave_path() {
    let mut g = Grid::blank(4);
    let mut s = Stroke::new(fill(),Tool::Brush,INK,17);
    let mut path = Vec::new();
    for (x,y) in [(-3.,4.),(65.,9.),(22.,37.),(29.,-2.),(75.,42.),(3.,21.),(15.,5.)] {
        path.push((x,y));
        s.push(point(x,y),&mut g);
        if path.len()<3 {continue;}
        for y in 0..H { for x in 0..W {
            let (px,py) = (x as f32+0.5,y as f32+0.5);
            let mut inside = false;
            let mut near = false;
            for i in 0..path.len() {
                let (a,b) = path[i];
                let (c,d) = path[(i+1)%path.len()];
                let cross = (px-a)*(d-b) - (py-b)*(c-a);
                if cross.abs()<1.4*(d-b).hypot(c-a) {near=true;}
                if (b>py)!=(d>py) && (px < a+(c-a)*(py-b)/(d-b)) {inside = !inside;}
            }
            if !near {assert_eq!(g.at(x,y)[3]!=0,inside,"at {x},{y} n={}",path.len());}
        }}
    }
}
