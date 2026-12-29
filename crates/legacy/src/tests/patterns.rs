use super::*;
use mousedraw_fill::{self as fill,Spec,Swatch,Work,archive};

fn add_pattern(doc:&mut Document,low:u16,ctx:&Context){
    let mut tile=Tiles::default();
    tile.row_mut(0,0,2).copy_from_slice(&[[823,65317,low,0],[5023,311,63512,30000]]);
    let mut spec=Spec::swatch(Swatch::new("Pattern".into(),[2,1]));
    fill::embed(doc,&mut spec,&tile,&mut Work::new(ctx,8<<20)).unwrap();
    fill::save(doc.active_mut(),&spec).unwrap();
}
fn source(doc:&Document,ctx:&Context)->Tiles{
    let spec=fill::open(doc.active_layer()).unwrap();
    fill::pattern_tile(doc,&spec,&mut Work::new(ctx,8<<20)).unwrap().unwrap()
}

#[test]
fn new_pattern_export_and_deletion_keep_low_bits_and_shared_sources(){
    let ctx=Context::standalone();
    let tmp=tempdir().unwrap();
    for depth in [Depth::Eight,Depth::Sixteen]{
        let mut d=Document::new(11,8,depth).unwrap();
        d.paper=None;
        add_pattern(&mut d,1,&ctx);
        add_pattern(&mut d,2,&ctx);
        let mut copy=d.active_layer().clone();
        copy.id=2;
        d.layers.push(copy);
        assert_eq!(d.assets.len(),2);
        let path=tmp.path().join(format!("new-{depth:?}.mds"));
        write(&path,&d,&[],&ctx).unwrap();
        assert_eq!(d.assets.len(),2);
        assert!(d.metadata.get(manifest::ROOT).is_none());
        let mut got=load(&path);
        assert_eq!(got.assets.len(),1);
        assert_eq!(got.assets[&assets::key(0)],d.assets[&assets::key(1)]);
        assert_eq!(archive::index(&got).unwrap().len(),1);
        for id in [1,2]{
            got.active=id;
            assert_eq!(source(&got,&ctx).pixel(0,0),[823,65317,2,0]);
        }
        let bytes=mousedraw_mds::encode(&got,9,&ctx).unwrap();
        let mut data=mousedraw_mds::decode(&bytes,&ctx).unwrap();
        for layer in &mut data.layers{fill::detach(layer).unwrap();}
        let clean=tmp.path().join(format!("clean-{depth:?}.mds"));
        write(&clean,&data,&[],&ctx).unwrap();
        assert!(load(&clean).assets.is_empty());
        assert_eq!(data.assets.len(),1);
    }
}
#[test]
fn mixed_attachment_indices_are_rewritten_in_the_copy_only(){
    let ctx=Context::standalone();
    let mut d=Document::new(1,1,Depth::Sixteen).unwrap();
    d.paper=None;
    add_pattern(&mut d,112,&ctx);
    let mut parts:Vec<Vec<usize>>=serde_json::from_str(&d.metadata[assets::PARTS]).unwrap();
    let image=png();
    d.assets.insert(assets::key(1),image.clone().into());
    parts.push(vec![image.len()]);
    d.metadata.insert(assets::PARTS.into(),json!(parts).to_string().into());
    d.metadata.insert(manifest::ROOT.into(),json!({
        "referenceBoard":{"photos":[{"data":1,"thumb":1}]},
        "extra":{"artboards":[{"id":"A","x":0,"y":0,"w":1,"h":1,"future":"untouched"}]}
    }).to_string().into());
    add_pattern(&mut d,609,&ctx);
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("mixed.mds");
    write(&path,&d,&[],&ctx).unwrap();
    let got=load(&path);
    assert_eq!(got.assets.len(),2);
    assert_eq!(got.assets[&assets::key(0)].as_ref(),image);
    assert_eq!(source(&got,&ctx).pixel(0,0),[823,65317,609,0]);
    let root=|doc:&Document|serde_json::from_str::<Value>(&doc.metadata[manifest::ROOT]).unwrap();
    assert_eq!(root(&d)["referenceBoard"]["photos"][0]["thumb"],1);
    assert_eq!(root(&got)["referenceBoard"]["photos"][0]["thumb"],0);
    assert_eq!(root(&got)["extra"]["artboards"][0]["future"],"untouched");
}
#[test]
fn untracked_or_damaged_objects_are_never_silently_removed(){
    let ctx=Context::standalone();
    let mut d=Document::new(1,1,Depth::Sixteen).unwrap();
    add_pattern(&mut d,1,&ctx);
    fill::detach(d.active_mut()).unwrap();
    let mut unknown=d.clone();
    unknown.metadata.remove(archive::INDEX);
    let mut corrupt=d.clone();
    let mut bytes=corrupt.assets[&assets::key(0)].to_vec();
    *bytes.last_mut().unwrap()^=1;
    corrupt.assets.insert(assets::key(0),bytes.into());
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("retained.mds");
    for doc in [unknown,corrupt]{
        assert!(write(&path,&doc,&[],&ctx).is_err());
        assert!(!path.exists());
    }
}
#[test]
fn legacy_pattern_data_needs_an_intact_zlib_checksum_even_after_container_verification(){
    // Independent one-pixel zlib stored block with RGBA8 = [1,2,3,4].
    let mut bytes=vec![0x78,1,1,4,0,251,255,1,2,3,4,0,24,0,11];
    let mut root=base();
    root["layers"][0]["gradient"]=json!({"fill":{"kind":"pattern","tile":{
        "version":1,"width":1,"height":1,"attachment":0,"name":"A","id":"small"
    }}});
    root["assets"]=json!([{"size":bytes.len(),"parts":[1]}]);
    let make=|data:Vec<u8>|fixture(root.clone(),&[&[0]],&[vec![0,17,16,15,255],data],&[]);
    let loaded=open(&make(bytes.clone()),false).unwrap().doc;
    assert_eq!(archive::index(&loaded).unwrap()[&0].depth,8);
    *bytes.last_mut().unwrap()^=1;
    let broken=make(bytes);
    assert!(open(&broken,false).is_err());
    let repaired=open(&broken,true).unwrap();
    assert!(repaired.doc.assets.is_empty());
    assert!(!repaired.doc.metadata.contains_key(archive::INDEX));
    assert_eq!(repaired.doc.active_layer().pixels.pixel(0,0),rgba16([17,16,15,255]));
    assert!(repaired.warnings.iter().any(|v|v.contains("附件")));
}
#[test]
fn work_cap_counts_expanded_tiles_even_for_small_payloads(){
    let shape=archive::Size{width:16384,height:1024,depth:16};
    let kinds=[assets::Kind::Pattern(shape);2];
    assert!(assets::check_work(&kinds,15<<20).is_err());
    assets::check_work(&kinds,16<<20).unwrap();
}
