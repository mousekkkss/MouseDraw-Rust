use super::*;
use mousedraw_canvas::{Depth,Document,Tiles};
use serde_json::{Value,json};
fn image()->Document{
    let mut d=Document::new(131,7,Depth::Sixteen).unwrap();
    d.paper=None;
    let p=d.active_mut().pixels.row_mut(127,3,131);
    p[0]=[65535,30981,47,1];
    let p=d.active_mut().pixels.row_mut(128,3,131);
    p[0]=[1787,16439,7,65535];
    p[1]=[43521,65535,40000,0];
    d
}

#[test]
fn split_and_merge_preserve_straight_rgba_including_hidden_pixels(){
    exercise(|w|{
        let mut d=image();
        let layers=split(&d,Source::Layer(d.active),w).unwrap();
        let mut inputs=Vec::new();
        for (i,part) in layers.into_iter().enumerate(){
            let c=add_channel(&mut d,Channel::new(format!("通道 {}",i+1)),part).unwrap();
            inputs.push(Input::new(Source::Channel(c.plane),Component::Alpha));
        }
        let restored=merge(&d,[inputs[0],inputs[1],inputs[2]],Some(inputs[3]),w).unwrap();
        for x in 0..d.width{
            assert_eq!(restored.pixel(x,3),d.active_layer().pixels.pixel(x,3));
        }
        assert_eq!(restored.pixel(129,3),[43521,65535,40000,0]);
        let red=Input::new(Source::Layer(d.active),Component::Red);
        assert_eq!(extract(&d,red,true,w).unwrap().value(127,3),1);
        assert_eq!(extract(&d,red,false,w).unwrap().value(127,3),FULL);
        assert_eq!(extract(&d,red,true,w).unwrap().value(129,3),0);
    });
}

#[test]
fn legacy_unknown_fields_and_auxiliary_planes_survive_channel_mutations(){
    exercise(|w|{
        let mut d=image();
        let original=json!({"unknown":{"note":54},"channels":[{"mask":42,"id":"x","name":"旧通道","future":{"ok":true},"display":"spot"}]});
        d.metadata.insert("mds1.root".into(),original.to_string().into());
        d.planes.insert("mds1.plane.42".into(),Tiles::default());
        d.planes.insert("mds1.plane.43".into(),Tiles::default());
        let mut old=channels(&d).unwrap().remove(0);
        old.name="重新命名".into();
        old.color=[3,181,21];
        patch_channel(&mut d,&old).unwrap();
        let mut s=Selection::new(d.dimensions(),FULL);
        s.row_mut(130,5)[0]=43561;
        let row=add_channel(&mut d,Channel::selection_layer("选区图层"),channel_tiles(&s,w).unwrap()).unwrap();
        move_channel(&mut d,&row.id,0).unwrap();
        let after=channels(&d).unwrap();
        assert!(after[0].selection_layer);
        assert_eq!(after[1],old);
        let dst=extract(&d,Input::new(Source::Channel(row.plane),Component::Alpha),true,w).unwrap();
        assert_eq!(dst.value(130,5),43561);
        assert_eq!(dst.value(130,6),FULL);
        remove_channel(&mut d,&row.id).unwrap();
        let raw:Value=serde_json::from_str(&d.metadata["mds1.root"]).unwrap();
        assert_eq!(raw["unknown"],original["unknown"]);
        assert_eq!(raw["channels"][0]["future"],original["channels"][0]["future"]);
        assert!(d.planes.contains_key("mds1.plane.43"));
        assert!(!d.planes.contains_key(&row.key()));
    });
}

#[test]
fn inconsistent_channel_directories_are_rejected_without_partial_changes(){
    let mut d=image();
    d.metadata.insert("mds1.root".into(),r#"{"channels":[{"id":"x","name":"坏通道","mask":12}]}"#.into());
    let before=d.metadata.clone();
    assert!(add_channel(&mut d,Channel::new("新增"),Tiles::default()).is_err());
    assert_eq!(d.metadata,before);
    assert!(d.planes.is_empty());
    d.metadata.clear();
    let mut spot=Channel::selection_layer("无效");
    spot.display=Display::Spot;
    assert!(add_channel(&mut d,spot,Tiles::default()).is_err());
    assert!(d.metadata.is_empty());
}

#[test]
fn histogram_uses_all_native_levels_and_counts_sparse_empty_space(){
    exercise(|w|{
        let d=image();
        let hist=histogram(&d,Input::new(Source::Layer(d.active),Component::Red),w).unwrap();
        let all=hist.range(0,FULL);
        assert_eq!(all.count,2);
        assert_eq!(all.mean,(1787.+65535.)/2.);
        assert_eq!(all.median,1787);
        assert_eq!(hist.range(1786,1787).count,1);
        let huge=Document::new(65536,65536,Depth::Sixteen).unwrap();
        let hist=histogram(&huge,Input::new(Source::Merged,Component::Alpha),w).unwrap();
        assert_eq!(hist.range(0,0).count,1u64<<32);
        let hist=histogram(&huge,Input::new(Source::Visible,Component::Green),w).unwrap();
        assert_eq!(hist.bars()[255],1u64<<32);
    });
}

#[test]
fn signed_channel_arithmetic_clips_only_after_scale_and_offset(){
    exercise(|w|{
        let mut d=image();
        d.selection=Some(Selection::rectangle(d.dimensions(),[127,3],[128,4]));
        let mut options=Calculation{
            base:Input::new(Source::Layer(d.active),Component::Rgb),
            front:Input::new(Source::Layer(d.active),Component::Red),
            gate:Some(Input::new(Source::Selection,Component::Alpha)),
            mode:Arithmetic::Minus{scale:2.,offset:128.},
            preserve_alpha:true,opacity:FULL
        };
        let p=calculate(&d,options,w).unwrap();
        assert_eq!(p.pixel(127,3),[32896,15619,152,1]);
        assert_eq!(p.pixel(128,3),d.active_layer().pixels.pixel(128,3));
        options.mode=Arithmetic::Plus{scale:2.,offset:-1.};
        let p=calculate(&d,options,w).unwrap();
        assert_eq!(p.pixel(127,3)[0],65278);
        assert_eq!(restrict([1,2,3,4],[7,8,9,10],5),[7,2,9,4]);
        assert_eq!(paint_value(0,65535,1738),1738);
    });
}
