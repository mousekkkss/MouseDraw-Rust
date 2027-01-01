use super::*;
use std::f32::consts::{FRAC_PI_2,FRAC_PI_4,PI};
fn window()->Viewport{Viewport::axis_aligned([0.,0.,480.,360.],1.)}

#[test]
fn a_slow_first_segment_suppresses_spray_until_the_direction_is_known(){
    let mut trace=line().begin_ink(p(50.,51.,0),1.).unwrap();
    let mut out=Vec::new();
    for n in 1..=6{trace.push(p(50.+0.05*n as f32,51.,n),|op|out.push(op));}
    assert!(trace.paused()&&out.is_empty());
    trace.push(p(50.4,51.,7),|op|out.push(op));
    assert_eq!(out.len(),7);
    assert!(!trace.paused());
    for (i,s) in out.iter().enumerate(){assert_eq!(s.point().time_us,1625*(i+1)as u64);}
}

#[test]
fn pending_interruption_projects_each_real_move_with_its_original_sensor_data(){
    for mut r in [line(),ellipse()]{
        for rubber in [false,true]{
            r.set_lazy(Lazy{enabled:rubber,rubber_band:rubber,..Default::default()});
            let mut t=r.begin_ink(p(170.,100.,0),16.).unwrap();
            let moves=[p(171.,104.,1),p(174.,118.,2),p(174.,118.,3)];
            for point in moves{t.push(point,|_|panic!("decision is still pending"));}
            assert!(t.paused()&&t.mode().is_none());
            let mut expected=Vec::new();
            t.clone().finish(moves[2],|op|expected.push(op));
            assert!(matches!(expected.pop(),Some(Output::Up(_))));
            let mut flushed=Vec::new();
            t.flush_pending(|op|flushed.push(op));
            assert_eq!(flushed,expected);
            for raw in moves{
                let saved=flushed.iter().find(|op|op.point().time_us==raw.time_us).unwrap().point();
                assert_eq!(saved,InkPoint{x:saved.x,y:saved.y,..raw});
            }
        }
    }
}

#[test]
fn pending_hatching_uses_the_strongest_direction_and_never_fills_a_return(){
    let mut r=line();
    r.set_hatching(Hatching{enabled:true,..Default::default()});
    let mut t=r.begin_ink(p(100.,100.,0),16.).unwrap();
    for point in [p(120.,102.,1),p(101.,102.,2),p(119.,103.,3)]{
        t.push(point,|_|panic!("initial direction must still be undecided"));
    }
    let mut out=Vec::new();
    t.flush_pending(|op|out.push(op));
    assert_eq!(out,[Output::Point(p(120.,100.,1)),Output::Gap(p(101.,102.,2)),
        Output::Point(p(119.,102.,3))]);

    // These samples have already selected the axis. A small forward
    // movement inside the return threshold is still a dry gesture.
    let mut t=r.begin_ink(p(100.,100.,0),16.).unwrap();
    let mut out=Vec::new();
    for point in [p(150.,101.,1),p(101.,122.,2),p(111.,123.,3)]{
        t.push(point,|op|out.push(op));
    }
    assert!(t.paused()&&t.mode().is_some());
    t.flush_pending(|op|out.push(op));
    assert_eq!(out,[Output::Point(p(150.,100.,1))]);
}

#[test]
fn lazy_leash_tracks_screen_radius_and_never_catches_up_on_lift(){
    let mut r=Rulers::default();
    assert_eq!(r.settings().lazy.radius,50.);
    r.set_lazy(Lazy{enabled:true,..Default::default()});
    let mut t=r.begin_ink(p(30.,40.,1),0.5).unwrap();
    t.push(p(45.,40.,2),|op|at(op.point(),30.,40.));
    t.push(p(66.,40.,3),|op|at(op.point(),41.,40.));
    assert_eq!(t.cursor(),Some(Cursor{pointer:[66.,40.],tip:[41.,40.],radius:25.,rubber_band:false}));
    t.finish(p(66.,40.,4),|op|assert_eq!(op,Output::Up(p(41.,40.,4))));
}

#[test]
fn elastic_follow_uses_elapsed_time_and_stays_on_the_active_ruler(){
    let mut r=line();
    r.set_lazy(Lazy{enabled:true,rubber_band:true,..Default::default()});
    let mut once=r.begin_ink(p(10.,100.,0),1.).unwrap();
    let mut batched=once.clone();
    for i in 1..=8{batched.push(p(50.,103.,i),|_|{});}
    once.push(p(50.,103.,8),|_|{});
    let tip=once.last();
    assert!(tip.x>10.&&tip.x<50.);
    at(batched.last(),tip.x,100.);
    batched.finish(p(50.,103.,10),|op|at(op.point(),tip.x,100.));
    let v=serde_json::from_str::<Settings>("{}").unwrap();
    assert_eq!(v,Settings::default());
}
fn p(x:f32,y:f32,n:u64)->InkPoint{
    let mut p=InkPoint::new(x,y,0.1+n as f32*0.06,n*1625);
    p.tilt_x=0.011*n as f32;
    p.tilt_y=-0.024*n as f32;
    p.azimuth=0.85;
    p
}
fn line()->Rulers{
    let mut r=Rulers::default();
    r.set_guide(Guide::Line(Line{start:[40.,40.],end:[220.,40.]}));
    r
}
fn ellipse()->Rulers{
    let mut r=Rulers::default();
    r.set_guide(Guide::Ellipse(Ellipse{center:[100.,100.],major:80.,minor:40.,angle:0.}));
    r
}
fn near(a:f32,b:f32){assert!((a-b).abs()<0.001,"{a} != {b}");}
fn at(a:InkPoint,x:f32,y:f32){near(a.x,x);near(a.y,y);}

#[test]
fn first_contact_only_places_the_axis_and_undo_is_per_gesture(){
    let mut r=Rulers::default();
    assert!(!r.active()&&r.begin_ink(p(50.,50.,1),1.).is_none());
    assert!(r.handles(window()).is_empty());
    r.select(Tool::Line);
    assert!(r.begin_adjust([50.,80.],window()));
    assert!(!r.end_adjust([50.,81.]));
    assert!(r.awaiting_axis()&&!r.can_undo());
    assert!(r.begin_adjust([50.,80.],window()));
    for i in 1..120{r.adjust([50.+i as f32,80.5]);}
    assert!(r.begin_ink(p(40.,40.,3),1.).is_none());
    assert_eq!(r.snapped_angle(),Some(0.));
    assert!(r.end_adjust([180.,80.]));
    let original=r.settings().line.unwrap();
    assert!(!r.begin_adjust([120.,80.],window()));
    assert!(r.begin_adjust(original.end,window()));
    assert!(r.end_adjust([151.,180.]));
    near(r.guide().unwrap().angle(),FRAC_PI_4);
    assert_eq!(r.settings().line.unwrap().start,original.start);
    let moved=r.settings().line.unwrap();
    assert!(r.begin_adjust(moved.start,window()));
    assert!(r.end_adjust([150.,45.]));
    near(r.guide().unwrap().angle(),FRAC_PI_2);
    assert_eq!(r.settings().line.unwrap().end,moved.end);
    assert!(r.undo()&&r.undo());
    assert_eq!(r.settings().line,Some(original));
    assert!(r.undo()&&r.awaiting_axis()&&r.redo());
    r.suspend(true);
    assert!(!r.active()&&!r.begin_adjust(original.start,window()));
    r.suspend(false);
    assert!(r.set_angle(0.1_f32.to_radians()));
    near(r.guide().unwrap().angle(),0.1_f32.to_radians());
    assert!(!r.can_redo());
    let old=r.settings();
    r.select(Tool::Ellipse);
    r.select(Tool::Line);
    assert_eq!(r.settings(),old);
}

#[test]
fn ellipse_has_four_independent_controls_and_no_jump_from_displaced_knobs(){
    let mut r=Rulers::default();
    r.select(Tool::Ellipse);
    assert!(r.begin_adjust([100.,80.],window()));
    assert!(r.end_adjust([200.,80.]));
    let e=r.settings().ellipse.unwrap();
    assert_eq!(e.center,[100.,80.]);
    near(e.major,100.);near(e.minor,60.);
    assert!(r.begin_adjust([100.,140.],window()));
    assert!(r.end_adjust([100.,110.]));
    near(r.settings().ellipse.unwrap().minor,30.);
    let scale=r.handles(window()).into_iter().find(|h|h.handle==Handle::Scale).unwrap();
    assert!(r.begin_adjust(scale.at,window()));
    assert!(r.end_adjust([scale.at[0]+50.,scale.at[1]]));
    near(r.settings().ellipse.unwrap().minor,45.);
    let state=r.settings();
    let clipped=Viewport::axis_aligned([0.,40.,480.,360.],1.);
    let rotate=r.handles(clipped).into_iter().find(|h|h.handle==Handle::Rotate).unwrap();
    assert!(rotate.at[1]>rotate.anchor[1]);
    assert!(r.begin_adjust(rotate.at,clipped));
    r.adjust([rotate.at[0]-45.,rotate.at[1]+45.]);
    near(r.guide().unwrap().angle(),-FRAC_PI_2);
    r.cancel_adjust();
    assert_eq!(r.settings(),state);
    let small=Viewport::new([0.,0.],[0.,1200.],[900.,0.],[400.,300.]);
    assert!(small.valid());
    r.set_guide(Guide::Ellipse(Ellipse{center:[5.,3.],major:8.,minor:2.,angle:0.}));
    let knobs=r.handles(small);
    assert_eq!(knobs.len(),4);
    for a in &knobs{
        assert_eq!(r.hit(a.at,small).unwrap().handle,a.handle);
        assert!(a.at[0]>0.&&a.at[1]>0.);
    }
    let center=knobs.iter().find(|h|h.handle==Handle::Center).unwrap();
    assert!(r.begin_adjust(center.at,small));
    assert!(r.end_adjust([center.at[0]+9.,center.at[1]+18.]));
    let [x,y]=r.guide().unwrap().center();
    near(x,14.);near(y,21.);
}

#[test]
fn rotated_ellipse_knobs_follow_both_axes_with_a_screen_space_leader(){
    let mut r=Rulers::default();
    let angle=113_f32.atan2(229.);
    let major=229_f32.hypot(113.)-43.;
    let minor=50_f32.hypot(101.);
    r.set_guide(Guide::Ellipse(Ellipse{center:[340.,209.],major,minor,angle}));
    for zoom in [1.,1.25]{
        let view=Viewport::axis_aligned([340.-360./zoom,209.-225./zoom,720./zoom,450./zoom],1./zoom);
        let controls=r.handles(view);
        let knob=|h|*controls.iter().find(|k|k.handle==h).unwrap();
        let top=knob(Handle::Rotate);
        let low=knob(Handle::Flatten);
        let side=knob(Handle::Scale);
        for (k,[x,y]) in [(top,[390.,108.]),(low,[290.,310.])]{
            assert!((k.at[0]-x).abs()<0.3&&(k.at[1]-y).abs()<0.3);
            assert_eq!(r.hit(k.at,view),Some(k));
        }
        let gap=(side.at[0]-side.anchor[0]).hypot(side.at[1]-side.anchor[1])*zoom;
        assert!((gap-43.).abs()<0.001);
        if zoom==1.{
            assert!((side.at[0]-569.).abs()<0.01&&(side.at[1]-322.).abs()<0.01);
        }
    }
}

#[test]
fn subpixel_packets_are_preserved_when_locking_parallel_or_perpendicular(){
    let r=line();
    for vertical in [true,false]{
        let start=p(203.,156.,1);
        let mut t=r.begin_ink(start,1.).unwrap();
        assert_eq!(t.start(),start);
        let mut out=Vec::new();
        let mut input=Vec::new();
        for i in 2..=12{
            let d=i as f32*0.22;
            let q=if vertical{p(203.12,156.-d,i)}else{p(203.+d,156.12,i)};
            input.push(q);
            t.push(q,|op|out.push(op));
        }
        assert_eq!(t.mode(),Some(if vertical{Mode::Perpendicular}else{Mode::Parallel}));
        t.finish(p(211.,150.,13),|op|out.push(op));
        assert_eq!(out.len(),input.len()+1);
        for (op,raw) in out.iter().zip(input){
            assert!(matches!(op,Output::Point(_)));
            let expected=if vertical{InkPoint{x:start.x,..raw}}else{InkPoint{y:start.y,..raw}};
            assert_eq!(op.point(),expected);
        }
        assert!(matches!(out.last(),Some(Output::Up(_))));
        let (x,y)=if vertical{(203.,150.)}else{(211.,156.)};
        at(out.last().unwrap().point(),x,y);
    }
}

#[test]
fn concentric_arcs_follow_real_tangents_and_interpolate_pose_across_zero(){
    let r=ellipse();
    let mut a=p(140.,100.,1);
    a.azimuth=2.*PI-0.1;
    let mut t=r.begin_ink(a,1.).unwrap();
    let mut b=p(139.,106.,6);
    b.azimuth=0.1;
    let mut out=Vec::new();
    t.push(b,|op|out.push(op.point()));
    assert_eq!(t.mode(),Some(Mode::Arc));
    assert!(out.len()>=2);
    assert!(out[0].azimuth.cos()>0.98);
    t.finish(p(100.,183.,13),|op|out.push(op.point()));
    let mut last=a;
    for &q in &out{
        near(((q.x-100.)/40.).powi(2)+((q.y-100.)/20.).powi(2),1.);
        assert!(q.time_us>=last.time_us&&q.pressure>=last.pressure);
        last=q;
    }
    at(last,100.,120.);
    assert_eq!(last.time_us,p(0.,0.,13).time_us);
    let mut ray=r.begin_ink(p(130.,130.,1),1.).unwrap();
    ray.push(p(137.,137.,2),|_|{});
    assert_eq!(ray.mode(),Some(Mode::Radial));
    ray.finish(p(148.,152.,3),|op|at(op.point(),150.,150.));
}

#[test]
fn hatching_skips_reverse_motion_and_keeps_the_first_forward_sensor_packet(){
    let mut r=line();
    r.set_hatching(Hatching{enabled:true,spacing:8.,angle:None});
    let mut t=r.begin_ink(p(10.,20.,1),1.).unwrap();
    let mut out=Vec::new();
    t.push(p(30.,19.,2),|o|out.push(o));
    t.push(p(12.,25.,3),|o|out.push(o));
    let turn=p(10.,27.,4);
    t.push(turn,|o|out.push(o));
    assert!(t.paused());
    t.push(p(10.3,27.,5),|o|out.push(o));
    t.push(p(26.,28.,6),|o|out.push(o));
    assert!(!t.paused());
    assert_eq!(t.gaps(),1);
    assert!((t.distance()-36.).abs()<0.0001);
    assert_eq!(out.len(),4);
    assert_eq!(out[1],Output::Gap(InkPoint{y:28.,..turn}));
    assert_eq!(out[2],Output::Point(p(10.3,28.,5)));
    assert_eq!(out[3],Output::Point(p(26.,28.,6)));
    t.finish(p(14.,34.,7),|op|assert_eq!(op,Output::Up(p(26.,28.,6))));
}

#[test]
fn hatching_alone_preserves_a_freehand_path_and_can_gate_arc_motion(){
    let hatch=Hatching{enabled:true,..Default::default()};
    let mut r=Rulers::default();
    r.set_hatching(hatch);
    let mut t=r.begin_ink(p(4.,11.,1),1.).unwrap();
    let mut out=Vec::new();
    for (x,y,i) in [(9.,11.,2),(18.,12.,3),(4.,24.,4),(10.,23.,5)]{
        t.push(p(x,y,i),|o|out.push(o));
    }
    assert_eq!(out,[Output::Point(p(9.,11.,2)),Output::Point(p(18.,12.,3)),
        Output::Gap(p(4.,24.,4)),Output::Point(p(10.,23.,5))]);
    let mut r=ellipse();
    r.set_hatching(hatch);
    let mut t=r.begin_ink(p(180.,100.,1),1.).unwrap();
    let mut resumes=Vec::new();
    for (x,y,i) in [(180.,106.,2),(100.,140.,3),(160.,100.,4),(160.,106.,5),(100.,130.,6)]{
        t.push(p(x,y,i),|o|if let Output::Gap(p)=o{resumes.push(p);});
    }
    assert_eq!(t.mode(),Some(Mode::Arc));
    assert_eq!(resumes,[p(160.,100.,4)]);
    at(t.last(),100.,130.);
}

#[test]
fn preferences_are_bounded_and_do_not_capture_the_temporary_bypass(){
    let mut r=ellipse();
    let prior=r.settings();
    assert!(!r.set_spacing(f32::NAN));
    assert!(!r.restore(Settings{ellipse:Some(Ellipse{minor:0.,..prior.ellipse.unwrap()}),..prior}));
    assert_eq!(r.settings(),prior);
    assert!(!r.begin_adjust([f32::INFINITY,0.],window()));
    assert!(r.begin_ink(p(1.,1.,1),0.).is_none());
    r.suspend(true);
    let data=serde_json::to_vec(&r.settings()).unwrap();
    let mut next=Rulers::default();
    assert!(next.restore(serde_json::from_slice(&data).unwrap()));
    assert!(next.active()&&!next.can_undo());
    for i in 1..=100{next.set_spacing(i as f32);}
    let mut n=0;
    while next.undo(){n+=1;}
    assert_eq!(n,64);
}

#[test]
fn projected_sensor_trace_matches_a_hand_constructed_straight_stroke(){
    use mousedraw_ink::{Brush,PreviewSampler,Tool as InkTool};
    let origin=p(8.,72.,1);
    let mut trace=line().begin_ink(origin,0.5).unwrap();
    let mut corrected=vec![trace.start()];
    let mut reference=vec![origin];
    for n in 2..=12{
        let x=8.+(n-1)as f32*6.;
        reference.push(p(x,72.,n));
        trace.push(p(x,71.+(n%3)as f32,n),|op|corrected.push(op.point()));
    }
    trace.finish(p(78.,78.,13),|op|corrected.push(op.point()));
    reference.push(p(78.,72.,13));
    let sample=|points:&[InkPoint]|{
        let b=Brush{size:7.,flow:0.6,pressure_size:true,spacing:0.19,scatter:0.35,
            size_jitter:0.14,..Default::default()};
        let mut sampler=PreviewSampler::new(b,InkTool::Brush,[314,137,52799,65535],71,[128,128]);
        let mut dabs=Vec::new();
        let (up,points)=points.split_last().unwrap();
        for &p in points{sampler.push_into(p,&mut dabs);}
        sampler.finish_at_into(*up,&mut dabs);
        dabs
    };
    let expected=sample(&reference);
    assert!(!expected.is_empty());
    assert_eq!(sample(&corrected),expected);
}
