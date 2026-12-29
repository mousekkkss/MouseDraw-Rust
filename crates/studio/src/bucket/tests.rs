use super::*;
use mousedraw_canvas::{Editor,Depth};
use std::time::Instant;
fn desk()->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.size=[800,580];
    d.editor=Editor::new(Document::new(74,53,Depth::Sixteen).unwrap());
    d.view=crate::View::new([74,53]);
    d.view.layout(Rect::from_min_size(Pos2::ZERO,vec2(800.,580.)));
    d.view.zoom=5.;d.view.fitted=false;
    d.tick_selection();
    assert!(d.bucket_command());
    d
}
fn pen(phase:Phase)->Pointer{
    Pointer{phase,source:Source::Pen,id:3,pressure:0.31,buttons:1,x:400.,y:290.,time_us:5000,tilt_x:0.,tilt_y:0.,azimuth:0.}
}
fn settle(d:&mut Desk){
    let until=Instant::now()+Duration::from_secs(12);
    while d.bucket.busy()||d.edits.busy(){
        assert!(Instant::now()<until,"{}",d.message);
        d.now+=0.03;d.tick_edits();d.tick_bucket();std::thread::sleep(Duration::from_millis(2));
    }
}
#[test]
fn local_fill_is_one_edit_and_cancel_and_plane_changes_never_publish(){
    let mut d=desk();
    let at=d.view.rect.center();
    let rev=d.editor.revision();
    assert!(d.bucket_pointer(pen(Phase::Down),at));
    assert!(d.bucket_pointer(pen(Phase::Cancel),at));
    assert!(!d.bucket.captured()&&!d.edits.busy());assert_eq!(d.editor.revision(),rev);
    assert!(d.bucket_pointer(pen(Phase::Down),at));
    d.editor.add_layer().unwrap();
    assert!(d.bucket_pointer(pen(Phase::Up),at));
    assert!(!d.edits.busy());
    assert_eq!(d.editor.doc().stored_tiles(),0);
    let before=d.editor.revision();
    assert!(d.bucket_pointer(pen(Phase::Down),at));
    assert!(d.bucket_pointer(pen(Phase::Up),at));settle(&mut d);
    assert_ne!(d.editor.revision(),before,"{}",d.message);
    assert_eq!(d.editor.doc().active_layer().pixels.pixel(10,9)[3],65535);
    assert!(d.editor.undo());assert_eq!(d.editor.revision(),before);
}
#[test]
fn replace_all_uses_only_the_seed_without_recording_a_drag(){
    let mut d=desk();
    let center=d.view.rect.center();
    d.bucket.settings.options.contiguous=false;
    d.bucket.settings.options.multi=true;
    assert!(d.bucket_pointer(pen(Phase::Down),center));
    let first=d.bucket.drag.as_ref().unwrap().request.points[0];
    for i in 1..=64{
        assert!(d.bucket_pointer(pen(Phase::Move),center+vec2(i as f32,5.)));
    }
    assert_eq!(d.bucket.drag.as_ref().unwrap().request.points,[first]);
    assert!(d.bucket_cancel());
    assert!(!d.edits.busy()&&!d.editor.can_undo());
    d.bucket.settings.options.contiguous=true;
    assert!(d.bucket_pointer(pen(Phase::Down),center));
    assert!(d.bucket_pointer(pen(Phase::Move),center+vec2(30.,5.)));
    assert_eq!(d.bucket.drag.as_ref().unwrap().request.points.len(),2);
    assert!(d.bucket_cancel());
}
#[test]
fn pressure_and_mode_are_frozen_and_the_second_finger_navigates(){
    let mut d=desk();
    d.bucket.settings.options.mode=Mode::Missed;
    let at=d.view.rect.center();
    assert!(d.bucket_pointer(pen(Phase::Down),at));
    d.bucket.settings.options.mode=Mode::Point;
    let mut motion=pen(Phase::Move);motion.pressure=0.9;
    assert!(d.bucket_pointer(motion,at+vec2(20.,0.)));
    let request=&d.bucket.drag.as_ref().unwrap().request;
    assert_eq!(request.options.mode,Mode::Missed);
    assert_eq!(request.points.len(),2);
    assert!(request.points[0].pressure<request.points[1].pressure);
    assert!(d.bucket_cancel());
    let mut tap=pen(Phase::Down);tap.source=Source::Finger;
    assert!(d.bucket_pointer(tap,at));
    tap.id+=1;
    assert!(d.bucket_pointer(tap,at+vec2(25.,0.)));
    assert!(!d.bucket.captured()&&!d.edits.busy());
    assert!(!d.editor.can_undo());
}
#[test]
fn reference_and_preset_changes_are_private_until_applied(){
    let mut d=desk();
    d.open_bucket_settings();
    let panel=d.bucket.panel.as_mut().unwrap();
    panel.refs.insert(d.editor.doc().active);
    panel.settings.options.mode=Mode::Area;
    panel.settings.presets.push(Preset{name:"测试".into(),options:panel.settings.options});
    assert!(d.bucket_cancel());
    assert!(!edit::paper::reference(d.editor.doc().active_layer()));
    assert!(d.bucket.settings.presets.is_empty());
    assert_eq!(d.bucket.settings.options.mode,Mode::Point);
    d.open_bucket_settings();d.editor.add_layer().unwrap();d.tick_bucket();
    assert!(!d.bucket.modal());
}
#[test]
fn preview_and_responsive_controls_are_bounded_and_do_not_change_the_source(){
    let mut d=desk();let old=d.editor.revision();
    d.bucket_example();settle(&mut d);
    assert_eq!(d.bucket.preview_ready(),Ok(true));
    for (i,(size,tab)) in [([1390,874],Tab::Region),([805,1200],Tab::Source),
        ([362,742],Tab::Paint),([753,396],Tab::Region),([800,500],Tab::Paint),
        ([800,500],Tab::Source),([534,435],Tab::Region)].into_iter().enumerate(){
        d.size=size;d.bucket.panel.as_mut().unwrap().tab=tab;
        for j in 0..4{let _=d.run(Duration::from_millis((i*100+j*15) as u64));}
        let [r,title,preview,options,footer,cancel,apply]=d.bucket.panel.as_ref().unwrap().bounds;
        assert!(d.context.screen_rect().expand(1.).contains_rect(r),"{size:?} {r:?}");
        for item in [title,preview,options,footer,cancel,apply]{
            assert!(item.is_positive()&&r.expand(1.).contains_rect(item),"{size:?} {r:?} {item:?}");
        }
        assert!(!preview.intersects(options));
        assert!(footer.contains_rect(cancel)&&footer.contains_rect(apply)&&cancel.right()<apply.left());
    }
    d.bucket.reset_graphics();settle(&mut d);
    assert_eq!(d.bucket.preview_ready(),Ok(true));
    assert!(d.bucket_cancel());assert_eq!(d.editor.revision(),old);
}
