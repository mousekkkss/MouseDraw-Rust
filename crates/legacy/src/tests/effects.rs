use super::*;
use mousedraw_canvas::{Editor,effect,EDGE};
use mousedraw_filters::{self as fx,Gallery,LensSource,Mask,Mode,Op,Stack,Step};
use std::sync::Arc;

fn native()->Document{
    let width=2*EDGE+5;
    let mut doc=Document::new(width,7,Depth::Sixteen).unwrap();
    doc.paper=None;
    doc.active_mut().pixels.row_mut(4,1,width)[0]=[33101,13122,251,0];
    doc.active_mut().metadata.insert(manifest::ROW.into(),r#"{"id":"brush","other":29}"#.into());
    let mut base=Tiles::default();
    base.row_mut(4,1,width)[0]=[61772,2,35913,41269];
    let mut mask=Tiles::default();
    // A transparent hole before an implicit white page, followed by
    // meaningful colour hidden under a transparent edge pixel.
    mask.row_mut(1,1,width)[0]=[0;4];
    mask.row_mut(2*EDGE+2,1,width)[0]=[51852,12,41000,0];
    let mut levels=fx::definition(3).unwrap().defaults([0x7a,15,0xbb],[73,8,132]);
    levels.values=vec![11.,1.125,252.,8.,245.];
    let mut a=Step::new(Op::Filter(levels),None);
    a.opacity=25127;
    a.mask=Some(Mask::Plane(mask,65535));
    a.mask_enabled=false;
    a.blend=Blend::Multiply;
    let mut lens=Gallery::new(Mode::Lens,doc.dimensions());
    lens.lens.depth=LensSource::Channel;
    lens.lens.name="Depth".into();
    lens.lens.channel="ch".into();
    let mut b=Step::new(Op::Gallery(Arc::new(lens)),None);
    let mut depth=Tiles::default();
    depth.row_mut(4,1,width)[0]=[13112,3432,8,40997];
    b.enabled=false;
    b.depth=Some(Mask::Plane(depth,27512));
    Stack{base,steps:vec![a,b],editing:false}.store(&mut doc,1).unwrap();
    doc
}

fn save(doc:&Document)->(Value,Vec<u8>){
    let temp=tempdir().unwrap();
    let path=temp.path().join("filters.mds");
    write_with_limit(&path,doc,&png(),write_reservation(doc),&Context::standalone()).unwrap();
    let data=fs::read(path).unwrap();
    let p=48+u32_at(&data,20);
    let root=serde_json::from_slice(&data[p..p+u32_at(&data,16)]).unwrap();
    (root,data)
}

fn verify(doc:&Document,id:u64,opacity:u16){
    let s=Stack::read(doc,id).unwrap().unwrap();
    assert_eq!(s.base.pixel(4,1),[61772,2,35913,41269]);
    let first=&s.steps[0];
    let mask=first.mask.as_ref().unwrap();
    assert_eq!(mask.base(),65535);
    assert_eq!(mask.pages(),2);
    assert_eq!(mask.value(1,1),0);
    assert_eq!(mask.value(EDGE+5,1),65535);
    assert_eq!(mask.tiles().pixel(2*EDGE+2,1),[51852,12,41000,0]);
    assert!(!first.mask_enabled);
    assert_eq!(first.opacity,opacity);
    assert_eq!(first.blend,Blend::Multiply);
    let depth=s.steps[1].depth.as_ref().unwrap();
    assert_eq!(depth.base(),27512);
    assert_eq!(depth.pages(),1);
    assert_eq!(depth.tiles().pixel(4,1),[13112,3432,8,40997]);
    assert_eq!(depth.value(EDGE+1,1),27512);
    assert!(!s.steps[1].enabled);
    assert_eq!(doc.layer(id).unwrap().pixels.pixel(4,1),[33101,13122,251,0]);
}

#[test]
fn edited_filters_are_legacy_recipes_with_real_planes_and_reopen_losslessly(){
    let original=native();
    assert!(compatibility_note(&original).unwrap().contains("滤镜"));
    let (root,bytes)=save(&original);
    let row=&root["layers"][0];
    assert_eq!(row["other"],29);
    assert_eq!(row["image"],0);
    assert_eq!(row["filterBase"],1);
    let first=&row["filters"][0];
    assert_eq!(first["id"],"levels");
    assert_eq!(first["fg"],"#7a0fbb");
    assert_eq!(first["bg"],"#490884");
    assert_eq!(first["values"],json!([11.,1.125,252.,8.,245.]));
    assert_eq!(first["blend"],"multiply");
    assert_eq!(first["mask"],2);
    assert_eq!(first["maskEnabled"],false);
    let second=&row["filters"][1];
    assert_eq!(second["id"],"lensBlur");
    assert_eq!(second["gallery"]["lens"]["depth"],"channel");
    assert_eq!(second["depthMap"],3);
    assert_eq!(u32_at(&bytes,28),8);
    let doc=open(&bytes,false).unwrap().doc;
    assert_eq!(doc.active_layer().metadata[effect::STACK],original.active_layer().metadata[effect::STACK]);
    verify(&doc,1,25127);
    let mut editor=Editor::new(doc);
    let id=editor.duplicate_layers(&[1]).unwrap()[0];
    let mut fork=Stack::read(editor.doc(),id).unwrap().unwrap();
    fork.steps[0].opacity=105;
    editor.edit("filter",|d|fork.store(d,id)).unwrap();
    let (_,bytes)=save(editor.doc());
    let doc=open(&bytes,false).unwrap().doc;
    verify(&doc,id,105);
    verify(&doc,1,25127);
    let ctx=Context::standalone();
    let log=mousedraw_mds::encode(&doc,3,&ctx).unwrap();
    let resumed=mousedraw_mds::decode_with_limit(&log,LIMIT,&ctx).unwrap();
    verify(&resumed,id,105);
    verify(&resumed,1,25127);
}

#[test]
fn older_recipe_edits_win_over_stale_defaults_and_survive_a_second_copy(){
    let (_,mut bytes)=save(&native());
    let start=48+u32_at(&bytes,20);
    let end=start+u32_at(&bytes,16);
    let at=start+bytes[start..end].windows(7).position(|w|w==b"#7a0fbb").unwrap();
    bytes[at..at+7].copy_from_slice(b"#163e7b");
    crc(&mut bytes);
    let edited=open(&bytes,false).unwrap();
    assert!(edited.warnings.iter().any(|s|s.contains("稀疏蒙版")));
    assert!(!edited.doc.active_layer().metadata.contains_key(effect::STACK));
    let s=Stack::read(&edited.doc,1).unwrap().unwrap();
    let Op::Filter(r)=&s.steps[0].op else{panic!("expected levels")};
    assert_eq!(r.fg,[22,62,123]);
    let mask=s.steps[0].mask.as_ref().unwrap();
    assert_eq!(mask.base(),0);
    assert_eq!(mask.value(EDGE+5,1),65535);
    assert_eq!(mask.value(1,1),0);
    let (root,_)=save(&edited.doc);
    assert_eq!(root["layers"][0]["filters"][0]["fg"],"#163e7b");
    assert!(root["layers"][0][manifest::STATE].get("nativeFilters").is_none());
}

#[test]
fn readback_checks_every_known_parameter_record_and_a_real_liquify_stream(){
    let mut d=Document::new(7,9,Depth::Eight).unwrap();
    d.paper=None;
    for start in (1u16..=190).step_by(fx::STEPS){
        let steps=(start..=(start+fx::STEPS as u16-1).min(190)).map(|code|{
            let recipe=fx::definition(code).unwrap().defaults([187,99,2],[197,222,112]);
            Step::new(Op::Filter(recipe),None)
        }).collect();
        Stack{base:Tiles::default(),steps,editing:false}.store(&mut d,1).unwrap();
        let (_,bytes)=save(&d);
        let reopened=open(&bytes,false).unwrap().doc;
        assert_eq!(reopened.active_layer().metadata[effect::STACK],d.active_layer().metadata[effect::STACK]);
    }
    let grid=fx::liquify::Grid::blank(d.dimensions(),false).unwrap();
    let mesh=Step::new(Op::Liquify(Arc::new(fx::liquify::Liquify::new(grid))),None);
    let pins=Step::new(Op::Gallery(Arc::new(Gallery::new(Mode::Iris,d.dimensions()))),None);
    Stack{base:Tiles::default(),steps:vec![mesh,pins],editing:false}.store(&mut d,1).unwrap();
    let (raw,bytes)=save(&d);
    assert_eq!(raw["layers"][0]["filters"][0]["id"],"liquify");
    assert_eq!(raw["layers"][0]["filters"][1]["id"],"blurGallery");
    let loaded=open(&bytes,false).unwrap().doc;
    assert_eq!(loaded.active_layer().metadata[effect::STACK],d.active_layer().metadata[effect::STACK]);
    let mut records:Value=serde_json::from_str(&d.active_layer().metadata[effect::STACK]).unwrap();
    records[0]["op"]["Liquify"]["packed"]=json!("AAAAAAAAAAAA");
    d.active_mut().metadata.insert(effect::STACK.into(),records.to_string().into());
    assert!(export::plan(&d,LIMIT,&Context::standalone()).is_err());
}

#[test]
fn unverifiable_stack_changes_never_publish_an_incomplete_file(){
    let temp=tempdir().unwrap();
    let path=temp.path().join("unavailable.mds");
    let ctx=Context::standalone();
    for n in 0..7{
        let mut d=native();
        match n{
            0=>{fx::edit_source(&mut d).unwrap();}
            1=>{d.planes.remove(&effect::source_key(1));}
            2=>{d.planes.insert(effect::depth_key(1,5),Tiles::default());}
            3=>{d.planes.remove(&effect::depth_key(1,1));}
            _=>{
                let mut v:Value=serde_json::from_str(&d.active_layer().metadata[effect::STACK]).unwrap();
                match n{
                    4=>v[0]["future"]=json!(33),
                    5=>v[1]["op"]["Gallery"]["lens"]["name"]=json!("a".repeat(145)),
                    _=>v[1]["op"]["Gallery"]["seed"]=json!(1_000_000_001),
                }
                d.active_mut().metadata.insert(effect::STACK.into(),v.to_string().into());
            }
        }
        let err=write(&path,&d,&png(),&ctx).unwrap_err();
        assert!(err.contains("MDS 2"),"case {n}: {err}");
        assert!(!path.exists());
        let saved=mousedraw_mds::encode(&d,8,&ctx).unwrap();
        let recovered=mousedraw_mds::decode_with_limit(&saved,LIMIT,&ctx).unwrap();
        assert_eq!(recovered.active_layer().metadata,d.active_layer().metadata);
    }
}
