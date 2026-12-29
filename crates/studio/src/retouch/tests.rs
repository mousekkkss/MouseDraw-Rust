use super::*;
use crate::View;
use mousedraw_canvas::{Depth,Editor};
use std::time::{Duration,Instant};

fn desk()->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.gallery.open=false;
    let mut doc=Document::new(256,32,Depth::Sixteen).unwrap();
    for x in 0..256{for y in 0..32{
        doc.active_mut().pixels.row_mut(x,y,256)[0]=[413+x as u16*64,255*y as u16+121,19221,65535];
    }}
    d.editor=Editor::new(doc);d.size=[726,420];
    d.view=View::new([256,32]);d.view.layout(Rect::from_min_size(Pos2::ZERO,vec2(726.,420.)));
    d.view.zoom=2.;d.view.fitted=false;
    d.tick_retouch();d
}
fn event(d:&mut Desk,phase:Phase,x:f32,t:u64){
    let p=d.view.screen(pos2(x,12.5));
    let packet=Pointer{source:Source::Mouse,id:11,phase,x:p.x,y:p.y,pressure:1.,time_us:t,buttons:1,
        tilt_x:0.,tilt_y:0.,azimuth:0.};
    assert!(d.retouch_pointer(packet,p),"{} {:?}",d.message,phase);
}
fn wait(d:&mut Desk){
    let start=Instant::now();
    loop{
        d.tick_retouch();
        if !d.retouch.painting.busy(){break}
        assert!(start.elapsed().as_secs()<15,"{}",d.message);
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn sample_and_two_fast_strokes_share_an_aligned_offset_but_undo_separately(){
    let mut d=desk();
    d.retouch.tips[0].diameter=6.;d.retouch.tips[0].hardness=100.;
    assert!(d.retouch_command(275));
    d.raw.modifiers.alt=true;event(&mut d,Phase::Down,23.5,1000);d.raw.modifiers.alt=false;
    assert!(!d.retouch_captured());
    let original=d.editor.doc().active_layer().pixels.clone();
    for (i,x)in[75.5,127.5].into_iter().enumerate(){
        event(&mut d,Phase::Down,x,2000+3000*i as u64);
        event(&mut d,Phase::Up,x,3000+3000*i as u64);
    }
    assert!(d.retouch.editing());wait(&mut d);
    assert!(!d.retouch.editing());
    for x in [75,127]{assert_eq!(d.editor.doc().active_layer().pixels.pixel(x,12),original.pixel(23,12),"{}",d.message);}
    assert!(d.editor.undo());
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(127,12),original.pixel(127,12));
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(75,12),original.pixel(23,12));
    assert!(d.editor.undo());assert!(d.editor.doc().active_layer().pixels.same(&original));
}
#[test]
fn cancellation_invalidates_temporary_tiles_without_touching_history(){
    let mut d=desk();d.retouch_command(278);
    let rev=d.editor.revision();let src=d.editor.doc().active_layer().pixels.clone();
    event(&mut d,Phase::Down,72.5,100);
    event(&mut d,Phase::Move,130.5,3800);wait(&mut d);
    let p=d.retouch.preview().expect("interactive tiles");
    assert_ne!(p.active_layer().pixels.pixel(75,12),src.pixel(75,12));
    assert!(d.editor.doc().active_layer().pixels.same(&src));
    assert!(d.retouch_cancel());assert!(d.retouch.preview().is_none());
    assert!(!d.retouch.editing());assert_eq!(d.editor.revision(),rev);
}
#[test]
fn later_edits_supersede_queued_strokes(){
    let mut d=desk();d.retouch_command(277);
    event(&mut d,Phase::Down,12.5,100);event(&mut d,Phase::Up,24.5,2000);
    d.tick_retouch();
    d.editor.add_layer().unwrap();let rev=d.editor.revision();let id=d.editor.doc().active;
    wait(&mut d);assert_eq!(d.editor.revision(),rev);
    assert_eq!(d.editor.doc().active,id);assert!(d.editor.doc().active_layer().pixels.is_empty());
    assert!(!d.retouch.editing());
}
#[test]
fn adjustments_to_a_source_can_be_cancelled_and_reset_per_document(){
    let mut d=desk();d.retouch_command(275);
    d.retouch.sources.pick=true;event(&mut d,Phase::Down,11.4,1000);
    assert!(d.retouch_command(296));assert!(d.retouch.modal());
    d.retouch.source_dialog.as_mut().unwrap().slots[0]=None;
    assert!(d.retouch_cancel());
    let a=d.retouch.sources.active().unwrap();
    let m=a.transform(false,[22.8,14.1]);
    let q=m.at([22.8,14.1]).unwrap();
    assert!((q[0]-11.8).abs()<0.001);
    d.retouch.project=None;d.tick_retouch();
    assert!(d.retouch.sources.active().is_none());
}
#[test]
fn healing_uses_stamp_slot_without_overwriting_its_alignment(){
    let mut d=desk();
    d.retouch_command(275);d.retouch.sources.pick=true;event(&mut d,Phase::Down,22.5,1000);
    d.retouch_command(280);d.retouch.healing.settings.replace=true;
    d.retouch.tips[5].diameter=7.;
    let expected=d.editor.doc().active_layer().pixels.pixel(22,12);
    event(&mut d,Phase::Down,143.5,2000);event(&mut d,Phase::Up,143.5,3500);
    wait(&mut d);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(143,12),expected,"{}",d.message);
    let a=d.retouch.sources.active().unwrap();
    assert_eq!(a.destination,None);assert_eq!(a.healing_destination,Some([143.5,12.5]));
}
#[test]
fn manual_illumination_settings_do_not_override_spot_healing_algorithm(){
    let mut d=desk();
    assert!(d.retouch_command(279));assert_eq!(d.input.extra,Some(279));
    d.retouch.healing.settings.method=mousedraw_filters::retouch::repair::Method::Texture;
    assert!(d.retouch_command(282));assert_eq!(d.input.extra,Some(280));
    assert!(d.retouch_command(279));assert_eq!(d.retouch.healing.settings.method,mousedraw_filters::retouch::repair::Method::Texture);
}
#[test]
fn patch_polygon_creates_selection_and_the_repair_cycle_visits_each_tool(){
    let mut d=desk();
    for expected in [279,280,281]{d.retouch_command(282);assert_eq!(d.input.extra,Some(expected));}
    for (i,(phase,x,y)) in [(Phase::Down,24.,6.),(Phase::Move,61.,6.),(Phase::Move,61.,24.),(Phase::Move,24.,24.),(Phase::Up,24.,6.)].into_iter().enumerate(){
        let at=d.view.screen(pos2(x,y));
        let p=Pointer{source:Source::Mouse,id:12,phase,x:at.x,y:at.y,pressure:1.,tilt_x:0.,tilt_y:0.,azimuth:0.,buttons:1,time_us:i as u64*2400};
        assert!(d.retouch_pointer(p,at));
    }
    let start=Instant::now();
    while d.retouch.busy(){
        d.tick_retouch();assert!(start.elapsed().as_secs()<10);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(d.editor.doc().selection.as_ref().expect("patch lasso").value(37,17),65535);
    assert_eq!(d.editor.doc().selection.as_ref().unwrap().value(183,17),0);
    assert!(d.editor.undo());assert!(d.editor.doc().selection.is_none());
    d.retouch_command(282);assert_eq!(d.input.extra,Some(279));
}
#[test]
fn cancelling_a_content_aware_preview_keeps_the_exact_selection(){
    let mut d=desk();
    d.editor.edit("合成区域",|doc|{
        doc.selection=Some(mousedraw_canvas::Selection::rectangle(doc.dimensions(),[21,9],[39,21]));Ok(())
    }).unwrap();
    let start=d.editor.revision();
    let mask=d.editor.doc().selection.clone().unwrap();
    d.retouch_command(44);assert!(d.retouch.modal());
    assert!(!d.retouch.repair_preview_ready().unwrap());d.tick_retouch();
    assert!(d.retouch_cancel());assert_eq!(d.editor.revision(),start);
    assert!(d.editor.doc().selection.as_ref().unwrap().same(&mask));
    assert!(!d.retouch.modal());assert!(!d.retouch.editing());
}
