use super::*;
use mousedraw_workset::Context;
use mousedraw_canvas::Layer;
use std::collections::BTreeSet;
const MEMORY:usize=48<<20;
const BLACK:Color=[0,0,0,FULL];
const PIGMENT:Color=[3003,42007,63013,FULL];
fn empty(width:u32,height:u32)->Document{
    let mut d=Document::new(width,height,Depth::Sixteen).unwrap();
    d.paper=None;d
}
fn request(d:&Document,x:f32,y:f32)->Request{
    Request{options:Options{aa:false,tolerance:0,..Default::default()},size:d.dimensions(),mask:d.edit_mask,
        points:vec![Dot::at(x,y)],color:PIGMENT}
}
fn put(d:&mut Document,x:u32,y:u32,c:Color){
    let width=d.width;
    d.active_mut().pixels.row_mut(x,y,width)[0]=c;
}
fn outline(d:&mut Document,x:u32,y:u32,w:u32,h:u32){
    for i in x..=x+w{put(d,i,y,BLACK);put(d,i,y+h,BLACK);}
    for j in y..=y+h{put(d,x,j,BLACK);put(d,x+w,j,BLACK);}
}
fn mask(d:&Document,q:&Request)->Result<Selection>{
    region(d,q,&[d.active],&mut Work::new(&Context::standalone(),MEMORY))
}
fn apply(d:&mut Document,q:&Request)->Result<()>{
    let id=d.active;
    fill(d,q,&[id],&mut Work::new(&Context::standalone(),MEMORY))
}

#[test]
fn cross_tile_component_stops_at_one_word_difference_and_respects_multiple_seeds(){
    let mut d=empty(EDGE+6,4);
    for y in 0..4{put(&mut d,EDGE,y,[0,0,0,1]);}
    let mut q=request(&d,1.,1.);
    let a=mask(&d,&q).unwrap();
    assert_eq!(a.value(EDGE-1,1),FULL);assert_eq!(a.value(EDGE+1,1),0);
    q.points.push(Dot::at(EDGE as f32+3.,1.));
    let a=mask(&d,&q).unwrap();
    assert_eq!(a.value(EDGE+1,1),FULL);assert_eq!(a.value(EDGE,1),0);
    q.options.multi=false;
    assert_eq!(mask(&d,&q).unwrap().value(EDGE+1,1),0);
    q.options.tolerance=1;
    assert_eq!(mask(&d,&q).unwrap().value(EDGE,1),FULL);
}
#[test]
fn a_virtual_closure_stays_closed_and_an_isolated_narrow_slot_is_recovered(){
    let mut d=empty(32,21);
    outline(&mut d,4,4,18,12);put(&mut d,11,4,CLEAR);
    let mut q=request(&d,12.,9.);
    assert_eq!(mask(&d,&q).unwrap().value(0,0),FULL);
    q.options.gap=1;q.options.scale=2;
    let got=mask(&d,&q).unwrap();
    assert_eq!(got.value(11,4),0);assert_eq!(got.value(11,2),0);
    assert_eq!(got.value(12,4),FULL);assert_eq!(got.value(12,3),0);
    outline(&mut d,25,4,2,10);
    q.points[0]=Dot::at(26.,8.);q.options.scale=0;
    assert_eq!(mask(&d,&q).unwrap().value(26,8),FULL);
    q.options.narrow=false;
    assert!(mask(&d,&q).is_err());
}
#[test]
fn diagonal_connectivity_and_noncontiguous_color_replace(){
    let mut d=empty(6,6);
    put(&mut d,1,1,BLACK);put(&mut d,2,2,BLACK);put(&mut d,4,4,BLACK);
    let mut q=request(&d,1.,1.);
    assert_eq!(mask(&d,&q).unwrap().value(2,2),0);
    q.options.diagonal=true;assert_eq!(mask(&d,&q).unwrap().value(2,2),FULL);
    q.options.contiguous=false;assert_eq!(mask(&d,&q).unwrap().value(4,4),FULL);
    q.options.mode=Mode::Area;q.options.target=Target::Color;q.options.closed=false;q.options.color=[0;3];
    apply(&mut d,&q).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(2,2),PIGMENT);
    assert_eq!(d.active_layer().pixels.pixel(3,3),CLEAR);
}

#[test]
fn selection_is_a_barrier_and_soft_coverage_is_only_applied_once(){
    let mut d=empty(25,7);
    let mut s=Selection::new(d.dimensions(),0);
    for x in [3,4,5,7]{s.row_mut(x,2)[0]=23456;}
    d.selection=Some(s.clone());
    let q=request(&d,3.,2.);
    apply(&mut d,&q).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(4,2)[3],23456);
    assert_eq!(d.active_layer().pixels.pixel(7,2),CLEAR);
    assert!(d.selection.as_ref().unwrap().same(&s));
    assert!(mask(&d,&request(&d,8.,2.)).is_err());
}

#[test]
fn closed_enclosure_outline_and_lasso_modes_have_distinct_domains(){
    let mut d=empty(31,24);
    outline(&mut d,7,6,13,10);
    let mut q=request(&d,2.,2.);
    q.points.extend([Dot::at(26.,2.),Dot::at(26.,21.),Dot::at(2.,21.)]);
    q.options.mode=Mode::Enclose;
    let area=mask(&d,&q).unwrap();
    assert_eq!(area.value(10,9),FULL);assert_eq!(area.value(7,9),0);assert_eq!(area.value(4,4),0);
    q.options.target=Target::Solids;
    let line=mask(&d,&q).unwrap();
    assert_eq!(line.value(10,9),0);assert_eq!(line.value(7,9),FULL);
    q.options.target=Target::Silhouette;
    assert_eq!(mask(&d,&q).unwrap().value(10,9),FULL);
    q.options.mode=Mode::Lasso;
    let whole=mask(&d,&q).unwrap();
    assert_eq!(whole.value(4,4),FULL);assert_eq!(whole.value(0,0),0);
}
#[test]
fn pressure_controls_missed_cells_and_open_border_is_optional(){
    let mut d=empty(32,32);
    outline(&mut d,10,10,12,12);
    let mut q=request(&d,16.,16.);
    q.options.mode=Mode::Missed;q.options.diameter=26;q.points[0].pressure=0.15;
    assert!(mask(&d,&q).is_err());
    q.options.pressure=false;
    assert_eq!(mask(&d,&q).unwrap().value(16,16),FULL);
    q.options.mode=Mode::Area;
    assert_eq!(mask(&d,&q).unwrap().value(1,1),0);
    q.options.border=true;
    assert_eq!(mask(&d,&q).unwrap().value(1,1),FULL);
}
#[test]
fn chosen_references_and_legacy_metadata_are_preserved(){
    let mut d=empty(31,30);
    outline(&mut d,7,6,13,10);
    let line=d.active;
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),r#"{"future":{"keep":42}}"#.into());
    super::super::insert_layer(&mut d,Layer::empty(0,"着色")).unwrap();
    let mut q=request(&d,9.,9.);
    q.options.reference=Reference::Reference;
    assert!(mask(&d,&q).is_err());
    assign_references(&mut d,&BTreeSet::from([line])).unwrap();
    assert!(paper::reference(d.layer(line).unwrap()));
    assert!(d.layer(line).unwrap().metadata[effect::OLD_ROW].contains("future"));
    apply(&mut d,&q).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(9,9),PIGMENT);
    assert_eq!(d.active_layer().pixels.pixel(2,2),CLEAR);
    assert_eq!(d.layer(line).unwrap().pixels.pixel(7,9),BLACK);
}
#[test]
fn vector_reference_uses_actual_centerline_and_can_include_the_edge(){
    use mousedraw_paths::{Paths,Curve,Point,Node,put_layer_vector};
    let mut d=empty(32,24);
    let mut curve=Curve::new("square");
    curve.nodes=[[6.5,4.5],[24.5,4.5],[24.5,18.5],[6.5,18.5]].map(|[x,y]|Node::at(Point::new(x,y))).to_vec();
    curve.closed=true;
    put_layer_vector(d.active_mut(),Some(&Paths::single(curve))).unwrap();
    super::super::insert_layer(&mut d,Layer::empty(0,"底色")).unwrap();
    let mut q=request(&d,15.,11.);
    q.options.vector=true;q.options.tolerance=128;
    let inside=mask(&d,&q).unwrap();
    assert_eq!(inside.value(15,11),FULL);assert_eq!(inside.value(1,1),0);
    assert_eq!(inside.value(6,11),0);
    q.options.include_path=true;
    assert_eq!(mask(&d,&q).unwrap().value(6,11),FULL);
}
#[test]
fn behind_erase_lock_and_mask_have_separate_writing_rules(){
    let mut d=empty(8,8);
    put(&mut d,6,6,BLACK);
    let mut q=request(&d,1.,1.);
    q.options.mode=Mode::Area;q.options.closed=false;q.options.target=Target::All;q.options.blend=Mix::Behind;
    apply(&mut d,&q).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(6,6),BLACK);
    assert_eq!(d.active_layer().pixels.pixel(1,1),PIGMENT);
    d.active_mut().alpha_lock=true;q.options.ink=Ink::Erase;
    assert!(apply(&mut d,&q).is_err());
    d.active_mut().mask=Some(Tiles::default());d.active_mut().mask_default=FULL;
    d.edit_mask=true;q.mask=true;q.options.opacity=23456;
    apply(&mut d,&q).unwrap();
    assert_eq!(d.active_layer().mask.as_ref().unwrap().pixel(1,1)[3],!23456u16);
    assert_eq!(d.active_layer().pixels.pixel(1,1),PIGMENT);
}
#[test]
fn large_sparse_page_uses_a_local_window_and_refuses_insufficient_budget(){
    let mut d=empty(14000,13000);
    outline(&mut d,9200,9000,330,160);
    let q=request(&d,9350.,9070.);
    apply(&mut d,&q).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(9210,9010),PIGMENT);
    assert_eq!(d.active_layer().pixels.pixel(9000,9100),CLEAR);
    let before=d.active_layer().pixels.clone();
    assert!(fill(&mut d,&q,&[],&mut Work::new(&Context::standalone(),256)).is_err());
    assert!(before.same(&d.active_layer().pixels));
}
#[test]
fn sample_has_separate_petals_and_a_three_pixel_gap_in_the_corner(){
    let context=Context::standalone();
    let doc=example(&mut Work::new(&context,MEMORY)).unwrap();
    assert_eq!(doc.dimensions(),SAMPLE_SIZE);
    assert!(doc.paper.is_none());
    let pixels=&doc.active_layer().pixels;
    assert_eq!(pixels.pixel(0,0),CLEAR);
    assert_eq!(pixels.pixel(212,58),CLEAR);
    assert_eq!(pixels.pixel(389,68),CLEAR);
    assert_eq!(pixels.pixel(387,41)[3],FULL);
    for x in 388..=390{assert_eq!(pixels.pixel(x,41),CLEAR);}
    assert_eq!(pixels.pixel(391,41)[3],FULL);
    let upper=mask(&doc,&request(&doc,212.,58.)).unwrap();
    assert_eq!(upper.value(212,58),FULL);
    assert_eq!(upper.value(0,0),0);
    assert_eq!(upper.value(140,93),0);
    let mut ring=request(&doc,389.,68.);
    ring.options.gap=2;
    assert_eq!(mask(&doc,&ring).unwrap().value(0,0),FULL);
    ring.options.gap=3;
    let closed=mask(&doc,&ring).unwrap();
    assert_eq!(closed.value(389,68),FULL);
    assert_eq!(closed.value(0,0),0);
    assert_eq!(pixels.pixel(389,41),CLEAR);
}

#[test]
fn preview_sheet_and_thumbnail_do_not_publish_any_project_data(){
    let ctx=Context::standalone();
    let mut w=Work::new(&ctx,MEMORY);
    let image=example(&mut w).unwrap();
    let q=request(&image,211.,68.);
    let page=thumbnail(&image,&[image.active],&BTreeSet::new(),&q.options,200,&mut w).unwrap();
    let output=render(page,q,false,&mut w).unwrap();
    assert_eq!(output.size[0],200);
    assert_eq!(output.rgba.len(),output.size[0] as usize*output.size[1] as usize*4);
    assert!(image.active_layer().pixels.pixel(211,128)[3]>0);
}
