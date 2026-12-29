use super::*;
const CAP:usize=64<<20;
fn scene()->Document{
    let mut d=Document::new(156,22,Depth::Sixteen).unwrap();
    d.paper=None;
    d.active_mut().pixels.row_mut(130,9,156)[0]=[123,234,345,65535];
    d.active_mut().pixels.row_mut(6,14,156)[0]=[6,5,1,0];
    d
}
fn make(d:Document)->Source{
    Source::from_document(d,"first",CAP,&Context::standalone()).unwrap()
}
fn host()->Document{
    let mut d=scene();d.active_mut().pixels=Tiles::default();d
}
fn translate(x:f64,y:f64)->[f64;9]{[1.,0.,x,0.,1.,y,0.,0.,1.]}

#[test]
fn linked_copies_share_the_original_but_keep_location_visibility_and_masks(){
    let ctx=Context::standalone();
    let mut d=host();
    let id=place(&mut d,make(scene()),Fit::Actual,true,CAP,&ctx).unwrap();
    assert!(effect::protected(d.active_layer()));
    let mut e=canvas::Editor::new(d);
    e.duplicate_layer().unwrap();
    let (_,mut d)=e.snapshot();
    let other=d.active;
    assert_eq!(info(&d,id).unwrap().id,info(&d,other).unwrap().id);
    transform(&mut d,other,translate(3.,5.),CAP,&ctx).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(133,14),[123,234,345,65535]);
    d.active_mut().mask=Some(Tiles::default());d.active_mut().mask_default=65535;
    let independent=independent(&mut d,other,CAP,&ctx).unwrap();
    let copy=info(&d,independent).unwrap();
    assert!(!copy.linked);
    assert_ne!(copy.id,info(&d,id).unwrap().id);
    assert!(Arc::ptr_eq(&d.assets[&copy.key()],&d.assets[&info(&d,id).unwrap().key()]));
    d.layer_mut(other).unwrap().visible=false;d.layer_mut(other).unwrap().locked=true;
    let mut fresh=scene();
    fresh.active_mut().pixels.row_mut(130,9,156)[0]=[111,213,99,50001];
    assert_eq!(replace(&mut d,id,make(fresh),None,true,CAP,&ctx).unwrap(),2);
    assert_eq!(d.layer(id).unwrap().pixels.pixel(130,9),[111,213,99,50001]);
    let l=d.layer(other).unwrap();
    assert_eq!(l.pixels.pixel(133,14),[111,213,99,50001]);
    assert!(l.locked&&!l.visible&&l.mask.is_some());
    assert_eq!(l.mask_default,65535);
    assert_eq!(d.active,independent);
    assert_eq!(d.active_layer().pixels.pixel(133,14),[123,234,345,65535]);
    assert_eq!(embed(&mut d,id,CAP,&ctx).unwrap(),2);
    assert!(!info(&d,id).unwrap().linked&&!info(&d,other).unwrap().linked);
}
#[test]
fn projection_always_reads_the_source_and_supports_projective_reset(){
    let ctx=Context::standalone();
    let mut d=host();
    let id=place(&mut d,make(scene()),Fit::Actual,false,CAP,&ctx).unwrap();
    transform(&mut d,id,translate(999.,-20.),CAP,&ctx).unwrap();
    assert!(d.active_layer().pixels.is_empty());
    transform(&mut d,id,translate(-999.,20.),CAP,&ctx).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(130,9),[123,234,345,65535]);
    assert_eq!(d.active_layer().pixels.pixel(6,14),[6,5,1,0]);
    transform_canvas(&mut d,id,translate(4.,1.),CAP,&ctx).unwrap();
    transform(&mut d,id,[1.,0.,0.,0.,1.,0.,0.0008,0.,1.],CAP,&ctx).unwrap();
    reset(&mut d,id,CAP,&ctx).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(134,10),[123,234,345,65535]);
    let before=info(&d,id).unwrap();let p=d.active_layer().pixels.clone();
    assert!(transform(&mut d,id,[0.;9],CAP,&ctx).is_err());
    assert!(transform(&mut d,id,[1.,0.,0.,0.,1.,0.,-0.5,0.,1.],CAP,&ctx).is_err());
    // This pole misses the 156px canvas but bisects the translated source.
    assert!(transform(&mut d,id,[1.,0.,0.,0.,1.,0.,-1./158.,0.,1.],CAP,&ctx).is_err());
    assert!(transform(&mut d,id,translate(1.,0.),2,&ctx).is_err());
    assert_eq!(before,info(&d,id).unwrap());assert!(p.same(&d.active_layer().pixels));
}
#[test]
fn group_roundtrip_and_original_export_preserve_low_bits_and_unrelated_data_stays_outside(){
    let ctx=Context::standalone();
    let mut d=scene();
    d.layers.push(Layer::empty(2,"第二层"));
    d.layers[1].pixels.row_mut(1,8,156)[0]=[98,76,54,321];
    d.layers.push(Layer::empty(3,"外部层"));
    d.layers[2].pixels.row_mut(2,8,156)[0]=[1,2,3,123];
    d.assets.insert("unrelated.test".into(),vec![1,3,7].into());
    let before=d.clone();
    let id=convert(&mut d,&[1,2],CAP,&ctx).unwrap();
    assert_eq!(d.layers.len(),2);
    let src=source(&d,id,CAP,&ctx).unwrap();
    assert_eq!(src.doc.layers.len(),2);
    assert!(!src.doc.assets.contains_key("unrelated.test"));
    let (name,bytes)=export_bytes(&d,id,CAP,&ctx).unwrap();
    assert!(name.ends_with(".mds"));
    assert!(bytes.starts_with(mds::MAGIC));
    let (group,kept)=unpack(&mut d,id,CAP,&ctx).unwrap();
    assert!(!kept);
    assert!(d.layer(group).unwrap().group);
    assert_eq!(d.layers.iter().filter(|l|l.parent==Some(group)).count(),2);
    for x in [1,2,130]{for y in [8,9]{
        assert_eq!(canvas::sample(&d,x,y,true),canvas::sample(&before,x,y,true));
    }}
    assert!(!d.assets.keys().any(|k|k.starts_with(PREFIX)));
}
#[test]
fn failed_replace_and_detach_are_atomic_and_undo_restores_the_source(){
    let ctx=Context::standalone();
    let mut d=scene();
    d.active_mut().mask=Some(Tiles::default());d.active_mut().mask_default=65535;
    d.active_mut().opacity=50000;
    let id=convert(&mut d,&[],CAP,&ctx).unwrap();
    assert!(d.active_layer().mask.is_some());assert_eq!(d.active_layer().opacity,50000);
    let src=source(&d,id,CAP,&ctx).unwrap();
    assert!(src.doc.active_layer().mask.is_none());
    assert_eq!(src.doc.active_layer().opacity,65535);
    let before=d.active_layer().pixels.clone();
    assert!(replace(&mut d,id,make(scene()),None,false,32,&ctx).is_err());
    assert!(before.same(&d.active_layer().pixels));
    let mut e=canvas::Editor::new(d);
    e.edit("栅格化",|d|{assert!(rasterize(d,id)?);Ok(())}).unwrap();
    assert!(!is_smart(e.doc().active_layer()));
    assert!(e.doc().assets.is_empty());
    assert!(e.undo());
    assert!(source(e.doc(),id,CAP,&ctx).is_ok());
}
#[test]
fn untrusted_keys_bad_hash_and_depth_cannot_replace_the_last_good_projection(){
    let ctx=Context::standalone();let mut d=host();
    let id=place(&mut d,make(scene()),Fit::Small,true,CAP,&ctx).unwrap();
    let mut item=info(&d,id).unwrap();
    let old=d.active_layer().pixels.clone();
    let key=item.key();
    item.id="../not-a-file".into();
    d.active_mut().metadata.insert(META.into(),serde_json::to_string(&item).unwrap().into());
    assert!(source(&d,id,CAP,&ctx).is_err());
    assert!(old.same(&d.active_layer().pixels));assert!(d.assets.contains_key(&key));
    let mut child=scene();
    for _ in 0..MAX_DEPTH{
        let mut doc=host();
        place(&mut doc,make(child),Fit::Small,false,CAP,&ctx).unwrap();
        child=doc;
    }
    assert!(Source::from_document(child,"deep",CAP,&ctx).is_err());
}
#[test]
fn old_smart_plane_migration_keeps_cached_data_and_never_interprets_project_links(){
    let ctx=Context::standalone();
    let mut d=scene();
    d.planes.insert("mds1.plane.5".into(),d.active_layer().pixels.clone());
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),
        r#"{"smart":{"source":5,"id":"legacy","matrix":[1,0,0,1,0,0],"linked":{"path":"../not-a-file","rev":"a"}},"keep":1}"#.into());
    upgrade(&mut d,1,CAP,&ctx).unwrap();
    let item=info(&d,1).unwrap();
    assert!(item.linked);
    assert!(!d.active_layer().metadata[META].contains("not-a-file"));
    assert!(d.active_layer().metadata[effect::OLD_ROW].contains("keep"));
    assert_eq!(source(&d,1,CAP,&ctx).unwrap().doc.active_layer().pixels.pixel(130,9),[123,234,345,65535]);
}
