use super::*;
use mousedraw_canvas::{Depth,Editor,Layer};
use std::io::Cursor;
use image::{ImageFormat,DynamicImage,RgbImage};

const CAP:usize=32<<20;
const RECT:Area=[1,2,4,3];
fn document()->Document{
    let mut doc=Document::new(20,19,Depth::Sixteen).unwrap();
    doc.paper=None;
    doc.active_mut().pixels.row_mut(0,0,20)[0]=[1,42,259,537];
    doc
}
fn image_bytes(format:ImageFormat,value:u8)->Bytes{
    let image=RgbImage::from_pixel(4,3,image::Rgb([value,8,39]));
    let mut cursor=Cursor::new(vec![]);
    DynamicImage::ImageRgb8(image).write_to(&mut cursor,format).unwrap();
    cursor.into_inner().into()
}
fn png(n:u8)->Bytes{image_bytes(ImageFormat::Png,n)}
fn root(d:&Document)->Value{serde_json::from_str(&d.metadata[ROOT]).unwrap()}
fn replace(d:&mut Document,v:Value){d.metadata.insert(ROOT.into(),v.to_string().into());}
fn photo(n:u8)->Candidate{
    let mut c=Candidate::new(png(n),RECT);
    c.id=format!("c-{n}");
    c.created_at="2024-03-09T12:00:00Z".into();
    c.params=json!({"seed":4294967295u32,"steps":18,"scale":6.5,"prompt":"山林","model":"demo"});
    c.extra=json!({"custom":{"v":42},"rect":{"future":"yes"}});
    c
}
fn drawing()->Project{
    let mut project=Project::default();
    let mut ordinary=Frame::new(RECT);
    ordinary.id="drawing".into();ordinary.name="眼睛".into();
    ordinary.locked=true;ordinary.seed="00042".into();ordinary.seed_mode="fixed".into();
    ordinary.extra=json!({"paletteId":"green"});
    project.boxes.push(ordinary);
    let mut board=Board::new([64,32]);
    board.source=Some(png(65));
    board.source_size=Some([4,3]);
    board.settings=json!({"defaultStrength":0.42,"globalPrompt":"河流","custom":{"rank":7}});
    board.extra=json!({"future":{"tools":[2,5,9]}});
    let mut row=Frame::new([9,3,8,9]);
    row.id="workspace".into();
    row.extra=json!({"seamFix":true,"generationLayers":["rust-1"],"resultOpacity":0.75});
    row.push(photo(72)).unwrap();
    row.push(photo(99)).unwrap();
    board.boxes.push(row);
    project.board=Some(board);
    project
}

#[test]
fn two_domains_keep_their_own_geometry_selection_and_unknown_metadata(){
    let ctx=Context::standalone();
    let mut d=document();
    replace(&mut d,json!({"extra":{"unrelated":{"url":"#local"}},"extension":true}));
    let original=d.clone();
    let p=drawing();
    p.write(&mut d).unwrap();
    assert_eq!(d.assets.len(),3);
    assert_eq!(root(&d)["extra"]["unrelated"]["url"],"#local");
    let before=d.clone();
    let mut p2=Project::read_with_limit(&d,CAP,&ctx).unwrap();
    assert_eq!(p2.boxes,p.boxes);
    assert_eq!(p2.board,p.board);
    let row=&mut p2.board.as_mut().unwrap().boxes[0];
    assert_eq!(row.current().unwrap().id,"c-99");
    assert!(row.select(Some("other-frame")).is_err());
    row.select(Some("c-72")).unwrap();
    p2.write_with_limit(&mut d,CAP,&ctx).unwrap();
    assert_eq!(root(&d)["extra"]["nai"]["boxes"][0]["selectedResultId"],"c-72");
    assert!(Arc::ptr_eq(&before.metadata[PARTS],&d.metadata[PARTS]));
    for (key,data) in &before.assets{assert!(Arc::ptr_eq(data,&d.assets[key]));}
    let encoded=mousedraw_mds::encode_embedded(&d,CAP,&ctx).unwrap();
    let reopened=mousedraw_mds::decode_with_limit(&encoded,CAP,&ctx).unwrap();
    let recovered=Project::read(&reopened).unwrap();
    assert_eq!(recovered.board,p2.board);
    assert_eq!(recovered.boxes,p2.boxes);
    assert_eq!(reopened.active_layer().pixels.pixel(0,0),original.active_layer().pixels.pixel(0,0));
    p2.board.as_mut().unwrap().boxes[0].select(None).unwrap();
    p2.write(&mut d).unwrap();
    let board=Project::read(&d).unwrap().board.unwrap();
    assert!(board.boxes[0].current().is_none());
    assert_eq!(board.boxes[0].remembered().unwrap().id,"c-72");
}

#[test]
fn removes_only_released_images_and_reuses_vacant_slots(){
    let mut d=document();
    let mut p=drawing();
    p.write(&mut d).unwrap();
    let before=d.clone();
    p.board.as_mut().unwrap().boxes[0].candidates.remove(0);
    p.write(&mut d).unwrap();
    assert!(d.assets["mds1.asset.1"].is_empty());
    assert!(!before.assets["mds1.asset.1"].is_empty());
    assert!(Arc::ptr_eq(&d.assets["mds1.asset.2"],&before.assets["mds1.asset.2"]));
    let ctx=Context::standalone();
    let bytes=mousedraw_mds::encode_embedded(&d,CAP,&ctx).unwrap();
    let mut d=mousedraw_mds::decode_with_limit(&bytes,CAP,&ctx).unwrap();
    let mut p=Project::read(&d).unwrap();
    p.board.as_mut().unwrap().boxes[0].push(photo(11)).unwrap();
    p.write(&mut d).unwrap();
    assert_eq!(d.assets.len(),3);
    let dir=root(&d);
    let list=&dir["extra"]["nai"]["boxes"][0]["candidates"];
    assert_eq!(list[0]["data"],2);
    assert_eq!(list[1]["data"],1);
    p.board=None;
    p.write(&mut d).unwrap();
    assert!(d.assets.is_empty()&&!d.metadata.contains_key(PARTS));
    assert_eq!(Project::read(&d).unwrap().boxes.len(),1);
}

#[test]
fn all_independent_mask_and_link_fields_reuse_one_picture_without_changing_its_pixels(){
    let mut d=document();
    let mut p=drawing();
    let data=png(51);
    let b=p.board.as_mut().unwrap();
    b.matte=Some(data.clone());
    let frame=&mut b.boxes[0];
    let mut m=Mask::new(data.clone(),RECT);
    m.extra=json!({"stretch":true,"rect":{"unknown":12}});
    frame.mask=Some(m.clone());frame.display_mask=Some(m.clone());
    frame.lock_area=Some(m.clone());frame.lock_image=Some(m.clone());
    let mut link=Link::new("rust-1".into(),[20,19],RECT,data.clone());
    link.paint=Some(m);link.refresh_on_unlock=true;
    link.extra=json!({"size":{"future":7}});
    frame.link=Some(link);
    p.write(&mut d).unwrap();
    assert_eq!(d.assets.len(),4);
    let back=Project::read(&d).unwrap();
    assert_eq!(back.board,p.board);
    let before=d.clone();
    p.board.as_mut().unwrap().boxes[0].link.as_mut().unwrap().area[2]=2;
    assert!(p.write(&mut d).is_err());
    assert_eq!(before.metadata,d.metadata);
    assert_eq!(before.assets,d.assets);
    p.board.as_mut().unwrap().boxes[0].link=None;
    p.board.as_mut().unwrap().boxes[0].lock_image=None;
    assert!(p.write(&mut d).is_err());
    assert_eq!(before.metadata,d.metadata);
}

#[test]
fn stale_snapshots_asset_swaps_and_identical_but_independent_documents_are_rejected(){
    let mut a=document();let mut b=document();
    let mut p=Project::read(&a).unwrap();
    p.boxes.push(Frame::new(RECT));
    assert!(p.write(&mut b).is_err());
    let mut p=drawing();
    p.write(&mut a).unwrap();
    let mut stale=p.clone();
    p.boxes[0].locked=false;
    p.write(&mut a).unwrap();
    let before=a.clone();
    stale.boxes[0].name="过时".into();
    assert!(stale.write(&mut a).is_err());
    assert_eq!(a.metadata,before.metadata);
    b=before.clone();
    b.assets.insert("mds1.asset.1".into(),png(100));
    assert!(p.write(&mut b).is_err());
    assert!(Project::default().write(&mut a).is_err());
    assert_eq!(a.metadata,before.metadata);
}

#[test]
fn candidate_layers_are_scoped_and_the_entire_choice_can_be_undone(){
    let mut d=document();
    for i in 2..=5{d.layers.push(Layer::empty(i,"结果"));}
    d.layers[0].metadata.insert(ROW.into(),r#"{"future":44}"#.into());
    for i in [1,2]{note(d.layer_mut(i).unwrap(),Some("box")).unwrap();}
    note(d.layer_mut(3).unwrap(),None).unwrap();
    note(d.layer_mut(4).unwrap(),Some("other")).unwrap();
    note_fit(d.layer_mut(5).unwrap(),"box").unwrap();
    assert_eq!(candidates(&d,"box"),[1,2]);
    assert!(select(&mut d,"box",4).is_err());
    assert!(d.layers.iter().all(|l|l.visible));
    let mut editor=Editor::new(d);
    editor.edit("切换候选",|doc|select(doc,"box",2)).unwrap();
    assert_eq!(editor.doc().active,2);
    assert!(!editor.doc().layers[0].visible);
    assert!(editor.doc().layers[1..].iter().all(|l|l.visible));
    let row:Value=serde_json::from_str(&editor.doc().layers[0].metadata[ROW]).unwrap();
    assert_eq!(row["future"],44);
    assert!(editor.undo());
    assert_eq!(editor.doc().active,1);
    assert!(editor.doc().layers[0].visible);
}

#[test]
fn serialized_fields_do_not_include_credentials_paths_or_automatic_actions(){
    let mut d=document();let mut p=drawing();
    p.boxes[0].negative="Bearer synthetic-private-value".into();
    let b=p.board.as_mut().unwrap();
    b.settings["future"]=json!([{"aPi_kEY":"secret","safe":51},{"autoUpload":true}]);
    b.extra["links"]=json!({"directory":"dir","target":"https://example.invalid/input"});
    b.boxes[0].candidates[0].params["headers"]=json!({"session":"sample"});
    p.write(&mut d).unwrap();
    let raw=&d.metadata[ROOT];
    for pattern in ["Bearer","aPi_kEY","autoUpload","example.invalid","session","directory"]{
        assert!(!raw.contains(pattern),"{pattern}");
    }
    let v=root(&d);
    assert_eq!(v["extra"]["nai"]["settings"]["future"][0]["safe"],51);
    assert_eq!(v["extra"]["nai"]["boxes"][0]["candidates"][0]["params"]["seed"],u32::MAX);
    let mut injected=root(&d);
    injected["extra"]["nai"]["settings"]["other"]=json!({"access_token":"sample","grid":6});
    replace(&mut d,injected);
    let notes=sanitize(&mut d).unwrap();
    assert!(notes.iter().any(|n|n==PRIVATE));
    assert!(!d.metadata[ROOT].contains("access_token"));
    let before=d.clone();
    assert!(sanitize(&mut d).unwrap().is_empty());
    assert!(Arc::ptr_eq(&before.metadata[ROOT],&d.metadata[ROOT]));
}

#[test]
fn oversized_candidates_bad_links_and_low_memory_leave_the_original_in_place(){
    let ctx=Context::standalone();
    let mut d=document();let mut p=drawing();
    p.write(&mut d).unwrap();
    let before=d.clone();
    assert!(Project::read_with_limit(&d,12,&ctx).is_err());
    p.boxes[0].area=[i32::MAX,0,8,8];
    assert!(p.write(&mut d).is_err());
    p.boxes[0].area=RECT;
    assert!(p.write_with_limit(&mut d,12,&ctx).is_err());
    let a=p.board.as_ref().unwrap().boxes[0].candidates[0].clone();
    p.board.as_mut().unwrap().boxes[0].candidates=vec![a;129];
    assert!(p.write(&mut d).is_err());
    assert_eq!(d.assets,before.assets);
    assert_eq!(d.metadata,before.metadata);
    let mut v=root(&d);
    v["extra"]["nai"]["boxes"][0]["candidates"][0]["data"]=json!(1555);
    replace(&mut d,v);
    assert!(Project::read(&d).is_err());
    let mut v=root(&before);
    v["referenceBoard"]=json!({"photos":[{"data":0,"thumb":1}]});
    replace(&mut d,v);
    assert!(Project::read(&d).is_err());
}

#[test]
fn static_envelopes_strip_optional_text_and_fail_closed_on_corrupt_or_animated_images(){
    for (format,mime) in [(ImageFormat::WebP,"image/webp"),(ImageFormat::Gif,"image/gif"),
        (ImageFormat::Jpeg,"image/jpeg"),(ImageFormat::Bmp,"image/bmp"),(ImageFormat::Png,"image/png")]{
        let data=image_bytes(format,4);
        let info=image_info(&data).unwrap();
        assert_eq!(info.size,[4,3]);
        assert_eq!(info.mime,mime);
        assert!(image_info(&data[..data.len()-1]).is_err());
    }
    let mut data=png(55).to_vec();
    let mut chunk=b"\0\0\0\x05tEXta\0xyz".to_vec();
    chunk.extend_from_slice(&crc32fast::hash(&chunk[4..]).to_be_bytes());
    data.splice(33..33,chunk);
    let mut p=drawing();let mut d=document();
    p.board.as_mut().unwrap().source=Some(data.clone().into());
    p.write(&mut d).unwrap();
    let sanitized=&d.assets["mds1.asset.0"];
    assert!(!sanitized.windows(4).any(|v|v==b"tEXt"));
    assert_eq!(image_info(sanitized).unwrap().size,[4,3]);
    data[43]^=1;
    assert!(image_info(&data).is_err());
    let mut animated=png(12).to_vec();
    let mut tag=b"\0\0\0\x08acTL\0\0\0\x02\0\0\0\x01".to_vec();
    tag.extend_from_slice(&crc32fast::hash(&tag[4..]).to_be_bytes());
    animated.splice(33..33,tag);
    assert!(image_info(&animated).is_err());
}

#[test]
fn old_selection_fallback_stays_within_the_same_box_and_fraction_tracks_movement(){
    let mut d=document();
    drawing().write(&mut d).unwrap();
    let mut v=root(&d);
    let frame=&mut v["extra"]["nai"]["boxes"][0];
    frame["selectedResultId"]=json!("missing");
    frame["fraction"]=json!({"x":0.0,"y":0.0,"width":0.1,"height":0.2,"custom":6});
    frame["own"]=json!(true);
    frame["strengthOwn"]=json!(false);
    replace(&mut d,v);
    let mut p=Project::read(&d).unwrap();
    assert!(!p.warnings.is_empty());
    let frame=&mut p.board.as_mut().unwrap().boxes[0];
    assert_eq!(frame.current().unwrap().id,"c-99");
    assert_eq!(frame.extra["noiseOwn"],true);
    frame.area=[8,4,32,16];
    p.write(&mut d).unwrap();
    let root=root(&d);
    let f=&root["extra"]["nai"]["boxes"][0]["fraction"];
    assert_eq!(f["x"],0.125);assert_eq!(f["width"],0.5);
    assert_eq!(f["custom"],6);
}

#[test]
fn recovery_of_a_missing_middle_asset_keeps_healthy_siblings_in_their_slots(){
    let ctx=Context::standalone();
    let mut d=document();
    let mut p=drawing();
    p.board.as_mut().unwrap().boxes[0].mask=Some(Mask::new(png(28),RECT));
    p.write(&mut d).unwrap();
    let mut raw=root(&d);
    raw["extra"]["slices"]=json!([{"url":"#keep"}]);
    let board=&mut raw["extra"]["nai"];
    board["settings"]["password"]=json!("private");
    board["settings"]["rows"]=json!(-1);
    let frame=&mut board["boxes"][0];
    frame["candidates"][1]["params"]["headers"]=json!({"a":7});
    frame["candidates"][1]["params"]["steps"]=json!(60);
    let missing=frame["candidates"][0]["data"].as_u64().unwrap();
    let good=frame["candidates"][1]["data"].as_u64().unwrap();
    frame["selectedResultId"]=json!("c-72");
    replace(&mut d,raw);
    d.assets.remove(&format!("mds1.asset.{missing}"));
    let before=d.clone();
    assert!(sanitize(&mut d).is_err());
    let notes=repair_with_limit(&mut d,CAP,&ctx).unwrap();
    assert!(notes.iter().any(|s|s==PRIVATE));
    assert_eq!(root(&d)["extra"]["slices"][0]["url"],"#keep");
    assert!(d.assets[&format!("mds1.asset.{missing}")].is_empty());
    let key=format!("mds1.asset.{good}");
    assert!(Arc::ptr_eq(&d.assets[&key],&before.assets[&key]));
    let back=Project::read(&d).unwrap();
    assert_eq!(back.boxes,p.boxes);
    let b=back.board.unwrap();
    assert_eq!(b.settings,p.board.as_ref().unwrap().settings);
    assert_eq!(b.boxes[0].mask,p.board.as_ref().unwrap().boxes[0].mask);
    assert_eq!(b.boxes[0].candidates.len(),1);
    let c=b.boxes[0].current().unwrap();
    assert_eq!(c.id,"c-99");
    assert_eq!(c.params["steps"],60);
    assert!(c.params.get("headers").is_none());
    assert!(repair_with_limit(&mut d,CAP,&ctx).unwrap().is_empty());
}

#[test]
fn recovery_never_inherits_images_that_belong_to_other_tools(){
    let mut d=document();
    let ctx=Context::standalone();
    let mut p=drawing();
    p.board.as_mut().unwrap().boxes.push(Frame::new([0,0,1,1]));
    p.write(&mut d).unwrap();
    let mut v=root(&d);
    v["referenceBoard"]=json!({"photos":[{"data":1,"thumb":1}]});
    let mut bad=png(12).to_vec();bad[22]^=1;
    d.assets.insert("mds1.asset.0".into(),bad.into());
    v["extra"]["nai"]["boxes"][0]["lockArea"]=json!({"data":2,"rect":{"x":0,"y":0,"w":1,"h":1}});
    v["extra"]["nai"]["boxes"][1]["x"]=json!(-4);
    replace(&mut d,v);
    let before=d.clone();
    assert!(repair_with_limit(&mut d,10,&ctx).is_err());
    assert_eq!(d.metadata,before.metadata);
    assert_eq!(d.assets,before.assets);
    assert!(!repair_with_limit(&mut d,CAP,&ctx).unwrap().is_empty());
    assert!(Arc::ptr_eq(&before.assets["mds1.asset.1"],&d.assets["mds1.asset.1"]));
    assert_eq!(root(&d)["referenceBoard"],root(&before)["referenceBoard"]);
    assert!(d.assets["mds1.asset.0"].is_empty());
    let b=Project::read(&d).unwrap().board.unwrap();
    assert!(b.source.is_none());
    assert_eq!(b.boxes.len(),1);
    assert_eq!(b.boxes[0].candidates,vec![photo(99)]);
    assert!(b.boxes[0].lock_area.is_none());
}

#[test]
fn recovery_preserves_the_other_directory_and_refuses_unreadable_outer_json(){
    let mut d=document();
    drawing().write(&mut d).unwrap();
    let mut raw=root(&d);
    raw["extra"]["boxes"]=json!("broken");
    replace(&mut d,raw);
    let ctx=Context::standalone();
    repair_with_limit(&mut d,CAP,&ctx).unwrap();
    let p=Project::read(&d).unwrap();
    assert!(p.boxes.is_empty());
    assert_eq!(p.board,drawing().board);
    d.metadata.insert(ROOT.into(),r#"{"extra":{"nai":"#.into());
    let before=d.clone();
    assert!(repair_with_limit(&mut d,CAP,&ctx).is_err());
    assert_eq!(before.metadata,d.metadata);
    assert_eq!(before.assets,d.assets);
}
