use super::*;
use mousedraw_canvas::{Brush,Depth,Document,Editor};
use mousedraw_rulers::{Guide,Hatching,Lazy,Line};
mod pending;

fn desk()->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.gallery.open=false;
    d.size=[960,648];
    d.ppp=1.5;
    let size=[160,96];
    d.editor=Editor::new(Document::new(size[0],size[1],Depth::Sixteen).unwrap());
    d.view=crate::View::new(size);
    d.view.layout(egui::Rect::from_min_size(pos2(0.,0.),vec2(640.,432.)));
    d.view.zoom=3.;
    d.view.fitted=false;
    d.tool=Tool::Brush;
    *d.brush_mut()=Brush{size:4.,hardness:1.,pressure_size:false,..Default::default()};
    d
}
fn send(d:&mut Desk,source:Source,phase:Phase,x:f32,y:f32,t:u64){
    let screen=d.view.screen(pos2(x,y));
    let p=Pointer{id:11,source,phase,x:screen.x*d.ppp,y:screen.y*d.ppp,pressure:0.75,
        tilt_x:0.11,tilt_y:0.14,azimuth:0.32,time_us:t,buttons:1};
    d.pointer(p);
}

#[test]
fn ruler_axis_capture_is_reversible_and_cannot_consume_a_finger_as_a_handle(){
    let mut d=desk();
    let revision=d.editor.revision();
    d.tracing.select(Ruler::Line);
    d.finger_paint=true;
    send(&mut d,Source::Finger,Phase::Down,10.,10.,1000);
    send(&mut d,Source::Finger,Phase::Up,10.,10.,1500);
    assert!(d.tracing.awaiting_axis()&&!d.paint.busy()&&d.input.ruler_drag.is_none());
    send(&mut d,Source::Pen,Phase::Down,10.,10.,2000);
    assert!(d.input.ruler_drag.is_some()&&d.input.contact.is_none());
    send(&mut d,Source::Pen,Phase::Move,105.,10.,3000);
    send(&mut d,Source::Pen,Phase::Up,110.,10.,4000);
    assert!(d.input.ruler_drag.is_none()&&!d.paint.busy());
    let before=d.tracing.guide().unwrap();
    send(&mut d,Source::Mouse,Phase::Down,110.,10.,5000);
    send(&mut d,Source::Mouse,Phase::Move,10.,80.,6000);
    assert_ne!(d.tracing.guide(),Some(before));
    send(&mut d,Source::Mouse,Phase::Cancel,10.,80.,7000);
    assert_eq!(d.tracing.guide(),Some(before));
    assert!(d.tracing.undo()&&d.tracing.awaiting_axis());
    assert_eq!(d.editor.revision(),revision);
}

#[test]
fn actual_studio_input_keeps_hatching_disconnected_through_up_and_undo(){
    let mut d=desk();
    d.tracing.set_guide(Guide::Line(Line{start:[15.,12.],end:[110.,12.]}));
    d.tracing.set_hatching(Hatching{enabled:true,..Default::default()});
    send(&mut d,Source::Pen,Phase::Down,8.5,30.5,1000);
    assert!(d.input.trace.is_some());
    send(&mut d,Source::Pen,Phase::Move,100.5,33.5,9000);
    send(&mut d,Source::Pen,Phase::Move,8.5,62.5,17000);
    assert!(d.input.trace.as_ref().unwrap().paused());
    assert!(d.spray().is_none());
    send(&mut d,Source::Pen,Phase::Up,100.5,60.5,25000);
    assert!(d.input.trace.is_none()&&d.input.contact.is_none());
    d.finish_ink();
    let img=d.editor.doc().current_plane();
    assert!(img.pixel(44,30)[3]>0&&img.pixel(44,62)[3]>0);
    assert_eq!(img.pixel(54,46),[0;4]);
    assert!(d.editor.undo());
    assert_eq!(d.editor.doc().current_plane().pixel(44,62),[0;4]);
    assert!(!d.editor.undo());
}

#[test]
fn native_cancel_discards_the_follow_circle_and_all_unconfirmed_points(){
    let mut d=desk();
    d.tracing.set_lazy(Lazy{enabled:true,..Default::default()});
    send(&mut d,Source::Pen,Phase::Down,25.,25.,1000);
    send(&mut d,Source::Pen,Phase::Move,71.,25.,5000);
    let cursor=d.input.trace.as_ref().unwrap().cursor().unwrap();
    assert!((cursor.tip[0]-(71.-50./3.)).abs()<0.001);
    send(&mut d,Source::Pen,Phase::Cancel,71.,25.,6000);
    assert!(d.input.trace.is_none()&&d.input.contact.is_none());
    assert!(!d.paint.busy()&&!d.editor.drawing());
    assert_eq!(d.editor.doc().current_plane().pixel(25,25),[0;4]);
}

#[test]
fn interrupted_hatch_return_does_not_emit_a_gap_lift_or_spray_sample(){
    let mut d=desk();
    d.paint.sharing=true;
    d.tracing.set_guide(Guide::Line(Line{start:[15.,12.],end:[110.,12.]}));
    d.tracing.set_hatching(Hatching{enabled:true,..Default::default()});
    send(&mut d,Source::Pen,Phase::Down,8.5,30.5,1000);
    send(&mut d,Source::Pen,Phase::Move,100.5,33.5,9000);
    send(&mut d,Source::Pen,Phase::Move,8.5,62.5,17000);
    send(&mut d,Source::Pen,Phase::Move,8.6,62.5,21000);
    let trace=d.input.trace.as_ref().unwrap();
    assert!(trace.paused()&&trace.mode().is_some());
    d.event(crate::Event::Interrupted);
    assert_eq!(d.paint.recorded.len(),1);
    let log=&d.paint.recorded[0].2;
    assert_eq!(log.points.len(),2);
    assert!(log.up.is_none());
    let img=d.editor.doc().current_plane();
    assert!(img.pixel(44,30)[3]>0);
    assert_eq!(img.pixel(54,46),[0;4]);
    assert_eq!(img.pixel(8,62),[0;4]);
}
