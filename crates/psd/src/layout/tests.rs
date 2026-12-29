use super::*;
use descriptor::{Field,Fields};
use std::io::Cursor as File;

const CAP:usize=24<<20;
fn artwork()->Document{
    let mut d=Document::new(36,25,Depth::Sixteen).unwrap();
    d.paper=None;
    d.active_mut().pixels.row_mut(3,5,36)[0]=[1,65,257,60103];
    let name=format!("rust-{}",d.active);
    d.metadata.insert(ROOT.into(),json!({"extra":{
        "guides":{"items":[
            {"id":"line-a","axis":"x","at":4.11,"color":"#08192b","locked":true},
            {"id":"line-b","axis":"y","at":8.125,"color":"#ff6942"},
            {"id":"line-c","axis":"x","at":11.5,"angle":20.0}
        ],"unit":"mm","grid":{"x":48.0,"y":80.0,"divisions":4}},
        "slices":{"visible":false,"automatic":true,"locked":true,"items":[
            {"id":"first","name":"图标 🦋","x":1,"y":2,"w":9,"h":5,"layer":name,
                "format":"webp","quality":72,"scale":1.5,"background":"#831cc9",
                "alt":"原图","url":"#icon","target":"_blank","message":"链接提示"},
            {"id":"second","name":"说明","x":14,"y":1,"w":4,"h":5,"format":"none",
                "text":"图注","psdGroup":99}
        ]}
    }}).to_string().into());
    d
}
fn decode(d:&Document)->Value{serde_json::from_str(&d.metadata[ROOT]).unwrap()}
fn plan(d:&Document,b:&mut Budget<'_>)->Plan{
    Plan::prepare(d,&BTreeMap::from([(d.active,57)]),b).unwrap()
}
fn install(d:&mut Document,p:&Plan){
    d.metadata.remove(ROOT);
    for (&id,raw) in &p.resources{d.assets.insert(asset(id),raw.clone().into());}
}
fn source(d:&Document,p:Plan)->Source{
    let mut src=Source{tags:p.tags,..Default::default()};
    src.layer(57,d.active);
    src
}
#[test]
fn older_comp_key_is_verified_before_exporting_a_linked_slice(){
    let ctx=Context::standalone();
    let mut b=Budget::new(CAP,&ctx).unwrap();
    let mut d=artwork();
    d.active_mut().metadata.insert("mds1.row".into(),r#"{"id":"mdr-1","mouseDrawRustV1":{"id":"1"}}"#.into());
    let p=plan(&d,&mut b);
    install(&mut d,&p);
    source(&d,p).apply(&mut d,&mut b).unwrap();
    assert_eq!(decode(&d)["extra"]["slices"]["items"][0]["layer"],"mdr-1");
}
#[test]
fn native_layout_and_angled_companion_survive_both_layer_directories(){
    let ctx=Context::standalone();
    let d=artwork();
    let original=mousedraw_guides::State::load(&d).unwrap();
    for format in [Format::Psd,Format::Psb]{
        let mut output=File::new(vec![]);
        let warnings=write(&mut output,&d,format,CAP,&ctx).unwrap();
        assert!(warnings.iter().any(|v|v.contains("斜线")));
        let file=read_editable(File::new(output.into_inner()),Mode::Layers,CAP,&ctx).unwrap();
        let doc=file.doc;
        assert_eq!(mousedraw_guides::State::load(&doc).unwrap(),original,"{:?}",file.warnings);
        let root=decode(&doc);
        let saved=&root["extra"]["slices"];
        assert_eq!(saved["visible"],false);
        assert_eq!(saved["automatic"],true);
        assert_eq!(saved["locked"],true);
        assert_eq!(saved["items"].as_array().unwrap().len(),2);
        let before=decode(&d);
        for row in 0..2{
            let expected=&before["extra"]["slices"]["items"][row];
            let item=&saved["items"][row];
            for (key,value) in expected.as_object().unwrap(){
                assert_eq!(&item[key.as_str()],value,"{key}");
            }
        }
        assert!(GUIDE_IDS.into_iter().chain(SLICE_IDS).all(|i|!doc.assets.contains_key(&asset(i))));
        assert_eq!(doc.active_layer().pixels.pixel(3,5),[1,65,257,60103]);
    }
}
#[test]
fn native_records_independently_preserve_units_color_and_slice_metadata(){
    let ctx=Context::standalone();
    let mut b=Budget::new(CAP,&ctx).unwrap();
    let mut d=artwork();
    let mut p=plan(&d,&mut b);
    p.tags.clear();
    install(&mut d,&p);
    source(&d,p).apply(&mut d,&mut b).unwrap();
    let g=mousedraw_guides::State::load(&d).unwrap().guides;
    assert_eq!(g.items.len(),2);
    assert_eq!(g.items[0].at,132./32.);
    assert_eq!(g.items[0].color,"#08192b");
    assert_eq!(g.items[1].id,"line-b");
    assert_eq!(g.items[1].axis,mousedraw_guides::Axis::Y);
    let grid=g.grid.unwrap();
    assert_eq!((grid.x,grid.y,grid.divisions),(12.,20.,1));
    let root=decode(&d);
    let s=&root["extra"]["slices"];
    assert_eq!(s["automatic"],true);
    assert_eq!(s["items"][0]["format"],"png");
    assert_eq!(s["items"][0]["alt"],"原图");
    assert_eq!(s["items"][0]["name"],"图标 🦋");
    assert_eq!(s["items"][1]["format"],"none");
    assert_eq!(s["items"][1]["text"],"图注");
}
#[test]
fn native_edits_win_and_invalid_companions_do_not_replace_content(){
    let ctx=Context::standalone();
    let mut b=Budget::new(CAP,&ctx).unwrap();
    let mut d=artwork();
    let mut p=plan(&d,&mut b);
    let geometry=p.resources.get_mut(&1032).unwrap();
    geometry[16..20].copy_from_slice(&192u32.to_be_bytes());
    let web=p.resources.get_mut(&1050).unwrap();
    let i=web.windows(4).position(|v|v==[0,b'#',0,b'i']).unwrap();
    web[i+3]=b'I';
    install(&mut d,&p);
    source(&d,p).apply(&mut d,&mut b).unwrap();
    let root=decode(&d);
    let g=&root["extra"]["guides"]["items"];
    assert_eq!(g.as_array().unwrap().len(),2);
    assert_eq!(g[0]["at"],6.0);
    let item=&root["extra"]["slices"]["items"][0];
    assert_eq!(item["format"],"png");
    assert_eq!(item["url"],"#Icon");
    assert!(b.warnings.iter().any(|s|s==FALLBACK));
}
#[test]
fn modern_bounds_and_layer_origins_refuse_ambiguous_or_missing_ids(){
    let ctx=Context::standalone();
    let rect=Fields::from([
        ("Left".into(),Field::Int(1)),("Top ".into(),Field::Int(2)),
        ("Rght".into(),Field::Unit(*b"#Pxl",19.)),("Btom".into(),Field::Real(18.))
    ]);
    let item=Field::Object("slice".into(),Fields::from([
        ("sliceID".into(),Field::Int(11)),("origin".into(),Field::choice("ESliceOrigin","layer")),
        ("associatedLayer".into(),Field::Int(57)),("Type".into(),Field::choice("ESliceType","Img ")),
        ("bounds".into(),Field::Object("Rct1".into(),rect)),("Nm  ".into(),Field::Text("按钮".into())),
        ("altTag".into(),Field::Text("图标".into()))
    ]));
    let fields=Fields::from([("slices".into(),Field::List(vec![item]))]);
    for (version,links) in [(7,1),(8,0),(8,2)]{
        let mut d=Document::new(30,20,Depth::Eight).unwrap();
        let mut b=Budget::new(CAP,&ctx).unwrap();
        let mut data=vec![];
        push(&mut data,version);
        descriptor::write(&mut data,"slices",&fields);
        d.assets.insert(asset(1050),data.into());
        let mut src=Source::default();
        for i in 0..links{src.layer(57,d.active+i);}
        src.apply(&mut d,&mut b).unwrap();
        let root=decode(&d);
        let item=&root["extra"]["slices"]["items"][0];
        assert_eq!(item["name"],"按钮");
        assert_eq!(item["w"],18);
        assert_eq!(item["h"],16);
        assert_eq!(item["alt"],"图标");
        assert_eq!(item["layer"].is_string(),links==1);
        assert_eq!(b.warnings.iter().any(|s|s.contains("关联图层")),links!=1);
    }
}
#[test]
fn malformed_geometry_and_conflicting_catalogs_are_kept_untouched(){
    let ctx=Context::standalone();
    let mut b=Budget::new(CAP,&ctx).unwrap();
    let mut d=artwork();
    let mut p=plan(&d,&mut b);
    let raw=p.resources.get_mut(&1050).unwrap();
    raw.truncate(raw.len()-1);
    let before=d.metadata[ROOT].clone();
    install(&mut d,&p);
    d.metadata.insert(ROOT.into(),before.clone());
    source(&d,p).apply(&mut d,&mut b).unwrap();
    assert_eq!(d.metadata[ROOT],before);
    assert!(d.assets.contains_key(&asset(1050)));
    assert!(d.assets.contains_key(&asset(1032)));
    assert!(b.original);
}
