//! Tiny independent MDS 1 strips. The low bytes differ from their high
//! bytes and the leftmost transparent pixel has non-black colour.
use super::*;
use mousedraw_canvas::{Editor,history::comps::EDGE_PREFIX};

const LEFT:[u8;9]=[1,4,37,2,0,1,2,3,230];
const LOW:[u8;9]=[1,7,8,11,0,33,47,6,42];
const MASK:[u8;9]=[1,0,0,0,0,0,0,0,226];
const FINE:[u8;9]=[1,0,0,0,0,0,0,0,85];

fn old(depth:Depth)->Document{
    let mut d=Document::new(9,6,depth).unwrap();
    d.paper=None;
    let l=d.active_mut();
    l.pixels.row_mut(4,2,9)[0]=[257,514,1285,65535];
    l.mask=Some(Tiles::default());
    l.mask_default=65535;
    l.mask_linked=true;
    l.metadata.insert(effect::OLD_ROW.into(),json!({"image":5,"mask":6,"keep":{"raw":[3,1,4]}}).to_string().into());
    let mut other=Layer::empty(2,"Untouched");
    other.metadata.insert(effect::OLD_ROW.into(),json!({"image":9,"preserve":17}).to_string().into());
    d.layers.push(other);
    let deep=depth==Depth::Sixteen;
    d.metadata.insert("mds1.root".into(),json!({
        "width":9,"height":6,"depth":if deep{16}else{8},
        "margins":{
            "5":[{"x":-2,"y":1,"w":2,"h":1,"attachment":0,"other":45}],
            "6":[{"x":-2,"y":1,"w":2,"h":1,"attachment":1}]
        }
    }).to_string().into());
    let lengths=if deep{vec![9,9]}else{vec![9]};
    d.metadata.insert("mds1.parts".into(),json!([lengths,lengths]).to_string().into());
    for (slot,(top,low)) in [(LEFT,LOW),(MASK,FINE)].into_iter().enumerate(){
        let mut bytes=top.to_vec();
        if deep{bytes.extend(low);}
        d.assets.insert(format!("mds1.asset.{slot}"),bytes.into());
    }
    d
}
fn check(d:&Document,depth:Depth,left:u32,right:u32){
    check_with_row(d,depth,left,right,json!({"keep":{"raw":[3,1,4]}}))
}
fn check_with_row(d:&Document,depth:Depth,left:u32,right:u32,expected:serde_json::Value){
    let l=d.active_layer();
    let deep=depth==Depth::Sixteen;
    let hidden=if deep{[1031,9480,523,0]}else{rgba16([4,37,2,0])};
    let ink=if deep{[289,559,774,58922]}else{rgba16([1,2,3,230])};
    assert_eq!(l.pixels.pixel(left,1),hidden);
    assert_eq!(l.pixels.pixel(right,1),ink);
    assert_eq!(l.mask_weight(left,1),0);
    assert_eq!(l.mask_weight(right,1),if deep{57941}else{58082});
    assert_eq!(l.mask_weight(3,1),65535);
    let row:serde_json::Value=serde_json::from_str(&l.metadata[effect::OLD_ROW]).unwrap();
    assert_eq!(row,expected);
}
fn reopen(d:&Document,ctx:&Context)->Document{
    let saved=mousedraw_mds::encode(d,1,ctx).unwrap();
    mousedraw_mds::decode_with_limit(&saved,CAP,ctx).unwrap()
}
#[test]
fn ordinary_strips_expand_losslessly_and_undo_redo_never_replay_over_new_paint(){
    let ctx=Context::standalone();
    for depth in [Depth::Eight,Depth::Sixteen]{
        let src=old(depth);
        let mut e=Editor::new(src.clone());
        e.edit("扩图",|d|Layout::canvas([9,6],[11,6],[2,0]).apply(d,&mut Work::new(&ctx,CAP))).unwrap();
        check(e.doc(),depth,0,1);
        assert_eq!(e.doc().layer(2).unwrap().metadata,src.layer(2).unwrap().metadata);
        assert_eq!(e.doc().assets,src.assets);
        assert_eq!(e.doc().metadata["mds1.root"],src.metadata["mds1.root"]);
        assert!(e.undo());
        assert_eq!(e.doc().active_layer().metadata,src.active_layer().metadata);
        assert_eq!(e.doc().dimensions(),[9,6]);
        assert!(e.redo());
        let mut d=reopen(e.doc(),&ctx);
        check(&d,depth,0,1);
        d.active_mut().pixels.row_mut(1,1,11)[0]=[2056,1028,0,65535];
        let mut d=reopen(&d,&ctx);
        Layout::canvas([11,6],[12,6],[1,0]).apply(&mut d,&mut Work::new(&ctx,CAP)).unwrap();
        assert_eq!(d.active_layer().pixels.pixel(2,1),[2056,1028,0,65535]);
        assert_eq!(d.active_layer().pixels.pixel(0,1),CLEAR);
        assert_eq!(d.assets,src.assets);
    }
}

#[test]
fn masks_and_transparent_rgb_follow_a_flip_then_reopen_on_the_opposite_side(){
    let ctx=Context::standalone();
    for depth in [Depth::Eight,Depth::Sixteen]{
        let mut d=old(depth);
        if depth==Depth::Eight{change_depth(&mut d,Depth::Sixteen,&mut Work::new(&ctx,CAP)).unwrap();}
        Layout::turn([9,6],Basis::FlipX).apply(&mut d,&mut Work::new(&ctx,CAP)).unwrap();
        assert!(d.assets.keys().any(|k|k.starts_with(EDGE_PREFIX)));
        let mut d=reopen(&d,&ctx);
        Layout::canvas([9,6],[11,6],[0,0]).apply(&mut d,&mut Work::new(&ctx,CAP)).unwrap();
        check(&d,depth,10,9);
        assert!(!d.assets.keys().any(|k|k.starts_with(EDGE_PREFIX)));
    }
}

#[test]
fn moving_only_an_unlinked_mask_keeps_the_pixels_and_their_legacy_reference(){
    let ctx=Context::standalone();
    let mut d=old(Depth::Sixteen);
    d.active_mut().mask_linked=false;
    let row=|d:&Document|serde_json::from_str::<serde_json::Value>(&d.active_layer().metadata[effect::OLD_ROW]).unwrap();
    assert_eq!(row(&d),json!({"image":5,"mask":6,"keep":{"raw":[3,1,4]}}));
    let pixels=d.active_layer().pixels.clone();
    let field=tx::Field::mapped(tx::canvas(d.dimensions()),tx::Matrix::translation([2.,0.])).unwrap();
    tx::apply(&mut d,&[],&field,tx::Options{scope:tx::Scope::Mask,..Default::default()},
        &mut Work::new(&ctx,CAP)).unwrap();
    assert_eq!(d.active_layer().mask_weight(1,1),57941);
    assert!(d.active_layer().pixels.same(&pixels));
    // Layer translations persist separate image and mask positions. A
    // page-layout edit above leaves both absent when no comp was captured.
    let mask_only=json!({"image":5,"keep":{"raw":[3,1,4]},
        "compOrigin":{"x":0.0,"y":0.0},"maskOrigin":{"x":2.0,"y":0.0}});
    assert_eq!(row(&d),mask_only);
    let mut d=reopen(&d,&ctx);
    assert_eq!(row(&d),mask_only);
    assert!(!d.active_layer().mask_linked);
    assert_eq!(d.active_layer().pixels.pixel(4,2),[257,514,1285,65535]);
    tx::apply(&mut d,&[],&field,tx::Options::default(),&mut Work::new(&ctx,CAP)).unwrap();
    let both=json!({"keep":{"raw":[3,1,4]},
        "compOrigin":{"x":2.0,"y":0.0},"maskOrigin":{"x":2.0,"y":0.0}});
    check_with_row(&d,Depth::Sixteen,0,1,both.clone());
    check_with_row(&reopen(&d,&ctx),Depth::Sixteen,0,1,both);
}

#[test]
fn malformed_aliases_or_insufficient_memory_leave_both_roles_and_all_sources_in_place(){
    let ctx=Context::standalone();
    for case in 0..5{
        let mut d=old(Depth::Sixteen);
        match case{
            0=>{d.assets.insert("mds1.asset.1".into(),vec![255;18].into());}
            1=>{d.active_mut().metadata.insert(format!("{EDGE_PREFIX}pixels"),"\"invalid\"".into());}
            2=>{
                let mut root:serde_json::Value=serde_json::from_str(&d.metadata["mds1.root"]).unwrap();
                root["referenceBoard"]=json!({"photos":[{"data":1}]});
                d.metadata.insert("mds1.root".into(),root.to_string().into());
            }
            3=>{
                let mut root:serde_json::Value=serde_json::from_str(&d.metadata["mds1.root"]).unwrap();
                root["margins"]["6"][0]["x"]=0.into();
                d.metadata.insert("mds1.root".into(),root.to_string().into());
            }
            _=>{}
        }
        let before=d.clone();
        let budget=if case==4{300}else{CAP};
        assert!(object::prepare_canvas(&mut d,false,budget,&ctx).is_err());
        assert_eq!(d.metadata,before.metadata);
        assert_eq!(d.assets,before.assets);
        assert_eq!(d.active_layer().metadata,before.active_layer().metadata);
        assert!(d.active_layer().pixels.same(&before.active_layer().pixels));
        assert!(d.active_layer().mask.as_ref().unwrap().same(before.active_layer().mask.as_ref().unwrap()));
    }
}
