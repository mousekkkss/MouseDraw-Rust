//! Only generated contacts, rasters and reference clocks. No device,
//! personal brush or user project is needed for these checks.
use super::*;
use crate::timing::Timing;
use mousedraw_canvas::{Document,Editor,Depth,StrokeSpec,Tool,InkPoint};
use std::path::PathBuf;
mod point_progress;
mod dispatch;

fn event(phase:Phase,n:u64)->Pointer{
    Pointer{phase,source:Source::Pen,id:182,time_us:7_000+n*1000,x:432.+n as f32*18.,y:322.,
        pressure:if phase==Phase::Up{0.}else{0.75},tilt_x:0.,tilt_y:-0.1,azimuth:0.,buttons:u32::from(phase!=Phase::Up)}
}
fn frame(at:Instant)->Frame{
    Frame{start:at,acquiring:at,acquired:at,rendered:at,submitted:at,returned:at+Duration::from_millis(1),
        active:true,refresh:120.}
}

#[test]
fn layer_projection_requires_the_actual_activated_layer_and_same_workspace(){
    let mut monitor=Monitor::default();
    monitor.begin();
    let first=Instant::now();
    monitor.canvas(7,1,2);
    let switched=Instant::now();
    monitor.activation(7,2,switched,true);
    if switched>first{
        // The projection was encoded before the click, so cannot confirm it.
        monitor.present(frame(first));
        assert_eq!(monitor.session().unwrap().stats.operations.layer_projection.n,0);
    }
    monitor.before_frame();
    monitor.canvas(7,1,2);
    monitor.present(frame(switched+Duration::from_millis(6)));
    monitor.activation(7,3,Instant::now(),true);
    monitor.activation(7,4,Instant::now(),true);
    monitor.canvas(8,1,4);
    monitor.present(frame(Instant::now()));
    monitor.activation(7,2,Instant::now(),false);
    monitor.activation(7,5,Instant::now(),true);
    monitor.canvas(7,1,1);
    monitor.present(frame(Instant::now()));
    monitor.activation(7,6,Instant::now(),true);
    monitor.session().unwrap().stop();
    let op=&monitor.run.as_ref().unwrap().stats.operations;
    assert_eq!(op.layer_activate.n,5);
    assert_eq!((op.layer_projection.n,op.layer_projection.max),(1,7000));
    assert_eq!((op.layer_refused,op.layer_superseded,op.layer_no_projection),(1,1,3));
}

#[test]
fn a_frame_without_the_matching_changed_projection_never_ends_the_timer(){
    let mut track=Contact::new(1,5,Source::Pen);
    let mut row=Lane::default();
    let start=Instant::now();
    let at=|ms:u64|start+Duration::from_millis(ms);
    let sample=|ms:u64|Sample{received:at(ms),device:Some(at(ms-2))};
    track.receive(&mut row,Phase::Down,1,sample(2));
    track.receive(&mut row,Phase::Move,2,sample(3));
    track.present(&mut row,at(5),Some((5,3)));
    assert_eq!(row.down.n,0);
    track.adopt(&mut row,1,3,None,true,at(7),at(8));
    track.present(&mut row,at(10),Some((7,3)));
    track.present(&mut row,at(11),Some((5,4)));
    assert_eq!(row.down.n,0);
    track.present(&mut row,at(13),Some((5,3)));
    assert_eq!((row.down.n,row.down.max,row.device_down.max),(1,11_000,13_000));
    assert_eq!(row.motion.n,0);
    track.receive(&mut row,Phase::Up,2,sample(14));
    track.adopt(&mut row,2,4,Some(true),true,at(17),at(21));
    assert_eq!((row.lift_worker.max,row.worker_adoption.max,row.lift_adoption.max),(3000,4000,7000));
    assert_eq!(row.lift_projection.n,0);
    track.present(&mut row,at(24),Some((5,4)));
    assert_eq!((row.motion.n,row.motion.max,row.device_motion.max),(1,21_000,23_000));
    assert_eq!((row.lift_projection.max,row.device_lift_projection.max),(10_000,12_000));
    assert_eq!((row.drawn_by_preview,row.drawn_by_raster),(0,2));
}

#[test]
fn monitor_is_disabled_until_requested_and_copies_only_bounded_aggregates(){
    let mut monitor=Monitor::default();
    let time=Instant::now();
    monitor.clock(Some(time));
    monitor.present(frame(time));
    assert!(monitor.run.is_none()&&monitor.device.is_none());
    monitor.begin();
    monitor.save(Duration::from_micros(350),true,false);
    monitor.save(Duration::from_micros(480),false,false);
    monitor.save(Duration::from_micros(120),true,true);
    let s=monitor.session().unwrap();
    let mut track=Contact::new(9123,84455,Source::Eraser);
    let row=&mut s.stats.lanes[1];
    let tick=Sample{received:time,device:None};
    assert!(!track.receive(row,Phase::Down,1,tick));
    let mut discarded=0;
    for i in 2..=WAITERS+44{
        discarded+=usize::from(track.receive(row,Phase::Move,i,tick));
    }
    assert_eq!(discarded,44);
    assert!(track.outstanding.front().unwrap().down);
    assert_eq!(track.outstanding.len(),WAITERS);
    s.tracks.push_back(track);
    monitor.cancel(9123);
    let s=monitor.session().unwrap();
    s.stop();
    let json=s.report();
    assert_eq!(json["origin"],"synthetic_test");
    let ops=&json["aggregate"]["operations"];
    assert_eq!(ops["automatic_launch"]["n"],1);
    assert_eq!(ops["explicit_launch"]["n"],1);
    assert_eq!(ops["schedule_error"],1);
    assert_eq!(json["aggregate"]["lanes"][1]["cancelled"],1);
    assert!(json.to_string().len()<65536);
    for key in ["serial","project","coordinate","title","brush","pointer_id","device_id","tilt","pressure"]{
        assert!(!json.to_string().contains(&format!("\"{key}\"")));
    }
    monitor.save(Duration::from_secs(8),true,false);
    assert_eq!(monitor.run.as_ref().unwrap().report(),json);
    monitor.begin();
    assert_eq!(monitor.session().unwrap().stats.operations.automatic_launch.n,0);
}

#[test]
fn physical_clock_is_optional_and_same_timestamp_changes_remain_distinct(){
    let mut app=crate::App::new(PathBuf::new(),false,None);
    app.resize(1024,720,1.);
    for n in 1..=3{let _=app.desk.run(Duration::from_millis(n*16));}
    app.desk.paint.diagnostics.begin();
    for (n,phase) in [Phase::Down,Phase::Move,Phase::Move,Phase::Up].into_iter().enumerate(){
        let mut p=event(phase,n as u64);
        p.time_us=11_000;
        if n==1{app.event(crate::Event::Pointer(p));}
        else{app.pointer_at(p,Instant::now());}
    }
    let d=&mut app.desk;
    d.finish_ink();
    let tracker=&mut d.paint.diagnostics;
    let run=tracker.run.as_ref().unwrap();
    let row=&run.stats.lanes[0];
    assert_eq!((row.strokes,row.moves,row.lifts,row.changes),(1,2,1,1));
    assert_eq!(row.worker_points,3);
    assert_eq!((row.point_worker.n,row.point_adoption.n),(3,3));
    assert_eq!(row.point_clean_batch+row.point_dirty_batch,3);
    assert_eq!(row.point_progress_dropped,0);
    assert_eq!(row.down.n,0);
    tracker.canvas(d.projects.current.key,d.editor.revision(),d.editor.doc().active);
    tracker.present(frame(Instant::now()));
    let run=tracker.run.as_ref().unwrap();
    let row=&run.stats.lanes[0];
    assert_eq!((row.down.n,row.device_down.n,row.motion.n,row.device_motion.n),(1,1,2,1));
    assert_eq!((row.lift_adoption.n,row.lift_projection.n,row.device_lift_projection.n),(1,1,1));
    assert!(run.tracks.is_empty());
}

fn spec()->StrokeSpec{
    StrokeSpec{brush:mousedraw_ink::Brush{size:14.,opacity:1.,hardness:1.,stabilization:0.,
        ..mousedraw_ink::Brush::studio_default(Tool::Brush)},tool:Tool::Brush,color:[121,4103,543,65535],seed:77}
}
#[test]
fn cancelled_contact_and_new_contact_do_not_share_a_report_even_with_a_reused_id(){
    let mut editor=Editor::new(Document::new(128,32,Depth::Sixteen).unwrap());
    let mut paint=Paint::default();
    paint.lane=None;
    paint.diagnostics.begin();
    let begin=|paint:&mut Paint,editor:&mut Editor|{
        let received=Instant::now();
        assert!(paint.start(editor,spec(),InkPoint::new(16.,12.,0.75,7000)));
        paint.observe_input(event(Phase::Down,0),received,1);
    };
    begin(&mut paint,&mut editor);
    paint.cancel(&mut editor);
    begin(&mut paint,&mut editor);
    let up=Instant::now();
    paint.release_at(&mut editor,InkPoint::new(67.,12.,0.5,8000),up);
    paint.observe_input(event(Phase::Up,1),up,1);
    paint.finish_all(&mut editor,&mut Timing::default());
    paint.diagnostics.canvas(1,editor.revision(),editor.doc().active);
    paint.diagnostics.present(frame(Instant::now()));
    let row=&paint.diagnostics.run.as_ref().unwrap().stats.lanes[0];
    assert_eq!((row.strokes,row.cancelled,row.down.n,row.changes),(2,1,1,1));
    assert_eq!(row.device_down.n,0);
}

#[test]
#[ignore="requires the CI Vulkan adapter"]
fn offscreen_feedback_is_acknowledged_only_when_the_gpu_callback_encodes(){
    let mut gpu=pollster::block_on(crate::gpu::Gpu::offscreen()).unwrap();
    let texture=gpu.device.create_texture(&wgpu::TextureDescriptor{
        label:None,size:wgpu::Extent3d{width:128,height:32,depth_or_array_layers:1},
        mip_level_count:1,sample_count:1,dimension:wgpu::TextureDimension::D2,
        format:wgpu::TextureFormat::Rgba8Unorm,usage:wgpu::TextureUsages::RENDER_ATTACHMENT,view_formats:&[],
    });
    let ctx=egui::Context::default();
    let mut editor=Editor::new(Document::new(128,32,Depth::Sixteen).unwrap());
    let mut paint=Paint::default();
    paint.diagnostics.begin();
    // Match Desk::pointer. The worker can finish a batch before start
    // or point returns, so receipt must precede dispatch.
    let down=Instant::now();
    assert!(paint.start(&mut editor,spec(),InkPoint::new(12.,16.,1.,7000)));
    paint.observe_input(event(Phase::Down,0),down,4);
    let motion=Instant::now();
    paint.point(&mut editor,InkPoint::new(75.,16.,1.,8000));
    paint.observe_input(event(Phase::Move,1),motion,4);
    let bounds=egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(128.,32.));
    let mut view=crate::View::new([128,32]);
    view.fitted=false;
    view.layout(bounds);
    let out=ctx.run(egui::RawInput{screen_rect:Some(bounds),..Default::default()},|ctx|{
        let painter=ctx.layer_painter(egui::LayerId::background());
        paint.paint(&painter,&view,editor.doc(),false,120.,None);
    });
    paint.diagnostics.present(frame(Instant::now()));
    assert_eq!(paint.diagnostics.run.as_ref().unwrap().stats.lanes[0].down.n,0);
    gpu.draw(&ctx,out,&texture.create_view(&Default::default()),[128,32]);
    paint.diagnostics.present(frame(Instant::now()));
    let row=&paint.diagnostics.run.as_ref().unwrap().stats.lanes[0];
    assert_eq!((row.down.n,row.motion.n,row.drawn_by_preview),(1,1,2));
    assert_eq!(row.drawn_by_raster,0);
    // The preview consumed presentation probes only. The independent
    // progress probes still have to observe the raster acknowledgements.
    paint.finish_all(&mut editor,&mut Timing::default());
    let row=&paint.diagnostics.run.as_ref().unwrap().stats.lanes[0];
    assert_eq!(row.worker_points,2);
    assert_eq!((row.point_dispatch.n,row.point_start.n),(2,2));
    assert_eq!((row.point_worker.n,row.point_adoption.n),(2,2));
    assert_eq!(row.point_clean_batch+row.point_dirty_batch,2);
    assert_eq!(row.point_progress_dropped,0);
    paint.cancel(&mut editor);
    // Software Vulkan may compile the first pipeline asynchronously.
    // Finish only during test teardown, after every timing assertion.
    gpu.device.poll(wgpu::Maintain::Wait);
}
