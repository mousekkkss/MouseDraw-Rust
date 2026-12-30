use super::*;
use crate::Source;
use egui::{Modifiers,pos2};
use std::time::Duration;

fn app(android:bool)->App {
    let mut app=App::new(Default::default(),android,None);
    app.resize(1024,720,1.);
    for n in 1..=3 {let _=app.desk.run(Duration::from_millis(n*16));}
    assert!(!app.publish_layout());
    app
}

fn point(source:Source,phase:Phase,time_us:u64)->Pointer{
    Pointer {
        source,phase,id:7,x:800.,y:500.,pressure:0.87,time_us,
        tilt_x:0.12,tilt_y:0.24,azimuth:0.49,
        buttons:u32::from(matches!(phase,Phase::Down|Phase::Move)),
    }
}

#[test]
fn a_complete_tap_and_same_tick_pressure_are_bound_to_the_new_layout_once() {
    for android in [true,false] {
        let mut a=app(android);
        a.resize(1600,1000,1.5);
        let down=point(Source::Pen,Phase::Down,770);
        a.pointer_at(down,Instant::now());
        a.resize(1600,1000,1.5);
        a.pointer_at(Pointer{phase:Phase::Move,pressure:0.67,..down},Instant::now());
        a.event(Event::Pointer(point(Source::Pen,Phase::Up,778)));
        a.end_pointer_batch();
        assert!(!a.publish_layout()); // No presentation on an acquire timeout.
        assert!(a.desk.input.contact.is_none() && !a.desk.paint.busy());
        let _=a.desk.run(Duration::from_millis(80));
        a.desk.paint.action_results=Some(Default::default());
        let expected=a.desk.view.document(pos2(down.x,down.y)/a.desk.ppp);
        assert!(a.publish_layout());
        assert!(!a.publish_layout());
        a.desk.finish_ink();
        let log=&a.desk.paint.action_results.as_ref().unwrap().strokes;
        assert_eq!(log.len(),1);
        let ink=&log[0].1;
        assert_eq!(ink.points.len(),3);
        assert!(ink.release);
        assert_eq!((ink.points[0].x,ink.points[0].y),(expected.x,expected.y));
        assert_eq!(ink.points.iter().map(|p|p.time_us).collect::<Vec<_>>(),[770,770,778]);
        assert!(ink.points[0].pressure>ink.points[1].pressure);
    }
}

#[test]
fn dpi_only_change_preserves_a_quick_ui_tap_and_modifier_order() {
    let mut a=app(true);
    a.desk.shell.settings=true;
    a.resize(1024,720,1.25);
    a.event(Event::Modifiers(Modifiers{shift:true,..Default::default()}));
    a.event(Event::Pointer(point(Source::Finger,Phase::Down,12)));
    a.event(Event::Modifiers(Modifiers::default()));
    a.event(Event::Pointer(point(Source::Finger,Phase::Up,24)));
    assert!(a.desk.input.ui.is_none());
    let _=a.desk.run(Duration::from_millis(80));
    assert!(a.publish_layout());
    assert!(!a.publish_layout());
    assert!(!a.desk.raw.modifiers.shift);
    let clicks=a.desk.raw.events.iter().filter_map(|event|match event {
        egui::Event::PointerButton{pressed,modifiers,..}=>Some((*pressed,modifiers.shift)),
        _=>None,
    }).collect::<Vec<_>>();
    assert_eq!(clicks,[(true,true),(false,false)]);
    assert!(a.desk.input.ui.is_none() && !a.desk.editor.drawing());
}

#[test]
fn an_obsolete_geometry_or_session_never_receives_a_queued_pen_press() {
    for cause in 0..6 {
        let mut a=app(false);
        a.resize(1600,1000,1.);
        a.event(Event::Pointer(point(Source::Pen,Phase::Down,12)));
        match cause {
            0=>a.resize(1024,720,1.),
            1=>a.event(Event::Interrupted),
            2=>a.event(Event::Focus(false)),
            3=>a.event(Event::Back),
            4=>a.detach(),
            _=>a.event(Event::Pause),
        }
        let _=a.desk.run(Duration::from_millis(80));
        assert!(!a.publish_layout());
        assert!(a.desk.input.contact.is_none() && !a.desk.editor.drawing());
        assert_eq!(a.desk.editor.doc().stored_tiles(),0);
    }
}

#[test]
fn hovering_is_coalesced_but_a_stalled_gesture_never_replays_a_partial_stroke() {
    let mut a=app(true);
    a.resize(1600,1000,1.);
    for n in 0..LIMIT {
        a.event(Event::Pointer(point(Source::Pen,Phase::Hover,n as u64)));
    }
    assert_eq!(a.layout_input.packets.len(),1);
    a.event(Event::Pointer(point(Source::Pen,Phase::Down,5000)));
    for i in 0..LIMIT {
        a.event(Event::Pointer(point(Source::Pen,Phase::Move,5001+i as u64)));
    }
    a.event(Event::Pointer(point(Source::Pen,Phase::Up,12000)));
    assert!(a.layout_input.overflow && a.layout_input.packets.is_empty());
    let _=a.desk.run(Duration::from_millis(80));
    assert!(a.publish_layout());
    assert!(!a.desk.editor.drawing() && !a.desk.editor.can_undo());
    assert!(a.desk.message.contains("输入积压"));
}
