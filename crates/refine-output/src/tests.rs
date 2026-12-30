use super::*;
use refine::{Bytes,Candidate,Link};
use serde_json::json;
use std::io::Cursor;

const CAP:usize=96<<20;
fn png([w,h]:[u32;2],color:Color)->Bytes{
    let mut bytes=vec![];
    let raw=color.into_iter().flat_map(u16::to_be_bytes).collect::<Vec<_>>().repeat((w*h)as usize);
    let mut encoder=png::Encoder::new(&mut bytes,w,h);
    encoder.set_color(png::ColorType::Rgba);encoder.set_depth(png::BitDepth::Sixteen);
    let mut stream=encoder.write_header().unwrap();
    stream.write_image_data(&raw).unwrap();
    stream.finish().unwrap();
    bytes.into()
}
fn board()->Board{
    let mut b=Board::new([264,137]);
    b.source=Some(png(b.size,[1234,437,5566,65535]));
    let mut f=Frame::new([126,4,9,6]);
    f.name="A".into();f.id="face".into();f.overlap=2;f.feather=0;
    f.extra=json!({"liveFeather":true,"blendNatural":false});
    for (id,c) in [("a",[0,0,65535,65535]),("b",[0,65535,0,65535])]{
        let mut candidate=Candidate::new(png([9,6],c),f.area);
        candidate.id=id.into();
        f.push(candidate).unwrap();
    }
    b.boxes.push(f);
    b
}
fn export(b:&Board,format:&Format)->Vec<u8>{
    let mut sink=Cursor::new(Vec::new());
    write(&mut sink,b,None,Depth::Sixteen,format,CAP,&Context::standalone()).unwrap();
    sink.into_inner()
}
#[test]
fn layered_export_keeps_unselected_candidates_hidden_and_crops_originals_at_tile_edges(){
    let board=board();
    let ctx=Context::standalone();
    let all=layered(&board,None,Depth::Sixteen,true,true,CAP,&ctx).unwrap();
    let chosen=layered(&board,None,Depth::Sixteen,false,false,CAP,&ctx).unwrap();
    assert!(all.layers.len()>chosen.layers.len());
    let versions=all.layers.iter().filter(|l|l.name.starts_with("精修 v")).collect::<Vec<_>>();
    assert_eq!(versions.len(),2);
    assert!(!versions[0].visible&&versions[1].visible);
    assert_eq!(versions[1].pixels.pixel(130,7),[0,65535,0,65535]);
    assert_eq!(versions[1].mask_weight(130,7),65535);
    assert_eq!(versions[1].mask_weight(125,7),0);
    let group=all.layers.iter().find(|l|l.name=="原始裁片").unwrap();
    let part=all.layers.iter().find(|l|l.parent==Some(group.id)).unwrap();
    assert!(!all.effective_visible(part.id));
    for x in [124,127,128,136]{assert_eq!(part.pixels.pixel(x,4),[1234,437,5566,65535]);}
    for x in [123,137]{assert_eq!(part.pixels.pixel(x,4),[0;4]);}
    assert_eq!(canvas::sample(&chosen,130,7,true),canvas::sample(&all,130,7,true));
    for fmt in [Format::Psd{all:true,guides:true},Format::Psb{all:true,guides:true}]{
        let bytes=export(&board,&fmt);
        let back=mousedraw_psd::read(Cursor::new(bytes),mousedraw_psd::Mode::Layers,CAP,&ctx).unwrap().doc;
        assert_eq!(back.depth,Depth::Sixteen);
        assert_eq!(back.layers.iter().filter(|l|l.name.starts_with("精修 v")).count(),2);
        assert_eq!(canvas::sample(&back,130,7,true),canvas::sample(&all,130,7,true));
    }
}
#[test]
fn transparent_replacement_cuts_through_an_existing_candidate_without_destroying_the_base(){
    let ctx=Context::standalone();
    let mut b=board();
    let mut f=Frame::new([126,4,9,6]);
    f.extra=json!({"liveFeather":true,"removeBackground":true,"blendNatural":false});
    f.feather=0;f.overlap=0;
    f.push(Candidate::new(png([9,6],[65535,0,0,25341]),f.area)).unwrap();
    b.boxes.insert(0,f);
    let scene=Scene::prepare(&b,None,Depth::Sixteen,CAP,&ctx).unwrap();
    let preview=scene.render(View::full(b.size),CAP,&ctx).unwrap();
    let d=layered(&b,None,Depth::Sixteen,false,false,CAP,&ctx).unwrap();
    assert_eq!(d.layers[0].pixels.pixel(130,7),[1234,437,5566,65535]);
    assert_eq!(d.layers[0].mask_weight(130,7),0);
    assert_eq!(d.layers[0].mask_weight(5,5),65535);
    assert_eq!(canvas::sample(&d,130,7,true),preview.sample(130,7));
    assert_eq!(canvas::sample(&d,130,7,true),[65535,0,0,25341]);
}
#[test]
fn merged_png_stripes_crop_and_candidate_copy_preserve_sixteen_bit_content(){
    let b=board();
    let decoded=|fmt:&Format|image::load_from_memory(&export(&b,fmt)).unwrap().into_rgba16();
    let merged=decoded(&Format::Composite);
    assert_eq!(merged.get_pixel(130,7).0,[0,65535,0,65535]);
    for y in [0,127,128,136]{assert_eq!(merged.get_pixel(8,y).0,[1234,437,5566,65535]);}
    let crop=decoded(&Format::Crop("face".into()));
    assert_eq!(crop.dimensions(),(13,10));assert_eq!(crop.get_pixel(6,3).0,[1234,437,5566,65535]);
    let choice=Format::Candidate("face".into());
    assert_eq!(extension(&b,&choice).unwrap(),"png");
    assert_eq!(export(&b,&choice).as_slice(),b.boxes[0].current().unwrap().data.as_ref());
    let overlay=decoded(&Format::Overlay);
    assert_eq!(overlay.get_pixel(0,0).0,[0;4]);
    assert!(overlay.get_pixel(126,5).0[3]>0);
}
#[test]
fn independent_snapshot_freezes_links_and_keeps_the_original_workbench_untouched(){
    let mut b=board();
    b.follow_drawing=true;
    let mut link=Link::new("rust-1".into(),b.size,[0,0,3,4],png([3,4],[7,8,9,65535]));
    link.refresh_on_unlock=true;
    b.boxes[0].link=Some(link);
    b.settings["autoUpload"]=json!(true);
    let before=b.clone();
    let bytes=export(&b,&Format::Mds);
    assert_eq!(b,before);
    let mut reader=mousedraw_mds::Reader::new(Cursor::new(bytes)).unwrap();
    assert!(reader.summary().has_preview);
    let doc=reader.document(CAP,&Context::standalone()).unwrap();
    assert_eq!(doc.layers.len(),1);
    assert_eq!(doc.active_layer().pixels.pixel(130,7),[0,65535,0,65535]);
    let loaded=Project::read(&doc).unwrap().board.unwrap();
    assert!(!loaded.follow_drawing);
    assert!(loaded.settings.get("autoUpload").is_none());
    assert_eq!(loaded.boxes[0].candidates,b.boxes[0].candidates);
    let restored=loaded.boxes[0].link.as_ref().unwrap();
    assert_ne!(restored.layer_id,"rust-1");
    assert_eq!(restored.extra["sourceLayerId"],"rust-1");
    assert!(!restored.refresh_on_unlock);
    assert_eq!(restored.data,b.boxes[0].link.as_ref().unwrap().data);
}
#[test]
fn output_budget_and_nonempty_destinations_fail_before_publication(){
    let ctx=Context::standalone();
    let board=board();
    let f=Format::Psd{all:true,guides:true};
    let mut out=Cursor::new(Vec::new());
    assert!(write(&mut out,&board,None,Depth::Sixteen,&f,256,&ctx).is_err());
    assert!(out.get_ref().is_empty());
    out.write_all(b"keep").unwrap();
    assert!(write(&mut out,&board,None,Depth::Sixteen,&f,CAP,&ctx).is_err());
    assert_eq!(out.into_inner(),b"keep");
}
