use super::*;
use mousedraw_fill as fill;
use serde_json::json;

const CAP:usize=48<<20;
fn sheet()->Document{
    let mut d=Document::new(21,15,Depth::Sixteen).unwrap();
    d.paper=None;
    d.active_mut().pixels.row_mut(5,6,21)[0]=[58403,617,657,55673];
    d
}
fn row(l:&Layer)->Value{serde_json::from_str(&l.metadata[effect::OLD_ROW]).unwrap()}
fn plane(n:u16)->Tiles{
    let mut t=Tiles::default();
    t.row_mut(2,4,21)[0]=[n,427,295,0];
    t.row_mut(5,6,21)[0]=[8000+n,112,296,617];
    t
}
fn reopen(d:&Document,ctx:&Context)->Document{
    let bytes=mds::encode_embedded_with_limit(d,CAP,CAP,ctx).unwrap();
    mds::decode_with_limit(&bytes,CAP,ctx).unwrap()
}
fn put(d:&mut Document,src:Document,ctx:&Context)->u64{
    let source=Source::from_document(src,"独立子稿",CAP,ctx).unwrap();
    place(d,source,Fit::Actual,false,CAP,ctx).unwrap()
}

#[test]
fn only_typed_sources_follow_a_layer_into_its_snapshot(){
    let mut d=sheet();
    for i in 1..=7{d.planes.insert(format!("mds1.plane.{i}"),plane(i));}
    d.assets.insert("psd.private".into(),vec![0,1,2].into());
    d.assets.insert("mds1.asset.0".into(),vec![3,4,5].into());
    d.assets.insert("psd.block.1.0.TySh".into(),vec![6,7,8].into());
    let l=d.active_mut();
    l.metadata.insert(effect::OLD_ROW.into(),json!({
        "filterBase":1,"filters":[{"mask":2,"depthMap":3,"depth":6}],
        "warpSelection":4,"smart":{"source":5,"matrix":[1,0,0,1,0,0]},
        "other":{"attachment":0,"source":7,"name":"psd.private"}
    }).to_string().into());
    l.metadata.insert("psd.unknown".into(),r#"["psd.private",{"attachment":0}]"#.into());
    l.metadata.insert("psd.tagged".into(),json!({
        "keys":["psd.block.1.0.TySh"],"hash":"a".repeat(64),"size":[21,15]
    }).to_string().into());
    let ctx=Context::standalone();
    let snapshot=isolate_layer_with_limit(&d,d.active,CAP,&ctx).unwrap();
    assert_eq!(snapshot.planes.len(),5);
    for i in 1..=5{
        let key=format!("mds1.plane.{i}");
        assert!(snapshot.planes[&key].same(&d.planes[&key]));
    }
    assert_eq!(snapshot.assets.len(),1);
    assert!(snapshot.assets.contains_key("psd.block.1.0.TySh"));
    assert!(isolate_layer_with_limit(&d,d.active,100,&ctx).is_err());
    d.planes.remove("mds1.plane.4");
    assert!(isolate_layer(&d,d.active).is_err());
}

#[test]
fn a_document_owned_slot_cannot_be_exported_by_a_fake_layer_reference(){
    let mut d=sheet();
    d.metadata.insert("mds1.root".into(),r#"{"referenceBoard":{"photos":[{"data":0}]}}"#.into());
    d.metadata.insert("mds1.parts".into(),"[[5]]".into());
    d.assets.insert("mds1.asset.0".into(),vec![5;5].into());
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),
        r#"{"smart":{"attachment":0,"matrix":[1,0,0,1,0,0]}}"#.into());
    assert!(isolate_layer(&d,d.active).is_err());
    let mut parent=sheet();
    let ctx=Context::standalone();
    let id=put(&mut parent,d,&ctx);
    let before=parent.clone();
    assert!(unpack(&mut parent,id,CAP,&ctx).is_err());
    assert_eq!(before.layers.len(),parent.layers.len());
    assert_eq!(before.active,parent.active);
    assert_eq!(parent.assets,before.assets);
    assert!(parent.layer(id).unwrap().visible);
}

#[test]
fn colliding_plane_numbers_do_not_bind_to_unrelated_parent_data(){
    let ctx=Context::standalone();
    let mut src=sheet();
    src.planes.insert("mds1.plane.4".into(),plane(515));
    src.planes.insert("mds1.plane.6".into(),plane(613));
    src.active_mut().metadata.insert(effect::OLD_ROW.into(),
        r#"{"warpSelection":4,"filters":[{"depthMap":4}],"extra":{"depth":4}}"#.into());
    let mut parent=sheet();
    parent.planes.insert("mds1.plane.4".into(),plane(517));
    let id=put(&mut parent,src,&ctx);
    let (group,kept)=unpack(&mut parent,id,CAP,&ctx).unwrap();
    assert!(kept);
    let out=reopen(&parent,&ctx);
    let child=out.layers.iter().find(|l|l.parent==Some(group)).unwrap();
    let data=row(child);
    let slot=data["warpSelection"].as_u64().unwrap();
    assert_ne!(slot,4);
    assert_eq!(data["filters"][0]["depthMap"],slot);
    assert_eq!(data["extra"]["depth"],4);
    assert_eq!(out.planes["mds1.plane.4"].pixel(2,4),[517,427,295,0]);
    assert_eq!(out.planes[&format!("mds1.plane.{slot}")].pixel(2,4),[515,427,295,0]);
    assert!(!out.planes.contains_key("mds1.plane.6"));
    let original=source(&out,id,CAP,&ctx).unwrap().into_document();
    assert_eq!(original.planes["mds1.plane.6"].pixel(2,4),[613,427,295,0]);
}

#[test]
fn projection_keeps_the_unrelated_parent_pattern_and_moves_only_child_controls(){
    let ctx=Context::standalone();
    let mut src=sheet();
    src.metadata.insert("mds1.parts".into(),"[[3]]".into());
    src.assets.insert("mds1.asset.0".into(),vec![1,2,3].into());
    let mut model=fill::Spec::swatch(fill::Swatch::new("图样".into(),[3,2]));
    let mut tile=Tiles::default();
    tile.row_mut(0,0,3)[0]=[317,60617,139,65535];
    let mut w=fill::Work::new(&ctx,16<<20);
    fill::embed(&mut src,&mut model,&tile,&mut w).unwrap();
    fill::save(src.active_mut(),&model).unwrap();
    let mut data=row(src.active_layer());
    data["gradient"]["vendor"]=json!({"depth":13});
    src.active_mut().metadata.insert(effect::OLD_ROW.into(),data.to_string().into());
    let child=isolate_layer(&src,src.active).unwrap();
    assert_eq!(child.assets.len(),1);
    assert_eq!(child.assets["mds1.asset.0"],src.assets["mds1.asset.1"]);
    assert_eq!(row(child.active_layer())["gradient"]["fill"]["tile"]["attachment"],0);
    assert!(fill::archive::index(&child).unwrap().contains_key(&0));
    let mut parent=sheet();
    parent.metadata.insert("mds1.parts".into(),"[[4]]".into());
    parent.assets.insert("mds1.asset.0".into(),vec![13,21,34,55].into());
    let id=put(&mut parent,child,&ctx);
    transform(&mut parent,id,[1.,0.,2.,0.,1.,3.,0.,0.,1.],CAP,&ctx).unwrap();
    let (group,kept)=unpack(&mut parent,id,CAP,&ctx).unwrap();
    assert!(kept);
    let reopened=reopen(&parent,&ctx);
    let layer=reopened.layers.iter().find(|l|l.parent==Some(group)).unwrap();
    assert_eq!(row(layer)["gradient"]["vendor"]["depth"],13);
    let q=fill::open(layer).unwrap();
    assert_eq!(q.start.x,model.start.x+2.);
    assert_eq!(q.start.y,model.start.y+3.);
    let actual=fill::pattern_tile(&reopened,&q,&mut w).unwrap().unwrap();
    assert_eq!(actual.pixel(0,0),[317,60617,139,65535]);
    assert!(fill::archive::index(&reopened).unwrap().contains_key(&1));
    assert_eq!(&*reopened.assets["mds1.asset.0"],&[13,21,34,55]);
    // A dense snapshot table is not the layer's original slot number.
    // Repeated restores must not append the same compressed pattern.
    let point=reopen(&isolate_layer(&reopened,layer.id).unwrap(),&ctx);
    let mut latest=reopened.clone();
    for _ in 0..3{
        latest=restore_layer(point.clone(),latest,CAP,&ctx).unwrap();
        assert_eq!(latest.assets.len(),reopened.assets.len());
        assert_eq!(latest.metadata["mds1.parts"],reopened.metadata["mds1.parts"]);
        assert_eq!(row(latest.active_layer())["gradient"]["fill"]["tile"]["attachment"],1);
    }
}

#[test]
fn hidden_child_keeps_selection_channels_and_unknown_extensions_without_overlaying_parent(){
    let mut src=sheet();
    src.selection=Some(canvas::Selection::new(src.dimensions(),4093));
    src.metadata.insert("vendor".into(),r#"{"child":true}"#.into());
    src.planes.insert("vendor.gray".into(),plane(101));
    src.assets.insert("vendor.data".into(),vec![1,2,3].into());
    let mut parent=sheet();
    parent.metadata.insert("vendor".into(),r#"{"parent":true}"#.into());
    parent.planes.insert("vendor.gray".into(),plane(103));
    let ctx=Context::standalone();
    let id=put(&mut parent,src,&ctx);
    let (group,kept)=unpack(&mut parent,id,CAP,&ctx).unwrap();
    assert!(kept&&group!=id);
    let reopened=reopen(&parent,&ctx);
    assert!(!reopened.layer(id).unwrap().visible);
    assert!(reopened.selection.is_none());
    assert_eq!(reopened.metadata["vendor"].as_ref(),r#"{"parent":true}"#);
    assert_eq!(reopened.planes["vendor.gray"].pixel(2,4)[0],103);
    assert!(!reopened.assets.contains_key("vendor.data"));
    let original=source(&reopened,id,CAP,&ctx).unwrap().into_document();
    assert_eq!(original.selection.unwrap().base(),4093);
    assert_eq!(original.metadata["vendor"].as_ref(),r#"{"child":true}"#);
    assert_eq!(original.planes["vendor.gray"].pixel(2,4)[0],101);
    assert_eq!(&*original.assets["vendor.data"],&[1,2,3]);
}

#[test]
fn a_snapshot_after_expansion_keeps_live_pixels_and_never_reuses_retired_numbers(){
    let ctx=Context::standalone();
    let mut d=margin_source(81);
    d.layers.truncate(1);d.planes.clear();
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),json!({"image":9,"mask":5,"future":309}).to_string().into());
    let used=prepare_canvas(&mut d,false,CAP,&ctx).unwrap();
    d.width=22;d.height=16;
    comps::remap_edges(&mut d,[21,15],[1.,0.,0.,0.,1.,1.,0.,0.,1.],CAP-used,&ctx).unwrap();
    let d=reopen(&d,&ctx);
    let point=reopen(&isolate_layer(&d,1).unwrap(),&ctx);
    assert!(point.assets.is_empty());
    assert_eq!(point.active_layer().pixels.pixel(0,0),[593,1,2,0]);
    assert_eq!(point.active_layer().mask.as_ref().unwrap().pixel(21,3),[849,1,2,0]);
    let mut host=d.clone();
    host.active_mut().pixels=Tiles::default();
    let restored=restore_layer(point.clone(),host,CAP,&ctx).unwrap();
    assert_eq!(restored.assets,d.assets);
    assert_eq!(restored.active_layer().pixels.pixel(0,0),[593,1,2,0]);
    assert_eq!(row(restored.active_layer())["future"],309);

    let mark=json!({"image":9,"mask":5}).to_string();
    let mut stale=d.clone();
    stale.active_mut().metadata.insert(effect::OLD_ROW.into(),mark.clone().into());
    assert!(isolate_layer(&stale,1).is_err());
    let mut independent=point;
    independent.active_mut().metadata.insert(effect::OLD_ROW.into(),mark.into());
    let mut merged=restore_layer(independent,d.clone(),CAP,&ctx).unwrap();
    let labels=row(merged.active_layer());
    assert_ne!(labels["image"],9);assert_ne!(labels["mask"],5);
    assert_eq!(prepare_canvas(&mut merged,false,CAP,&ctx).unwrap(),0);
    assert_eq!(merged.assets,d.assets);
}

#[test]
fn the_outer_mask_keeps_its_original_strip_slot_while_the_child_gets_only_its_own_pixels(){
    let ctx=Context::standalone();
    let mut d=margin_source(37);
    d.layers.truncate(1);d.planes.clear();
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),json!({"image":9,"mask":5,"maskFeather":3}).to_string().into());
    let id=convert(&mut d,&[],CAP,&ctx).unwrap();
    assert_eq!(row(d.layer(id).unwrap())["mask"],5);
    let child=source(&d,id,CAP,&ctx).unwrap().into_document();
    assert!(child.active_layer().mask.is_none());
    assert!(row(child.active_layer()).get("mask").is_none());
    assert_eq!(child.assets.len(),1);
    let mut d=reopen(&d,&ctx);
    let n=comps::prepare_layers(&mut d,&[id],true,CAP,&ctx).unwrap();
    assert!(n>0);
    comps::move_for_transform(&mut d,id,[1.,0.,-2.,0.,1.,0.,0.,0.,1.],true,CAP-n,&ctx).unwrap().unwrap();
    assert_eq!(d.layer(id).unwrap().mask.as_ref().unwrap().pixel(19,2),[805,1,2,0]);
    assert_eq!(d.layer(id).unwrap().mask_feather(),3.);
    assert_eq!(d.assets["mds1.asset.0"].as_ref(),[88,78,34,55]);
}

#[test]
fn old_psd_feather_follows_the_mask_to_the_outer_instance(){
    let ctx=Context::standalone();
    let mut d=sheet();
    let mut mask=Tiles::default();
    mask.row_mut(5,6,21)[0]=[0,0,0,65535];
    d.active_mut().mask=Some(mask);
    d.active_mut().mask_default=0;
    d.active_mut().metadata.insert("psd.feather".into(),"1.5".into());
    let before=canvas::sample(&d,5,6,false);
    assert!(before[3]>0&&before[3]<55673);
    let id=convert(&mut d,&[],CAP,&ctx).unwrap();
    assert_eq!(d.layer(id).unwrap().mask_feather(),1.5);
    assert_eq!(canvas::sample(&d,5,6,false),before);
    assert!(!source(&d,id,CAP,&ctx).unwrap().into_document().active_layer().metadata.contains_key("psd.feather"));
}

#[test]
fn expanded_links_are_local_to_each_instance(){
    let ctx=Context::standalone();
    let mut d=sheet();
    d.layers.push(Layer::empty(2,"二"));
    d.layers.push(Layer::empty(3,"三"));
    d.layers.push(Layer::empty(4,"四"));
    for l in &mut d.layers[..2]{l.link=Some(9);}
    for l in &mut d.layers[2..]{l.link=Some(1);}
    let id=convert(&mut d,&[1,2],CAP,&ctx).unwrap();
    let (group,kept)=unpack(&mut d,id,CAP,&ctx).unwrap();
    assert!(!kept);
    let inside=d.layers.iter().filter(|l|l.parent==Some(group)).map(|l|l.link).collect::<Vec<_>>();
    assert_eq!(inside.len(),2);
    assert!(inside[0].is_some()&&inside[0]==inside[1]&&inside[0]!=Some(1));
    assert_eq!(d.layer(3).unwrap().link,Some(1));
    assert_eq!(d.layer(4).unwrap().link,Some(1));
}

#[test]
fn restoring_one_shared_instance_never_rolls_back_its_live_sibling(){
    let ctx=Context::standalone();
    let mut d=sheet();
    let original=Source::from_document(sheet(),"第一个版本",CAP,&ctx).unwrap();
    let id=place(&mut d,original,Fit::Actual,true,CAP,&ctx).unwrap();
    let mut editor=canvas::Editor::new(d);
    editor.duplicate_layer().unwrap();
    let (_,mut d)=editor.snapshot();
    let other=d.active;
    let point=reopen(&isolate_layer(&d,id).unwrap(),&ctx);
    let mut later=sheet();
    later.active_mut().pixels.row_mut(5,6,21)[0]=[421,341,533,34567];
    let data=Source::from_document(later,"后续版本",CAP,&ctx).unwrap();
    assert_eq!(replace(&mut d,id,data,None,true,CAP,&ctx).unwrap(),2);
    let before=info(&d,other).unwrap();
    let draft=restore_layer(point,d.clone(),CAP,&ctx).unwrap();
    let result=reopen(&draft,&ctx);
    assert_eq!(info(&result,other).unwrap(),before);
    assert_eq!(result.assets[&before.key()],d.assets[&before.key()]);
    let restored=info(&result,id).unwrap();
    assert_ne!(restored.id,before.id);
    assert!(!restored.linked);
    let pixel=|id|source(&result,id,CAP,&ctx).unwrap().into_document().active_layer().pixels.pixel(5,6);
    assert_eq!(pixel(other),[421,341,533,34567]);
    assert_eq!(pixel(id),[58403,617,657,55673]);
}

#[test]
fn duplicate_psd_labels_keep_distinct_bytes_and_cannot_overwrite_document_originals(){
    let ctx=Context::standalone();
    let mut d=sheet();
    let key="psd.block.1.0.TySh";
    let spill="psd.extra.1.-1";
    let l=d.active_mut();
    l.metadata.insert("psd.tagged".into(),json!({"keys":[key],"hash":"f".repeat(64),"size":[21,15]}).to_string().into());
    l.metadata.insert("psd.outside.-1".into(),json!(spill).to_string().into());
    d.assets.insert(key.into(),vec![42,17].into());
    d.assets.insert(spill.into(),b"MXP1-old".as_slice().into());
    let mut other=d.active_layer().clone();other.id=2;d.layers.push(other);
    let point=reopen(&isolate_layer(&d,1).unwrap(),&ctx);
    d.assets.insert(key.into(),vec![13,11].into());
    d.assets.insert(spill.into(),b"MXP1-new".as_slice().into());
    let restored=restore_layer(point.clone(),d.clone(),CAP,&ctx).unwrap();
    let again=restore_layer(point,restored.clone(),CAP,&ctx).unwrap();
    assert_eq!(restored.assets,again.assets);
    assert_eq!(again.layer(2).unwrap().metadata,d.layer(2).unwrap().metadata);
    assert_eq!(again.assets[key],d.assets[key]);
    assert_eq!(again.assets[spill],d.assets[spill]);
    let one=isolate_layer(&again,1).unwrap();
    assert_eq!(one.assets.len(),2);
    assert!(one.assets.values().any(|v|v.as_ref()==[42,17]));
    assert!(one.assets.values().any(|v|v.as_ref()==b"MXP1-old"));
    d.active_mut().metadata.insert("interchange.source".into(),json!(io::ORIGINAL_KEY).to_string().into());
    d.assets.insert(io::ORIGINAL_KEY.into(),vec![1,2,3].into());
    let point=isolate_layer(&d,1).unwrap();
    d.assets.insert(io::ORIGINAL_KEY.into(),vec![4,5,6].into());
    assert!(restore_layer(point,d.clone(),CAP,&ctx).is_err());
    assert_eq!(&*d.assets[io::ORIGINAL_KEY],&[4,5,6]);
}

fn old_instances(n:u16)->Document{
    let mut d=sheet();
    d.planes.insert("mds1.plane.3".into(),plane(n));
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),
        r#"{"smart":{"source":3,"id":"same","matrix":[1,0,0,1,0,0]},"opaque":[3,4,5]}"#.into());
    let mut copy=d.active_layer().clone();
    copy.id=2;d.layers.push(copy);
    d
}

fn margin_source(n:u8)->Document{
    let mut d=old_instances(19);
    for l in &mut d.layers{
        let mut v=row(l);
        v["image"]=9.into();
        v["mask"]=5.into();
        l.mask=Some(plane(73));
        l.metadata.insert(effect::OLD_ROW.into(),v.to_string().into());
    }
    d.metadata.insert("mds1.root".into(),json!({
        "width":21,"height":15,"depth":16,
        "referenceBoard":{"photos":[{"data":0}]},
        "margins":{
            "3":[{"x":-1,"y":1,"w":1,"h":1,"attachment":1,"future":17}],
            "9":[{"x":0,"y":-1,"w":1,"h":1,"attachment":2,"future":18}],
            "5":[{"x":21,"y":2,"w":1,"h":1,"attachment":3,"future":19}]
        }
    }).to_string().into());
    d.metadata.insert("mds1.parts".into(),json!([[4],[5,5],[5,5],[5,5]]).to_string().into());
    d.assets.insert("mds1.asset.0".into(),vec![88,78,34,55].into());
    for i in 1..=3u8{
        d.assets.insert(format!("mds1.asset.{i}"),vec![0,i,0,0,0,0,n,1,2,0].into());
    }
    d
}
fn assert_strips(doc:&Document,id:u64,low:u8){
    let root:Value=serde_json::from_str(&doc.metadata["mds1.root"]).unwrap();
    let l=row(doc.layer(id).unwrap());
    for (number,path) in [(1u8,"/smart/source"),(2,"/image"),(3,"/mask")]{
        let name=l.pointer(path).unwrap().as_u64().unwrap().to_string();
        let strip=&root["margins"][name.as_str()][0];
        assert_eq!(strip["future"],number+16);
        let slot=strip["attachment"].as_u64().unwrap();
        assert_eq!(doc.assets[&format!("mds1.asset.{slot}")].as_ref(),[0,number,0,0,0,0,low,1,2,0]);
    }
}

#[test]
fn restoring_old_margins_decouples_only_the_affected_source_mask_and_image(){
    let ctx=Context::standalone();
    let point=reopen(&isolate_layer(&margin_source(81),1).unwrap(),&ctx);
    assert_eq!(point.assets.len(),3);
    let original:Value=serde_json::from_str(&point.metadata["mds1.root"]).unwrap();
    assert!(original.get("referenceBoard").is_none());
    assert_strips(&point,1,81);
    let mut host=margin_source(23);
    let mut counts=None;
    for _ in 0..3{
        host=reopen(&restore_layer(point.clone(),host,CAP,&ctx).unwrap(),&ctx);
        assert_strips(&host,1,81);
        assert_strips(&host,2,23);
        assert_eq!(host.assets["mds1.asset.0"].as_ref(),[88,78,34,55]);
        assert_ne!(row(host.layer(1).unwrap())["smart"]["id"],row(host.layer(2).unwrap())["smart"]["id"]);
        let state=(host.assets.len(),host.planes.len(),host.metadata["mds1.parts"].clone());
        if let Some(previous)=&counts{assert_eq!(previous,&state);}
        counts=Some(state);
    }
    for (id,n) in [(1,81),(2,23)]{
        upgrade(&mut host,id,CAP,&ctx).unwrap();
        let child=source(&host,id,CAP,&ctx).unwrap().into_document();
        assert_eq!(child.active_layer().pixels.pixel(0,0),[256+n,1,2,0]);
    }
}

#[test]
fn unpacking_a_moved_child_projects_the_shared_original_beyond_its_old_canvas(){
    let ctx=Context::standalone();
    let mut host=sheet();
    let mut child=margin_source(81);
    child.layers[1].visible=false;child.layers[1].locked=true;
    let placed=put(&mut host,child,&ctx);
    let shift=[1.,0.,2.,0.,1.,1.,0.,0.,1.];
    transform(&mut host,placed,shift,CAP,&ctx).unwrap();
    let (group,backup)=unpack(&mut host,placed,CAP,&ctx).unwrap();
    assert!(backup&&!host.layer(placed).unwrap().visible);
    let members=host.layers.iter().filter(|l|l.parent==Some(group)).collect::<Vec<_>>();
    assert_eq!(members.len(),2);
    let a=members[0];let b=members[1];
    assert_eq!(info(&host,a.id).unwrap().id,info(&host,b.id).unwrap().id);
    assert!(a.pixels.same(&b.pixels));
    assert!(!b.visible&&b.locked);
    assert_eq!(a.pixels.pixel(1,2),[337,1,2,0]);
    assert_eq!(a.pixels.pixel(7,7),[8019,112,296,617]);
    assert_eq!(a.mask.as_ref().unwrap().pixel(7,7),[8073,112,296,617]);
    assert!(!host.assets.contains_key("mds1.asset.0"));
    let restored=reopen(&host,&ctx);
    let native=source(&restored,b.id,CAP,&ctx).unwrap().into_document();
    assert_eq!(native.active_layer().pixels.pixel(0,0),[337,1,2,0]);
    assert_eq!(restored.layer(a.id).unwrap().pixels.pixel(1,2),[337,1,2,0]);
}

#[test]
fn unpacking_a_layer_without_strips_cannot_adopt_the_hosts_same_numbered_exterior(){
    let ctx=Context::standalone();
    let mut child=old_instances(19);
    child.layers.truncate(1);
    let mut v=row(child.active_layer());
    v["image"]=9.into();
    v["mask"]=5.into();
    child.active_mut().mask=Some(plane(73));
    child.active_mut().metadata.insert(effect::OLD_ROW.into(),v.to_string().into());
    let mut host=margin_source(23);
    let id=put(&mut host,child,&ctx);
    let (group,kept)=unpack(&mut host,id,CAP,&ctx).unwrap();
    assert!(kept);
    let inside=host.layers.iter().find(|l|l.parent==Some(group)).unwrap().id;
    let point=isolate_layer_with_limit(&host,inside,CAP,&ctx).unwrap();
    assert!(!point.metadata.contains_key("mds1.root"));
    assert!(point.assets.is_empty());
    assert_strips(&host,1,23);
    upgrade(&mut host,inside,CAP,&ctx).unwrap();
    assert_eq!(info(&host,inside).unwrap().dimensions,[21,15]);
}

#[test]
fn restoring_an_old_shared_source_only_splits_its_id_after_the_files_diverge(){
    let ctx=Context::standalone();
    let start=old_instances(303);
    let point=reopen(&isolate_layer(&start,1).unwrap(),&ctx);
    let restored=restore_layer(point.clone(),start,CAP,&ctx).unwrap();
    assert_eq!(row(restored.layer(1).unwrap())["smart"]["id"],"same");
    let mut changed=restore_layer(point.clone(),old_instances(307),CAP,&ctx).unwrap();
    let first=row(changed.layer(1).unwrap());
    assert_ne!(first["smart"]["id"],"same");
    assert_eq!(first["opaque"],json!([3,4,5]));
    assert_eq!(row(changed.layer(2).unwrap())["smart"]["id"],"same");
    let count=changed.planes.len();
    changed=restore_layer(point,changed,CAP,&ctx).unwrap();
    assert_eq!(changed.planes.len(),count);
    upgrade(&mut changed,1,CAP,&ctx).unwrap();
    assert!(!changed.layer(2).unwrap().metadata.contains_key(META));
    upgrade(&mut changed,2,CAP,&ctx).unwrap();
    for (layer,n) in [(1,303),(2,307)]{
        let child=source(&changed,layer,CAP,&ctx).unwrap().into_document();
        assert_eq!(child.active_layer().pixels.pixel(2,4)[0],n);
    }
}

#[test]
fn embedded_legacy_identifiers_cannot_join_the_outer_document(){
    let ctx=Context::standalone();
    let mut parent=old_instances(17);
    let id=put(&mut parent,old_instances(19),&ctx);
    let (group,kept)=unpack(&mut parent,id,CAP,&ctx).unwrap();
    assert!(kept);
    let inside=parent.layers.iter().filter(|l|l.parent==Some(group)).map(|l|l.id).collect::<Vec<_>>();
    assert_eq!(inside.len(),2);
    let first=row(parent.layer(inside[0]).unwrap());
    let second=row(parent.layer(inside[1]).unwrap());
    assert_ne!(first["smart"]["id"],"same");
    assert_eq!(first["smart"]["id"],second["smart"]["id"]);
    upgrade(&mut parent,inside[0],CAP,&ctx).unwrap();
    for id in [1,2]{assert!(!parent.layer(id).unwrap().metadata.contains_key(META));}
    assert_eq!(info(&parent,inside[0]).unwrap().id,info(&parent,inside[1]).unwrap().id);
    assert_eq!(source(&parent,inside[0],CAP,&ctx).unwrap().into_document()
        .active_layer().pixels.pixel(2,4)[0],19);
}

#[test]
fn expanding_a_placed_mds_keeps_the_complete_validated_file_even_on_a_matching_canvas(){
    let ctx=Context::standalone();
    let mut parent=sheet();
    let input:Arc<[u8]>=mds::encode(&sheet(),29,&ctx).unwrap().into();
    let s=Source::from_bytes(input.clone(),"文件型",CAP,&ctx).unwrap();
    let id=place(&mut parent,s,Fit::Actual,false,CAP,&ctx).unwrap();
    let mut parent=reopen(&parent,&ctx);
    let (group,kept)=unpack(&mut parent,id,CAP,&ctx).unwrap();
    assert!(kept&&group!=id);
    let after=reopen(&parent,&ctx);
    assert!(!after.layer(id).unwrap().visible);
    assert_eq!(export_bytes(&after,id,CAP,&ctx).unwrap().1,input);
}

#[test]
fn only_an_unchanged_local_capture_can_expand_without_a_hidden_original(){
    let ctx=Context::standalone();
    for mode in 0..7{
        let mut d=sheet();
        d.active_mut().pixels.row_mut(20,14,21)[0]=[501,3245,6033,0];
        d.active_mut().pixels.row_mut(20,7,21)[0]=[317,729,6139,53001];
        let id=convert(&mut d,&[],CAP,&ctx).unwrap();
        assert!(info(&d,id).unwrap().local_capture(d.layer(id).unwrap()));
        match mode{
            0=>{},
            1=>{transform(&mut d,id,[1.,0.,5.,0.,1.,0.,0.,0.,1.],CAP,&ctx).unwrap();},
            2=>{
                d.depth=Depth::Eight;
                for (x,y) in [(5,6),(20,14),(20,7)]{
                    let p=d.active_layer().pixels.pixel(x,y);
                    d.active_mut().pixels.row_mut(x,y,21)[0]=canvas::rgba16(canvas::rgba8(p));
                }
            },
            3=>d.dpi=600.,
            4=>{
                let mut other=sheet();
                other.active_mut().pixels.row_mut(20,14,21)[0]=[427,26,39,0];
                let fresh=Source::from_document(other,"替换内容",CAP,&ctx).unwrap();
                replace(&mut d,id,fresh,None,false,CAP,&ctx).unwrap();
                assert!(!info(&d,id).unwrap().local_capture(d.layer(id).unwrap()));
            },
            5=>{d.active_mut().metadata.remove("mousedraw.smart.local-capture.v1");},
            _=>{
                let mut item=info(&d,id).unwrap();
                item.linked=true;
                item.store(d.active_mut()).unwrap();
            }
        }
        let mut d=reopen(&d,&ctx);
        let original=export_bytes(&d,id,CAP,&ctx).unwrap().1;
        let (group,kept)=unpack(&mut d,id,CAP,&ctx).unwrap();
        assert_eq!(kept,mode!=0,"mode {mode}");
        assert!(d.layer(group).unwrap().group);
        if kept{
            let out=reopen(&d,&ctx);
            assert!(!out.layer(id).unwrap().visible);
            let data=export_bytes(&out,id,CAP,&ctx).unwrap().1;
            assert_eq!(original,data);
            let child=mds::decode_with_limit(&data,CAP,&ctx).unwrap();
            let p=child.active_layer().pixels.pixel(20,14);
            assert_eq!(p,if mode==4{[427,26,39,0]}else{[501,3245,6033,0]});
            if mode==1{
                assert_eq!(child.active_layer().pixels.pixel(20,7),[317,729,6139,53001]);
                assert_eq!(canvas::sample(&out,20,7,false)[3],0);
            }
        }else{
            assert_eq!(id,group);
            assert!(d.assets.keys().all(|key|!key.starts_with(PREFIX)));
            assert!(!d.active_layer().metadata.contains_key("mousedraw.smart.local-capture.v1"));
        }
    }
}
