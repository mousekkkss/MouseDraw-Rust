use super::*;
use mousedraw_fill::{Ramp,Kind};
fn sheet()->Document{Document::new(259,33,Depth::Sixteen).unwrap()}
#[test]
fn pixel_gradient_respects_selection_and_alpha_lock_at_a_page_boundary(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,16<<20);
    let mut d=sheet();let p=[54,81,121,12345];
    d.active_mut().pixels.row_mut(128,2,259)[0]=p;
    d.active_mut().pixels.row_mut(129,2,259)[0]=p;
    d.active_mut().alpha_lock=true;
    d.selection=Some(Selection::rectangle(d.dimensions(),[125,2],[129,3]));
    let mut recipe=Recipe::new(Spec::new(d.dimensions(),Ramp::default()));
    recipe.destination=Destination::Pixels;
    apply(&mut d,&recipe,None,&mut w).unwrap();
    let t=&d.active_layer().pixels;
    assert_eq!(t.pixel(127,2),CLEAR);
    assert_eq!(t.pixel(128,2)[3],12345);
    assert!(t.pixel(128,2)[0]>30000);
    assert_eq!(t.pixel(129,2),p);
    assert!(!effect::gradient(d.active_layer()));
}
#[test]
fn new_layer_preserves_inverted_soft_selection_as_independent_mask(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,12<<20);
    let mut d=sheet();
    let mut s=Selection::new(d.dimensions(),FULL);
    s.row_mut(4,7)[0]=26899;
    d.selection=Some(s);
    let rgb=[244,4321,12355];
    let recipe=Recipe::new(Spec::solid(rgb));
    apply(&mut d,&recipe,None,&mut w).unwrap();
    let l=d.active_layer();let id=l.id;
    assert_eq!(l.mask.as_ref().unwrap().len(),1);assert_eq!(l.mask_default,FULL);
    assert_eq!(l.mask.as_ref().unwrap().pixel(4,7)[3],26899);
    assert_eq!(l.pixels.pixel(4,7),[244,4321,12355,FULL]);
    assert!(effect::protected(l));
    let mut recipe=Recipe::existing(l).unwrap();
    recipe.spec=Spec::solid([123,234,345]);
    d.selection=None;
    apply(&mut d,&recipe,None,&mut w).unwrap();
    assert_eq!(d.layers.len(),2);assert_eq!(d.active,id);
    assert_eq!(d.active_layer().mask.as_ref().unwrap().pixel(4,7)[3],26899);
    assert_eq!(d.active_layer().pixels.pixel(4,7)[0],123);
}
#[test]
fn filling_a_mask_preserves_the_layer_and_coverage(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,8<<20);
    let mut d=sheet();
    let p=[7,8,9,FULL];
    d.active_mut().pixels.row_mut(0,0,259)[0]=p;
    d.active_mut().mask=Some(Tiles::default());
    d.active_mut().mask_default=FULL;
    d.edit_mask=true;
    let mut recipe=Recipe::new(Spec::solid([55;3]));
    recipe.destination=Destination::Pixels;
    apply(&mut d,&recipe,None,&mut w).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(0,0),p);
    assert_eq!(d.active_layer().mask.as_ref().unwrap().pixel(0,0)[3],55);
}
#[test]
fn changing_geometry_moves_the_editable_plane_and_fills_new_margins(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,32<<20);
    let mut d=sheet();
    let mut recipe=Recipe::new(Spec::new(d.dimensions(),Ramp::default()));
    recipe.spec.kind=Kind::Radial;recipe.spec.dither=false;
    apply(&mut d,&recipe,None,&mut w).unwrap();
    geometry::Layout::canvas(d.dimensions(),[302,41],[7,2]).apply(&mut d,&mut w).unwrap();
    let moved=fill::open(d.active_layer()).unwrap();
    assert_eq!(moved.start.x,7.);
    assert_eq!(d.active_layer().pixels.pixel(301,40),[FULL;4]);
    geometry::resize(&mut d,[604,41],geometry::Kernel::Cubic,&mut w).unwrap();
    let scaled=fill::open(d.active_layer()).unwrap();
    assert_eq!(scaled.start.x,14.);
    assert_eq!(scaled.axis.y,moved.axis.y);
    let mut b=fill::Work::new(&ctx,8<<20);
    let direct=fill::draw(d.dimensions(),d.depth,&scaled,None,&mut b).unwrap();
    for x in [0,127,128,371,603]{assert_eq!(direct.pixel(x,17),d.active_layer().pixels.pixel(x,17));}
}
#[test]
fn perspective_is_invertible_before_and_after_serialization(){
    let mut a=Spec::new([210,170],Ramp::default());
    let matrix=[1.1,0.12,30.,0.4,1.5,2.,0.0005,0.0004,1.];
    let b=a.location(0.36,0.89);
    let z=0.0005*b.x+0.0004*b.y+1.;
    a.project(matrix).unwrap();
    let mut l=Layer::empty(9,"图案");
    fill::save(&mut l,&a).unwrap();
    let m=fill::open(&l).unwrap();
    let p=m.location(0.36,0.89);
    assert!((p.x-(1.1*b.x+0.12*b.y+30.)/z).abs()<1e-8);
    assert!((p.y-(0.4*b.x+1.5*b.y+2.)/z).abs()<1e-8);
    let [u,v]=m.uv(p).unwrap();assert!((u-0.36).abs()+(v-0.89).abs()<1e-10);
}
#[test]
fn position_lock_and_failed_material_keep_existing_snapshot(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,8<<20);
    let mut d=sheet();
    let q=Recipe::new(Spec::solid([111,222,333]));
    apply(&mut d,&q,None,&mut w).unwrap();
    d.active_mut().lock_position=true;
    let before=d.active_layer().pixels.clone();
    let mut r=Recipe::existing(d.active_layer()).unwrap();
    r.spec.translate(1.,0.);
    assert!(apply(&mut d,&r,None,&mut w).is_err());
    r.spec=Spec::swatch(fill::Swatch::new("无附件".into(),[3,5]));
    d.active_mut().lock_position=false;
    assert!(apply(&mut d,&r,None,&mut w).is_err());
    assert!(before.same(&d.active_layer().pixels));
    assert_eq!(d.assets.len(),0);
}
