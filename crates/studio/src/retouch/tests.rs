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
