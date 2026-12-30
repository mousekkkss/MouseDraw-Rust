use super::*;
use mousedraw_canvas::vector_mask;
use mousedraw_paths::{Kind,Mask,Paths,Point,Primitive,Work};
use std::sync::Arc;

fn make(ctx:&Context)->Document{
    let mut d=Document::new(271,59,Depth::Sixteen).unwrap();
    d.paper=None;
    d.active_mut().pixels.row_mut(127,18,271)[0]=[5147,781,41245,63211];
    let mut brush=Selection::new(d.dimensions(),50000);
    brush.row_mut(127,18)[0]=16231;
    brush.install_mask(d.active_mut());
    let path=Primitive::new(Kind::Rect,Point::new(127.25,0.),Point::new(241.,48.)).build("box").unwrap();
    let mut mask=Mask::new(Paths::single(path));
    mask.density=0.703125;
    mask.linked=false;
    mousedraw_paths::set_mask(&mut d,1,Some(&mask),Work::new(ctx,LIMIT)).unwrap();
    d
}

#[test]
fn gallery_never_falls_back_to_a_stale_cover_with_a_mask_even_across_crc_blocks(){
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    let path=dir.path().join("thumbnail.mds");
    let mut root=base();
    let picture=png();
    let chunks=[vec![0,1,2,3,4]];
    let encode=|value:Value|fixture(value,&[&[0]],&chunks,&picture);
    let check=|raw:&[u8],safe:bool|{
        fs::write(&path,raw).unwrap();
        assert_eq!(preview(&path).unwrap(),picture);
        let mut f=fs::File::open(&path).unwrap();
        let selected=gallery_cover(&mut f,LIMIT,&ctx).unwrap();
        assert_eq!(!selected.is_empty(),safe);
        assert_eq!(fs::read(&path).unwrap(),raw);
    };
    check(&encode(root.clone()),true);
    root["layers"][0]["before"]=json!("");
    root["layers"][0]["vectorMask"]=json!({"items":[]});
    let text=serde_json::to_string(&root).unwrap();
    let pos=text.find("\"vectorMask\"").unwrap();
    for n in [1,6,11]{
        root["layers"][0]["before"]=json!("x".repeat(8192-pos-n));
        let bytes=encode(root.clone());
        let key=HEADER+picture.len()+8192-n;
        assert_eq!(&bytes[key..key+12],b"\"vectorMask\"");
        check(&bytes,false);
    }
    root["width"]=json!(2);
    root["preview"]=json!(format!("data:image/png;base64,{}",STANDARD.encode(&picture)));
    check(&md_raw(root,&picture),false);
}

#[test]
fn two_stage_mask_import_is_atomic_and_repair_hides_only_unreadable_layers(){
    let ctx=Context::standalone();
    let original=make(&ctx);
    let mut d=original.clone();
    vector_mask::set(&mut d,1,None).unwrap();
    let mut bad=Layer::empty(2,"opaque");
    bad.pixels.row_mut(9,10,271)[0]=[11,223,59,65535];
    let raw:Arc<str>=r#"{"vectorMask":true,"future":1}"#.into();
    bad.metadata.insert(manifest::ROW.into(),raw.clone());
    d.layers.push(bad);
    let stop=Context::from_stop(Arc::new(std::sync::atomic::AtomicBool::new(true)));
    assert!(complete_masks(&mut d,true,LIMIT,&stop).is_err());
    assert!(d.planes.is_empty()&&d.layers[1].visible);
    assert!(complete_masks(&mut d,false,LIMIT,&ctx).is_err());
    assert!(d.planes.is_empty()&&d.layers[1].visible);
    assert_eq!(d.layers[0].mask_weight(127,18),16231);
    let notes=complete_masks(&mut d,true,LIMIT,&ctx).unwrap();
    assert_eq!(notes.len(),1);
    assert!(!d.layers[1].visible);
    assert!(d.layers[0].visible);
    assert_eq!(d.layers[1].metadata[manifest::ROW],raw);
    assert_eq!(d.layers[1].pixels.pixel(9,10),[11,223,59,65535]);
    for x in 0..d.width{
        assert_eq!(vector_mask::weight(&d,&d.layers[0],x,18),
            vector_mask::weight(&original,&original.layers[0],x,18));
    }
}

#[test]
fn rebuild_missing_cache_never_replaces_healthy_coverage_or_enables_a_disabled_path(){
    let ctx=Context::standalone();
    let mut d=make(&ctx);
    let name=vector_mask::key(1);
    let saved=d.planes[&name].clone();
    assert!(complete_masks(&mut d,false,1,&ctx).unwrap().is_empty());
    assert!(d.planes[&name].same(&saved));
    d.planes.remove(&name);
    assert!(complete_masks(&mut d,false,1,&ctx).is_err());
    assert!(d.planes.is_empty());
    complete_masks(&mut d,false,LIMIT,&ctx).unwrap();
    assert_eq!(d.planes[&name].pixel(127,18),saved.pixel(127,18));
    let mut mask=mousedraw_paths::layer_mask(d.active_layer()).unwrap().unwrap();
    mask.enabled=false;
    mousedraw_paths::set_mask(&mut d,1,Some(&mask),Work::new(&ctx,LIMIT)).unwrap();
    complete_masks(&mut d,false,LIMIT,&ctx).unwrap();
    assert!(vector_mask::get(&d,1).is_none());
    assert_eq!(vector_mask::weight(&d,d.active_layer(),127,18),16231);
}

#[test]
fn export_and_reopen_keep_independent_brush_and_editable_vector_mask(){
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    let original=make(&ctx);
    let mut d=original.clone();
    let name=vector_mask::key(1);
    for n in 0..2{
        let p=dir.path().join(format!("mask-{n}.mds"));
        let before=d.planes[&name].clone();
        write_with_limit(&p,&d,&[],write_reservation(&d),&ctx).unwrap();
        assert!(d.planes[&name].same(&before));
        d=load(&p);
        assert!(!d.planes.contains_key(&name));
        assert_eq!(d.active_layer().mask_weight(127,18),16231);
        assert_eq!(d.active_layer().pixels.pixel(127,18),[5147,781,41245,63211]);
        let mask=mousedraw_paths::layer_mask(d.active_layer()).unwrap().unwrap();
        assert!(!mask.linked);
        assert_eq!(mask.density,0.703125);
        mousedraw_paths::rebuild_masks(&mut d,&ctx,LIMIT).unwrap();
        for x in 0..d.width{
            assert_eq!(vector_mask::weight(&d,d.active_layer(),x,18),
                vector_mask::weight(&original,original.active_layer(),x,18));
        }
    }
}

#[test]
fn stale_or_unbound_cache_is_never_dropped_and_budget_errors_leave_no_file(){
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    let p=dir.path().join("declined.mds");
    let d=make(&ctx);
    let key=vector_mask::key(1);
    for case in 0..7{
        let mut copy=d.clone();
        match case{
            0=>copy.planes.get_mut(&key).unwrap().row_mut(127,18,271)[0][3]^=1,
            1=>copy.planes.get_mut(&key).unwrap().row_mut(127,18,271)[0][0]=1,
            2=>{copy.active_mut().metadata.remove(vector_mask::BASE);}
            3=>{copy.active_mut().metadata.remove(manifest::ROW);}
            4=>{copy.planes.remove(&key);}
            5=>{copy.planes.insert("future".into(),Tiles::default());}
            _=>{copy.active_mut().metadata.insert(vector_mask::BASE.into(),"123".into());}
        }
        assert!(write(&p,&copy,&[],&ctx).is_err(),"{case}");
        assert!(!p.exists());
    }
    assert!(write_with_limit(&p,&d,&[],256,&ctx).is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(),0);
}

#[test]
fn constant_inverted_background_mask_needs_no_materialized_page(){
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    let mut d=Document::new(512,3,Depth::Eight).unwrap();
    let all=Primitive::new(Kind::Rect,Point::ZERO,Point::new(512.,3.)).build("full").unwrap();
    mousedraw_paths::set_mask(&mut d,1,Some(&Mask::new(Paths::single(all))),Work::new(&ctx,LIMIT)).unwrap();
    let (cache,base)=vector_mask::get(&d,1).unwrap();
    assert!(cache.is_empty());
    assert_eq!(base,u16::MAX);
    let p=dir.path().join("full.mds");
    write(&p,&d,&[],&ctx).unwrap();
    let mut imported=load(&p);
    mousedraw_paths::rebuild_masks(&mut imported,&ctx,LIMIT).unwrap();
    assert_eq!(vector_mask::get(&imported,1).unwrap().1,base);
}

#[test]
fn newly_added_selection_or_spot_plane_does_not_require_an_original_legacy_grid(){
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    let p=dir.path().join("spot.mds");
    let mut d=Document::new(44,30,Depth::Sixteen).unwrap();
    d.metadata.insert(manifest::ROOT.into(),json!({"channels":[
        {"name":"Color","id":"aux-65536","display":"spot","mask":65536,"color":"#342112","opacity":0.48}
    ]}).to_string().into());
    let mut plane=Tiles::default();
    plane.row_mut(40,19,44)[0][3]=37229;
    d.planes.insert(manifest::plane_key(65536),plane);
    write(&p,&d,&[],&ctx).unwrap();
    let got=load(&p);
    let raw:Value=serde_json::from_str(&got.metadata[manifest::ROOT]).unwrap();
    assert_eq!(raw["channels"][0]["display"],"spot");
    let key=manifest::plane_key(count(&raw["channels"][0]["mask"]).unwrap());
    assert_eq!(got.planes[&key].pixel(40,19)[3],37229);
    assert!(d.planes.contains_key(&manifest::plane_key(65536)));
}
