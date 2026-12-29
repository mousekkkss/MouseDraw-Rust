use super::*;
use crate::{Job,Op,Output,Stack,Preview};
use mousedraw_canvas::{Depth,Document,Selection};

fn stroke(from:[f32;2],to:[f32;2],dt:f32,reverse:bool)->Motion{
    Motion{from:Point{xy:from,pressure:1.},to:Point{xy:to,pressure:1.},seconds:dt,reverse}
}
fn brush()->Brush{Brush{size:48.,density:0.7,strength:1.,..Default::default()}}
fn scene()->Document{
    let mut d=Document::new(402,58,Depth::Sixteen).unwrap();
    for y in 0..d.height{for x in 0..d.width{
        d.active_mut().pixels.row_mut(x,y,402)[0]=[419+x as u16*122,83+y as u16*921,38017,46007];
    }}
    d
}
#[test]
fn codec_accepts_sparse_signed_samples_and_rejects_invalid_lengths_and_trailers(){
    let mut g=Grid::new(43,12).unwrap();
    for (x,y,v) in [(0,0,-2.),(42,1,2.),(11,5,-0.10939874)]{
        g.set(x,y,Node{uv:[v,-v],frozen:131});
    }
    let mesh=Liquify::new(g.clone());
    let bytes=mesh.export().unwrap();
    let parsed=Liquify::import(&bytes).unwrap();
    let loaded=parsed.grid().unwrap();
    for y in 0..12{for x in 0..43{
        let sample=g.node(x,y);let decoded=loaded.node(x,y);
        assert_eq!(sample.frozen,decoded.frozen);
        assert!((sample.uv[0]-decoded.uv[0]).abs()<=1./8388608.);
    }}
    let mut wire:serde_json::Value=serde_json::from_slice(&bytes).unwrap();
    wire["cols"]=serde_json::json!(1538);
    assert!(Liquify::import(&serde_json::to_vec(&wire).unwrap()).is_err());
    wire["cols"]=serde_json::json!(43);
    let mut s=wire["packed"].as_str().unwrap().to_owned();s.push_str("AAAA");wire["packed"]=s.into();
    assert!(Liquify::import(&serde_json::to_vec(&wire).unwrap()).is_err());
}
#[test]
fn frozen_pinned_and_selected_mesh_nodes_resist_motion(){
    let size=[200,100];let mut g=Grid::blank(size,false).unwrap();
    let ctx=Context::standalone();
    g.apply(size,Operation::Brush(Tool::Freeze,brush(),vec![stroke([60.,40.],[60.,40.],0.,false)],None),&ctx).unwrap();
    let initial=g.clone();
    g.apply(size,Operation::Brush(Tool::Warp,brush(),vec![stroke([40.,40.],[136.,40.],0.12,false)],
        Some(Mask::Coverage(Selection::rectangle(size,[0,0],[110,100])))),&ctx).unwrap();
    assert_eq!(g.node(60,40),initial.node(60,40));assert_eq!(g.node(120,40),initial.node(120,40));
    assert!(g.node(94,40).uv[0]<0.);assert_eq!(initial.node(94,40).uv,[0.;2]);
    g.apply(size,Operation::Brush(Tool::Bloat,Brush{pin:true,..brush()},vec![stroke([5.,5.],[5.,5.],0.08,false)],None),&ctx).unwrap();
    assert_eq!(g.node(0,5).uv,[0.;2]);
    g.apply(size,Operation::Clear,&ctx).unwrap();assert!(!g.active());
    assert_eq!(g.node(60,40).frozen,255);
}
#[test]
fn radial_direction_and_reverse_are_consistent_with_the_inverse_map(){
    let size=[90,90];let ctx=Context::standalone();
    let perform=|tool,reverse|{
        let mut field=Grid::blank(size,false).unwrap();
        field.apply(size,Operation::Brush(tool,brush(),vec![stroke([45.,45.],[45.,45.],0.05,reverse)],None),&ctx).unwrap();
        field.node(53,45).uv
    };
    assert!(perform(Tool::Pucker,false)[0]>0.);
    assert_eq!(perform(Tool::Pucker,true),perform(Tool::Bloat,false));
    assert!(perform(Tool::Cw,false)[1]<0.);
    assert_eq!(perform(Tool::Ccw,true),perform(Tool::Cw,false));
}
#[test]
fn editing_then_reopening_a_mesh_yields_the_same_words_and_shares_untouched_pages(){
    let ctx=Context::standalone();let mut doc=scene();let size=doc.dimensions();
    let base=doc.active_layer().pixels.clone();let mut grid=Grid::blank(size,false).unwrap();
    grid.apply(size,Operation::Brush(Tool::Warp,brush(),vec![stroke([81.,29.],[114.,29.],0.08,false)],None),&ctx).unwrap();
    let job=Job::single(&doc,Op::Liquify(Liquify::new(grid).into()),Output::Stack,false).unwrap();
    crate::render(&doc,&job,64<<20,&ctx).unwrap().apply(&mut doc).unwrap();
    let first=doc.active_layer().pixels.clone();
    assert_ne!(base.pixel(113,29),first.pixel(113,29));
    assert!(Arc::ptr_eq(base.tile([3,0]).unwrap(),first.tile([3,0]).unwrap()));
    let stack=Stack::read(&doc,doc.active).unwrap().unwrap();
    let copy=Job::stack(&doc,&stack);crate::render(&doc,&copy,64<<20,&ctx).unwrap().apply(&mut doc).unwrap();
    for (key,p)in first.iter(){assert_eq!(doc.active_layer().pixels.tile(key).unwrap().pixels(),p.pixels());}
}
#[test]
fn live_preview_resets_pages_that_revert_to_identity(){
    let doc=scene();let size=doc.dimensions();let ctx=Context::standalone();
    let mut grid=Grid::blank(size,true).unwrap();
    let build=|g:Grid|Job::single(&doc,Op::Liquify(Liquify::new(g).into()),Output::Replace,false).unwrap();
    let base=build(grid.clone());let mut cache=Preview::build(&doc,&base,400,72<<20,&ctx).unwrap();
    let old=cache.render(&base,0,&ctx).unwrap();
    grid.apply(size,Operation::Brush(Tool::Ccw,brush(),vec![stroke([30.,37.],[30.,37.],0.08,false)],None),&ctx).unwrap();
    let warped=cache.render(&build(grid),0,&ctx).unwrap();
    assert_ne!(old.after,warped.after);assert_eq!(cache.render(&base,0,&ctx).unwrap().after,old.after);
}
#[test]
fn linear_transparent_sampling_never_leaks_hidden_rgb(){
    let mut image=Tiles::default();image.row_mut(0,0,2).copy_from_slice(&[[65401,95,300,0],[1225,7294,173,65535]]);
    let mut grid=Grid::new(2,2).unwrap();for y in 0..2{for x in 0..2{grid.set(x,y,Node{uv:[0.25,0.],frozen:0});}}
    let mut model=Liquify::new(grid);model.quality=Quality::Linear;
    let step=Step::new(Op::Liquify(model.clone().into()),None);
    let output=render(&image,[2,1],Depth::Sixteen,&step,&model,None,&Context::standalone()).unwrap();
    assert_eq!(output.pixel(0,0),[1225,7294,173,32768]);assert_eq!(output.pixel(1,0),[1225,7294,173,32768]);
}
