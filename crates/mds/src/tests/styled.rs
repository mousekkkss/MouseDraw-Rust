use super::*;
use mousedraw_canvas::{EDGE,effect::OLD_ROW,rgba8,sample,style};
use serde_json::json;

fn stroke(d:&mut Document){
    let l=d.active_mut();
    l.fill_opacity=0;
    let v=json!({"style":{"enabled":true,"items":[
        {"kind":"stroke","id":"edge","enabled":true,"size":6.,"side":"outside","color":"#FC6321"}
    ]}});
    l.metadata.insert(OLD_ROW.into(),v.to_string().into());
    assert!(style::active(l));
}
fn same_at(d:&Document,size:[u32;2],out:&[u8],x:u32,y:u32){
    let [w,h]=size;
    let sx=(2*x+1)*d.width/(2*w);
    let sy=(2*y+1)*d.height/(2*h);
    let at=((y*w+x)*4)as usize;
    assert_eq!(&out[at..at+4],&rgba8(sample(d,sx,sy,true)),"{x} {y} in {size:?}");
}
#[test]
fn zero_fill_stroke_reaches_a_neighbour_with_no_paint_in_a_recovery_log(){
    let ctx=Context::standalone();
    let mut d=Document::new(513,137,Depth::Sixteen).unwrap();
    d.paper=None;
    stroke(&mut d);
    d.active_mut().pixels.row_mut(127,64,513)[0]=[234,678,4321,65535];
    d.active_mut().pixels.row_mut(383,127,513)[0]=[529,311,21,65535];
    assert!(d.active_layer().pixels.tile([1,0]).is_none());
    assert_ne!(sample(&d,128,64,true)[3],0);
    let tmp=tempdir().unwrap();
    let path=tmp.path().join("log.mds");
    checkpoint(&path,&d,None,1,&ctx).unwrap();
    let mut reader=Reader::open(&path).unwrap();
    assert!(!reader.summary().has_preview);
    for edge in [53,221,513]{
        let (size,out)=reader.preview_pixels(edge,12<<20,&ctx).unwrap();
        for y in (0..size[1]).step_by(19){
            for x in (0..size[0]).step_by(31){same_at(&d,size,&out,x,y);}
        }
        if size==d.dimensions(){
            for (x,y) in [(127,64),(128,64),(130,64),(378,127),(384,128),(512,136)]{
                same_at(&d,size,&out,x,y);
            }
        }
    }
    assert_same(&d,&reader.document(12<<20,&ctx).unwrap());
}

#[test]
fn global_gradient_alignment_uses_both_edges_and_a_bounded_workset(){
    let ctx=Context::standalone();
    let mut d=Document::new(808,31,Depth::Sixteen).unwrap();
    d.paper=Some([307,500,115,3178]);
    let l=d.active_mut();
    let v=json!({"style":{"enabled":true,"items":[
        {"kind":"gradientOverlay","id":"color","enabled":true,"align":true,"angle":0.}
    ]}});
    l.metadata.insert(OLD_ROW.into(),v.to_string().into());
    for x in [0,1,127,128,309,710,807]{
        l.pixels.row_mut(x,15,808)[0]=[119,292,619,65535];
    }
    assert!(d.style_reach().1);
    let bytes=encode_embedded(&d,1<<20,&ctx).unwrap();
    let mut reader=Reader::new(Cursor::new(&bytes)).unwrap();
    assert!(reader.preview_pixels(808,1<<20,&ctx).is_err());
    let (size,out)=reader.preview_pixels(808,16<<20,&ctx).unwrap();
    for x in [0,1,2,127,128,309,599,710,807]{same_at(&d,size,&out,x,15);}
}
#[test]
fn feather_without_a_style_reads_the_unsampled_neighbour_on_layers_and_groups(){
    let ctx=Context::standalone();
    for group in [false,true]{
        for base in [0,65535]{
            let mut d=Document::new(8192,129,Depth::Sixteen).unwrap();
            d.paper=None;
            let mut matte=Selection::new(d.dimensions(),base);
            for y in 0..129{
                for x in 122..128{matte.row_mut(x,y)[0]=!base;}
                for x in 128..140{d.active_mut().pixels.row_mut(x,y,8192)[0]=[4251,20573,63497,65535];}
            }
            if group{
                let mut folder=Layer::empty(2,"folder");
                folder.group=true;
                folder.passthrough=true;
                d.active_mut().parent=Some(2);
                d.layers.push(folder);
            }
            let target=d.layers.last_mut().unwrap();
            matte.install_mask(target);
            if group{target.metadata.insert("psd.feather".into(),"3.25".into());}
            else{target.set_mask_feather(3.25).unwrap();}
            assert!(target.mask.as_ref().unwrap().tile([1,0]).is_none());
            assert!(!style::present(&d));
            let alpha=sample(&d,128,64,true)[3];
            assert!(alpha>0&&alpha<65535,"{alpha}, {base}, {group}");
            let bytes=encode_embedded(&d,4<<20,&ctx).unwrap();
            let mut reader=Reader::new(Cursor::new(bytes)).unwrap();
            let (size,out)=reader.preview_pixels(32,10<<20,&ctx).unwrap();
            assert_eq!(size,[32,1]);
            for x in 0..32{same_at(&d,size,&out,x,0);}
            let (size,out)=reader.preview_pixels(1024,10<<20,&ctx).unwrap();
            for y in 0..size[1]{
                for x in 15..19{same_at(&d,size,&out,x,y);}
            }
            assert_same(&d,&reader.document(10<<20,&ctx).unwrap());
        }
    }
}

#[test]
fn skipped_source_columns_still_contribute_to_sampled_pixels(){
    let ctx=Context::standalone();
    let mut d=Document::new(8192,1,Depth::Sixteen).unwrap();
    d.paper=None;
    stroke(&mut d);
    // A 32-pixel preview samples x=128,384,... only. The neighbour at
    // x=127 lies in a column with zero samples of its own.
    d.active_mut().pixels.row_mut(EDGE-1,0,8192)[0]=[65535;4];
    let blob:Arc<str>=format!("\"{}\"","b".repeat(1<<20)).into();
    for i in 0..17{d.metadata.insert(format!("unrelated.{i}"),blob.clone());}
    let data=encode_embedded(&d,2<<20,&ctx).unwrap();
    let mut r=Reader::new(Cursor::new(data)).unwrap();
    assert!(r.document(12<<20,&ctx).is_err());
    let (size,out)=r.preview_pixels(32,12<<20,&ctx).unwrap();
    assert_eq!(size,[32,1]);
    assert!(out[3]>0);
    for x in 0..32{same_at(&d,size,&out,x,0);}
}
