use super::*;
use serde_json::json;
mod scaling;
const ROOM:usize=32<<20;
const RED:Color=[65001,1,79,65535];
const BLUE:Color=[17,31,65003,65535];
fn ctx()->Context{Context::standalone()}
fn solid(area:Area,c:Color)->Plane{plane::generate(area,ROOM,&ctx(),|_,_|c).unwrap()}
fn png(plane:&Plane)->Bytes{plane.png(Depth::Sixteen,ROOM,&ctx()).unwrap()}
fn candidate(area:Area,c:Color)->Candidate{Candidate::new(png(&solid(area,c)),area)}
fn frame(area:Area,c:Color)->Frame{
    let mut frame=Frame::new(area);
    frame.feather=0;
    frame.overlap=0;
    frame.extra=json!({"liveFeather":true,"blendMode":"outside","blendNatural":false});
    frame.push(candidate(area,c)).unwrap();
    frame
}
fn board(size:[u32;2],back:Color)->Board{
    let mut b=Board::new(size);
    b.source=Some(png(&solid(full(size),back)));
    b
}
fn check_stage(scene:&Scene,stage:&Stage){
    let pixels=scene.render(stage.view(),ROOM,&ctx()).unwrap();
    let actual=stage.cpu(scene,ROOM,&ctx()).unwrap();
    let [w,h]=stage.size();
    for y in 0..h{for x in 0..w{
        let i=((y*w+x)*4)as usize;
        let expected=premul(pixels.pixels.pixel(x,y));
        assert_eq!(&actual[i..i+4],&expected,"({x},{y})");
    }}
}

#[test]
fn rgba16_and_hidden_rgb_survive_png_and_scaling_ignores_transparent_colour(){
    let mut original=solid([14,7,2,1],RED);
    let transparent=[77,9143,52213,0];
    original.pixels.row_mut(1,0,2)[0]=transparent;
    let encoded=png(&original);
    let restored=Plane::decode(&encoded,original.area,ROOM,&ctx()).unwrap();
    assert_eq!(restored.sample(14,7),RED);
    assert_eq!(restored.sample(15,7),transparent);
    assert_eq!(restored.sample(13,7),CLEAR);
    let bigger=Plane::decode(&encoded,[0,2,3,3],ROOM,&ctx()).unwrap();
    assert_eq!(bigger.sample(1,3),[RED[0],RED[1],RED[2],32768]);
    let reduced=original.png(Depth::Eight,ROOM,&ctx()).unwrap();
    let restored=Plane::decode(&reduced,original.area,ROOM,&ctx()).unwrap();
    assert_eq!(restored.sample(14,7),rgba16(rgba8(RED)));
    let mut broken=encoded.to_vec();
    broken[20]^=1;
    assert!(Plane::decode(&broken,original.area,ROOM,&ctx()).is_err());
    assert!(Plane::decode(&encoded,[0,0,16000,16000],ROOM,&ctx()).is_err());
    assert!(Plane::decode(&encoded,original.area,12,&ctx()).is_err());
    assert!(original.png(Depth::Sixteen,32,&ctx()).is_err());
}

#[test]
fn mask_origin_and_cutout_alpha_stay_separate_from_candidate_colour(){
    let mut b=board([10,6],CLEAR);
    let area=[2,1,6,4];
    let color=[34,48231,79,32768];
    let mut f=frame(area,color);
    f.mask=Some(Mask::new(png(&solid([0,0,2,2],[100,32768,91,65535])),[3,2,2,2]));
    f.display_mask=Some(Mask::new(png(&solid([0,0,1,1],[0,0,0,32768])),[4,2,1,1]));
    b.boxes.push(f);
    let scene=Scene::prepare(&b,None,Depth::Sixteen,ROOM,&ctx()).unwrap();
    let f=&b.boxes[0];
    let plane=scene.layer(&f.id,ROOM,&ctx()).unwrap();
    assert_eq!(plane.sample(2,1),CLEAR);
    assert_eq!(plane.sample(3,2),[34,48231,79,16384]);
    assert_eq!(plane.sample(4,2),[34,48231,79,8192]);
    let (colors,mask)=candidate_planes(&b,scene.base(),f,f.current().unwrap(),Depth::Sixteen,ROOM,&ctx()).unwrap();
    assert_eq!(colors.sample(2,1),color);
    assert_eq!(mask.sample(2,1),CLEAR);
    assert_eq!(mask.sample(3,2)[3],32768);
    assert_eq!(mask.sample(4,2)[3],16384);
}

#[test]
fn two_boxes_and_a_seam_keep_stack_order_and_live_controls_use_the_same_stage(){
    let mut b=board([32,20],BLUE);
    let mut first=frame([4,0,20,20],RED);
    first.lock_area=Some(Mask::new(png(&solid([0,0,4,4],[0,0,0,65535])),[10,8,4,4]));
    first.lock_image=Some(Mask::new(png(&solid([0,0,4,4],[17711;4])),[10,8,4,4]));
    let id=first.id.clone();
    let mut seam=frame([14,8,2,4],[999,1234,42000,65535]);
    seam.extra["seamFix"]=true.into();
    b.boxes=vec![first,seam,frame([8,3,23,16],[0,22222,0,65535])];
    for depth in [Depth::Eight,Depth::Sixteen]{
        let mut scene=Scene::prepare(&b,None,depth,ROOM,&ctx()).unwrap();
        let view=View::full(b.size);
        let mut stage=scene.stage(view,ROOM,&ctx()).unwrap();
        check_stage(&scene,&stage);
        let original=scene.render(view,ROOM,&ctx()).unwrap();
        assert_eq!(original.sample(9,9),quantize(RED,depth));
        assert_eq!(original.sample(14,9),quantize([999,1234,42000,65535],depth));
        assert_eq!(original.sample(10,9),quantize(over([0,22222,0,65535],[17711;4],65535,false),depth));
        scene.set_protected(&id,false).unwrap();
        check_stage(&scene,&stage);
        let unlocked=scene.render(view,ROOM,&ctx()).unwrap();
        assert_eq!(unlocked.sample(10,9),quantize(RED,depth));
        let mut style=Blend::read(&b,&b.boxes[0]);
        for i in 0..6{
            style.overlap_set=true;
            style.overlap=i;
            style.feather=2*i;
            style.natural=i%2==1;
            style.inside=i<3;
            style.opacity=0.79;
            scene.set_blend(&id,style).unwrap();
            stage.set_compare(Some(i as f32/5.));
            check_stage(&scene,&stage);
        }
        let small=View{area:[3,4,22,13],size:[13,6],compare:Some(0.23)};
        check_stage(&scene,&scene.stage(small,ROOM,&ctx()).unwrap());
        let mut other=scene.clone();
        other.set_edits(&id,None).unwrap();
        assert!(stage.cpu(&other,ROOM,&ctx()).is_err());
        assert!(scene.stage(view,1024,&ctx()).is_err());
        assert!(stage.cpu(&scene,16,&ctx()).is_err());
        assert!(scene.render(view,1,&ctx()).is_err());
    }
}

#[test]
fn live_edge_keeps_candidate_coordinates_and_half_strength_overlap(){
    let mut b=board([16,12],CLEAR);
    let mut f=Frame::new([4,2,8,8]);
    f.extra=json!({"blendMode":"inside","blendNatural":false,"liveFeather":true,"overlapSet":true});
    f.feather=0;f.overlap=1;
    f.push(candidate([2,1,12,10],RED)).unwrap();
    b.boxes.push(f);
    let mut scene=Scene::prepare(&b,None,Depth::Sixteen,ROOM,&ctx()).unwrap();
    let view=View::full(b.size);
    let p=scene.render(view,ROOM,&ctx()).unwrap();
    assert_eq!(p.sample(3,5),CLEAR);
    assert_eq!(p.sample(4,5)[3],49151);
    assert_eq!(p.sample(5,5),RED);
    assert_eq!(p.sample(11,5)[3],49151);
    assert_eq!(p.sample(12,5),CLEAR);
    let f=&b.boxes[0];
    let mut style=Blend::read(&b,f);
    style.inside=false;
    style.overlap=2;
    style.feather=1;
    scene.set_blend(&f.id,style).unwrap();
    let p=scene.render(view,ROOM,&ctx()).unwrap();
    assert_eq!(p.sample(1,5),CLEAR);
    assert_eq!(p.sample(2,5)[3],32768);
    assert_eq!(p.sample(3,5),RED);
}

#[test]
fn manual_erasure_and_remembered_equal_pixels_survive_outside_a_new_crop(){
    let size=[257,8];
    let area=[126,1,5,4];
    let old=solid(area,RED);
    let mut current=old.crop(full(size),ROOM,&ctx()).unwrap();
    let mut link=Link::new("layer".into(),size,area,png(&old));
    assert!(Edits::detect(&current.pixels,size,&link,ROOM,&ctx()).unwrap().is_none());
    current.pixels.row_mut(127,2,257)[0]=CLEAR;
    current.pixels.row_mut(244,1,257)[0]=[13,17,99,1];
    link.paint=Some(Mask::new(png(&solid([0,0,1,1],[65535;4])),[128,2,1,1]));
    let edits=Edits::detect(&current.pixels,size,&link,ROOM,&ctx()).unwrap().unwrap();
    let mut next=solid(full(size),BLUE);
    let before=next.clone();
    assert!(edits.apply(&mut next,1,&ctx()).is_err());
    assert!(before.pixels.same(&next.pixels));
    edits.apply(&mut next,ROOM,&ctx()).unwrap();
    assert_eq!(next.sample(127,2),CLEAR);
    assert_eq!(next.sample(128,2),RED);
    assert_eq!(next.sample(129,2),BLUE);
    assert_eq!(next.sample(244,1),[13,17,99,1]);
    let mask=edits.mask(ROOM,&ctx()).unwrap();
    let restored=Plane::decode(&mask.data,mask.area,ROOM,&ctx()).unwrap();
    assert_eq!(restored.sample(127,2)[3],65535);
    assert_eq!(restored.sample(130,2)[3],0);
    let mut b=board(size,CLEAR);
    b.boxes.push(frame([125,0,8,6],BLUE));
    let mut scene=Scene::prepare(&b,None,Depth::Sixteen,ROOM,&ctx()).unwrap();
    scene.set_edits(&b.boxes[0].id,Some(edits)).unwrap();
    check_stage(&scene,&scene.stage(View::full(size),ROOM,&ctx()).unwrap());
    check_stage(&scene,&scene.stage(View::fit(size,89),ROOM,&ctx()).unwrap());
    let out=scene.render(View::full(size),ROOM,&ctx()).unwrap();
    assert_eq!(out.sample(127,2),CLEAR);
    assert_eq!(out.sample(244,1),[13,17,99,1]);
}

#[test]
fn mixing_is_local_pressure_sensitive_undoable_and_restores_the_original(){
    let area=[14,7,256,56];
    let mut m=Mixer::new(solid(area,RED),solid(area,BLUE),Depth::Sixteen,ROOM).unwrap();
    let point=(141.5,26.5);
    let pen=Pen{size:20.,hardness:0.5,opacity:0.5,..Pen::default()};
    m.begin(pen).unwrap();
    m.point(point.0,point.1,1.).unwrap();
    assert!(m.end());
    assert_eq!(m.plane().sample(141,26),mix(RED,BLUE,32768));
    assert_eq!(m.plane().sample(146,26),mix(RED,BLUE,32768));
    assert_eq!(m.plane().sample(149,26),mix(RED,BLUE,unit(0.2)));
    assert_eq!(m.plane().sample(151,26),RED);
    assert!(m.undo()&&!m.changed()&&m.can_redo());
    assert!(m.redo()&&m.changed());
    let previous=m.plane().clone();
    m.begin(pen).unwrap();
    m.point(71.5,18.5,0.5).unwrap();
    assert_eq!(m.plane().sample(77,18),RED);
    m.cancel();
    assert!(m.plane().pixels.same(&previous.pixels));
    m.begin(Pen{size:10.,opacity:1.,erase:true,..pen}).unwrap();
    m.point(point.0,point.1,0.).unwrap();
    assert!(m.end());
    assert_eq!(m.plane().sample(141,26),RED);
    let mut template=candidate(area,BLUE);
    template.params=json!({"seed":"98","path":"omitted"});
    let saved=m.candidate(Some(&template),ROOM,&ctx()).unwrap();
    assert_ne!(saved.id,template.id);
    assert_eq!(saved.params["seed"],"98");
    assert!(saved.params["path"].is_null());
    let loaded=Plane::decode(&saved.data,area,ROOM,&ctx()).unwrap();
    assert_eq!(loaded.sample(141,26),RED);
    assert_eq!(loaded.sample(149,26),m.plane().sample(149,26));
}

#[test]
fn protection_and_low_memory_abort_return_to_the_preceding_patch(){
    let r=[0,0,260,32];
    let a=solid(r,RED);
    let b=solid(r,BLUE);
    let mut m=Mixer::new(a.clone(),b,Depth::Sixteen,160<<10).unwrap();
    m.begin(Pen{size:4.,..Default::default()}).unwrap();
    m.point(8.,8.,1.).unwrap();
    assert!(m.point(149.,8.,1.).is_err());
    assert!(!m.active()&&!m.changed()&&!m.can_undo());
    let mut protect=Mixer::protect(a,None,Depth::Eight,ROOM,&ctx()).unwrap();
    protect.begin(Pen{size:5.,..Default::default()}).unwrap();
    protect.point(10.5,8.5,0.).unwrap();
    protect.point(231.5,8.5,0.).unwrap();
    assert!(protect.end());
    let (mask,locked)=protect.protection(false,ROOM,&ctx()).unwrap().unwrap();
    assert!(!mask.enabled);
    assert_eq!(Plane::decode(&locked.data,r,ROOM,&ctx()).unwrap().sample(11,8),rgba16(rgba8(RED)));
    let saved=Plane::decode(&mask.data,r,ROOM,&ctx()).unwrap();
    assert!((11..230).all(|x|saved.sample(x,8)[3]==65535));
    assert!(protect.clear().unwrap());
    assert!(protect.protection(true,ROOM,&ctx()).unwrap().is_none());
    assert!(protect.undo());
    assert!(protect.protection(true,ROOM,&ctx()).unwrap().is_some());
}

#[test]
fn cancelled_work_neither_leaves_a_partial_stroke_nor_emits_a_new_candidate(){
    use mousedraw_workset::{Scheduler,Priority};
    use std::sync::mpsc;
    let pool=Scheduler::new(1,2,ROOM).unwrap();
    let (start,started)=mpsc::channel();
    let (stop,go)=mpsc::channel();
    let (tx,rx)=mpsc::channel();
    let ticket=pool.submit(Priority::Interactive,ROOM/2,move |ctx|{
        let r=[0,0,8,8];
        let mut m=Mixer::new(solid(r,RED),solid(r,BLUE),Depth::Sixteen,ROOM)?;
        m.begin(Pen::default())?;
        m.point(3.,4.,1.)?;
        start.send(()).unwrap();
        go.recv().unwrap();
        let aborted=m.point_with_context(6.,4.,1.,ctx).is_err();
        tx.send(aborted&&!m.changed()&&!m.active()&&m.candidate(None,ROOM,ctx).is_err()).unwrap();
        Ok(())
    }).unwrap();
    started.recv().unwrap();
    ticket.cancel();
    stop.send(()).unwrap();
    assert!(rx.recv().unwrap());
    let _=ticket.join();
}

#[test]
fn preview_shader_is_valid_without_optional_features(){
    let module=naga::front::wgsl::parse_str(gpu::SOURCE)
        .unwrap_or_else(|e|panic!("{}",e.emit_to_string(gpu::SOURCE)));
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(),naga::valid::Capabilities::empty())
        .validate(&module).unwrap();
}
