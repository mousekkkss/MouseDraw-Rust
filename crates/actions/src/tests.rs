use super::*;
use mousedraw_canvas::{Depth,Document,Selection,StrokeSpec,Brush,Tool,EDGE};
use serde_json::json;
use std::sync::Arc;
const BUDGET:usize=64<<20;
fn sample()->Document{Document::new(13,7,Depth::Sixteen).unwrap()}
fn recipe(steps:Vec<Step>)->Recipe{Recipe{steps,..Recipe::new("合成动作")}}
fn play(steps:Vec<Step>)->Document{run(sample(),recipe(steps),Colors::default(),BUDGET,&Context::standalone()).unwrap()}
fn cmd(id:&str)->Step{Step::command(id,id)}
fn fill()->Step{Step::new("颜色",json!({"kind":"fill","rgba16":[1001,12345,65432,65535]}))}

#[test]
fn v1_import_separates_bookmarks_and_disables_unknown_commands(){
    let bytes=Book::default().encode().unwrap();
    let mut book=Book::read(&bytes,false).unwrap();
    let item=book.selected_mut().unwrap();
    item.key="Ctrl+Shift+F11".into();
    item.steps.push(Step{enabled:true,op:Arc::new(json!({"kind":"command","id":"open"})),..cmd("copy")});
    let bytes=book.encode().unwrap();
    let stored=Book::read(&bytes,false).unwrap();
    assert_eq!(stored.selected().unwrap().key,"Ctrl+Shift+F11");
    let mut extra=Book::read(&bytes,true).unwrap();
    assert_eq!(extra.unsupported(),1);
    assert_ne!(extra.selected,book.selected);
    assert!(extra.selected().unwrap().key.is_empty());
    assert!(!extra.selected().unwrap().steps.last().unwrap().enabled);
    extra.merge(stored).unwrap();
    assert_eq!(extra.count(),6);
    assert!(valid_key("Alt+F12"));
    assert!(!valid_key("F01"));
    assert!(!valid_key("F13"));
}
#[test]
fn malformed_structures_and_external_operations_never_dispatch(){
    for data in [b"{}".as_slice(),br#"{"version":1,"sets":[]}"#,br#"{"version":2,"sets":[{"items":[]}]}"#]{
        assert!(Book::read(data,true).is_err());
    }
    assert!(Book::read(&[b'[';60],true).is_err());
    for name in ["network","script","saveAs","print","launch","run_command","pasteFile","open"]{
        let mut s=Step::new("未知",json!({"kind":name,"path":"synthetic.txt"}));
        assert!(!s.available());s.enabled=true;
        assert!(run(sample(),recipe(vec![s]),Colors::default(),BUDGET,&Context::standalone()).is_err());
    }
}
#[test]
fn pauses_resume_once_and_original_is_not_touched(){
    let d=sample();
    let mut step=fill();step.ask=true;
    let r=recipe(vec![step,Step::new("确认",json!({"kind":"stop","resume":true})),cmd("right")]);
    let mut p=Playback::new(d.clone(),r,Colors::default(),0,false).unwrap();
    let ctx=Context::standalone();
    assert_eq!(p.advance(&ctx,BUDGET,false,false,false).unwrap(),Pause::Prompt);
    assert_eq!(p.position(),(0,3));
    assert_eq!(p.advance(&ctx,BUDGET,true,true,false).unwrap(),Pause::Delay);
    assert_eq!(p.advance(&ctx,BUDGET,false,false,false).unwrap(),Pause::Prompt);
    assert_eq!(p.position(),(1,3));
    assert_eq!(p.advance(&ctx,BUDGET,false,true,false).unwrap(),Pause::Complete);
    let result=p.finish().unwrap();
    assert_eq!(result.dimensions(),[7,13]);
    assert_eq!(result.active_layer().pixels.pixel(0,0),[1001,12345,65432,65535]);
    assert_eq!(d.stored_tiles(),0);
    assert_eq!(d.dimensions(),[13,7]);
}
#[test]
fn runtime_errors_and_partial_sessions_cannot_commit(){
    let ctx=Context::standalone();
    let original=sample();
    let mut player=Playback::new(original.clone(),recipe(vec![fill(),cmd("paste")]),Colors::default(),0,false).unwrap();
    assert!(player.advance(&ctx,BUDGET,false,false,false).is_err());
    assert!(player.finish().is_err());
    assert!(run(original.clone(),recipe(vec![fill()]),Colors::default(),1,&ctx).is_err());
    assert_eq!(original.stored_tiles(),0);
    assert!(run(original,recipe(vec![cmd("paste")]),Colors::default(),BUDGET,&ctx).is_err());
}
#[test]
fn v1_alpha_bytes_cross_tile_boundary_and_detect_truncation(){
    let ctx=Context::standalone();
    let size=[EDGE+7,3];
    let mut mask=Selection::new(size,0);
    mask.row_mut(EDGE-1,1)[0]=178;
    mask.row_mut(EDGE,1)[0]=53248;
    let mut encoded=store_mask(&mask,BUDGET,&ctx).unwrap();
    assert_eq!(encoded["depth"],16);
    let op=json!({"kind":"selection","source":"alpha","mode":"replace","area":encoded});
    let doc=Document::new(size[0],size[1],Depth::Sixteen).unwrap();
    let new=run(doc.clone(),recipe(vec![Step::new("选区",op)]),Colors::default(),BUDGET,&ctx).unwrap();
    let got=new.selection.unwrap();
    assert_eq!(got.value(EDGE-1,1),178);
    assert_eq!(got.value(EDGE,1),53248);
    assert_eq!(got.value(EDGE,2),0);
    encoded["alpha"]="AAAA".into();
    let op=json!({"kind":"selection","source":"alpha","mode":"replace","area":encoded});
    assert!(run(doc,recipe(vec![Step::new("损坏",op)]),Colors::default(),BUDGET,&ctx).is_err());
    let exact=Selection::new(size,257);
    assert!(store_mask(&exact,BUDGET,&ctx).unwrap()["depth"].is_null());
    assert!(store_mask(&exact,1,&ctx).is_err());
}
#[test]
fn percent_region_and_channel_roundtrip_limit_fill(){
    let doc=play(vec![
        Step::new("矩形",json!({"kind":"region","shape":"rect","points":[{"x":0,"y":0},{"x":50,"y":100}],"percent":true,"mode":"replace","antialias":true})),
        Step::new("存储",json!({"kind":"saveSelection","name":"通道","mode":"replace"})),
        cmd("none"),
        Step::new("载入",json!({"kind":"selection","source":"stored","name":"通道","mode":"replace"})),
        fill()
    ]);
    assert_eq!(doc.active_layer().pixels.pixel(1,3),[1001,12345,65432,65535]);
    assert_eq!(doc.active_layer().pixels.pixel(12,2)[3],0);
    assert!((32000..33500).contains(&doc.active_layer().pixels.pixel(6,1)[3]));
}
#[test]
fn multi_layer_properties_and_local_clipboard(){
    let d=play(vec![fill(),cmd("copy"),cmd("paste"),cmd("allLayers"),
        Step::new("降低不透明度",json!({"kind":"layer","patch":{"opacity":0.5,"blend":"multiply"}}))]);
    assert_eq!(d.layers.len(),2);
    assert!(d.layers.iter().all(|l|l.opacity==32768&&l.blend.code()=="multiply"));
    assert_eq!(d.active_layer().pixels.pixel(3,4),[1001,12345,65432,65535]);
}
#[test]
fn relative_size_and_affine_selection_are_bounded(){
    let d=play(vec![Step::new("调整大小",json!({"kind":"resize","mode":"percent","width":200,"height":200})),cmd("all"),
        Step::new("移动选区",json!({"kind":"moveSelection","x":2,"y":0}))]);
    assert_eq!(d.dimensions(),[26,14]);
    let mask=d.selection.unwrap();
    assert_eq!(mask.value(0,0),0);
    assert_eq!(mask.value(2,0),65535);
}
#[test]
fn native_samples_are_deterministic_and_have_no_embedded_resources(){
    let spec=StrokeSpec{brush:Brush{size:3.,pressure_size:false,..Brush::default()},tool:Tool::Brush,color:[400,12123,900,65535],seed:4};
    let op=json!({"kind":"paint","native":spec,"points":[{"x":2,"y":3,"p":1},{"x":10,"y":3,"p":1}]});
    let d=play(vec![Step::new("笔画",op.clone())]);
    assert!(d.active_layer().pixels.pixel(4,3)[3]>0);
    let next=play(vec![Step::new("笔画",op)]);
    assert_eq!(next.active_layer().pixels.pixel(6,3),d.active_layer().pixels.pixel(6,3));
}
#[test]
fn atn_roundtrip_rejects_truncation_and_unsupported_exports(){
    let mut set=Set::new("示例 🎨");
    set.items.push(recipe(vec![cmd("duplicate"),cmd("stamp"),Step::new("暂停",json!({"kind":"stop","text":"检查","resume":true}))]));
    let bytes=atn::write(&set).unwrap();
    let book=Book::read(&bytes,true).unwrap();
    assert_eq!(book.current().name,"示例 🎨");
    let steps=&book.selected().unwrap().steps;
    assert_eq!(steps[0].op["id"],"duplicate");
    assert_eq!(steps[1].op["id"],"stamp");
    assert_eq!(steps[2].op["text"],"检查");
    for len in 0..bytes.len(){assert!(Book::read(&bytes[..len],true).is_err());}
    set.items[0].steps.push(fill());
    assert!(atn::write(&set).is_err());
}
#[test]
fn batch_sanitizes_names_skips_errors_and_never_overwrites(){
    let folder=tempfile::tempdir().unwrap();
    let path=folder.path().join("outputs.zip");
    let ctx=Context::standalone();
    let options=BatchOptions{prefix:"../前缀/".into(),..Default::default()};
    let batch=Batch{inputs:vec![Item::Current("A.png".into(),Box::new(sample())),
        Item::File(folder.path().join("missing.png")),Item::Current("a.png".into(),Box::new(sample()))],
        recipe:recipe(vec![fill()]),colors:Colors::default(),options};
    let report=batch.write(&path,BUDGET,&ctx,|_|{}).unwrap();
    assert_eq!(report.succeeded,2);
    assert!(report.records[1].error.is_some());
    let mut zip=zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
    assert_eq!(zip.len(),3);
    assert!(zip.file_names().all(|s|!s.contains(['\\','/'])));
    assert_eq!(zip.file_names().map(str::to_lowercase).collect::<std::collections::HashSet<_>>().len(),3);
    let mut report=String::new();
    zip.by_name("批处理记录.json").unwrap().read_to_string(&mut report).unwrap();
    assert!(!report.contains(&folder.path().to_string_lossy().to_string()));
    drop(zip);
    let before=std::fs::read(&path).unwrap();
    assert!(batch.write(&path,BUDGET,&ctx,|_|{}).is_err());
    assert_eq!(std::fs::read(path).unwrap(),before);
}
#[test]
fn failed_batch_leaves_no_partial_archive_or_staging_files(){
    let folder=tempfile::tempdir().unwrap();
    let path=folder.path().join("outputs.zip");
    let ctx=Context::standalone();
    let batch=Batch{inputs:vec![Item::Current("图像".into(),Box::new(sample()))],
        recipe:recipe(vec![fill()]),colors:Colors::default(),options:BatchOptions{limit:1,..Default::default()}};
    assert!(batch.write(&path,BUDGET,&ctx,|_|{}).is_err());
    assert!(!path.exists());
    assert_eq!(folder.path().read_dir().unwrap().count(),0);
}
