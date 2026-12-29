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
    let brush=mousedraw_canvas::Brush{size:3.,tip:Some(tip),..Default::default()};
    let spec=StrokeSpec{brush,tool:mousedraw_canvas::Tool::Brush,color:[0,0,0,65535],seed:0};
    let p=InkPoint::new(5.,5.,1.,100000);
    assert!(d.paint.start(&mut d.editor,spec,p));
    let end=InkPoint::new(9.,8.,0.25,108000);
    d.paint.release_at(&mut d.editor,end,Instant::now());
    d.paint.finish_all(&mut d.editor,&mut d.timing);
    d.tick_actions();d.actions_command(403);wait(&mut d);
    let steps=&d.actions.book.selected().unwrap().steps;
    assert_eq!(steps.len(),1,"{}",d.message);
    assert!(steps[0].op["native"]["brush"]["tip"].is_null());
    assert_eq!(steps[0].op["points"][1]["us"],8000);
    assert_eq!(steps[0].op["points"][1]["p"],0.25);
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
