use super::*;
use mousedraw_canvas::{Depth,Editor};
use std::time::Instant;

fn desk()->Desk{
    let mut d=Desk::new(Default::default(),false,None);
    d.size=[880,630];
    let mut image=Document::new(96,64,Depth::Sixteen).unwrap();
    for y in 5..59{
        for x in 6..90{
            let red=if (37..59).contains(&x){55001}else{12000};
            image.active_mut().pixels.row_mut(x,y,96)[0]=[red,7400,13000,65535];
        }
    }
    d.view=crate::View::new(image.dimensions());d.editor=Editor::new(image);
    assert!(d.scale_command());settle(&mut d);d
}
fn settle(d:&mut Desk){
    let until=Instant::now()+Duration::from_secs(12);
    while d.scaling.busy()||d.scaling.dialog.as_ref().is_some_and(|s|s.at.is_some()){
        assert!(Instant::now()<until,"{}",d.message);
        d.now+=0.03;d.tick_scaling();std::thread::sleep(Duration::from_millis(1));
    }
}
fn apply(d:&mut Desk){
    let mut s=d.scaling.dialog.take().unwrap();s.apply(d).unwrap();
    d.scaling.dialog=Some(s);
}
#[test]
fn pen_samples_use_pressure_and_cancel_preserves_the_last_mark(){
    let mut d=desk();
    let s=d.scaling.dialog.as_mut().unwrap();
    s.tool=Tool::Brush(Pen::Protect);
    s.layout(Rect::from_min_size(Pos2::ZERO,vec2(450.,330.)));
    let mut event=Pointer{id:4,source:Source::Pen,phase:Phase::Down,x:120.,y:100.,pressure:0.35,tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:1000,buttons:1};
    assert!(d.scale_pointer(event,pos2(120.,100.)));
    event.phase=Phase::Move;event.pressure=0.8;assert!(d.scale_pointer(event,pos2(145.,140.)));
    event.phase=Phase::Up;event.pressure=0.;assert!(d.scale_pointer(event,pos2(150.,145.)));
    let mark=&d.scaling.dialog.as_ref().unwrap().q.guard.marks[0];
    assert_eq!(mark.points.len(),2);assert_eq!(mark.points[0].pressure,0.35);
    event.phase=Phase::Down;assert!(d.scale_pointer(event,pos2(180.,130.)));
    event.phase=Phase::Cancel;assert!(d.scale_pointer(event,pos2(220.,170.)));
    assert_eq!(d.scaling.dialog.as_ref().unwrap().q.guard.marks.len(),1);
    assert!(d.scale_history(false));
    assert!(d.scaling.dialog.as_ref().unwrap().q.guard.marks.is_empty());
    assert!(d.scale_history(true));assert!(d.scale_cancel());
    assert!(!d.editor.can_undo());
}
#[test]
fn preview_rebuild_and_commit_are_separate_from_studio_history(){
    let mut d=desk();
    let rev=d.editor.revision();
    d.scaling.reset_graphics();
    d.tick_scaling();settle(&mut d);
    let s=d.scaling.dialog.as_mut().unwrap();
    assert!(s.images.is_some(),"{}",s.error);
    s.q.dimension(false,80.,true);s.q.copy=true;s.changed(d.now);
    settle(&mut d);assert_eq!(d.editor.revision(),rev);
    apply(&mut d);settle(&mut d);
    assert_eq!(d.editor.doc().layers.len(),2,"{}",d.message);
    assert!(!d.scaling.modal());assert!(d.editor.undo());
    assert_eq!(d.editor.revision(),rev);
    assert_eq!(d.editor.doc().layers.len(),1);
}
#[test]
fn stale_or_cancelled_work_cannot_replace_current_drawing(){
    let mut d=desk();
    d.scaling.dialog.as_mut().unwrap().q.shift(-3.,0.);
    apply(&mut d);
    assert!(d.scale_cancel());
    assert!(d.scaling.modal());assert!(!d.editor.can_undo());
    apply(&mut d);
    d.editor.add_layer().unwrap();
    let id=d.editor.doc().active;
    d.tick_scaling();
    assert!(!d.scaling.modal());assert_eq!(d.editor.doc().active,id);
    assert_eq!(d.editor.doc().layers.len(),2);
}
#[test]
fn responsive_controls_do_not_change_the_document(){
    let mut d=desk();let old=d.editor.revision();
    for (i,size) in [[1390,874],[805,1200],[1180,720],[380,740],[772,416]].into_iter().enumerate(){
        d.size=size;
        for j in 0..4{
            let _=d.run(Duration::from_millis((i*100+j*15) as u64));
        }
        let session=d.scaling.dialog.as_ref().unwrap();
        let screen=d.context.screen_rect().expand(1.);
        let [window,title,close,toolbar,board,nav,inspector,footer,cancel,confirm]=session.bounds;
        assert!(window.is_positive()&&screen.contains_rect(window),"size={size:?} {screen:?} {window:?}");
        for (key,area) in [("title",title),("close",close),("tools",toolbar),("board",board),("nav",nav),
            ("inspector",inspector),("footer",footer),("cancel",cancel),("confirm",confirm)]{
            assert!(area.is_positive()&&window.expand(1.).contains_rect(area),"size={size:?} {key}={area:?} {window:?}");
        }
        assert!(title.right()<=close.left()&&title.bottom()<=toolbar.top());
        assert!(board.top()>=toolbar.bottom()&&board.bottom()<=nav.top());
        assert!(!board.intersects(inspector)&&!nav.intersects(inspector));
        assert!(inspector.bottom()<=footer.top()&&nav.bottom()<=footer.top());
        assert!(footer.contains_rect(cancel)&&footer.contains_rect(confirm));
        assert!(cancel.right()<=confirm.left()&&cancel.height()>=32.&&confirm.height()>=32.);
        assert!(session.screen.is_positive()&&board.expand(1.).contains_rect(session.screen));
        assert!(session.paper.is_positive()&&board.expand(1.).contains_rect(session.paper));
    }
    assert!(d.scale_cancel());assert_eq!(d.editor.revision(),old);
}
