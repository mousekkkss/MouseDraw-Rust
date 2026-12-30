use super::*;
use crate::originals as recover;
use std::sync::Arc;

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
