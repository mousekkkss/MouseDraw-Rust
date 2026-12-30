use super::*;
use mousedraw_canvas::{Editor,Depth,StrokeSpec,InkPoint};
use std::time::Instant;
fn desk()->Desk{
    let mut d=Desk::new(PathBuf::new(),false,None);
    d.size=[850,680];d.editor=Editor::new(Document::new(31,19,Depth::Sixteen).unwrap());
    d.view=crate::View::new([31,19]);d.tick_actions();d
}
fn wait(d:&mut Desk){
    let until=Instant::now()+Duration::from_secs(15);
    while d.actions.task.is_some()||d.actions.finishing_recording(){
        assert!(Instant::now()<until,"{}",d.message);
        d.now+=0.01;d.tick_actions();std::thread::sleep(Duration::from_millis(1));
    }
}
fn capture(d:&mut Desk){
    d.actions.book.append(Recipe::new("录制")).unwrap();
    d.with_actions(|a,d|a.start_capture(d)).unwrap();
}
fn sequence(d:&mut Desk,ask:bool){
    let mut first=Step::new("新建图层",json!({"kind":"new","patch":{"name":"合成层"}}));
    first.ask=ask;
    let second=Step::command("顺时针","right");
    d.actions.book.append(Recipe{steps:vec![first,second],..Recipe::new("测试回放")}).unwrap();
}
#[test]
fn studio_lowers_confirmed_commands_only_and_tracks_undo_redo(){
    let mut d=desk();
    capture(&mut d);
    d.action_invoked(117);
    d.tick_actions();
    assert!(d.actions.book.selected().unwrap().steps.is_empty());
    d.action_invoked(110);
    d.editor.add_layer().unwrap();d.tick_actions();
    assert_eq!(d.actions.book.selected().unwrap().steps[0].op["kind"],"new");
    d.action_invoked(26);assert!(d.editor.undo());d.tick_actions();
    assert!(d.actions.book.selected().unwrap().steps.is_empty());
    d.action_invoked(27);assert!(d.editor.redo());d.tick_actions();
    d.actions_command(403);
    assert!(!d.actions.recording());
    assert_eq!(d.actions.book.selected().unwrap().steps.len(),1);
}
#[test]
fn clipboard_steps_require_success_and_aborted_ink_is_ignored(){
    let mut d=desk();d.actions.book.tools=true;
    capture(&mut d);
    d.action_invoked(30);d.action_clipboard();d.tick_actions();
    let spec=StrokeSpec{brush:Default::default(),tool:mousedraw_canvas::Tool::Brush,color:[0,0,0,65535],seed:0};
    assert!(d.paint.start(&mut d.editor,spec,InkPoint::new(3.,2.,1.,10000)));
    d.paint.point(&mut d.editor,InkPoint::new(5.,6.,0.8,20000));
    d.paint.cancel(&mut d.editor);
    d.actions_command(403);
    let steps=&d.actions.book.selected().unwrap().steps;
    assert_eq!(steps.len(),1);assert_eq!(steps[0].op["id"],"copy");
}
#[test]
fn recording_pressure_uses_relative_time_and_discards_texture_payloads(){
    let mut d=desk();d.actions.book.tools=true;
    capture(&mut d);
    let tip=mousedraw_ink::Texture::new(2,2,vec![65535;4]).unwrap();
    let brush=mousedraw_canvas::Brush{size:3.,tip:Some(tip.clone()),..Default::default()};
    let spec=StrokeSpec{brush,tool:mousedraw_canvas::Tool::Brush,color:[0,0,0,65535],seed:0};
    let p=InkPoint::new(5.,5.,1.,100000);
    assert!(d.paint.start(&mut d.editor,spec,p));
    let mut end=InkPoint::new(9.,8.,0.25,108000);
    end.tilt_x=0.7914352;
    end.tilt_y=-0.24237904;
    d.paint.release_at(&mut d.editor,end,Instant::now());
    d.paint.finish_all(&mut d.editor,&mut d.timing);
    d.tick_actions();d.actions_command(403);wait(&mut d);
    let steps=&d.actions.book.selected().unwrap().steps;
    assert_eq!(steps.len(),1,"{}",d.message);
    assert_eq!(steps[0].op["kind"],"paintLocal");
    assert_eq!(steps[0].op["localImages"]["tip"].as_str().unwrap().len(),64);
    assert!(!steps[0].op.to_string().contains("coverage"));
    assert!(steps[0].op["native"]["brush"]["tip"].is_null());
    assert_eq!(steps[0].op["points"][1]["us"],8000);
    assert_eq!(steps[0].op["points"][1]["p"],0.25);
    assert_eq!(steps[0].op["timeOriginKnown"],true);
    let tilt:[f32;2]=serde_json::from_value(steps[0].op["points"][1]["tiltRad"].clone()).unwrap();
    assert_eq!(tilt,[end.tilt_x,end.tilt_y]);
    let expected=d.editor.doc().clone();
    assert!(d.editor.undo());
    let rev=d.editor.revision();
    assert!(d.actions_command(404));wait(&mut d);
    assert_eq!(d.editor.revision(),rev);
    assert!(d.message.contains("原笔刷"),"{}",d.message);
    assert!(!d.editor.can_undo());
    d.brushes[0].tip=Some(tip);
    assert!(d.actions_command(404));wait(&mut d);
    assert!(d.editor.can_undo(),"{}",d.message);
    for y in 0..19 {for x in 0..31 {
        assert_eq!(d.editor.doc().active_layer().pixels.pixel(x,y),
            expected.active_layer().pixels.pixel(x,y),"at {x},{y}");
    }}
    assert!(d.editor.undo());
    assert!(!d.editor.can_undo());
}
#[test]
fn three_commits_between_frames_keep_order_and_do_not_change_sharing(){
    let mut d=desk();d.actions.book.tools=true;
    assert!(d.paint.action_results.is_none());
    capture(&mut d);d.paint.sharing=true;
    for i in 0..3{
        let spec=StrokeSpec{brush:mousedraw_canvas::Brush{size:2.,..Default::default()},
            tool:mousedraw_canvas::Tool::Brush,color:[24000,0,0,65535],seed:10+i};
        let y=4.+i as f32*5.;
        let p=InkPoint::new(3.,y,1.,10000);
        assert!(d.paint.start(&mut d.editor,spec,p));
        d.paint.release_at(&mut d.editor,InkPoint::new(18.,y,1.,18000),Instant::now());
    }
    d.paint.finish_all(&mut d.editor,&mut d.timing);
    assert_eq!(d.paint.recorded.len(),3);
    assert!(d.paint.recorded.iter().all(|(_,_,ink)|!ink.points.is_empty()&&ink.up.is_some()));
    d.actions_command(403);wait(&mut d);
    assert!(d.paint.action_results.is_none());
    let steps=&d.actions.book.selected().unwrap().steps;
    assert_eq!(steps.len(),3);
    for (i,step) in steps.iter().enumerate(){assert_eq!(step.op["native"]["seed"],10+i);}
}
#[test]
fn playback_commits_once_and_never_publishes_a_stale_result(){
    let mut d=desk();sequence(&mut d,false);
    assert!(d.actions_command(404));wait(&mut d);
    assert_eq!(d.editor.doc().dimensions(),[19,31],"{}",d.message);
    assert_eq!(d.editor.doc().layers.len(),2);
    assert!(d.editor.undo());
    assert_eq!(d.editor.doc().dimensions(),[31,19]);
    assert!(!d.editor.can_undo());
    assert!(d.actions_command(404));d.editor.add_layer().unwrap();wait(&mut d);
    assert_eq!(d.editor.doc().dimensions(),[31,19]);
    assert_eq!(d.editor.doc().layers.len(),2);
}
#[test]
fn paused_work_and_picker_cancel_leave_the_source_unchanged(){
    let mut d=desk();sequence(&mut d,true);
    let revision=d.editor.revision();
    assert!(d.actions_command(404));wait(&mut d);
    assert!(d.actions.player.is_some(),"{}",d.message);
    assert!(d.actions_cancel());
    assert_eq!(d.editor.revision(),revision);
    d.with_actions(|a,d|a.pick(d,Picker::Inputs));
    assert!(!d.actions_file(&Event::Open("unused".into())));
    assert!(d.actions_file(&Event::BatchFiles(vec!["first".into(),"first".into(),"second".into()])));
    assert_eq!(d.actions.batch.paths.len(),2);
    assert!(d.actions.waiting.is_none());
    assert_eq!(d.editor.revision(),revision);
}
#[test]
fn compact_and_desktop_action_dialogs_do_not_edit_documents(){
    let mut d=desk();let old=d.editor.revision();
    for (i,(size,code)) in [([340,690],401),([418,762],402),([1100,735],405)].into_iter().enumerate(){
        d.size=size;d.actions.open=false;d.actions_command(code);
        for j in 0..3{let _=d.run(Duration::from_millis((i*100+j*16) as u64));}
        assert!(d.actions_cancel());
    }
    assert_eq!(d.editor.revision(),old);
}

fn wait_edits(d:&mut Desk){
    let end=Instant::now()+Duration::from_secs(15);
    while d.edits.busy(){
        assert!(Instant::now()<end,"{}",d.message);
        d.tick_edits();d.tick_actions();std::thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn recorder_does_not_evaluate_parameters_when_off_or_publish_failed_jobs(){
    let mut d=desk();
    assert!(d.action_parameter("空闲",||panic!("录制未开启")).is_none());
    capture(&mut d);
    let param=|d:&Desk|d.action_parameter("填充",||json!({"kind":"fill","rgba16":[765,4321,9876,65535]}));
    d.edit_recorded("填充",param(&d),|_,_|Err("模拟失败".into()));
    wait_edits(&mut d);
    d.edit_recorded("填充",param(&d),|_,_|Ok(()));
    assert!(d.cancel_edit());
    d.edit_recorded("填充",param(&d),|_,_|Ok(()));
    d.editor.add_layer().unwrap();
    wait_edits(&mut d);
    d.actions_command(403);wait(&mut d);
    let steps=&d.actions.book.selected().unwrap().steps;
    assert_eq!(steps.len(),1);
    assert_eq!(steps[0].op["kind"],"new");
    assert_eq!(d.editor.doc().layers.len(),2);
}
#[test]
fn committed_filter_records_the_suffix_or_replacement_with_16_bit_maps(){
    use mousedraw_canvas::Selection;
    use mousedraw_filters as fx;
    let mut d=desk();
    let mut doc=d.editor.doc().clone();
    let mut alpha=Selection::new(doc.dimensions(),0);
    alpha.row_mut(3,4)[0]=21543;
    let id=doc.active;
    let op=fx::Op::Automatic(fx::Automatic::Contrast);
    let mut first=fx::Step::new(op.clone(),Some(&alpha));
    first.depth=Some(fx::Mask::Coverage(alpha.clone()));
    let base=fx::Stack{base:Default::default(),steps:vec![first],editing:false};
    base.store(&mut doc,id).unwrap();
    d.editor=Editor::new(doc);
    capture(&mut d);
    let mut stack=fx::Stack::read(d.editor.doc(),id).unwrap().unwrap();
    stack.steps.push(fx::Step::new(op.clone(),None));
    stack.steps.push(fx::Step::new(op,None));
    let job=fx::Job::stack(d.editor.doc(),&stack);
    d.editor.edit("追加",|d|stack.store(d,id)).unwrap();
    d.action_filter(&job);
    let mut updated=fx::Stack::read(d.editor.doc(),id).unwrap().unwrap();
    updated.steps[0].opacity=14321;updated.steps[1].enabled=false;
    let job=fx::Job::stack(d.editor.doc(),&updated);
    d.editor.edit("修改",|d|updated.store(d,id)).unwrap();
    d.action_filter(&job);
    d.actions_command(403);wait(&mut d);
    let recorded=&d.actions.book.selected().unwrap().steps;
    assert_eq!(recorded.len(),2,"{}",d.message);
    let append=&recorded[0].op;
    assert_eq!(append["output"],"stack");
    assert_eq!(append["chain"].as_array().unwrap().len(),2);
    let replace=&recorded[1].op;
    assert_eq!(replace["output"],"replace");
    assert_eq!(replace["chain"].as_array().unwrap().len(),3);
    assert_eq!(replace["chain"][0]["mask"]["depth"],16);
    assert_eq!(replace["chain"][0]["depthMap"]["depth"],16);
    assert_eq!(replace["chain"][1]["enabled"],false);
    assert!((replace["chain"][0]["opacity"].as_f64().unwrap()*65535.-14321.).abs()<1e-6);
}
#[test]
fn playing_a_composed_mesh_uses_original_bounds_and_matches_every_channel(){
    use crate::geometry::frame::{Frame,Mode};
    use mousedraw_edits::transform as tx;
    let mut d=desk();
    let mut doc=d.editor.doc().clone();
    for y in 2..17{
        for x in 4..24{
            doc.active_mut().pixels.row_mut(x,y,31)[0]=[(x*1409)as u16,(y*2751)as u16,23519,54521];
        }
    }
    d.editor=Editor::new(doc);
    capture(&mut d);
    let source=[4.,2.,24.,17.];
    let mut frame=Frame::new(Mode::Grid,source);
    frame.grid.destination[5][1]+=2.;
    frame.translate([1.25,-0.5]);
    frame.switch_creative(Mode::Distort).unwrap();
    frame.corners[2][0]-=1.75;
    frame.switch_creative(Mode::Free).unwrap();
    frame.affine.turn=8.;
    assert_ne!(frame.rect,source);
    let opt=tx::Options::default();
    let action=d.action_transform("组合变形",&frame,opt);
    let field=frame.field().unwrap();
    d.edit_recorded("组合变形",action,move|doc,w|tx::apply(doc,&[],&field,opt,w));
    wait_edits(&mut d);
    d.actions_command(403);wait(&mut d);
    let steps=&d.actions.book.selected().unwrap().steps;
    assert_eq!(steps.len(),1,"{}",d.message);
    assert_eq!(steps[0].op["kind"],"matrix");
    assert_eq!(steps[0].op["bounds"],json!(source));
    assert_eq!(steps[0].op["mesh"]["points"].as_array().unwrap().len(),37*37);
    let expected=d.editor.doc().active_layer().pixels.clone();
    assert!(d.editor.undo());
    assert!(d.actions_command(404));wait(&mut d);
    assert!(d.editor.can_undo(),"{}",d.message);
    let actual=&d.editor.doc().active_layer().pixels;
    for y in 0..19{for x in 0..31{assert_eq!(actual.pixel(x,y),expected.pixel(x,y),"{x}, {y}");}}
    assert!(d.editor.undo());
    assert!(!d.editor.can_undo());
}
#[test]
fn affine_crop_and_selection_parameters_require_their_own_session(){
    use crate::geometry::{frame::{Frame,Mode},page::model::{Model,Kind}};
    use mousedraw_selection::{Mode as Combine,Shape};
    let mut d=desk();capture(&mut d);
    let abandoned=d.action_parameter("旧录制",||json!({"kind":"fill"}));
    d.actions_command(403);wait(&mut d);capture(&mut d);
    let mut f=Frame::new(Mode::Free,[0.,0.,23.,19.]);
    f.affine.turn=15.;f.affine.pivot=[0.1,0.9];f.affine.size=[-1.,0.8];
    let action=d.action_transform("自由变换",&f,Default::default());
    d.editor.edit("自由变换",|doc|{doc.active_mut().opacity=30000;Ok(())}).unwrap();
    d.action_committed(abandoned);
    d.action_committed(action);
    let mut model=Model::new(Kind::Canvas,d.editor.doc());
    model.relative=true;model.rect=[0.,0.,41.,20.];model.anchor=Some([1.,0.]);
    model.normalize();
    let plan=model.plan(d.color,d.background);
    let action=d.action_frame(model,plan);
    d.edit_recorded("画布大小",action,move|d,w|plan.apply(d,w));
    wait_edits(&mut d);
    let shape=Shape::Rect{a:[1.,1.],b:[12.,9.],radius:3.};
    let action=d.action_region("选区",&shape,Combine::Add,false,1.5);
    d.editor.edit("选区",|doc|{doc.selection=Some(mousedraw_canvas::Selection::new(doc.dimensions(),65535));Ok(())}).unwrap();
    d.action_committed(action);
    d.actions_command(403);wait(&mut d);
    let steps=&d.actions.book.selected().unwrap().steps;
    assert_eq!(steps.len(),3,"{}",d.message);
    assert_eq!(steps[0].op["params"]["sx"],-1.);
    assert_eq!(steps[0].op["params"]["pivotY"],0.9);
    assert_eq!(steps[1].op["anchor"],2);
    assert_eq!(steps[1].op["rect"]["w"],10.);
    assert_eq!(steps[1].op["erase"],false);
    assert_eq!(steps[2].op["radius"],3.);
    assert_eq!(steps[2].op["mode"],"add");
    assert_eq!(steps[2].op["antialias"],false);
}

#[test]
fn image_turn_records_only_completed_requests_with_replayable_ids() {
    use mousedraw_edits::geometry::Basis;
    let mut d = desk();
    d.editor.edit("原稿", |doc| {
        doc.active_mut().pixels.row_mut(2, 1, 31)[0] = [2, 4, 6, 32103];
        Ok(())
    }).unwrap();
    capture(&mut d);
    assert!(d.turn_image(Basis::Half));
    assert!(d.cancel_edit());
    for basis in [Basis::FlipY, Basis::Half] {
        assert!(d.turn_image(basis));
        let end = Instant::now() + Duration::from_secs(10);
        while d.edits.busy() {
            d.tick_edits();
            assert!(Instant::now() < end);
            std::thread::yield_now();
        }
        d.tick_actions();
    }
    d.actions_command(403);
    let steps = &d.actions.book.selected().unwrap().steps;
    assert_eq!(steps.len(), 2);
    for (step, name) in steps.iter().zip(["flipY", "half"]) {
        assert!(step.available());
        assert_eq!(*step.op, json!({"kind":"command","id":name}));
    }
}
