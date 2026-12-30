//! Independent archive fixtures. No external accounts, private workspaces
//! or pre-existing image files are involved in these tests.
use super::*;
use mousedraw_refine::{self as refine,Board,Candidate,Frame,Mask,Project};
use std::sync::Arc;

const AREA:[i32;4]=[0,0,2,1];

fn complete()->Value{
    let mut v=base();
    v["width"]=json!(2);
    v["layers"][0]["note"]=json!("novel:face");
    let rect=json!({"x":0,"y":0,"w":2,"h":1});
    v["extra"]=json!({
        "boxes":[{"id":"face","x":0,"y":0,"w":2,"h":1,"locked":true,"seed":"23","own":true,"extraSource":"A"}],
        "nai":{
            "width":8,"height":4,"sourceWidth":2,"sourceHeight":1,"scale":4,
            "source":0,"matte":0,"settings":{"globalPrompt":"示例","modelFamily":"demo","drawGrid":true},
            "boxes":[{"id":"face","name":"工作台","x":1,"y":1,"w":4,"h":2,
                "selectedResultId":"b","previewMode":"result",
                "link":{"layerId":"a","size":{"width":2,"height":1},"rect":rect,"data":0,"paint":{"rect":rect,"data":0}},
                "mask":{"rect":rect,"data":0,"enabled":true},
                "displayMask":{"rect":rect,"data":0,"enabled":false},
                "lockArea":{"rect":rect,"data":0},"lockImage":{"rect":rect,"data":0},
                "candidates":[{"id":"a","rect":rect,"data":0,"params":{"seed":0}},
                              {"id":"b","rect":rect,"data":0,"params":{"seed":4294967295u32}}]
            }]
        },"drawingState":{"opaque":{"keep":[1,7]}}
    });
    v
}
fn archive(mut root:Value,image:Vec<u8>)->Vec<u8>{
    root["assets"]=json!([{"size":image.len(),"parts":[1]}]);
    fixture(root,&[&[0]],&[vec![0,7,8,42,255],image],&[])
}

#[test]
fn damaged_current_candidate_does_not_discard_the_workbench_or_healthy_settings(){
    let mut root=complete();
    let image=png();
    root["extra"]["nai"]["boxes"][0]["candidates"][1]["data"]=json!(1);
    let second=png_variant(92);
    root["assets"]=json!([{"size":image.len(),"parts":[1]},{"size":second.len(),"parts":[2]}]);
    let mut bytes=fixture(root,&[&[0]],&[vec![0,7,8,42,255],image.clone(),second],&[]);
    open(&bytes,false).expect("intact workbench with two distinct images");
    *bytes.last_mut().unwrap()^=1;
    assert!(open(&bytes,false).is_err());
    let result=open(&bytes,true).unwrap();
    let ctx=Context::standalone();
    let dir=tempdir().unwrap();
    let path=dir.path().join("repaired.mds");
    write(&path,&result.doc,&[],&ctx).unwrap();
    for d in [result.doc,load(&path)]{
        let p=Project::read(&d).unwrap();
        let board=p.board.unwrap();
        assert_eq!(board.source.as_deref(),Some(image.as_slice()));
        assert_eq!(board.boxes.len(),1);
        let frame=&board.boxes[0];
        assert_eq!(frame.candidates.len(),1);
        assert_eq!(frame.candidates[0].id,"a");
        assert_eq!(frame.candidates[0].params["seed"],0);
        assert!(frame.mask.is_some());
        assert_eq!(p.boxes[0].extra["extraSource"],"A");
    }
}

#[test]
fn workspace_and_canvas_candidates_remain_distinct_across_legacy_and_native_saves(){
    let source=archive(complete(),png());
    let mut d=open(&source,false).unwrap().doc;
    let mut project=Project::read(&d).unwrap();
    assert_eq!(project.boxes[0].area,AREA);
    assert_eq!(project.boxes[0].extra["extraSource"],"A");
    assert_eq!(refine::candidates(&d,"face"),[d.active]);
    let b=project.board.as_mut().unwrap();
    let f=&mut b.boxes[0];
    assert_eq!(f.area,[1,1,4,2]);
    assert_eq!(f.current().unwrap().params["seed"],u32::MAX);
    assert_eq!(f.link.as_ref().unwrap().layer_id,"a");
    assert!(Arc::ptr_eq(&f.current().unwrap().data,b.source.as_ref().unwrap()));
    assert!(!f.display_mask.as_ref().unwrap().enabled);
    f.select(Some("a")).unwrap();
    project.write(&mut d).unwrap();
    let ctx=Context::standalone();
    let raw=mousedraw_mds::encode_embedded(&d,LIMIT,&ctx).unwrap();
    let d=mousedraw_mds::decode_with_limit(&raw,LIMIT,&ctx).unwrap();
    let dir=tempdir().unwrap();
    let path=dir.path().join("workspace.mds");
    write(&path,&d,&[],&ctx).unwrap();
    let reopened=load(&path);
    let p=Project::read(&reopened).unwrap();
    assert_eq!(p.board,project.board);
    assert_eq!(p.boxes,project.boxes);
    let root:Value=serde_json::from_str(&reopened.metadata[manifest::ROOT]).unwrap();
    assert_eq!(root["extra"]["drawingState"]["opaque"]["keep"][1],7);
    assert_eq!(reopened.assets.len(),1);
    assert_eq!(refine::candidates(&reopened,"face"),[reopened.active]);
}

#[test]
fn a_removed_alternative_does_not_displace_the_other_masks_and_pattern_tile(){
    use mousedraw_fill::{self as fill,Spec,Swatch,Work};
    let ctx=Context::standalone();
    let mut d=Document::new(2,1,Depth::Sixteen).unwrap();
    d.paper=None;
    let mut board=Board::new([2,1]);
    board.source=Some(png().into());
    let mut frame=Frame::new(AREA);
    frame.mask=Some(Mask::new(png().into(),AREA));
    frame.push(Candidate::new(png().into(),AREA)).unwrap();
    let keep=Candidate::new(png().into(),AREA);
    frame.push(keep.clone()).unwrap();
    board.boxes.push(frame);
    let mut p=Project::default();p.board=Some(board);
    p.write(&mut d).unwrap();
    let mut tile=Tiles::default();
    let pixel=[145,22017,61234,3011];
    tile.row_mut(0,0,2)[0]=pixel;
    let mut spec=Spec::swatch(Swatch::new("图案".into(),[2,1]));
    fill::embed(&mut d,&mut spec,&tile,&mut Work::new(&ctx,8<<20)).unwrap();
    fill::save(d.active_mut(),&spec).unwrap();
    let mut p=Project::read(&d).unwrap();
    p.board.as_mut().unwrap().boxes[0].candidates.remove(0);
    p.write(&mut d).unwrap();
    assert!(d.assets[&assets::key(2)].is_empty());
    assert_eq!(d.assets.len(),5);
    let before=d.clone();
    let tmp=tempdir().unwrap();
    let file=tmp.path().join("picture-and-tile.mds");
    write(&file,&d,&[],&ctx).unwrap();
    let loaded=load(&file);
    assert_eq!(loaded.assets.len(),4);
    let saved=Project::read(&loaded).unwrap().board.unwrap();
    assert_eq!(saved.boxes[0].current(),Some(&keep));
    assert_eq!(saved.boxes[0].mask.as_ref().unwrap().data.as_ref(),png());
    let recipe=fill::open(loaded.active_layer()).unwrap();
    let layer=fill::pattern_tile(&loaded,&recipe,&mut Work::new(&ctx,8<<20)).unwrap().unwrap();
    assert_eq!(layer.pixel(0,0),pixel);
    assert_eq!(d.metadata,before.metadata);
    for (key,value) in &d.assets{assert!(Arc::ptr_eq(value,&before.assets[key]));}
}
#[test]
fn imported_settings_and_compatibility_output_strip_private_fields_in_the_refinement_scope_only(){
    let mut v=complete();
    v["extra"]["nai"]["settings"]["unrecognized"]=json!({"authToken":"sample","strength":0.33});
    v["extra"]["boxes"][0]["prompt"]=json!("Bearer synthetic-string");
    let result=open(&archive(v,png()),false).unwrap();
    assert!(result.warnings.iter().any(|s|s.contains("凭据")));
    let mut d=result.doc;
    let mut clean:Value=serde_json::from_str(&d.metadata[manifest::ROOT]).unwrap();
    assert!(clean["extra"]["nai"]["settings"]["unrecognized"].get("authToken").is_none());
    assert_eq!(clean["extra"]["nai"]["settings"]["unrecognized"]["strength"],0.33);
    assert_eq!(clean["extra"]["boxes"][0]["prompt"],"");
    clean["extra"]["nai"]["boxes"][0]["candidates"][1]["params"]["cookie"]=json!("synthetic-token");
    d.metadata.insert(manifest::ROOT.into(),clean.to_string().into());
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("filtered.mds");
    write(&path,&d,&[],&Context::standalone()).unwrap();
    let data=fs::read(path).unwrap();
    assert!(!data.windows(b"synthetic-token".len()).any(|part|part==b"synthetic-token"));
    assert!(d.metadata[manifest::ROOT].contains("synthetic-token"));
}
#[test]
fn damaged_images_and_attachments_borrowed_from_a_different_role_are_not_accepted(){
    let mut raw=png();
    raw[18]^=1;
    assert!(open(&archive(complete(),raw),false).is_err());
    let mut shared=complete();
    shared["referenceBoard"]=json!({"photos":[{"data":0,"thumb":0}]});
    assert!(open(&archive(shared,png()),false).is_err());
    let mut missing=complete();
    missing["extra"]["nai"]["boxes"][0]["mask"]["data"]=json!(2);
    assert!(open(&archive(missing,png()),false).is_err());
    let mut mismatched=complete();
    mismatched["extra"]["nai"]["boxes"][0]["link"]["rect"]["w"]=json!(1);
    assert!(open(&archive(mismatched,png()),false).is_err());
}
