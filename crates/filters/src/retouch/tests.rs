use super::*;
fn document()->Document{
    let mut d=Document::new(260,15,Depth::Sixteen).unwrap();
    for y in 0..15{for x in 0..260{
        d.active_mut().pixels.row_mut(x,y,260)[0]=[x as u16*211+19,y as u16*71+37,29871,65535]
    }}
    d
}
fn brush()->Brush{
    Brush{size:7.,hardness:1.,pressure_size:false,spacing:0.2,..Default::default()}
}
fn stroke(kind:Kind,doc:&Document,split:bool)->Document{
    let mut recipe=Recipe::new(kind,brush());
    recipe.map.target=[3.,0.];
    let source=Reference::from_doc(doc,doc.active,false,Range::Current,false).unwrap();
    let mut s=Session::new(doc.clone(),recipe,Some(source),48<<20).unwrap();
    let ctx=Context::standalone();
    let p=[InkPoint::new(123.5,7.5,1.,1010),InkPoint::new(126.5,7.5,1.,2602),InkPoint::new(132.5,7.5,1.,5104)];
    if split{for point in p{s.advance(&[point],None,&ctx).unwrap();}}
    else{s.advance(&p,None,&ctx).unwrap();}
    s.advance(&[],Some(p[2]),&ctx).unwrap();
    s.finish().unwrap()
}
#[test]
fn clone_across_tile_seam_never_resamples_its_own_results(){
    let d=document();let result=stroke(Kind::Clone,&d,true);
    for x in 124..=132{
        assert_eq!(result.active_layer().pixels.pixel(x,7),d.active_layer().pixels.pixel(x-3,7));
    }
    assert_eq!(d.active_layer().pixels.pixel(128,7),[27027,534,29871,65535])
}
#[test]
fn retouch_partitioning_preserves_the_same_dabs_and_result(){
    let mut d=document();
    d.active_mut().pixels.row_mut(128,7,260)[0]=[298,1634,985,25111];
    for kind in [Kind::Clone,Kind::Blur,Kind::Sharpen,Kind::Push,Kind::Dodge,Kind::Burn]{
        let a=stroke(kind,&d,false);let b=stroke(kind,&d,true);
        for (key,p) in a.active_layer().pixels.iter(){
            assert_eq!(p.pixels(),b.active_layer().pixels.tile(key).unwrap().pixels(),"{kind:?}")
        }
        for x in 0..260{assert_eq!(a.active_layer().pixels.pixel(x,0),d.active_layer().pixels.pixel(x,0))}
    }
}
#[test]
fn masks_edit_the_virtual_base_and_selection_coverage_is_applied_only_once(){
    let mut doc=document();
    let mut selection=mousedraw_canvas::Selection::new(doc.dimensions(),0);
    selection.row_mut(128,7)[0]=32768;
    doc.selection=Some(selection);
    doc.active_mut().mask=Some(Tiles::default());doc.active_mut().mask_default=8193;doc.edit_mask=true;
    let mut reference=doc.clone();reference.selection=None;
    let edited=stroke(Kind::Dodge,&doc,true);
    let all=stroke(Kind::Dodge,&reference,true);
    let pixels=edited.active_layer().mask.as_ref().unwrap();
    let end=all.active_layer().mask.as_ref().unwrap().pixel(128,7)[3];
    assert!(end>8193);
    assert_eq!(pixels.pixel(128,7)[3],interpolate([0,0,0,8193],[0,0,0,end],32768)[3]);
    assert_eq!(pixels.pixel(129,7)[3],8193);
    assert!(edited.active_layer().pixels.same(&doc.active_layer().pixels));
}
#[test]
fn tiled_sampling_wraps_before_interpolation_and_avoids_transparent_rgb_bleed(){
    let mut pixels=Tiles::default();
    pixels.row_mut(0,0,2).copy_from_slice(&[[9,32111,6477,65535],[65535,0,0,0]]);
    let reference=Reference::pattern(pixels,[2,1]).unwrap();
    let mut s=Sampler::new(reference,Map::default(),true).unwrap();
    assert_eq!(s.get(-0.5,0.),[9,32111,6477,32768]);
    assert_eq!(s.get(3.5,0.),[9,32111,6477,32768]);
}
#[test]
fn budget_failure_and_locked_layers_are_atomic(){
    let mut doc=document();let ctx=Context::standalone();
    let make=|d:&Document|Session::new(d.clone(),Recipe::new(Kind::Burn,brush()),None,SCRATCH+4*tiles::BYTES);
    let mut limited=make(&doc).unwrap();
    assert!(limited.advance(&[InkPoint::new(128.,7.,1.,10)],None,&ctx).is_err());
    doc.active_mut().locked=true;
    assert!(make(&doc).is_err())
}
