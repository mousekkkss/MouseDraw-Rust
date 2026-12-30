use super::*;
use std::io::Cursor;
use mousedraw_filters::{Job,Mask,Op,definition,render};

const CAP:usize=48<<20;

#[test]
fn a_repeated_filter_source_and_mask_fit_without_ignoring_the_index_budget(){
    let ctx=Context::standalone();
    let mut doc=Document::new(16_384,256,Depth::Sixteen).unwrap();
    doc.paper=None;
    let mut base=Tiles::default();
    let pixel=[51,65530,16,3311];
    base.row_mut(0,0,16_384)[0]=pixel;
    let page=base.tile([0,0]).unwrap().clone();
    for n in 1..256{base.set([n%128,n/128],Some(page.clone()));}
    let mut invert=step(11);
    invert.mask=Some(Mask::Plane(base.clone(),0));
    let stack=Stack{base,steps:vec![invert],editing:false};
    let cap=20<<20;
    let layer=doc.active_layer();
    let mut b=Budget::new(cap,&ctx).unwrap();
    let bytes=encode(&doc,layer,&stack,None,None,&mut b).unwrap();
    let mut b=Budget::new(cap,&ctx).unwrap();
    let restored=decode(&doc,layer,None,&bytes,&mut b).unwrap();
    assert!(restored.plain);
    assert_eq!(restored.stack.base.pixel(127*128,128),pixel);
    assert_eq!(restored.stack.steps[0].mask.as_ref().unwrap().value(127*128,128),3311);
    assert!(b.free>16<<20);
    let mut limited=Budget::new(4<<20,&ctx).unwrap();
    let before=limited.free;
    assert!(decode(&doc,layer,None,&bytes,&mut limited).is_err());
    assert_eq!(limited.free,before);
}

fn step(code:u16)->Step{
    let mut r=definition(code).unwrap().defaults([1,2,3],[242,241,240]);
    if code==44{r.values[1]=100.;}
    Step::new(Op::Filter(r),None)
}
fn setup(mask:bool,smart:bool)->Document{
    let ctx=Context::standalone();
    let mut doc=Document::new(12,6,Depth::Sixteen).unwrap();
    doc.paper=None;
    doc.active_mut().pixels.row_mut(5,2,12)[0]=[212,725,51468,65535];
    if smart{
        let source=mousedraw_mds::encode_embedded(&doc,8<<20,&ctx).unwrap();
        let id="f51af371cefb4e46beaaa2b409db0c79";
        doc.active_mut().metadata.insert(effect::SMART.into(),json!({
            "id":id,"name":"背景","format":"mds","digest":sha(&source,&ctx).unwrap(),
            "levels":1,"matrix":IDENTITY,"reset":IDENTITY,"dimensions":[12,6],"linked":true
        }).to_string().into());
        doc.assets.insert(format!("{PREFIX}{id}"),source.into());
    }
    let mut invert=step(11);
    if mask{
        let mut m=Tiles::default();
        m.row_mut(5,2,12)[0][3]=18002;
        invert.mask=Some(Mask::Plane(m,0));
    }
    let mut blur=step(18);
    blur.enabled=false;blur.opacity=21222;blur.blend=Blend::Multiply;
    let stack=Stack{base:doc.active_layer().pixels.clone(),steps:vec![invert,blur],editing:false};
    let job=Job::stack(&doc,&stack);
    render(&doc,&job,CAP,&ctx).unwrap().apply(&mut doc).unwrap();
    doc
}
fn save(d:&Document,format:Format)->Vec<u8>{
    let mut out=Cursor::new(Vec::new());
    let warnings=crate::write(&mut out,d,format,CAP,&Context::standalone()).unwrap();
    assert!(warnings.iter().all(|s|s==CUSTOM||s==NATIVE),"{warnings:?}");
    out.into_inner()
}
fn reopen(data:&[u8])->Imported{
    crate::read(Cursor::new(data),Mode::Layers,CAP,&Context::standalone()).unwrap()
}
fn at(file:&[u8],k:&[u8])->usize{file.windows(k.len()).position(|s|s==k).unwrap()}
#[test]
fn all_supported_filterfx_descriptors_roundtrip_with_blend_and_opacity(){
    let mut steps=Vec::new();
    for code in [1,3,4,11,18,19,20,21,23,24,26,27,28,29,34,35,44,45,48]{
        let mut s=step(code);
        s.enabled=code%2==0;s.opacity=17829;s.blend=Blend::LinearLight;
        steps.push(s);
    }
    let stack=Stack{base:Tiles::default(),steps,editing:false};
    let size=[128,96];
    let field=native(&stack,size).unwrap();
    let mut bytes=Vec::new();
    descriptor::write(&mut bytes,"null",&Fields::from([("filterFX".into(),field)]));
    let (_,f)=Reader::new(&bytes).descriptor().unwrap();
    let decoded=recipe::decode(&f["filterFX"],size).unwrap();
    assert_eq!(decoded.len(),stack.steps.len());
    for (a,b) in stack.steps.iter().zip(decoded){
        assert_eq!(a.op,b.op);
        assert_eq!((a.opacity,a.blend,a.enabled),(b.opacity,b.blend,b.enabled));
    }
}
#[test]
fn ordinary_and_smart_sources_preserve_editability_without_reapplying_filters(){
    for smart in [false,true]{for masked in [false,true]{
        let doc=setup(masked,smart);
        let expected=doc.active_layer().pixels.pixel(5,2);
        for format in [Format::Psd,Format::Psb]{
            let bytes=save(&doc,format);
            assert_eq!(bytes.windows(8).any(|s|s==b"8BIMSoLd"),!masked);
            assert!(bytes.windows(8).any(|s|s==b"8BIMmDfx"));
            let imported=reopen(&bytes);
            assert!(imported.warnings.is_empty(),"{:?}",imported.warnings);
            let fresh=imported.doc;
            assert_eq!(effect::smart(fresh.active_layer()),smart);
            if smart{
                let meta:Value=serde_json::from_str(&fresh.active_layer().metadata[effect::SMART]).unwrap();
                assert_eq!(meta["linked"],false);assert_eq!(meta["format"],"psb");
                assert_eq!(fresh.assets.len(),1);
            }else{assert!(fresh.assets.is_empty());}
            assert_eq!(fresh.active_layer().pixels.pixel(5,2),expected);
            let stack=Stack::read(&fresh,1).unwrap().unwrap();
            assert_eq!(stack.base.pixel(5,2),[212,725,51468,65535]);
            assert_eq!(stack.steps[0].mask.as_ref().map(|m|m.value(5,2)),masked.then_some(18002));
            assert_eq!(stack.steps[1].opacity,21222);
            let job=Job::stack(&fresh,&stack);
            let mut edited=fresh.clone();
            render(&fresh,&job,CAP,&Context::standalone()).unwrap().apply(&mut edited).unwrap();
            for y in 0..doc.height{for x in 0..doc.width{
                assert_eq!(edited.active_layer().pixels.pixel(x,y),doc.active_layer().pixels.pixel(x,y));
            }}
        }
    }}
}
#[test]
fn external_psb_and_edited_filter_settings_override_old_private_data(){
    let mut raw=save(&setup(false,false),Format::Psd);
    let tag=at(&raw,b"8BIMmDfx");
    raw[tag+4..tag+8].copy_from_slice(b"skip");
    let imported=reopen(&raw);
    assert!(imported.warnings.iter().any(|s|s==NATIVE));
    assert!(effect::smart(imported.doc.active_layer()));
    let stack=Stack::read(&imported.doc,1).unwrap().unwrap();
    assert_eq!(stack.base.pixel(5,2),[212,725,51468,65535]);
    assert_eq!(stack.steps[1].op,step(18).op);
    let mut raw=save(&setup(false,false),Format::Psb);
    let offset=at(&raw,b"Rds UntF#Pxl")+12;
    raw[offset..offset+8].copy_from_slice(&8.25f64.to_be_bytes());
    let imported=reopen(&raw);
    let stack=Stack::read(&imported.doc,1).unwrap().unwrap();
    let Op::Filter(r)=&stack.steps[1].op else{panic!("missing filter");};
    assert_eq!(r.values[0],8.25);
    assert!(imported.warnings.iter().any(|s|s==STALE));
}
#[test]
fn damaged_mask_backup_falls_back_without_losing_the_layer(){
    let doc=setup(true,false);
    let mut raw=save(&doc,Format::Psb);
    let offset=at(&raw,b"MDF2");
    raw[offset+12]^=1;
    let imported=reopen(&raw);
    assert!(imported.warnings.iter().any(|s|s==STALE));
    assert!(!effect::has_stack(imported.doc.active_layer()));
    assert_eq!(doc.active_layer().pixels.pixel(5,2),imported.doc.active_layer().pixels.pixel(5,2));
}
#[test]
fn embedded_png_is_projected_in_straight_rgba16_with_limits(){
    let mut image=image::ImageBuffer::<image::Rgba<u16>,Vec<u16>>::new(3,2);
    image.put_pixel(1,1,image::Rgba([3889,124,1400,517]));
    let mut buf=Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba16(image).write_to(&mut buf,image::ImageFormat::Png).unwrap();
    let d=Document::new(10,7,Depth::Sixteen).unwrap();
    let ctx=Context::standalone();
    let mut b=Budget::new(CAP,&ctx).unwrap();
    let shifted=[1.,0.,2.,0.,1.,3.,0.,0.,1.];
    let t=base::project(&d,buf.get_ref(),[3,2],shifted,&mut b).unwrap();
    assert_eq!(t.pixel(3,4),[3889,124,1400,517]);
    assert_eq!(t.pixel(1,1),[0;4]);
    assert!(base::project(&d,buf.get_ref(),[300,200],shifted,&mut b).is_err());
    b.free=1<<20;
    assert!(base::project(&d,buf.get_ref(),[3,2],shifted,&mut b).is_err());
}
