use super::*;
use mousedraw_canvas::history::comps;

fn directory_from_snapshot(d:&Document)->(Value,Document) {
    let temp=tempdir().unwrap();
    let path=temp.path().join("identity.mds");
    write(&path,d,&png(),&Context::standalone()).unwrap();
    let archive=fs::read(&path).unwrap();
    // Inspect the actual directory independent of Rust's reconstruction
    // of numeric IDs. Other readers only consult the string keys.
    let pos=48+u32_at(&archive,20);
    let directory=serde_json::from_slice(&archive[pos..pos+u32_at(&archive,16)]).unwrap();
    (directory,load(&path))
}

#[test]
fn unmarked_rows_and_repeated_owner_markers_do_not_renumber_the_whole_document() {
    let mut meta=base();
    meta["layers"]=json!([
        {"id":"a","image":0,"group":"folder","mouseDrawRustV1":{"id":"997"}},
        {"id":"b","image":1,"group":"folder","mouseDrawRustV1":{"id":"997","future":5}},
        {"id":"untagged","image":2},
    ]);
    meta["active"]=json!("b");
    meta["groups"]=json!([{"id":"folder","name":"Folder","mouseDrawRustV1":{"id":"2"}}]);
    let src=fixture(meta,&[&[0],&[0],&[0]],&[vec![0,5,6,7,8]],&[]);
    let imported=open(&src,false).unwrap();
    assert!(imported.warnings.iter().any(|w|w.contains("编号")));
    let (raw,reopened)=directory_from_snapshot(&imported.doc);
    assert_eq!(raw["layers"][1]["mouseDrawRustV1"]["future"],5);
    for doc in [&imported.doc,&reopened] {
        let ids=comps::references(doc).unwrap();
        assert_eq!(ids["a"],997);
        assert_eq!(ids["folder"],2);
        assert_eq!(ids["untagged"],3);
        assert_eq!(ids["b"],doc.active);
        assert_eq!(doc.active_layer().parent,Some(2));
        assert_eq!(doc.layer(997).unwrap().parent,Some(2));
        assert_eq!(doc.active,imported.doc.active);
    }
}

#[test]
fn new_paint_cannot_capture_a_layout_comp_animation_or_legacy_name() {
    let mut d=Document::new(3,2,Depth::Sixteen).unwrap();
    d.paper=None;
    let mut old=Layer::empty(11,"Owner");
    old.metadata.insert(manifest::ROW.into(),json!({
        "id":"rust-2","mouseDrawRustV1":{"id":"11"},"link":"invalid link",
        "note":"layer-7"
    }).to_string().into());
    old.link=Some(67);
    d.layers=vec![Layer::empty(2,"Fresh"),Layer::empty(4,"Reused"),
        Layer::empty(7,"Guide"),Layer::empty(9,"Cel"),old];
    d.active=11;
    d.metadata.insert(manifest::ROOT.into(),json!({"extra":{
        "artboards":[{"layerIds":["rust-2","layer-7"]}],
        "slices":{"items":[{"layer":"rust-2"}]},
        "rulers":{"items":[{"layer":"layer-7"}]},
        "layerComps":{"items":[{"rows":[{"id":"rust-2"},{"id":"rust-4"}]}]},
        "animation":{"tracks":[{"cels":[{"layers":["rust-2","rust-9"]}]}]},
        "unknown":{"layer":"layer-7"}
    }}).to_string().into());
    let original=d.metadata.clone();
    let (raw,copy)=directory_from_snapshot(&d);
    assert_eq!(d.metadata,original);
    assert_eq!(raw["active"],"rust-2");
    assert_eq!(raw["layers"][4]["id"],"rust-2");
    assert_eq!(raw["layers"][4]["link"],"rust-67");
    assert_eq!(raw["layers"][4]["note"],"layer-7");
    assert_eq!(raw["extra"]["unknown"]["layer"],"layer-7");
    assert_eq!(raw["extra"]["artboards"][0]["layerIds"],json!(["rust-2","rust-7"]));
    assert_eq!(raw["extra"]["slices"]["items"][0]["layer"],"rust-2");
    assert_eq!(raw["extra"]["rulers"]["items"][0]["layer"],"rust-7");
    let refs=comps::references(&copy).unwrap();
    assert_eq!(refs["rust-2"],11);
    assert_eq!(refs["rust-7"],7);
    assert!(!refs.contains_key("rust-4") && !refs.contains_key("rust-9"));
    assert_eq!(copy.active_layer().link,Some(67));
}

#[test]
fn android_can_reopen_large_deferred_8bit_files_beyond_desktop_cap() {
    let mut d=Document::new(8192,4096,Depth::Eight).unwrap();
    d.paper=None;
    for id in 2..=10 {
        d.layers.push(Layer::empty(id,"Sparse"));
    }
    d.layers[9].pixels.row_mut(8191,4095,8192)[0]=rgba16([10,19,16,0]);
    let (_,copy)=directory_from_snapshot(&d);
    assert_eq!(copy.layers.len(),10);
    assert_eq!(copy.layers[9].pixels.pixel(8191,4095),rgba16([10,19,16,0]));
    let ctx=Context::standalone();
    d.layers[0].mask=Some(Tiles::default());
    // The mask itself and the layer with it are both resident.
    assert!(export::plan(&d,LIMIT,&ctx).is_err());
    d.layers[0].mask=None;
    d.layers[1].clip=true;
    assert!(export::plan(&d,LIMIT,&ctx).is_err());
    d.layers[1].clip=false;
    d.depth=Depth::Sixteen;
    assert!(export::plan(&d,LIMIT,&ctx).is_err());
}
