use super::*;
use mousedraw_typography::{
    self as typography,Spec,CharacterPatch,ParagraphPatch,Range,Ruby,Align,Envelope,TextPath,
    METRICS,TEXT,
};

fn spec()->Spec {
    let mut s=Spec{
        value:"春🙂夜\nAB".into(),x:12.25,y:-3.5,box_width:83.,box_height:61.,clip_box:true,
        matrix:[1.25,-0.25,0.75,1.], ..Spec::default()
    };
    s.set_character(Range::new(1,3),CharacterPatch{
        color:Some("#fa8963".into()),underline:Some(true),weight:Some(true),..Default::default()
    });
    s.set_paragraph(Range::new(5,7),ParagraphPatch{align:Some(Align::Right),..Default::default()});
    s.ruby.push(Ruby{start:0,end:1,text:"はる".into(),size:0.5});
    s.validate().unwrap();
    s
}

fn layer_data(s:&Spec,guides:bool)->Document {
    let mut d=Document::new(96,64,Depth::Sixteen).unwrap();
    d.paper=None;
    let l=d.active_mut();
    l.metadata.insert(TEXT.into(),serde_json::to_string(s).unwrap().into());
    l.metadata.insert(manifest::ROW.into(),json!({"id":"type","note":"kept","future":{"v":7}}).to_string().into());
    if guides {
        l.metadata.insert(METRICS.into(),json!({
            "frame":[0,0,83,61],"baselines":[[[0,25],[59,25]],[[0,54],[77,54]]]
        }).to_string().into());
    }
    // Independent stored appearance. No system fonts or rasterizer needed.
    l.pixels.row_mut(3,5,96)[..3].copy_from_slice(&[
        [34,65000,2131,0],[11,718,30026,53],[5,57,257,65535]
    ]);
    d
}

fn save(d:&Document)->(Value,Vec<u8>){
    let temp=tempdir().unwrap();
    let file=temp.path().join("typeset.mds");
    write(&file,d,&png(),&Context::standalone()).unwrap();
    let data=fs::read(file).unwrap();
    let start=48+u32_at(&data,20);
    let root=serde_json::from_slice(&data[start..start+u32_at(&data,16)]).unwrap();
    (root,data)
}

#[test]
fn edited_text_restores_actual_utf16_runs_metrics_and_color_without_resurrecting_rasterized_type(){
    let s=spec();
    let d=layer_data(&s,true);
    assert!(compatibility_note(&d).unwrap().contains("文字"));
    let (root,archive)=save(&d);
    let visible=&root["layers"][0]["text"];
    assert_eq!(visible["value"],s.value);
    assert_eq!(visible["font"],s.character.font);
    assert_eq!(visible["runs"][0]["start"],1);
    assert_eq!(visible["runs"][0]["end"],3);
    assert_eq!(visible["runs"][0]["style"]["weight"],true);
    assert_eq!(visible["paragraphs"][0]["style"]["align"],"right");
    assert_eq!(visible["ruby"][0]["text"],"はる");
    assert_eq!(visible["matrix"],json!([1.25,-0.25,0.75,1.0]));
    let read=open(&archive,false).unwrap().doc;
    let ctx=Context::standalone();
    let native=mousedraw_mds::encode(&read,1,&ctx).unwrap();
    let mut current=mousedraw_mds::decode_with_limit(&native,LIMIT,&ctx).unwrap();
    assert_eq!(typography::read(current.active_layer()).unwrap(),s);
    for key in [TEXT,METRICS] {
        assert_eq!(current.active_layer().metadata[key],d.active_layer().metadata[key]);
    }
    assert_eq!(&current.active_layer().pixels.row(3,5,96)[..3],&d.active_layer().pixels.row(3,5,96)[..3]);
    typography::transform(current.active_mut(),[1.,0.,0.,1.,10.,-2.]).unwrap();
    let (next,bytes)=save(&current);
    assert_eq!(next["layers"][0]["text"]["x"],22.25);
    let mut moved=open(&bytes,false).unwrap().doc;
    assert_eq!(moved.active_layer().metadata[METRICS],d.active_layer().metadata[METRICS]);
    assert!(typography::rasterize(moved.active_mut()).unwrap());
    let (plain,raster)=save(&moved);
    assert!(plain["layers"][0].get("text").is_none());
    assert!(plain["layers"][0][manifest::STATE].get("nativeType").is_none());
    assert_eq!(plain["layers"][0]["future"]["v"],7);
    assert!(!typography::is_text(open(&raster,false).unwrap().doc.active_layer()));
}

#[test]
fn an_old_editor_changing_a_run_supersedes_cached_baselines(){
    let (_,mut bytes)=save(&layer_data(&spec(),true));
    let start=48+u32_at(&bytes,20);
    let data=&mut bytes[start..];
    let at=data.windows(7).position(|w|w==b"#fa8963").unwrap();
    data[at..at+7].copy_from_slice(b"#483d11");
    crc(&mut bytes);
    let edited=open(&bytes,false).unwrap();
    assert!(edited.warnings.iter().any(|w|w.contains("原生文字基线")));
    let layer=edited.doc.active_layer();
    assert!(!layer.metadata.contains_key(TEXT) && !layer.metadata.contains_key(METRICS));
    let spec=typography::read(layer).unwrap();
    assert_eq!(spec.character_at(1).color,"#483d11");
    assert_eq!(save(&edited.doc).0["layers"][0]["text"]["runs"][0]["style"]["color"],"#483d11");
}

#[test]
fn all_native_envelopes_and_an_elliptic_path_keep_their_editable_parameters(){
    for kind in Envelope::ALL {
        let mut s=spec();
        s.vertical=true;
        s.warp.style=kind;
        s.warp.bend=-0.37;
        if kind==Envelope::None {
            s.path=Some(TextPath::new(15.,true));
        }
        let (root,data)=save(&layer_data(&s,false));
        assert_eq!(root["layers"][0]["text"]["vertical"],true);
        let copy=open(&data,false).unwrap().doc;
        assert!(copy.active_layer().metadata.contains_key(TEXT));
        assert_eq!(typography::read(copy.active_layer()).unwrap(),s);
        assert!(!copy.active_layer().metadata.contains_key(METRICS));
    }
}

#[test]
fn incompatible_font_or_a_split_surrogate_cannot_be_silently_reflowed(){
    let temp=tempdir().unwrap();
    let path=temp.path().join("incompatible.mds");
    for i in 0..4 {
        let mut s=spec();
        match i {
            0=>s.character.font="x".repeat(161),
            1=>s.runs[0].end=2,
            2=>s.value.insert(0,'\r'),
            _=>s.character.font="Unstable'Family".into(),
        }
        let d=layer_data(&s,false);
        let error=write(&path,&d,&png(),&Context::standalone()).unwrap_err();
        assert!(error.contains("MDS 2"));
        assert!(!path.exists());
    }
}

#[test]
fn moving_imported_text_remains_editable_and_does_not_strip_another_layers_extensions(){
    let mut root=base();
    let row=json!({"value":"旧文字","x":2.25,"y":0.5,"font":"sans-serif",
        "size":12,"spacing":1.25,"stroke":0});
    let mut other=row.clone();
    other["bubble"]=json!({"kind":"cloud","future":{"shape":7}});
    root["layers"]=json!([
        {"id":"a","image":0,"text":row,"future":{"note":45}},
        {"id":"b","image":1,"text":other,"visible":false}
    ]);
    let input=fixture(root,&[&[0],&[1]],&[vec![0,23,57,19,0],vec![0,6,19,0,0]],&[]);
    let mut imported=open(&input,false).unwrap().doc;
    assert!(typography::transform(imported.active_mut(),[1.,0.,0.,1.,3.,4.]).unwrap());
    let (out,bytes)=save(&imported);
    assert_eq!(out["layers"][0]["text"]["value"],"旧文字");
    assert_eq!(out["layers"][0]["text"]["x"],5.25);
    assert_eq!(out["layers"][0]["future"]["note"],45);
    assert_eq!(out["layers"][1]["text"],other);
    let got=open(&bytes,false).unwrap().doc;
    assert_eq!(typography::read(got.active_layer()).unwrap().y,4.5);
    assert_eq!(got.layers[1].pixels.pixel(0,0),rgba16([6,19,0,0]));
    assert!(!got.layers[1].visible);
}
