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
fn layered_exchange_and_projected_samples_do_not_expand_hidden_rows(){
    use mousedraw_output::{self as output,Format as FileFormat,Settings};
    let ctx=Context::standalone();
    let mut d=scene();
    let mut layer=Layer::empty(2,"Hidden");
    layer.visible=false;
    layer.pixels.row_mut(3,6,156)[0]=[0,0,0,65535];
    layer.pixels.row_mut(7,6,156)[0]=[0,0,0,32125];
    let compact=Arc::new(layer.pixels.tile([0,0]).unwrap().compact_rows().unwrap());
    let cold=compact.buffer_bytes();
    assert!(cold<tiles::BYTES);
    layer.pixels.set([0,0],Some(compact.clone()));
    layer.mask=Some(layer.pixels.clone());
    d.layers.push(layer);
    for format in [FileFormat::Psd,FileFormat::Psb,FileFormat::Ora]{
        let mut writer=std::io::Cursor::new(Vec::<u8>::new());
        output::write(&mut writer,&d,&Settings{format,..Default::default()},CAP,&ctx).unwrap();
        assert_eq!(compact.buffer_bytes(),cold,"{format:?}");
        let reopened=io::from_bytes(&writer.into_inner(),CAP,&ctx).unwrap().doc;
        let hidden=reopened.layers.iter().find(|l|l.name=="Hidden").unwrap();
        assert!(!hidden.visible);
        assert_eq!(hidden.pixels.pixel(3,6)[3],65535);
        assert_eq!(hidden.mask.as_ref().unwrap().pixel(3,6)[3],65535);
    }
    let mut free=CAP;
    let out=project::instance(&d.layers[1].pixels,d.dimensions(),d.dimensions(),d.depth,
        Matrix(translate(1.,0.)),&mut free,&ctx).unwrap();
    assert_eq!(out.pixel(4,6)[3],65535);
    assert_eq!(compact.buffer_bytes(),cold);
}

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

#[test]
fn an_existing_edge_slot_must_really_contain_the_bytes_that_are_leaving_the_canvas(){
    use canvas::history::comps::{Book,Flags,Point,EDGE_PREFIX,strips};
    let ctx=Context::standalone();
    let mut d=Document::new(16,8,Depth::Sixteen).unwrap();
    let pixel=[51,292,157,0];
    d.active_mut().pixels.row_mut(15,5,16)[0]=pixel;
    let mut book=Book::default();
    let id=book.add(&mut d,"Left","",Flags::ALL).unwrap();
    let mut shift=book.find(id).unwrap().clone();
    shift.rows[0].at=Some(Point{x:2.,y:0.});
    let mut raw=Vec::new();
    strips::append(&mut raw,d.dimensions(),17,5,&[pixel]).unwrap();
    let slot=format!("{EDGE_PREFIX}{}",source::hash(&raw,&ctx).unwrap());
    let mut broken=raw.clone();
    broken[22]^=3;
    d.assets.insert(slot.clone(),broken.into());
    let before=d.clone();
    assert!(comps::project(&mut d,&shift,CAP,&ctx).is_err());
    assert_eq!(d.assets,before.assets);
    assert_eq!(d.active_layer().metadata,before.active_layer().metadata);
    assert!(d.active_layer().pixels.same(&before.active_layer().pixels));
    let valid:Arc<[u8]>=raw.into();
    d.assets.insert(slot.clone(),valid.clone());
    comps::project(&mut d,&shift,CAP,&ctx).unwrap();
    assert!(Arc::ptr_eq(&valid,&d.assets[&slot]));
    comps::project(&mut d,book.find(id).unwrap(),CAP,&ctx).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(15,5),pixel);
}

#[test]
fn comp_translation_retains_margin_pixels_mask_origins_and_unrelated_new_paint(){
    use canvas::history::comps::{Book,Flags,EDGE_PREFIX};
    let ctx=Context::standalone();
    let mut d=scene();
    let mut mask=Tiles::default();
    mask.row_mut_with(130,9,156,[0,0,0,65535])[0]=[0,0,0,405];
    d.active_mut().mask=Some(mask);d.active_mut().mask_default=65535;
    d.active_mut().mask_linked=false;
    let mut b=Book::default();
    let a=b.add(&mut d,"前","",Flags::ALL).unwrap();
    b.save(&mut d).unwrap();
    for (image,x,y) in [(true,43.,-1.),(false,-290.,0.)]{
        assert!(comps::move_for_transform(&mut d,1,translate(x,y),!image,CAP,&ctx).unwrap().is_some());
    }
    assert!(d.assets.keys().filter(|k|k.starts_with(EDGE_PREFIX)).count()>=2);
    assert_eq!(d.active_layer().pixels.pixel(49,13),[6,5,1,0]);
    d.active_mut().pixels.row_mut(77,5,156)[0]=[11,12,13,14];
    d.active_mut().opacity=287;
    let z=b.add(&mut d,"后","",Flags::ALL).unwrap();
    b.save(&mut d).unwrap();
    let bytes=make(d).bytes;
    let mut d=Source::from_bytes(bytes,"copy",CAP,&ctx).unwrap().doc;
    let b=Book::load(&d).unwrap();
    for _ in 0..3{
        assert_eq!(comps::project(&mut d,b.find(a).unwrap(),CAP,&ctx).unwrap(),0);
        let l=d.active_layer();
        assert_eq!(l.pixels.pixel(130,9),[123,234,345,65535]);
        assert_eq!(l.pixels.pixel(6,14),[6,5,1,0]);
        assert_eq!(l.pixels.pixel(34,6),[11,12,13,14]);
        assert_eq!(l.mask.as_ref().unwrap().pixel(130,9)[3],405);
        assert_eq!(l.mask_weight(131,9),65535);
        assert_eq!(l.opacity,65535);
        assert_eq!(comps::project(&mut d,b.find(z).unwrap(),CAP,&ctx).unwrap(),0);
        assert_eq!(d.active_layer().opacity,287);
        assert_eq!(d.active_layer().pixels.pixel(77,5),[11,12,13,14]);
    }
    let before=d.clone();
    assert!(comps::project(&mut d,b.find(a).unwrap(),16,&ctx).is_err());
    assert!(before.active_layer().pixels.same(&d.active_layer().pixels));
    let edge=d.assets.keys().find(|s|s.starts_with(EDGE_PREFIX)).unwrap().clone();
    d.assets.insert(edge,vec![0;60].into());
    assert!(comps::project(&mut d,b.find(a).unwrap(),CAP,&ctx).is_err());
    assert!(before.active_layer().pixels.same(&d.active_layer().pixels));
}

fn old_pair()->Document{
    let mut d=host();
    d.layers.push(Layer::empty(2,"Second"));
    for (i,l) in d.layers.iter_mut().enumerate(){
        l.metadata.insert(effect::OLD_ROW.into(),serde_json::json!({
            "keep":true,"smart":{"id":"old-id","source":i+3,
                "attachment":i,"format":"mds","name":"child.mds",
                "sourceMap":[156,0,0,22,i*3,0],"matrix":[1,0,0,1,i*9,0]}
        }).to_string().into());
    }
    d
}

#[test]
fn placing_a_shared_source_preserves_hidden_colour_and_charges_its_selection(){
    let temp=tempfile::tempdir().unwrap();
    let file=temp.path().join("tiles.mds");
    let ctx=Context::standalone();
    let mut d=Document::new(16_384,512,Depth::Sixteen).unwrap();
    d.paper=None;
    let rgb=[55_003,701,3,0];
    let tiles=&mut d.active_mut().pixels;
    tiles.row_mut(0,0,16_384)[0]=rgb;
    let page=tiles.tile([0,0]).unwrap().clone();
    for i in 1..256{tiles.set([i%128,i/128],Some(page.clone()));}
    let cap=24*MIB;
    assert!(d.stored_tiles()*PAGE>cap);
    let base=memory(&d,cap,&ctx).unwrap();
    assert!(base<MIB);
    d.metadata.insert("retain".into(),format!("\"{}\"","s".repeat(65_536)).into());
    let mut selection=canvas::Selection::new(d.dimensions(),421);
    selection.row_mut(0,0)[0]=1227;
    d.selection=Some(selection);
    assert!(memory(&d,cap,&ctx).unwrap()>=base+65_536+canvas::PIXELS*2);
    mds::checkpoint(&file,&d,None,1,&ctx).unwrap();
    let source=Source::open(&file,cap,&ctx).unwrap();
    assert!(source.resident(cap,&ctx).unwrap()<MIB);
    let mut target=Document::new(d.width,d.height,d.depth).unwrap();
    let id=place(&mut target,source,Fit::Actual,false,cap,&ctx).unwrap();
    assert_eq!(target.layer(id).unwrap().pixels.pixel(127*128,128),rgb);
    let copy=extract_content(&target,id,cap,&ctx).unwrap();
    let again=mds::decode_with_limit(&copy.data,cap,&ctx).unwrap();
    assert_eq!(again.metadata,d.metadata);
    assert_eq!(again.selection.as_ref().unwrap().row(0,0)[0],1227);
    assert_eq!(again.active_layer().pixels.pixel(0,0),rgb);
}

#[test]
fn replacing_a_legacy_object_reserves_both_live_documents_and_the_surviving_row(){
    let ctx=Context::standalone();
    let mut d=old_pair();
    d.layers.truncate(1);
    let asset=make(scene()).bytes;
    d.assets.insert("mds1.asset.0".into(),asset.clone());
    let raw=d.active_mut().metadata.get_mut(effect::OLD_ROW).unwrap();
    let mut row:serde_json::Value=serde_json::from_str(raw).unwrap();
    let retained="x".repeat(32<<10);
    row["note"]=serde_json::json!(retained);
    *raw=row.to_string().into();
    let before=d.clone();
    let mut fresh=scene();
    fresh.assets.insert("extra".into(),vec![37;4*MIB].into());
    let incoming=make(fresh.clone());
    let room=incoming.resident(CAP,&ctx).unwrap()+256*1024;
    // Each half can be prepared alone. They cannot coexist in this room.
    upgrade(&mut d.clone(),1,room,&ctx).unwrap();
    assert!(replace_counted(&mut d,1,incoming,None,false,room,&ctx).is_err());
    assert_eq!(d.assets,before.assets);
    assert_eq!(d.active_layer().metadata,before.active_layer().metadata);
    assert!(d.active_layer().pixels.same(&before.active_layer().pixels));
    let incoming=make(fresh);
    let bytes=incoming.bytes.len();
    let result=replace_counted(&mut d,1,incoming,None,false,CAP,&ctx).unwrap();
    assert_eq!(result.instances,1);
    assert!(result.retained>=bytes+retained.len());
    let saved:serde_json::Value=serde_json::from_str(&d.active_layer().metadata[effect::OLD_ROW]).unwrap();
    assert_eq!(saved["note"],retained);
    assert!(Arc::ptr_eq(&asset,&d.assets["mds1.asset.0"]));
    assert_eq!(source(&d,1,CAP,&ctx).unwrap().doc.assets["extra"].len(),4*MIB);
}

#[test]
fn colliding_old_object_ids_refuse_group_replacement_but_allow_individual_extraction(){
    let ctx=Context::standalone();
    let mut d=old_pair();
    let mut changed=scene();
    changed.active_mut().pixels.row_mut(6,14,156)[0]=[7,5,1,0];
    let a:Arc<[u8]>=mds::encode_embedded(&scene(),CAP,&ctx).unwrap().into();
    let b:Arc<[u8]>=mds::encode_embedded(&changed,CAP,&ctx).unwrap().into();
    d.assets.insert("mds1.asset.0".into(),a.clone());
    d.assets.insert("mds1.asset.1".into(),b.clone());
    let before=d.clone();
    assert!(upgrade(&mut d,1,CAP,&ctx).unwrap_err().contains("不同原稿"));
    assert!(replace(&mut d,2,make(scene()),None,false,CAP,&ctx).is_err());
    assert_eq!(d.assets,before.assets);
    for (l,original) in d.layers.iter().zip([&a,&b]){
        assert_eq!(l.metadata,before.layer(l.id).unwrap().metadata);
        let payload=extract_content(&d,l.id,CAP,&ctx).unwrap();
        assert!(Arc::ptr_eq(&payload.data,original));
    }
    let snapshot=mds::encode_embedded(&d,CAP,&ctx).unwrap();
    let mut reopened=mds::decode_with_limit(&snapshot,CAP,&ctx).unwrap();
    assert!(upgrade(&mut reopened,2,CAP,&ctx).is_err());
    assert_eq!(extract_content(&reopened,2,CAP,&ctx).unwrap().data,b);
}

#[test]
fn identical_old_attachments_allow_independent_maps_but_not_mixed_roles_or_links(){
    let ctx=Context::standalone();
    let mut d=old_pair();
    let bytes=mds::encode_embedded(&scene(),CAP,&ctx).unwrap();
    d.assets.insert("mds1.asset.0".into(),Arc::from(bytes.clone()));
    d.assets.insert("mds1.asset.1".into(),Arc::from(bytes));
    for (key,value) in [
        ("format",serde_json::json!("png")),
        ("attachment",serde_json::Value::Null),
        ("linked",serde_json::json!({"path":"synthetic.mds","rev":"r"})),
        ("develop",serde_json::json!({"attachment":1})),
    ]{
        let mut altered=d.clone();
        let row=altered.layers[1].metadata.get_mut(effect::OLD_ROW).unwrap();
        let mut v:serde_json::Value=serde_json::from_str(row).unwrap();
        v["smart"][key]=value;
        *row=v.to_string().into();
        assert!(upgrade(&mut altered,1,CAP,&ctx).is_err());
        assert!(altered.layers.iter().all(|l|!l.metadata.contains_key(META)));
    }
    upgrade(&mut d,2,CAP,&ctx).unwrap();
    let a=info(&d,1).unwrap();
    let b=info(&d,2).unwrap();
    assert_eq!(a.key(),b.key());
    assert_eq!(a.matrix.0[2],0.);
    assert_eq!(b.reset.0[2],3.);
    assert_eq!(b.matrix.0[2],12.);
    assert!(d.layers.iter().all(|l|l.metadata[effect::OLD_ROW].contains("keep")));
}

#[test]
fn a_canvas_cached_object_recovers_its_hidden_strip_at_the_old_transform(){
    use io::clipboard;
    let ctx=Context::standalone();
    let mut d=host();
    let mut cache=Tiles::default();
    cache.row_mut(7,3,156)[0]=[123,4,5,0];
    d.planes.insert("mds1.plane.3".into(),cache);
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),serde_json::json!({
        "smart":{"source":3,"id":"saved","matrix":[1,0,0,1,11,2]}
    }).to_string().into());
    d.metadata.insert("mds1.root".into(),serde_json::json!({
        "width":156,"height":22,"depth":16,
        "margins":{"3":[{"x":-4,"y":2,"w":2,"h":1,"attachment":0}]}
    }).to_string().into());
    d.metadata.insert("mds1.parts".into(),"[[5,5]]".into());
    d.assets.insert("mds1.asset.0".into(),vec![0,0,91,1,255,0,52,4,13,255].into());
    let expected=[52,0x5b04,0x10d,65535];
    let exported=extract_content(&d,1,CAP,&ctx).unwrap();
    let bitmap=clipboard::decode(clipboard::Format::Png,&exported.data,CAP,&ctx).unwrap();
    assert_eq!(bitmap.size,[12,2]);
    assert_eq!(bitmap.depth,Depth::Sixteen);
    assert_eq!(bitmap.pixels.pixel(0,0),expected);
    assert_eq!(bitmap.pixels.pixel(11,1),[123,4,5,0]);
    upgrade(&mut d,1,CAP,&ctx).unwrap();
    let item=info(&d,1).unwrap();
    assert_eq!(item.dimensions,[12,2]);
    assert_eq!(item.reset.0,translate(-4.,2.));
    assert_eq!(item.matrix.0,translate(7.,4.));
    let (_,mut child)=edit_source(&d,1,CAP,&ctx).unwrap();
    assert_eq!(child.active_layer().pixels.pixel(11,1),[123,4,5,0]);
    child.active_mut().pixels.row_mut(11,1,12)[0]=[22,33,44,65535];
    replace(&mut d,1,make(child),None,false,CAP,&ctx).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(7,4),expected);
    assert_eq!(d.active_layer().pixels.pixel(18,5),[22,33,44,65535]);
}

#[test]
fn a_shared_cached_source_must_agree_on_off_canvas_content_too(){
    let ctx=Context::standalone();
    let mut d=old_pair();
    for (i,l) in d.layers.iter_mut().enumerate(){
        l.metadata.insert(effect::OLD_ROW.into(),serde_json::json!({
            "smart":{"id":"same","source":i+1,"matrix":[1,0,0,1,0,0]}
        }).to_string().into());
        d.planes.insert(format!("mds1.plane.{}",i+1),Tiles::default());
    }
    d.metadata.insert("mds1.root".into(),serde_json::json!({
        "width":156,"height":22,"depth":16,
        "margins":{"1":[{"x":-1,"y":0,"w":1,"h":1,"attachment":0}],
                   "2":[{"x":-1,"y":0,"w":1,"h":1,"attachment":1}]}
    }).to_string().into());
    d.metadata.insert("mds1.parts".into(),"[[5,5],[5,5]]".into());
    d.assets.insert("mds1.asset.0".into(),vec![0,1,2,3,0,0,4,5,6,0].into());
    d.assets.insert("mds1.asset.1".into(),vec![0,1,2,3,0,0,4,5,7,0].into());
    assert!(upgrade(&mut d,1,CAP,&ctx).unwrap_err().contains("不同原稿"));
    assert!(!d.active_layer().metadata.contains_key(META));
    assert_ne!(extract_content(&d,1,CAP,&ctx).unwrap().data,extract_content(&d,2,CAP,&ctx).unwrap().data);
    d.assets.insert("mds1.asset.1".into(),d.assets["mds1.asset.0"].to_vec().into());
    upgrade(&mut d,2,CAP,&ctx).unwrap();
    assert_eq!(info(&d,1).unwrap().id,info(&d,2).unwrap().id);
}

#[test]
fn legacy_plane_collision_compares_hidden_16_bit_colour_before_joining(){
    let ctx=Context::standalone();
    let mut d=old_pair();
    for (i,l) in d.layers.iter_mut().enumerate(){
        l.metadata.insert(effect::OLD_ROW.into(),serde_json::json!({
            "smart":{"id":"same","source":i+1,"matrix":[1,0,0,1,0,0]}
        }).to_string().into());
        d.planes.insert(format!("mds1.plane.{}",i+1),scene().active_layer().pixels.clone());
    }
    d.planes.get_mut("mds1.plane.2").unwrap().row_mut(6,14,156)[0][0]=7;
    assert!(upgrade(&mut d,1,CAP,&ctx).is_err());
    assert!(!d.active_layer().metadata.contains_key(META));
    assert_ne!(extract_content(&d,1,CAP,&ctx).unwrap().data,extract_content(&d,2,CAP,&ctx).unwrap().data);
    d.planes.get_mut("mds1.plane.2").unwrap().row_mut(6,14,156)[0][0]=6;
    upgrade(&mut d,1,CAP,&ctx).unwrap();
    assert_eq!(info(&d,1).unwrap().key(),info(&d,2).unwrap().key());
}
#[test]
fn smart_instance_comp_isolated_from_its_peer_survives_movement_and_replacement(){
    use canvas::history::comps::{Book,Flags};
    let ctx=Context::standalone();
    let mut src=scene();
    let mut b=Book::default();
    let yes=b.add(&mut src,"有墨","",Flags::ALL).unwrap();
    src.active_mut().visible=false;
    let no=b.add(&mut src,"无墨","",Flags::ALL).unwrap();
    src.active_mut().visible=true;b.save(&mut src).unwrap();
    let mut d=host();
    let first=place(&mut d,make(src.clone()),Fit::Actual,false,CAP,&ctx).unwrap();
    let mut editor=canvas::Editor::new(d);
    editor.duplicate_layer().unwrap();
    let mut d=editor.snapshot().1;
    let second=d.active;
    let initial=d.assets.clone();
    comps::set_variant(&mut d,first,Some(no),CAP,&ctx).unwrap();
    assert_eq!(d.assets,initial);
    assert_eq!(d.layer(first).unwrap().pixels.pixel(130,9)[3],0);
    assert_eq!(d.layer(second).unwrap().pixels.pixel(130,9)[3],65535);
    assert_eq!(comps::variants(&d,first,CAP,&ctx).unwrap().0,Some(no));
    assert_eq!(comps::variants(&d,second,CAP,&ctx).unwrap().0,None);
    let mut parent=Book::default();
    let hidden=parent.add(&mut d,"隐藏","",Flags::ALL).unwrap();
    parent.save(&mut d).unwrap();
    comps::set_variant(&mut d,first,Some(yes),CAP,&ctx).unwrap();
    assert_eq!(d.layer(first).unwrap().pixels.pixel(130,9)[3],65535);
    comps::project(&mut d,parent.find(hidden).unwrap(),CAP,&ctx).unwrap();
    transform(&mut d,first,translate(1.,1.),CAP,&ctx).unwrap();
    assert_eq!(d.layer(first).unwrap().pixels.pixel(131,10)[3],0);
    src.active_mut().pixels.row_mut(130,9,156)[0]=[1,3,7,149];
    replace(&mut d,first,make(src),None,false,CAP,&ctx).unwrap();
    assert_eq!(d.layer(first).unwrap().pixels.pixel(131,10)[3],0);
    assert_eq!(d.layer(second).unwrap().pixels.pixel(130,9)[3],149);
    let before=d.clone();
    assert!(comps::set_variant(&mut d,first,Some(0),CAP,&ctx).is_err());
    assert!(before.layer(first).unwrap().pixels.same(&d.layer(first).unwrap().pixels));
    comps::set_variant(&mut d,first,None,CAP,&ctx).unwrap();
    assert_eq!(d.layer(first).unwrap().pixels.pixel(131,10),[1,3,7,149]);
}

#[test]
fn replacement_groups_projects_by_variant_and_retains_each_flattened_page_once(){
    use canvas::history::comps::{Book,Flags};
    let ctx=Context::standalone();
    let mut src=Document::new(20,18,Depth::Sixteen).unwrap();
    src.active_mut().pixels.row_mut(0,0,20)[0]=[565,177,509,65535];
    let mut top=Layer::empty(2,"上");
    top.pixels.row_mut(0,0,20)[0]=[167,211,917,65535];
    src.layers.push(top);
    let mut b=Book::default();
    let upper=b.add(&mut src,"上","",Flags::ALL).unwrap();
    src.layers[1].visible=false;
    let lower=b.add(&mut src,"下","",Flags::ALL).unwrap();
    src.layers[0].visible=false;
    let paper=b.add(&mut src,"纸张","",Flags::ALL).unwrap();
    b.save(&mut src).unwrap();
    let mut canvas=Document::new(20,18,Depth::Sixteen).unwrap();
    let first=place(&mut canvas,make(src.clone()),Fit::Actual,true,CAP,&ctx).unwrap();
    let mut item=info(&canvas,first).unwrap();
    for (i,variant) in [upper,upper,lower,paper].into_iter().enumerate(){
        let mut l=canvas.layer(first).unwrap().clone();
        l.id=first+i as u64;
        item.variant=Some(variant);item.store(&mut l).unwrap();
        if i==0{*canvas.layer_mut(first).unwrap()=l;}else{canvas.layers.push(l);}
    }
    let input=make(src.clone());
    let resident=input.resident(CAP,&ctx).unwrap();
    let before=canvas.clone();
    // Two and a half fresh pages can render every individual comp, but
    // cannot hold three different outputs at once. Never commit a prefix.
    assert!(replace_counted(&mut canvas,first,input,None,false,resident+PAGE*5/2,&ctx).is_err());
    assert_eq!(before.assets,canvas.assets);
    for l in &before.layers{assert!(l.pixels.same(&canvas.layer(l.id).unwrap().pixels));}
    let input=make(src);
    let size=input.bytes.len();
    let budget=input.resident(CAP,&ctx).unwrap()+PAGE*7/2;
    let change=replace_counted(&mut canvas,first,input,None,false,budget,&ctx).unwrap();
    assert_eq!(change.instances,4);
    assert!((size+PAGE*3..size+PAGE*4).contains(&change.retained));
    let data=|i:u64|&canvas.layer(first+i).unwrap().pixels;
    assert!(data(0).same(data(1)));
    assert_eq!(data(1).pixel(0,0),[167,211,917,65535]);
    assert_eq!(data(2).pixel(0,0),[565,177,509,65535]);
    assert_eq!(data(3).pixel(0,0),[65535;4]);
    canvas.layer_mut(first).unwrap().pixels.row_mut(0,0,20)[0][0]=310;
    assert_eq!(canvas.layer(first+1).unwrap().pixels.pixel(0,0)[0],167);
    transform_objects(&mut canvas,[20,18],translate(1.,2.),CAP,&ctx).unwrap();
    assert!(canvas.layer(first).unwrap().pixels.same(&canvas.layer(first+1).unwrap().pixels));
    for (i,color) in [[167,211,917,65535],[167,211,917,65535],[565,177,509,65535],[65535;4]].into_iter().enumerate(){
        assert_eq!(canvas.layer(first+i as u64).unwrap().pixels.pixel(1,2),color);
    }
}

#[test]
fn a_canvas_batch_shares_only_matching_sources_positions_and_unfiltered_pixels(){
    use mousedraw_filters::{Automatic,Op,Step,Stack};
    let ctx=Context::standalone();
    let mut d=host();
    let id=place(&mut d,make(scene()),Fit::Actual,false,CAP,&ctx).unwrap();
    let alone=independent(&mut d,id,CAP,&ctx).unwrap();
    assert_ne!(info(&d,id).unwrap().id,info(&d,alone).unwrap().id);
    for _ in 0..3{
        let mut l=d.layer(id).unwrap().clone();
        l.id=d.next_id();
        d.layers.push(l);
    }
    let peer=alone+1;
    let moved=peer+1;
    let filtered=moved+1;
    let mut mask=Tiles::default();
    mask.row_mut(132,10,156)[0]=[0,0,0,545];
    let hidden=d.layer_mut(peer).unwrap();
    hidden.locked=true;hidden.visible=false;hidden.mask=Some(mask.clone());
    let mut object=info(&d,moved).unwrap();
    object.matrix=Matrix(translate(4.,0.));
    object.store(d.layer_mut(moved).unwrap()).unwrap();
    let step=Step::new(Op::Automatic(Automatic::Desaturate),None);
    Stack{base:d.layer(id).unwrap().pixels.clone(),steps:vec![step],editing:false}
        .store(&mut d,filtered).unwrap();
    let charge=transform_objects(&mut d,[156,22],translate(2.,1.),CAP,&ctx).unwrap();
    assert!(charge>0);
    let main=&d.layer(id).unwrap().pixels;
    let hidden=d.layer(peer).unwrap();
    assert!(hidden.locked&&!hidden.visible&&hidden.mask.as_ref().unwrap().same(&mask));
    assert!(main.same(&hidden.pixels));
    assert!(!main.same(&d.layer(alone).unwrap().pixels));
    assert_eq!(main.pixel(132,10),[123,234,345,65535]);
    assert_eq!(main.pixel(8,15),[6,5,1,0]);
    assert_eq!(d.layer(moved).unwrap().pixels.pixel(136,10),main.pixel(132,10));
    assert_eq!(info(&d,moved).unwrap().reset,Matrix(translate(2.,1.)));
    assert!(Stack::read(&d,filtered).unwrap().unwrap().base.same(main));
    let grey=d.layer(filtered).unwrap().pixels.pixel(132,10);
    assert_eq!(grey,[grey[0],grey[0],grey[0],65535]);
    d.layer_mut(id).unwrap().pixels.row_mut(132,10,156)[0]=[0;4];
    assert_eq!(d.layer(peer).unwrap().pixels.pixel(132,10)[0],123);
    d.validate().unwrap();
}

#[test]
fn a_failed_late_source_or_conflicting_peer_never_publishes_a_partial_transform(){
    let ctx=Context::standalone();
    let mut original=host();
    let first=place(&mut original,make(scene()),Fit::Actual,false,CAP,&ctx).unwrap();
    let second=independent(&mut original,first,CAP,&ctx).unwrap();
    for scenario in 0..3{
        let mut d=original.clone();
        let a=info(&d,first).unwrap();
        let mut b=info(&d,second).unwrap();
        if scenario==0{
            // Batches are sorted by ID. Make the second decode fail.
            d.assets.insert(a.key().max(b.key()),vec![0;16].into());
        }else if scenario==1{
            b.id=a.id;b.linked=!a.linked;b.store(d.layer_mut(second).unwrap()).unwrap();
        }
        let before=d.clone();
        let budget=if scenario==2{4096}else{CAP};
        assert!(transform_objects(&mut d,[156,22],translate(-2.,1.),budget,&ctx).is_err());
        assert_eq!(d.assets,before.assets);
        for (l,r) in d.layers.iter().zip(&before.layers){
            assert!(l.pixels.same(&r.pixels));
            assert_eq!(l.metadata,r.metadata);
        }
    }
}

#[test]
fn same_transform_copies_share_their_projected_pages_while_masks_remain_independent(){
    let ctx=Context::standalone();
    let mut d=host();
    let id=place(&mut d,make(scene()),Fit::Actual,false,CAP,&ctx).unwrap();
    transform(&mut d,id,translate(2.,1.),CAP,&ctx).unwrap();
    let mut peer=d.active_layer().clone();
    peer.id=d.next_id();let other=peer.id;
    peer.mask=Some(plane_mask(5763));peer.mask_default=293;peer.locked=true;peer.visible=false;
    d.layers.push(peer);
    replace(&mut d,id,make(scene()),None,false,CAP,&ctx).unwrap();
    let a=d.layer(id).unwrap();let b=d.layer(other).unwrap();
    assert!(a.pixels.same(&b.pixels));
    assert_eq!(b.pixels.pixel(132,10),[123,234,345,65535]);
    assert!(a.mask.is_none()&&b.locked&&!b.visible);
    assert_eq!(b.mask.as_ref().unwrap().pixel(132,10)[3],5763);
    fn plane_mask(alpha:u16)->Tiles{
        let mut mask=Tiles::default();mask.row_mut(132,10,156)[0]=[0,0,0,alpha];mask
    }
}

#[test]
fn hidden_margins_follow_canvas_turns_flips_and_expansion_exactly(){
    use canvas::history::comps as model;
    let ctx=Context::standalone();
    let mut d=scene();
    let mut book=model::Book::default();
    let home=book.add(&mut d,"原位","",model::Flags::ALL).unwrap();
    book.save(&mut d).unwrap();
    comps::move_for_transform(&mut d,1,translate(1000.,0.),false,CAP,&ctx).unwrap();
    assert!(d.active_layer().pixels.is_empty());
    let mut wider=d.clone();
    wider.width=1250;
    comps::remap_edges(&mut wider,d.dimensions(),translate(3.,0.),CAP,&ctx).unwrap();
    assert_eq!(wider.active_layer().pixels.pixel(1133,9),[123,234,345,65535]);
    assert_eq!(wider.active_layer().pixels.pixel(1009,14),[6,5,1,0]);
    assert!(wider.assets.keys().all(|k|!k.starts_with(model::EDGE_PREFIX)));
    for (m,size,visible,clear) in [
        ([0.,-1.,22.,1.,0.,0.,0.,0.,1.],[22,156],[12,130],[7,6]),
        ([-1.,0.,156.,0.,1.,0.,0.,0.,1.],[156,22],[25,9],[149,14]),
        ([1.,0.,0.,0.,-1.,22.,0.,0.,1.],[156,22],[130,12],[6,7]),
    ]{
        let mut turned=d.clone();
        model::remap(&mut turned,[m[0],m[3],m[1],m[4]]).unwrap();
        [turned.width,turned.height]=size;
        comps::remap_edges(&mut turned,d.dimensions(),m,CAP,&ctx).unwrap();
        let book=model::Book::load(&turned).unwrap();
        comps::project(&mut turned,book.find(home).unwrap(),CAP,&ctx).unwrap();
        let row=turned.active_layer();
        assert_eq!(row.pixels.pixel(visible[0],visible[1]),[123,234,345,65535]);
        assert_eq!(row.pixels.pixel(clear[0],clear[1]),[6,5,1,0]);
    }
}
#[test]
fn offpage_resample_retains_transparent_rgb_and_respects_the_transform_budget(){
    use canvas::history::comps as model;
    let ctx=Context::standalone();
    let mut d=scene();
    let mut book=model::Book::default();
    let home=book.add(&mut d,"原位","",model::Flags::ALL).unwrap();
    book.save(&mut d).unwrap();
    let before=d.clone();
    d.active_mut().pixels=Tiles::default();
    let op=[2.,0.,1000.,0.,2.,0.,0.,0.,1.];
    assert!(comps::finish_transform(&mut d,&before,1,false,op,48,&ctx).is_err());
    comps::finish_transform(&mut d,&before,1,false,op,CAP,&ctx).unwrap();
    let mut larger=d.clone();
    larger.width=420;larger.height=90;
    comps::remap_edges(&mut larger,d.dimensions(),Matrix::IDENTITY.0,CAP,&ctx).unwrap();
    comps::project(&mut larger,book.find(home).unwrap(),CAP,&ctx).unwrap();
    let pixel=larger.active_layer().pixels.pixel(260,18);
    assert_eq!(pixel[..3],[123,234,345]);
    assert_eq!(pixel[3],36863);
    let clear=larger.active_layer().pixels.pixel(12,28);
    assert_eq!(clear,[3,3,1,0]);
}
