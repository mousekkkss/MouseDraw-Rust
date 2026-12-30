//! The only mutation in these fixtures is a byte inside a payload. All
//! directory lengths, roles, page indices and cover checks stay authentic.
use super::*;
use crate::originals as recover;
use mousedraw_canvas::vector_mask;
use mousedraw_paths::{Paths,Primitive,Kind,Point};

#[test]
fn one_failed_original_keeps_hidden_colour_channels_source_plane_and_other_photos(){
    let ctx=Context::standalone();
    let mut v=base();
    v["width"]=json!(2);
    let square=Primitive::new(Kind::Rect,Point::new(1.,0.),Point::new(2.,1.)).build("right").unwrap();
    v["layers"][0]["vectorMask"]=json!(Paths::single(square));
    v["layers"][0]["mask"]=json!(1);
    v["layers"][0]["smart"]=json!({
        "id":"same","attachment":0,"source":2,"format":"png",
        "matrix":[1,0,0,1,0,0],"sourceMap":[1,0,0,1,7,7]
    });
    v["channels"]=json!([{"id":"channel","name":"local","mask":3}]);
    v["extra"]=json!({"independent":{"value":123}});
    v["referenceBoard"]=json!({"photos":[{"name":"source","data":1,"thumb":1}]});
    let photo=png();
    let original=png_variant(31);
    v["assets"]=json!([{"size":original.len(),"parts":[4]},{"size":photo.len(),"parts":[5]}]);
    let mut bytes=fixture(v,&[&[0],&[1],&[2],&[3]],&[
        vec![0,27,16,9,255],vec![0,0,0,0,111],vec![0,2,18,44,0],vec![0,0,0,0,41],
        original,photo.clone(),
    ],&[]);
    open(&bytes,false).expect("intact object and reference attachments");
    let lost=u32_at(&bytes,8)+20;
    bytes[lost]^=1;
    assert!(open(&bytes,false).is_err());
    let repaired=open(&bytes,true).unwrap();
    assert!(repaired.warnings.iter().any(|s|s.contains("智能对象")));
    let mut d=repaired.doc;
    assert!(d.assets["mds1.asset.0"].is_empty());
    assert_eq!(d.assets["mds1.asset.1"].as_ref(),photo);
    let layer=d.active_layer();
    let row:Value=serde_json::from_str(&layer.metadata[manifest::ROW]).unwrap();
    assert!(row["smart"]["attachment"].is_null());
    assert!(row["smart"]["sourceMap"].is_null());
    assert_eq!(row["smart"]["source"],2);
    assert_eq!(d.planes["mds1.plane.2"].pixel(0,0),rgba16([2,18,44,0]));
    assert_eq!(d.planes["mds1.plane.3"].pixel(0,0)[3],41*257);
    complete_masks(&mut d,true,LIMIT,&ctx).unwrap();
    let check=|d:&Document|{
        let l=d.active_layer();
        assert_eq!(l.pixels.pixel(0,0),rgba16([27,16,9,255]));
        assert_eq!(vector_mask::weight(d,l,0,0),0);
        assert_eq!(vector_mask::weight(d,l,1,0),111*257);
        assert_eq!(recover::photo(d,0,LIMIT,&ctx).unwrap().1.as_ref(),photo);
        let root:Value=serde_json::from_str(&d.metadata[manifest::ROOT]).unwrap();
        assert_eq!(root["extra"]["independent"]["value"],123);
        assert_eq!(root["channels"][0]["name"],"local");
    };
    check(&d);
    let encoded=mousedraw_mds::encode_embedded(&d,LIMIT,&ctx).unwrap();
    let copy=mousedraw_mds::decode_with_limit(&encoded,LIMIT,&ctx).unwrap();
    check(&copy);
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("compatible.mds");
    write(&path,&copy,&[],&ctx).unwrap();
    let old=read_for_preview(&mut fs::File::open(path).unwrap(),LIMIT,&ctx).unwrap();
    check(&old);
}

#[test]
fn thumbnail_loss_keeps_the_full_image_and_removes_only_failed_occurrences(){
    let ctx=Context::standalone();
    let source=png();
    let mut v=base();
    v["referenceBoard"]=json!({"live":false,"index":1,"photos":[
        {"name":"bad-full","data":0,"thumb":1},
        {"name":"good","data":1,"thumb":0},
        {"name":"shared","data":1,"thumb":1}
    ]});
    let thumb=png_variant(34);
    v["assets"]=json!([{"size":thumb.len(),"parts":[1]},{"size":source.len(),"parts":[2]}]);
    let mut bytes=fixture(v,&[&[0]],&[vec![0,43,2,4,233],thumb,source.clone()],&[]);
    open(&bytes,false).expect("both image slots must be independently valid");
    let at=u32_at(&bytes,8)+5;
    bytes[at]^=1;
    let imported=open(&bytes,true).unwrap();
    assert!(imported.warnings.iter().any(|s|s.contains("缩略图")));
    let doc=imported.doc;
    let root:Value=serde_json::from_str(&doc.metadata[manifest::ROOT]).unwrap();
    assert_eq!(root["referenceBoard"]["index"],0);
    assert_ne!(doc.assets["mds1.asset.0"].as_ref(),source);
    assert_eq!(recover::list(&doc,LIMIT,&ctx).unwrap().photos,["good","shared"]);
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("survivors.mds");
    write(&path,&doc,&[],&ctx).unwrap();
    for d in [doc,load(&path)]{
        for i in 0..2{assert_eq!(recover::photo(&d,i,LIMIT,&ctx).unwrap().1.as_ref(),source);}
    }
}
