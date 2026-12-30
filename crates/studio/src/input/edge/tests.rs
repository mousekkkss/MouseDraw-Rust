use super::*;
use crate::Event;
use egui::pos2;

fn desk() -> Desk {
    let mut d=Desk::new(Default::default(),true,None);
    d.size=[1280,800];
    for i in 1..=3 {let _=d.run(Duration::from_millis(i*16));}
    d.raw.focused=true;
    d.controls.auto_pan=true;
    d.view.rect=Rect::from_center_size(d.view.rect.center(),vec2(640.,440.));
    d.view.fitted=false;
    d.view.zoom=2.;
    d
}

fn pen(d:&mut Desk,phase:Phase,inset:f32,time_us:u64,pressure:f32) {
    let at=d.view.rect.right_center()-vec2(inset,0.);
    d.event(Event::Pointer(Pointer{
        id:8,source:Source::Pen,phase,x:at.x*d.ppp,y:at.y*d.ppp,time_us,
        pressure,tilt_x:0.3,tilt_y:-0.08,azimuth:0.83,buttons:if phase==Phase::Up {0}else{1},
    }));
}

fn arm(d:&mut Desk)->Instant {
    pen(d,Phase::Down,70.,1000,0.88);
    assert!(d.input.edge.is_none() && d.editor.drawing());
    pen(d,Phase::Move,9.,1100,0.48);
    d.input.edge.expect("pressed pen at the right edge").last_motion
}

#[test]
fn same_raw_tick_and_lift_survive_camera_continuation() {
    let mut d=desk();
    d.paint.action_results=Some(Default::default());
    let started=arm(&mut d);
    let original=d.input.last.unwrap();
    let pose=d.view;
    assert_eq!(d.advance_edge(started),Some(DWELL));
    assert_eq!(d.view.pan,pose.pan);
    let at=started+DWELL+Duration::from_millis(20);
    assert_eq!(d.advance_edge(at),Some(Duration::ZERO));
    let step=d.input.last.unwrap();
    assert_eq!((step.time_us,step.pressure,step.tilt_x,step.tilt_y,step.azimuth),
        (original.time_us,original.pressure,original.tilt_x,original.tilt_y,original.azimuth));
    assert!((d.view.pan.x-pose.pan.x+6.6).abs()<0.001);
    assert!((step.x-original.x-3.3).abs()<0.001);
    assert_eq!(step.y,original.y);
    pen(&mut d,Phase::Move,7.,1100,0.79);
    pen(&mut d,Phase::Up,6.,1101,0.);
    assert!(d.input.edge.is_none() && d.input.contact.is_none());
    let after=d.view.pan;
    assert_eq!(d.advance_edge(at+Duration::from_millis(20)),None);
    assert_eq!(d.view.pan,after);
    d.finish_ink();
    let strokes=&d.paint.action_results.as_ref().unwrap().strokes;
    assert_eq!(strokes.len(),1);
    let ink=&strokes[0].1;
    assert!(ink.release);
    assert_eq!(ink.points.iter().map(|p|p.time_us).collect::<Vec<_>>(),[1000,1100,1100,1100,1101]);
    assert!(ink.points[3].pressure>step.pressure);
    assert!(ink.points[4].x>ink.points[3].x);
}

#[test]
fn first_anchor_matches_mirrored_rotations_and_clips_at_the_sheet() {
    let port=Rect::from_min_size(Pos2::ZERO,vec2(640.,480.));
    let at=pos2(639.,240.);
    let delta=vec2(-5.,1.5);
    for mirror in [false,true] {
        for angle in [-2.32_f32,0.,0.67,1.56] {
            let mut view=View::new([2400,1800]);
            view.rect=port;
            view.radians=angle;
            view.mirror=mirror;
            let target=view.document(at-delta);
            let (next,doc,limit)=shifted(view,at,delta).unwrap();
            assert!(!limit && target.distance(doc)<0.001);
            assert!(next.screen(target).distance(at)<0.001);
            assert_eq!((next.mirror,next.radians),(mirror,angle));
        }
    }
    let mut view=View::new([640,480]);
    view.rect=port;
    let (next,doc,limit)=shifted(view,at,vec2(-18.,0.)).unwrap();
    assert!(limit);
    assert_eq!(doc,pos2(640.,240.));
    assert!(shifted(next,at,vec2(-4.,0.)).is_none());
}

#[test]
fn no_edge_paint_after_capture_loss_or_when_drawing_through_controls() {
    for cause in 0..7 {
        let mut d=desk();
        let start=arm(&mut d);
        let pan=d.view.pan;
        match cause {
            0=>d.event(Event::Focus(false)),
            1=>d.view.locked=true,
            2=>d.shell.settings=true,
            3=>pen(&mut d,Phase::Move,-3.,1500,0.5),
            4=>pen(&mut d,Phase::Cancel,6.,1500,0.),
            5=>d.controls.auto_pan=false,
            _=>d.event(Event::Interrupted),
        }
        assert_eq!(d.advance_edge(start+Duration::from_millis(155)),None);
        assert_eq!(d.view.pan,pan);
        assert!(d.input.edge.is_none());
    }
}

#[test]
fn a_stall_never_causes_a_jump_or_an_unlimited_stroke() {
    let mut d=desk();
    let start=arm(&mut d);
    let pan=d.view.pan;
    assert_eq!(d.advance_edge(start+Duration::from_millis(600)),Some(Duration::ZERO));
    let step=pan.x-d.view.pan.x;
    assert!(step>0. && step<=MAX_STEP.as_secs_f32()*SPEED);
    let at=d.view.pan;
    assert_eq!(d.advance_edge(start+STALE),None);
    assert_eq!(d.view.pan,at);
}

#[test]
fn pressure_variation_at_a_stationary_down_does_not_start_panning() {
    let mut d=desk();
    pen(&mut d,Phase::Down,12.,20,0.3);
    pen(&mut d,Phase::Move,12.,21,0.4);
    assert!(d.input.edge.is_none());
    pen(&mut d,Phase::Move,11.,22,0.6);
    assert!(d.input.edge.is_some());
    pen(&mut d,Phase::Move,48.,23,0.7);
    assert!(d.input.edge.is_none());
    pen(&mut d,Phase::Up,56.,24,0.);
}
