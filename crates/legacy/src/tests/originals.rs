use super::*;
use crate::originals as recover;
use std::sync::Arc;

#[test]
fn independent_mds1_grids_become_shared_native_spans_without_copying_a_whole_plane(){
    use mousedraw_canvas::history::comps::{EDGE_PREFIX,strips};
    let ctx=Context::standalone();
    let meta=json!({
        "width":1,"height":1,"dpi":72,"depth":16,"active":"one",
        "layers":[{"id":"one","name":"Layer","image":0,"mask":1,"future":33}],
        "margins":{
            "0":[{"x":-1,"y":-1,"w":258,"h":1,"attachment":0}],
            "1":[{"x":1,"y":0,"w":1,"h":1,"attachment":1}]},
        "assets":[{"size":20,"parts":[4,5,6,7]},{"size":10,"parts":[8,9]}]
    });
    let bytes=fixture(meta,&[&[0],&[1],&[2],&[3]],&[
        vec![0,1,2,3,255],vec![0,0,0,0,232],vec![0,4,5,6,255],vec![0,0,0,0,229],
        vec![0,18,52,86,0],vec![0,86,18,52,0],vec![0,9,10,11,0],vec![0,41,42,43,0],
        vec![0,0,0,0,177],vec![0,0,0,0,117],
    ],&[]);
    let src=from_bytes(&bytes,LIMIT,&ctx).unwrap().doc;
    let mut editor=mousedraw_canvas::Editor::new(src.clone());
    let peer=editor.duplicate_layers(&[src.active]).unwrap()[0];
    let mut d=editor.snapshot().1;
    let n=recover::Margins::prepare_edges(&mut d,LIMIT,&ctx,|_|Ok([true;2])).unwrap();
    assert!(n>258*8&&n<64<<10);
    assert_eq!(d.assets.len(),src.assets.len()+2);
    for (name,data) in &src.assets{assert!(Arc::ptr_eq(&d.assets[name],data));}
    for (role,count) in [("pixels",258),("mask",1)]{
        let name=format!("{EDGE_PREFIX}{role}");
        let first=&d.layer(src.active).unwrap().metadata[&name];
        assert_eq!(first,&d.layer(peer).unwrap().metadata[&name]);
        let digest:String=serde_json::from_str(first).unwrap();
        let mut restored=Vec::new();
        strips::visit(&d.assets[&format!("{EDGE_PREFIX}{digest}")],[1,1],|span|{
            for i in 0..span.width(){restored.push((span.x+i as i32,span.y,span.color(i).unwrap()));}
            Ok(())
        }).unwrap();
        assert_eq!(restored.len(),count);
        if role=="pixels"{
            assert_eq!(restored[0],(-1,-1,[0x1209,0x340a,0x560b,0]));
            assert_eq!(restored[255],(254,-1,restored[0].2));
            assert_eq!(restored[256],(255,-1,[0x5629,0x122a,0x342b,0]));
        }else{assert_eq!(restored[0],(1,0,[0,0,0,0xb175]));}
    }
    assert_eq!(recover::Margins::prepare_edges(&mut d,LIMIT,&ctx,|_|Ok([true;2])).unwrap(),0);
    assert_eq!(d.assets.len(),src.assets.len()+2);
}

#[test]
fn a_margin_number_cannot_cross_between_images_masks_and_extra_planes(){
    let ctx=Context::standalone();
    let meta=json!({"width":2,"height":1,"dpi":72,"active":"one",
        "layers":[{"id":"one","name":"Example","image":0}],
        "margins":{"0":[{"x":-1,"y":0,"w":1,"h":1,"attachment":0}]},
        "assets":[{"size":5,"parts":[1]}]});
    let bytes=fixture(meta,&[&[0]],&[vec![0;5],vec![0,7,8,9,10]],&[]);
    let d=from_bytes(&bytes,LIMIT,&ctx).unwrap().doc;
    for case in 0..3{
        let mut bad=d.clone();
        match case{
            0=>{bad.planes.insert(manifest::plane_key(0),Tiles::default());}
            1=>{
                let mut other=Layer::empty(bad.next_id(),"Other");
                other.mask=Some(Tiles::default());
                other.metadata.insert(manifest::ROW.into(),json!({"mask":0}).to_string().into());
                bad.layers.push(other);
            }
            _=>{
                let mut root:Value=serde_json::from_str(&bad.metadata[manifest::ROOT]).unwrap();
                let record=root["margins"]["0"].take();
                root["margins"]=json!({"18446744073709551615":record});
                bad.metadata.insert(manifest::ROOT.into(),root.to_string().into());
            }
        }
        let before=bad.clone();
        assert!(recover::Margins::prepare_edges(&mut bad,LIMIT,&ctx,|_|Ok([true,false])).is_err());
        assert_eq!(bad.metadata,before.metadata);
        assert_eq!(bad.active_layer().metadata,before.active_layer().metadata);
        assert_eq!(bad.assets,before.assets);
    }
}

#[test]
fn a_cached_source_restores_each_high_and_low_margin_grid_before_repositioning(){
    let ctx=Context::standalone();
    let base=json!({
        "width":1,"height":1,"dpi":72,"depth":16,"active":"one",
        "layers":[{"id":"one","name":"Example","image":0,"smart":{"source":1,"matrix":[1,0,0,1,2,1]}}],
        "margins":{"1":[{"x":-1,"y":-1,"w":258,"h":1,"attachment":0}]},
        "assets":[{"size":20,"parts":[3,4,5,6]}]
    });
    let data=fixture(base,&[&[0],&[1],&[0],&[2]],&[
        vec![0,0,0,0,0],vec![0,1,2,3,255],vec![0,4,5,6,255],
        vec![0,18,52,86,0],vec![0,86,18,52,0],
        vec![0,9,10,11,0],vec![0,41,42,43,0],
    ],&[]);
    let doc=from_bytes(&data,LIMIT,&ctx).unwrap().doc;
    let cached=recover::expand_plane(&doc,1,LIMIT,&ctx).unwrap();
    assert_eq!(cached.size,[258,2]);
    assert_eq!(cached.origin,[-1,-1]);
    assert_eq!(cached.pixels.pixel(1,1),[0x104,0x205,0x306,65535]);
    assert_eq!(cached.pixels.pixel(0,1),[0;4]);
    assert_eq!(cached.pixels.pixel(255,0),[0x1209,0x340a,0x560b,0]);
    assert_eq!(cached.pixels.pixel(256,0),[0x5629,0x122a,0x342b,0]);
    assert_eq!(cached.pixels.pixel(257,0),cached.pixels.pixel(256,0));
    assert!(recover::expand_plane(&doc,1,cached.retained,&ctx).is_err());
    let mut altered=doc.clone();
    altered.metadata.insert("mds1.parts".into(),"[[5,5,4,6]]".into());
    assert!(recover::expand_plane(&altered,1,LIMIT,&ctx).is_err());
    for (key,v) in [("width",json!(2)),("depth",json!(8)),
            ("referenceBoard",json!({"photos":[{"data":0}]})),
            ("margins",json!({"1":[{"x":0,"y":0,"w":258,"h":1,"attachment":0}]}))]{
        let mut copy=doc.clone();
        let mut root=serde_json::from_str::<Value>(&copy.metadata["mds1.root"]).unwrap();
        root[key]=v;
        copy.metadata.insert("mds1.root".into(),root.to_string().into());
        assert!(recover::expand_plane(&copy,1,LIMIT,&ctx).is_err());
    }
}

#[test]
fn a_far_legacy_margin_is_local_to_its_content_and_does_not_allocate_the_gap(){
    let ctx=Context::standalone();
    let root=json!({
        "width":1,"height":1,"dpi":72,"active":"one",
        "layers":[{"id":"one","name":"Example","image":0,"smart":{"source":1,"matrix":[1,0,0,1,0,0]}}],
        "margins":{"1":[{"x":70000,"y":8,"w":1,"h":1,"attachment":0}]},
        "assets":[{"size":5,"parts":[1]}]
    });
    let data=fixture(root,&[&[0],&[0]],&[vec![0;5],vec![0,7,8,9,10]],&[]);
    let mut doc=from_bytes(&data,LIMIT,&ctx).unwrap().doc;
    let cached=recover::expand_plane(&doc,1,LIMIT,&ctx).unwrap();
    assert_eq!(cached.origin,[70000,8]);
    assert_eq!(cached.size,[1,1]);
    assert_eq!(cached.pixels.pixel(0,0),rgba16([7,8,9,10]));
    doc.planes.get_mut("mds1.plane.1").unwrap().row_mut(0,0,1)[0]=[257,0,0,0];
    assert!(recover::expand_plane(&doc,1,LIMIT,&ctx).is_err());
}

fn child(mut meta:Value)->Vec<u8>{
    meta["depth"]=json!(16);
    meta["width"]=json!(257);
    fixture(meta,&[&[0,1],&[2,3]],&[
        vec![0,18,33,66,0],vec![0,17,34,88,119],vec![0,5,1,4,0],vec![0,1,3,5,7]
    ],&[])
}

fn bundle(data:&[u8])->Document{
    let mut root=base();
    let photo=png();
    root["assets"]=json!([
        {"size":data.len(),"parts":[1,2]},
        {"size":photo.len(),"parts":[3]}
    ]);
    root["cropSource"]=json!({"width":257,"height":1,"data":0,"offset":{"x":42,"y":0}});
    root["referenceBoard"]=json!({"photos":[
        {"data":1,"thumb":1,"name":"folder/景色.png"},
        {"data":1,"thumb":1,"name":"细节"}
    ]});
    let bytes=fixture(root,&[&[0]],&[
        vec![0,3,4,5,0],data[..112].to_vec(),data[112..].to_vec(),photo
    ],&[]);
    from_bytes(&bytes,LIMIT,&Context::standalone()).unwrap().doc
}

#[test]
fn recover_embedded_crop_and_full_references_after_native_checkpoint(){
    let ctx=Context::standalone();
    let before=child(base());
    let mut d=bundle(&before);
    assert!(recover::hint(&d).crop&&recover::hint(&d).board);
    d.active_mut().pixels.row_mut(0,0,1)[0]=[771,1028,1285,65535];
    let archive=mousedraw_mds::encode(&d,8,&ctx).unwrap();
    let reopened=mousedraw_mds::decode_with_limit(&archive,LIMIT,&ctx).unwrap();
    let choices=recover::list(&reopened,LIMIT,&ctx).unwrap();
    assert!(choices.crop);
    assert_eq!(choices.photos,["景色.png","细节"]);
    let (original,data)=recover::crop(&reopened,LIMIT,&ctx).unwrap();
    assert!(Arc::ptr_eq(&data,&reopened.assets["mds1.asset.0"]));
    assert_eq!(data.as_ref(),before);
    assert_eq!(original.depth,Depth::Sixteen);
    assert_eq!(original.dimensions(),[257,1]);
    assert_eq!(original.active_layer().pixels.pixel(0,0),[0x1205,0x2101,0x4204,0]);
    assert_eq!(original.active_layer().pixels.pixel(256,0),[0x1101,0x2203,0x5805,0x7707]);
    assert!(!recover::hint(&original).crop);
    for i in 0..2{
        let (name,photo)=recover::photo(&reopened,i,LIMIT,&ctx).unwrap();
        assert_eq!(name,choices.photos[i]);
        assert_eq!(photo.as_ref(),png());
        assert!(Arc::ptr_eq(&photo,&reopened.assets["mds1.asset.1"]));
    }
    assert!(recover::photo(&reopened,2,LIMIT,&ctx).is_err());
    assert_eq!(reopened.active_layer().pixels.pixel(0,0),[771,1028,1285,65535]);
}

#[test]
fn trusted_field_must_match_type_role_lengths_content_and_budget(){
    let ctx=Context::standalone();
    let before=child(base());
    let mut d=bundle(&before);
    assert!(recover::list(&d,128,&ctx).is_err());
    assert!(recover::crop(&d,128,&ctx).is_err());
    assert!(recover::photo(&d,0,128,&ctx).is_err());
    let mut root:Value=serde_json::from_str(&d.metadata[manifest::ROOT]).unwrap();
    root["cropSource"]["height"]=json!(7);
    d.metadata.insert(manifest::ROOT.into(),root.to_string().into());
    assert!(recover::crop(&d,LIMIT,&ctx).is_err());
    root["cropSource"]["height"]=json!(1);
    root["referenceBoard"]["photos"][0]["data"]=json!(0);
    d.metadata.insert(manifest::ROOT.into(),root.to_string().into());
    assert!(recover::crop(&d,LIMIT,&ctx).err().unwrap().contains("冲突"));
    assert!(recover::photo(&d,0,LIMIT,&ctx).is_err());
    let mut d=bundle(&before);
    d.active_mut().metadata.insert(manifest::ROW.into(),r#"{"smart":{"\u0061ttachment":1}}"#.into());
    assert!(recover::photo(&d,1,LIMIT,&ctx).unwrap_err().contains("冲突"));
    let mut d=bundle(&before);
    d.metadata.insert(assets::PARTS.into(),"[[2],[3]]".into());
    assert!(recover::crop(&d,LIMIT,&ctx).is_err());
    assert!(recover::photo(&d,1,LIMIT,&ctx).is_err());
    let mut d=bundle(&before);
    let mut broken=before;
    *broken.last_mut().unwrap()^=1;
    d.assets.insert("mds1.asset.0".into(),broken.into());
    assert!(recover::crop(&d,LIMIT,&ctx).is_err());
    assert!(recover::photo(&d,1,LIMIT,&ctx).is_ok());
    let mut bad=png();
    *bad.last_mut().unwrap()^=1;
    d.assets.insert("mds1.asset.1".into(),bad.into());
    assert!(recover::photo(&d,0,LIMIT,&ctx).is_err());
    assert_eq!(d.dimensions(),[1,1]);
}

#[test]
fn outer_originals_never_release_an_inner_project_requiring_sanitization(){
    let mut root=base();
    root["extra"]=json!({"boxes":[{"id":"zone","x":0,"y":0,"w":1,"h":1,
        "transport":{"token":"example","autoUpload":true}}]});
    let data=child(root);
    let ctx=Context::standalone();
    let inspected=from_bytes(&data,LIMIT,&ctx).unwrap();
    assert!(!inspected.warnings.is_empty());
    assert!(!inspected.doc.metadata[manifest::ROOT].contains("example"));
    let d=bundle(&data);
    assert!(recover::crop(&d,LIMIT,&ctx).is_err());
    assert_eq!(d.assets["mds1.asset.0"].as_ref(),data);
    assert!(recover::photo(&d,1,LIMIT,&ctx).is_ok());
}
