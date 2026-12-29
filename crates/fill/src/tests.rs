use super::*;
use mousedraw_canvas::effect;
fn points(spec:&mut Spec,left:f64,right:f64){
    spec.set_line([left,0.5].into(),[right,0.5].into(),Some(1.));spec.dither=false;
}
fn pattern()->(Spec,Tiles){
    let mut pixels=Tiles::default();
    for y in 0..3{
        let line=pixels.row_mut(0,y,5);
        for (i,p) in line.iter_mut().enumerate(){*p=[192+58*i as u16,21111+901*y as u16,61001,49675];}
    }
    (Spec::swatch(Swatch::new("织纹".into(),[5,3])),pixels)
}
#[test]
fn exact_stops_survive_non_linear_conversion(){
    let a=[291,4277,32875];let b=[38999,63999,3];
    for method in [Method::Perceptual,Method::Linear,Method::Classic,Method::Smooth]{
        let mut q=Ramp::pair(a,b);
        q.method=method;
        q.colors[0].stop.mid=0.7;
        q.opacity[1].opacity=0.;
        let sampler=q.sampler().unwrap();
        assert_eq!(sampler.color(0.)[..3],a);
        assert_eq!(sampler.color(1.)[..3],b);
        assert_eq!(sampler.color(0.5)[3],32768);
        assert!(sampler.color(0.7)[0]>a[0]);
    }
}
#[test]
fn basic_gradient_is_not_a_quantized_lookup_and_endpoints_match(){
    let ctx=Context::standalone();
    let mut w=Work::new(&ctx,4<<20);
    let mut s=Spec::new([16001,4],Ramp::default());
    points(&mut s,0.5,16000.5);
    let src=Source::new(&s,None,Depth::Sixteen,1.,&mut w).unwrap();
    for x in 0..=16000{
        let v=(65535.*x as f64/16000.+1e-8).round()as u16;
        assert_eq!(src.pixel(x,0),[v,v,v,FULL]);
    }
    let small=Source::new(&s,None,Depth::Eight,1.,&mut w).unwrap();
    for x in [0,368,16000]{assert_eq!(small.pixel(x,0),quantize(src.pixel(x,0),Depth::Eight));}
}
#[test]
fn filters_discontinuities_without_invisible_fringes(){
    let ctx=Context::standalone();
    let mut w=Work::new(&ctx,8<<20);
    let mut q=Spec::new([5,1],Ramp::default());
    let red=[65535,0,0];let blue=[0,0,65535];
    q.ramp.colors=vec![Ink::new(0.,red),Ink::new(0.5,red),Ink::new(0.5,blue),Ink::new(1.,blue)];
    q.ramp.opacity=vec![Opacity::new(0.,1.),Opacity::new(0.5,1.),Opacity::new(0.5,0.),Opacity::new(1.,0.)];
    points(&mut q,0.5,4.5);
    let row=draw([5,1],Depth::Sixteen,&q,None,&mut w).unwrap();
    assert_eq!(row.pixel(2,0),[65535,0,0,32768]);
    assert_eq!(row.pixel(3,0)[3],0);
    q.spread=Spread::Transparent;
    let src=Source::new(&q,None,Depth::Sixteen,1.,&mut w).unwrap();
    assert_eq!(src.pixel(0,0)[3],32768);
    assert_eq!(src.pixel(7,0),CLEAR);
}
#[test]
fn smooth_repeat_averages_many_cycles_and_mirror_reflects_endpoints(){
    let ctx=Context::standalone();
    let mut w=Work::new(&ctx,4<<20);
    let mut q=Spec::new([4,2],Ramp::default());
    q.spread=Spread::Repeat;points(&mut q,0.,0.125);
    let a=Source::new(&q,None,Depth::Sixteen,1.,&mut w).unwrap();
    for x in 0..40{assert_eq!(a.pixel(x,1),[32768,32768,32768,FULL]);}
    q.spread=Spread::Reflect;points(&mut q,0.5,3.5);
    let a=Source::new(&q,None,Depth::Sixteen,1.,&mut w).unwrap();
    assert_eq!(a.pixel(1,0),a.pixel(5,0));
    assert_eq!(a.pixel(3,0),[FULL;4]);
}
#[test]
fn aligned_dither_is_repeatable_and_tile_order_independent(){
    let ctx=Context::standalone();
    for kind in [Kind::Linear,Kind::Radial,Kind::Angle,Kind::Reflected,Kind::Diamond]{
        let mut w=Work::new(&ctx,12<<20);
        let mut q=Spec::new([333,290],Ramp::default());
        q.kind=kind;
        let frame=draw([333,290],Depth::Sixteen,&q,None,&mut w).unwrap();
        let source=Source::new(&q,None,Depth::Sixteen,1.,&mut w).unwrap();
        for x in [0,1,70,127,128,129,255,256,332]{
            for y in [0,127,128,201,255,256,289]{
                assert_eq!(frame.pixel(x,y),source.pixel(x,y));
            }
        }
    }
}
#[test]
fn odd_pattern_mirror_bounds_tint_and_reduction_are_stable(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,8<<20);
    let (mut q,t)=pattern();
    let a=draw([17,8],Depth::Sixteen,&q,Some(&t),&mut w).unwrap();
    for y in 0..8{for x in 0..17{assert_eq!(a.pixel(x,y),t.pixel(x%5,y%3));}}
    if let Some(Material::Pattern(f))=&mut q.fill{
        f.mode=Repeat::Flip;f.direction=Direction::Horizontal;
    }
    let a=Source::new(&q,Some(&t),Depth::Sixteen,1.,&mut w).unwrap();
    assert_eq!(a.pixel(5,1),t.pixel(4,1));
    assert_eq!(a.pixel(7,3),CLEAR);
    if let Some(Material::Pattern(f))=&mut q.fill{
        f.mode=Repeat::Repeat;f.direction=Direction::Both;f.colors=Tint::Stencil;f.tint="#FF8040".into();
    }
    assert_eq!(preview([100,60],[1,1],Depth::Sixteen,&q,Some(&t),&mut w).unwrap(),vec![[65535,32896,16448,49675]]);
}
#[test]
fn source_has_low_bits_after_project_and_interchange_roundtrip(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,24<<20);
    let mut doc=Document::new(19,11,Depth::Sixteen).unwrap();
    let (mut q,t)=pattern();
    doc.active_mut().metadata.insert(effect::OLD_ROW.into(),r#"{"custom":"retained"}"#.into());
    embed(&mut doc,&mut q,&t,&mut w).unwrap();
    embed(&mut doc,&mut q,&t,&mut w).unwrap();
    assert_eq!(doc.assets.len(),1);
    save(doc.active_mut(),&q).unwrap();
    assert!(effect::protected(doc.active_layer()));
    project(doc.active_mut(),false,|[x,y]|[x*2.+y,-y]).unwrap();
    let re=open(doc.active_layer()).unwrap();
    assert_eq!(re.end,Point{x:10.,y:0.});
    assert_eq!(re.axis,Point{x:3.,y:-3.});
    let b=pattern_tile(&doc,&re,&mut w).unwrap().unwrap();
    assert_eq!(b.row(0,1,5),t.row(0,1,5));
    let raw=preset::encode_texture(&Swatch::new("织纹".into(),[5,3]),&t,&mut w).unwrap();
    let (_,b)=preset::decode_texture(&raw,&mut w).unwrap();
    assert_eq!(b.row(0,2,5),t.row(0,2,5));
    detach(doc.active_mut()).unwrap();
    assert!(!effect::protected(doc.active_layer()));
    assert!(doc.active_layer().metadata[effect::OLD_ROW].contains("retained"));
}
#[test]
fn pattern_sizes_and_checksum_apply_before_pixel_allocation(){
    use flate2::{Compression,write::ZlibEncoder};
    use std::io::Write;
    let ctx=Context::standalone();
    let full=archive::Size{width:16384,height:1024,depth:16};
    assert_eq!(full.bytes(),128<<20);
    assert_eq!(full.limit(),2*((64<<20)+65536));
    assert_eq!(archive::Size{depth:8,..full}.limit(),(64<<20)+65536);
    assert!(archive::Size{height:1025,..full}.check().is_err());
    assert!(archive::Size{width:u32::MAX,..full}.check().is_err());
    for depth in [8,16]{
        let shape=archive::Size{width:300,height:51,depth};
        let mut z=ZlibEncoder::new(Vec::new(),Compression::fast());
        let raw:Vec<_>=(0..shape.bytes()).map(|i|((i*1307)^(i>>3))as u8).collect();
        z.write_all(&raw).unwrap();
        let data=z.finish().unwrap();
        let verify=|bytes:&[u8]|shape.verify(bytes,&mut Work::new(&ctx,512<<10));
        verify(&data).unwrap();
        for n in [1,2,4,5]{assert!(verify(&data[..data.len()-n]).is_err());}
        let mut changed=data.clone();
        *changed.last_mut().unwrap()^=1;
        assert!(verify(&changed).is_err());
        let mut extra=data.clone();
        extra.push(0);
        assert!(verify(&extra).is_err());
        for height in [50,52]{
            assert!(archive::Size{height,..shape}.verify(&data,&mut Work::new(&ctx,512<<10)).is_err());
        }
        assert!(shape.verify(&data,&mut Work::new(&ctx,1)).is_err());
    }
}
#[test]
fn pattern_inventory_is_shared_without_mutating_prior_attachments(){
    let ctx=Context::standalone();let mut w=Work::new(&ctx,16<<20);
    let mut doc=Document::new(5,3,Depth::Sixteen).unwrap();
    let (mut q,mut pixels)=pattern();
    embed(&mut doc,&mut q,&pixels,&mut w).unwrap();
    let original=doc.clone();
    pixels.row_mut(0,0,5)[0][0]^=1;
    embed(&mut doc,&mut q,&pixels,&mut w).unwrap();
    assert_eq!(archive::index(&doc).unwrap().len(),2);
    assert_eq!(archive::index(&original).unwrap().len(),1);
    assert!(Arc::ptr_eq(&doc.assets["mds1.asset.0"],&original.assets["mds1.asset.0"]));
    let tile=Swatch::new("新 \"图案\" \\ 织物".into(),[5,3]);
    let raw=preset::encode_texture(&tile,&pixels,&mut w).unwrap();
    let (loaded,out)=preset::decode_texture(&raw,&mut w).unwrap();
    assert_eq!(loaded.name,tile.name);
    assert_eq!(out.row(0,0,5),pixels.row(0,0,5));
    doc.assets.remove("mds1.asset.0");
    assert!(archive::index(&doc).is_err());
}
#[test]
fn invalid_recipe_or_budget_cannot_silently_change_the_layer(){
    let ctx=Context::standalone();
    let mut l=Layer::empty(1,"填充");
    let mut q=Spec::solid([258,65533,8765]);
    save(&mut l,&q).unwrap();
    q.axis=q.end;
    assert!(save(&mut l,&q).is_err());
    assert_ne!(open(&l).unwrap().axis,q.end);
    let mut w=Work::new(&ctx,1000);
    assert!(draw([2048,2048],Depth::Sixteen,&Spec::new([2048,2048],Ramp::default()),None,&mut w).is_err());
    assert!(Spec::from_value(serde_json::json!({"kind":"linear","axis":{}})).is_err());
}
#[test]
fn noise_and_preset_roundtrip_include_curves_alpha_and_seed(){
    let mut list=preset::builtins();
    list[0].colors[0].stop.curve=vec![Point{x:0.27,y:0.7}];
    let bytes=preset::encode(&list).unwrap();
    let ramps=preset::decode(&bytes).unwrap();
    assert_eq!(ramps.len(),list.len());
    for (old,new) in list.iter().zip(ramps){
        let a=old.sampler().unwrap();let b=new.sampler().unwrap();
        for i in 0..32{let t=i as f64/31.;assert_eq!(a.color(t),b.color(t));}
    }
    let count=list.len();
    preset::import(&mut list,vec![Ramp::default()]).unwrap();
    assert_eq!(list.len(),count+1);assert_ne!(list[count].name,"黑白");
}
