//! Each fixture represents a single legacy cached source, a hidden peer,
//! and an unrelated raster layer. Coordinates are deliberately asymmetric.
use super::*;
use crate::transform as tx;
use mousedraw_canvas::effect;
use mousedraw_smart as object;
use serde_json::json;
mod edges;

const CAP:usize=64<<20;
const INK:Color=[0xba14,0xff02,301,65535];
const HIDDEN:Color=[321,500,1029,0];

fn sheet(depth:Depth,margin:bool)->Document{
    let mut d=Document::new(13,8,depth).unwrap();
    d.paper=None;
    let mut cache=Tiles::default();
    cache.row_mut(2,3,13)[0]=quantize(INK,depth);
    cache.row_mut(9,4,13)[0]=quantize(HIDDEN,depth);
    d.planes.insert("mds1.plane.3".into(),cache.clone());
    d.active_mut().pixels=cache;
    d.active_mut().metadata.insert(effect::OLD_ROW.into(),
        json!({"smart":{"id":"shared","source":3,"matrix":[1,0,0,1,0,0]},"keep":7}).to_string().into());
    let mut peer=d.active_layer().clone();
    peer.id=2;
    peer.visible=false;
    peer.locked=true;
    d.layers.push(peer);
    let mut ordinary=Layer::empty(3,"Raster");
    ordinary.pixels.row_mut(4,3,13)[0]=[257,0,0,65535];
    ordinary.metadata.insert(effect::OLD_ROW.into(),r#"{"image":4,"retained":true}"#.into());
    d.layers.push(ordinary);
    if margin{
        let deep=depth==Depth::Sixteen;
        d.metadata.insert("mds1.root".into(),json!({
            "width":13,"height":8,"depth":if deep{16}else{8},
            "margins":{"3":[{"x":-2,"y":2,"w":2,"h":1,"attachment":0}]}
        }).to_string().into());
        d.metadata.insert("mds1.parts".into(),(if deep{"[[5,5]]"}else{"[[5]]"}).into());
        let mut block=vec![0,2,171,2,255];
        if deep{block.extend_from_slice(&[0,3,1,4,255]);}
        d.assets.insert("mds1.asset.0".into(),block.into());
    }
    d
}
#[test]
fn the_source_survives_flip_translation_and_resampling_in_its_original_space(){
    let ctx=Context::standalone();
    let original=sheet(Depth::Sixteen,false);
    for route in 0..3{
        let mut doc=original.clone();
        let mut work=Work::new(&ctx,CAP);
        let src=doc.dimensions();
        match route{
            0=>{
                Layout::turn(src,Basis::FlipX).apply(&mut doc,&mut work).unwrap();
                assert_eq!(doc.active_layer().pixels.pixel(10,3),INK);
                assert_eq!(doc.active_layer().pixels.pixel(3,4),HIDDEN);
                assert_eq!(doc.layer(3).unwrap().pixels.pixel(8,3),[257,0,0,65535]);
            }
            1=>{
                let field=tx::Field::mapped(tx::canvas(src),tx::Matrix::translation([1.,2.])).unwrap();
                tx::remap_document(&mut doc,&field,src,Kernel::Nearest,&mut work).unwrap();
                assert_eq!(doc.active_layer().pixels.pixel(3,5),INK);
                assert_eq!(doc.active_layer().pixels.pixel(4,7),CLEAR);
            }
            _=>{
                resize(&mut doc,[26,16],Kernel::Nearest,&mut work).unwrap();
                assert_eq!(object::info(&doc,1).unwrap().matrix.0,[2.,0.,0.,0.,2.,0.,0.,0.,1.]);
            }
        }
        let obj=object::info(&doc,1).unwrap();
        assert_eq!(obj.dimensions,src);
        assert_eq!(obj.id,object::info(&doc,2).unwrap().id);
        assert!(!doc.layer(2).unwrap().visible&&doc.layer(2).unwrap().locked);
        assert!(doc.layer(1).unwrap().pixels.same(&doc.layer(2).unwrap().pixels));
        assert_eq!(doc.layer(3).unwrap().metadata,original.layer(3).unwrap().metadata);
        let child=object::source(&doc,2,CAP,&ctx).unwrap().doc;
        assert_eq!(child.active_layer().pixels.pixel(2,3),INK);
        assert_eq!(child.active_layer().pixels.pixel(9,4),HIDDEN);
    }
}

#[test]
fn enlarging_the_canvas_reveals_the_previous_smart_margin_and_saves_a_lossless_child(){
    let ctx=Context::standalone();
    for depth in [Depth::Eight,Depth::Sixteen]{
        let mut doc=sheet(depth,true);
        Layout::canvas([13,8],[16,10],[2,1]).apply(&mut doc,&mut Work::new(&ctx,CAP)).unwrap();
        let raw=mousedraw_mds::encode(&doc,1,&ctx).unwrap();
        let reopened=mousedraw_mds::decode_with_limit(&raw,CAP,&ctx).unwrap();
        let expected=if depth==Depth::Eight{rgba16([2,171,2,255])}else{[0x203,0xab01,0x204,65535]};
        assert_eq!(reopened.active_layer().pixels.pixel(0,3),expected);
        assert_eq!(reopened.active_layer().pixels.pixel(4,4),quantize(INK,depth));
        assert_eq!(reopened.active_layer().pixels.pixel(11,5),quantize(HIDDEN,depth));
        let child=object::source(&reopened,1,CAP,&ctx).unwrap().doc;
        assert_eq!(child.dimensions(),[12,3]);
        assert_eq!(child.depth,depth);
        assert_eq!(child.active_layer().pixels.pixel(0,0),expected);
        assert_eq!(child.active_layer().pixels.pixel(11,2),quantize(HIDDEN,depth));
    }
}

#[test]
fn changing_depth_converts_the_parent_but_retains_the_original_child_precision(){
    let ctx=Context::standalone();
    for (old,new) in [(Depth::Sixteen,Depth::Eight),(Depth::Eight,Depth::Sixteen)]{
        let mut d=sheet(old,true);
        change_depth(&mut d,new,&mut Work::new(&ctx,CAP)).unwrap();
        assert_eq!(d.depth,new);
        assert_eq!(d.active_layer().pixels.pixel(2,3),quantize(INK,Depth::Eight));
        let child=object::source(&d,1,CAP,&ctx).unwrap().doc;
        assert_eq!(child.depth,old);
        assert_eq!(child.active_layer().pixels.pixel(4,1),quantize(INK,old));
        assert_eq!(child.active_layer().pixels.pixel(11,2),quantize(HIDDEN,old));
    }
}

#[test]
fn a_damaged_second_source_or_budget_failure_never_promotes_the_first_one(){
    let ctx=Context::standalone();
    for cap in [CAP,100]{
        let mut d=sheet(Depth::Sixteen,true);
        if cap==CAP{
            d.layer_mut(2).unwrap().metadata.insert(effect::OLD_ROW.into(),
                json!({"smart":{"id":"other","source":9,"matrix":[1,0,0,1,0,0]}}).to_string().into());
        }
        let before=d.clone();
        assert!(Layout::turn(d.dimensions(),Basis::Clockwise).apply(&mut d,&mut Work::new(&ctx,cap)).is_err());
        assert_eq!(before.dimensions(),d.dimensions());
        assert_eq!(before.metadata,d.metadata);
        assert_eq!(before.assets,d.assets);
        for (a,b) in d.layers.iter().zip(&before.layers){
            assert_eq!(a.metadata,b.metadata);
            assert!(a.pixels.same(&b.pixels));
        }
    }
}
