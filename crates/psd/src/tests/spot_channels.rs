use super::*;
use serde_json::{Value,json};
use std::sync::Arc;

const ROOT:&str="mds1.root";
fn root(d:&Document)->Value{serde_json::from_str(&d.metadata[ROOT]).unwrap()}
fn old()->Document{
    let mut doc=Document::new(13,8,Depth::Sixteen).unwrap();
    let mut layers=vec![];
    for (i,(name,kind,color)) in [("印色","spot","#204681"),("选中","selected","#df88aa"),("保护","masked","#4a11ff")].into_iter().enumerate(){
        let key=format!("psd.channel.{i}");
        let mut mask=Tiles::default();
        mask.row_mut(12,7,13)[0][3]=41+i as u16;
        doc.planes.insert(key.clone(),mask);
        layers.push(json!({"plane":key,"name":name,"display":kind,"opacity":0.35,"color":color,"psdId":i+14}));
    }
    doc.metadata.insert(CHANNELS_KEY.into(),json!(layers).to_string().into());
    doc
}
fn pixel(doc:&Document,row:&Value)->u16{
    doc.planes[&format!("mds1.plane.{}",row["mask"].as_u64().unwrap())].pixel(12,7)[3]
}

#[test]
fn spot_ink_and_auxiliary_planes_are_editable_after_reorder_and_rename(){
    let ctx=Context::standalone();
    for format in [Format::Psd,Format::Psb]{
        let raw=encode(&old(),format);
        let mut d=read_editable(Cursor::new(&raw),Mode::Layers,CAP,&ctx).unwrap().doc;
        assert!(!d.metadata.contains_key(CHANNELS_KEY));
        assert_eq!(d.planes.len(),3);
        let mut book=root(&d);
        for (i,kind) in ["spot","selected","masked"].into_iter().enumerate(){
            let row=&book["channels"][i];
            assert_eq!(row["display"],kind);
            assert_eq!(row["opacity"],0.35);
            assert_eq!(row["psdId"],i+14);
            assert_eq!(pixel(&d,row),41+i as u16);
        }
        assert_eq!(book["channels"][0]["color"],"#204681");
        book["channels"][0]["name"]=json!("新名称");
        book["channels"][0]["color"]=json!("#112233");
        book["channels"][0]["display"]=json!("selected");
        book["channels"].as_array_mut().unwrap().swap(0,2);
        d.metadata.insert(ROOT.into(),book.to_string().into());
        let second=encode(&d,format);
        let back=read_editable(Cursor::new(second),Mode::Layers,CAP,&ctx).unwrap().doc;
        let book=root(&back);
        let last=&book["channels"][2];
        assert_eq!(last["psdId"],14);
        assert_eq!(last["display"],"selected");
        assert_eq!(last["color"],"#112233");
        assert_eq!(last["name"],"新名称");
        assert_eq!(pixel(&back,last),41);
        assert_eq!(pixel(&back,&book["channels"][0]),43);
    }
}

#[test]
fn older_projects_and_user_added_channels_merge_without_moving_the_source_snapshot(){
    let ctx=Context::standalone();
    let mut d=old();
    d.planes.insert("mds1.plane.65536".into(),Tiles::default());
    d.metadata.insert(ROOT.into(),json!({"extra":{"kept":true},"channels":[
        {"id":"aux-65537","mask":65536,"name":"新通道"}
    ]}).to_string().into());
    let before=d.clone();
    let raw=encode(&d,Format::Psd);
    assert_eq!(probe(Cursor::new(&raw)).unwrap().channels,8);
    let notes=upgrade_channels(&mut d,CAP,&ctx).unwrap();
    assert_eq!(notes.len(),1);
    let m=root(&d);
    assert_eq!(m["extra"]["kept"],true);
    assert_eq!(m["channels"][0]["id"],"aux-65537");
    assert_eq!(m["channels"][1]["mask"],65538);
    assert_eq!(m["channels"][1]["id"],"aux-65538");
    assert!(before.planes["psd.channel.0"].same(&d.planes["mds1.plane.65538"]));
    assert!(before.metadata.contains_key(CHANNELS_KEY));
    assert!(!d.metadata.contains_key(CHANNELS_KEY));
    assert!(upgrade_channels(&mut d,1,&ctx).unwrap().is_empty());
}

#[test]
fn malformed_and_unrelated_plane_references_never_consume_any_part_of_the_directory(){
    let ctx=Context::standalone();
    for source in ["psd.channel.1","mds1.plane.14","psd.channel.4","mousedraw.vector.coverage.4"]{
        let mut doc=old();
        doc.planes.insert("mds1.plane.14".into(),Tiles::default());
        doc.planes.insert("mousedraw.vector.coverage.4".into(),Tiles::default());
        let mut items:Value=serde_json::from_str(&doc.metadata[CHANNELS_KEY]).unwrap();
        items[2]["plane"]=json!(source);
        doc.metadata.insert(CHANNELS_KEY.into(),items.to_string().into());
        let before=doc.clone();
        for limit in [1,CAP]{
            assert!(upgrade_channels(&mut doc,limit,&ctx).is_err());
            assert_eq!(before.metadata,doc.metadata);
            assert_eq!(before.planes.len(),doc.planes.len());
            for (k,v) in &before.planes{assert!(doc.planes[k].same(v));}
        }
    }
}

#[test]
fn legacy_display_records_and_exact_ink_color_survive_untouched(){
    let ctx=Context::standalone();
    let mut d=old();
    let mut words=vec![];
    for kind in 0..3{
        for val in [0u16,333,45001,65432,0,88]{words.extend_from_slice(&val.to_be_bytes());}
        words.extend_from_slice(&[kind,0]);
    }
    d.assets.insert("psd.resource.1007".into(),Arc::from(words));
    upgrade_channels(&mut d,CAP,&ctx).unwrap();
    assert!(!d.assets.contains_key("psd.resource.1007"));
    let raw=encode(&d,Format::Psb);
    let back=decode(&raw,Mode::Layers);
    let items:Value=serde_json::from_str(&back.metadata[CHANNELS_KEY]).unwrap();
    assert_eq!(items[0]["display"],"selected");
    assert_eq!(items[1]["display"],"masked");
    assert_eq!(items[2]["display"],"spot");
    assert_eq!(items[1]["opacity"],0.88);
    let expected=[0u16,333,45001,65432,0].into_iter().flat_map(u16::to_be_bytes).collect::<Vec<_>>();
    assert_eq!(items[0]["psdColor"],json!(expected));
}
