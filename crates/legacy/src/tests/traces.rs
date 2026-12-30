//! Independent legacy records and a view of the directory an old reader sees.
use super::*;
use crate::traces::INDEX;
use mousedraw_canvas::Editor;

fn rows(depth:Depth)->Value{
    let mut meta=base();
    meta["depth"]=json!(if depth==Depth::Eight{8}else{16});
    meta["layers"]=json!([
        {"id":"a","name":"Ink","image":0,"mouseDrawRustV1":{"id":"91"}},
        {"id":"b","name":"Erase","image":1,"mouseDrawRustV1":{"id":"72"}}
    ]);
    meta["recentInk"]=json!(["brush-event-1","brush-event-2"]);
    let mut events=Vec::new();
    for (n,key,action) in [(1,"a","paint"),(2,"b","erase"),(3,"a","undo")]{
        events.push(json!({
            "id":format!("00000000-0000-0000-0000-{n:012}"),
            "author":"01234567-89ab-cdef-0123-456789abcdef",
            "layer":key,"kind":action,"runs":"AAE=","ink":-1,"flow":"AA==","future":{"v":n}
        }));
    }
    meta["coInk"]=json!({"w":1,"h":1,"events":events,"unknown":"keep"});
    meta
}

fn source(depth:Depth)->Vec<u8>{
    let streams=if depth==Depth::Eight{2}else{4};
    fixture(rows(depth),&[&[0][..],&[1][..],&[2][..],&[3][..]][..streams],
        &[vec![0,12,43,23,0],vec![0,1,2,3,199],vec![0,3,5,6,0],vec![0,6,7,8,55]][..streams],&[])
}

fn save(doc:&Document)->(Value,Document){
    let ctx=Context::standalone();
    let temp=tempdir().unwrap();
    let path=temp.path().join("compat.mds");
    write(&path,doc,&png(),&ctx).unwrap();
    let bytes=fs::read(&path).unwrap();
    let pos=48+u32_at(&bytes,20);
    let root=serde_json::from_slice(&bytes[pos..pos+u32_at(&bytes,16)]).unwrap();
    (root,load(&path))
}

#[test]
fn metadata_reorder_duplicate_and_native_reopen_do_not_change_the_original_event_owner(){
    let ctx=Context::standalone();
    for depth in [Depth::Eight,Depth::Sixteen]{
        let mut doc=open(&source(depth),false).unwrap().doc;
        assert!(doc.metadata.contains_key(INDEX));
        assert_eq!(doc.active,91);
        doc.active_mut().name="Reordered".into();
        doc.active_mut().visible=false;
        doc.active_mut().opacity=43120;
        let mut duplicate=doc.active_layer().clone();
        duplicate.id=7;
        doc.layers.reverse();
        doc.layers.insert(0,duplicate);
        let native=mousedraw_mds::encode_embedded(&doc,LIMIT,&ctx).unwrap();
        let reopened=mousedraw_mds::decode_with_limit(&native,LIMIT,&ctx).unwrap();
        let (raw,copy)=save(&reopened);
        let original=rows(depth);
        assert_eq!(raw["coInk"],original["coInk"]);
        assert_eq!(raw["recentInk"],original["recentInk"]);
        assert_eq!(raw["layers"][2]["id"],"a");
        assert_ne!(raw["layers"][0]["id"],"a");
        assert!(raw[manifest::STATE]["inactiveCoInkV1"].is_null());
        assert_eq!(save(&copy).0["coInk"],original["coInk"]);
    }
}

#[test]
fn changed_transparent_values_only_detach_the_affecting_events_and_undo_restores_them(){
    for depth in [Depth::Eight,Depth::Sixteen]{
        let initial=rows(depth);
        let original=open(&source(depth),false).unwrap().doc;
        let mut editor=Editor::new(original);
        editor.edit("改透明颜色",|doc|{
            let p=&mut doc.active_mut().pixels.row_mut(0,0,1)[0];
            assert_eq!(p[3],0);
            p[0]^=if depth==Depth::Eight{257}else{1};
            Ok(())
        }).unwrap();
        let (raw,copy)=save(editor.doc());
        let events=&initial["coInk"]["events"];
        assert_eq!(raw["coInk"]["events"],json!([events[1]]));
        assert_eq!(raw["coInk"]["unknown"],"keep");
        assert_eq!(raw["recentInk"],initial["recentInk"]);
        let archive=&raw[manifest::STATE]["inactiveCoInkV1"];
        assert_eq!(archive[0]["positions"],json!([[0,events[0]],[2,events[2]]]));
        assert_eq!(copy.active_layer().pixels.pixel(0,0),editor.doc().active_layer().pixels.pixel(0,0));
        let second=save(&copy).0;
        assert_eq!(&second[manifest::STATE]["inactiveCoInkV1"],archive);
        assert_eq!(second["coInk"],raw["coInk"]);
        assert!(compatibility_note(editor.doc()).unwrap().contains("协作笔迹"));
        assert!(editor.undo());
        assert_eq!(save(editor.doc()).0["coInk"],initial["coInk"]);
    }
}

#[test]
fn deletion_dimension_change_or_missing_proof_cannot_reassign_old_undo_regions(){
    let original=open(&source(Depth::Eight),false).unwrap().doc;
    let mut d=original.clone();
    d.layers.retain(|l|l.id==d.active);
    let raw=save(&d).0;
    let events=raw["coInk"]["events"].as_array().unwrap();
    assert_eq!(events.len(),2);
    assert!(events.iter().all(|e|e["layer"]=="a"));
    let mut cases=[original.clone(),original.clone(),original.clone()];
    cases[0].metadata.remove(INDEX);
    cases[1].depth=Depth::Sixteen;
    cases[2].width=2;
    for d in cases{
        let raw=save(&d).0;
        assert!(raw.get("coInk").is_none());
        assert_eq!(raw[manifest::STATE]["inactiveCoInkV1"][0]["log"],rows(Depth::Eight)["coInk"]);
    }
    assert_eq!(save(&original).0["coInk"],rows(Depth::Eight)["coInk"]);
}

#[test]
fn a_repaired_surface_cannot_resurrect_old_strokes_from_its_good_directory(){
    let mut damaged=source(Depth::Eight);
    let last=damaged.len()-1;
    damaged[last]^=1;
    let doc=open(&damaged,true).unwrap().doc;
    assert!(!doc.metadata.contains_key(INDEX));
    let raw=save(&doc).0;
    assert!(raw.get("coInk").is_none());
    assert_eq!(raw[manifest::STATE]["inactiveCoInkV1"][0]["log"],rows(Depth::Eight)["coInk"]);
}
