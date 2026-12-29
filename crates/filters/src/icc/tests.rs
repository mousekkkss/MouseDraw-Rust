use super::*;
fn sample()->Document{
    let mut d=Document::new(131,3,Depth::Sixteen).unwrap();
    d.active_mut().pixels.row_mut(127,1,131)[0]=[125,3201,43985,57931];
    d.active_mut().pixels.row_mut(128,1,131)[0]=[43311,7001,752,112];
    d
}
#[test]
fn assigning_six_builtin_profiles_only_changes_metadata(){
    let mut doc=sample();let original=doc.active_layer().pixels.clone();
    let ctx=Context::standalone();
    for kind in Kind::RGB{
        let mut cfg=Settings::default();cfg.assigned=Profile::builtin(kind);
        cfg.apply(&mut doc).unwrap();
        let data=doc.assets[ASSIGNED].clone();
        assert_eq!(data.len()%4,0,"{kind:?} file size");
        assert_eq!(tag_u32(&data,0),data.len());
        for i in 0..tag_u32(&data,128){assert_eq!(tag_u32(&data,136+12*i)%4,0,"{kind:?} tag {i}")}
        let parsed=Profile::import(data,"fixture").unwrap_or_else(|e|panic!("{kind:?} failed: {e}"));
        assert_eq!(parsed.kind,Kind::Custom);
        let loaded=Settings::read(&doc).unwrap();assert_eq!(loaded,cfg);
        assert!(original.same(&doc.active_layer().pixels));
        let table=display_lut(&loaded,View::default(),&ctx).unwrap();
        assert_eq!(table.is_none(),kind==Kind::Srgb);
        let c=lookup(table.as_ref(),doc.active_layer().pixels.pixel(127,1));assert_eq!(c[3],57931);
    }
}
#[test]
fn proof_uses_red_major_cube_and_never_bakes_warning_into_the_source(){
    let d=sample();let mut cfg=Settings::default();
    cfg.warning=[246,12,71];cfg.strength=100;
    let map=display_lut(&cfg,View{proof:true,gamut:true},&Context::standalone()).unwrap().unwrap();
    assert_eq!(map.len(),35937);
    assert_eq!(map[32],[63222,3084,18247,65535]);
    let src=[65535,0,0,2533];
    let dst=lookup(Some(&map),src);
    assert_eq!(dst,[63222,3084,18247,2533]);
    assert_eq!(lookup(Some(&map),[45,6,7,0]),[45,6,7,0]);
    assert_eq!(d.active_layer().pixels.pixel(127,1),[125,3201,43985,57931]);
}
#[test]
fn conversion_is_bounded_and_preserves_mask_and_hidden_layer_alpha(){
    let mut doc=sample();
    doc.active_mut().mask=Some(doc.active_layer().pixels.clone());
    doc.active_mut().visible=false;doc.active_mut().locked=true;
    let ctx=Context::standalone();
    let run=|budget|convert(&doc,&Settings::default(),Profile::builtin(Kind::P3),1,true,false,budget,&ctx);
    assert!(run(1).is_err());
    let result=run(100<<20).unwrap();
    let l=result.active_layer();
    assert!(l.locked&&!l.visible);
    assert_eq!(l.pixels.pixel(127,1)[3],57931);
    assert_ne!(l.pixels.pixel(127,1)[..3],doc.active_layer().pixels.pixel(127,1)[..3]);
    assert!(l.mask.as_ref().unwrap().same(doc.active_layer().mask.as_ref().unwrap()));
    assert!(doc.assets.is_empty());
}
#[test]
fn sampling_ignores_hidden_rgb_and_reads_full_size_across_a_page(){
    let ctx=Context::standalone();let mut d=sample();
    let mut cfg=Settings::default();
    d.active_mut().pixels.row_mut(127,1,131)[0]=[31,4081,551,65535];
    d.active_mut().pixels.row_mut(128,1,131)[0]=[1207,33161,10871,65535];
    d.active_mut().pixels.row_mut(129,1,131)[0]=[65277,0,0,0];
    cfg.samples.push(Spot{x:128,y:1,size:3});
    let before=Image::new(&d,12,&ctx).unwrap();
    let data=preview(&d,&before,&cfg,&cfg,View::default(),None,&ctx).unwrap();
    assert_eq!(data.samples[0].color,[619,18621,5711,14563]);
    assert_eq!(data.picture.before,data.picture.after)
}
#[test]
fn malformed_and_oversized_directory_rejected_without_loading_a_transform(){
    let mut bytes=Profile::builtin(Kind::Srgb).bytes().unwrap().to_vec();
    bytes[128..132].copy_from_slice(&u32::MAX.to_be_bytes());
    assert!(Profile::import(bytes.into(),"test").is_err());
    assert!(Profile::import(vec![1;48].into(),"test").is_err());
    let mut malformed=Profile::builtin(Kind::Srgb).bytes().unwrap().to_vec();
    malformed[139]|=2;
    assert!(Profile::import(malformed.into(),"unaligned").is_err());
    let mut cfg=Settings::default();
    cfg.assigned=Profile::builtin(Kind::Coated);
    assert!(cfg.validate().is_err());
}
#[test]
fn legacy_samples_use_normalized_centers_and_native_samples_use_pixel_indices(){
    let mut d=Document::new(101,60,Depth::Sixteen).unwrap();
    d.metadata.insert(LEGACY.into(),r#"{"extra":{"colorManagement":{"samples":[{"x":0.5,"y":0.75,"size":11},{"x":1,"y":1,"size":3},{"x":0,"y":0,"size":1}]}}}"#.into());
    let colors=Settings::read(&d).unwrap();
    assert_eq!(colors.samples,vec![Spot{x:50,y:45,size:11},Spot{x:100,y:59,size:3},Spot{x:0,y:0,size:1}]);
    colors.apply(&mut d).unwrap();
    assert_eq!(Settings::read(&d).unwrap().samples,colors.samples)
}
