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
fn back_and_escape_drop_only_the_live_gesture_between_completed_contacts() {
    for android in [true, false] {
        for back in [false, true] {
            let mut a = app(android);
            a.desk.shell.fullscreen = true;
            a.resize(1600, 1000, 1.5);
            for (phase, t) in [(Phase::Down, 10), (Phase::Up, 20)] {
                a.event(Event::Pointer(point(Source::Pen, phase, t)));
            }
            // Replaying the first finger by itself could leave one dot.
            for (id, phase, t) in [(7, Phase::Down, 30), (1, Phase::Down, 40), (7, Phase::Up, 50)] {
                a.event(Event::Pointer(Pointer { id, ..point(Source::Finger, phase, t) }));
            }
            if back { a.event(Event::Back); } else { a.event(escape()); }
            assert_eq!(a.layout_input.packets.len(), 2);
            assert!(!a.desk.requests.iter().any(|r| matches!(r,
                crate::Request::Window(crate::WindowOp::ToggleFullscreen))));
            a.event(Event::Pointer(Pointer { id: 1, ..point(Source::Finger, Phase::Up, 60) }));
            for (phase, t) in [(Phase::Down, 70), (Phase::Up, 80)] {
                a.event(Event::Pointer(Pointer { x: 870., ..point(Source::Pen, phase, t) }));
            }
            let _ = a.desk.run(Duration::from_millis(80));
            a.desk.paint.action_results = Some(Default::default());
            assert!(a.publish_layout());
            assert!(!a.publish_layout());
            a.desk.finish_ink();
            let log = &a.desk.paint.action_results.as_ref().unwrap().strokes;
            assert_eq!(log.iter().map(|(_, stroke)| stroke.points[0].time_us)
                .collect::<Vec<_>>(), [10, 70]);
            assert!(log.iter().all(|(_, stroke)| stroke.release));
            assert!(!a.desk.input.gesture.active() && a.desk.input.contact.is_none());
        }
    }
}

fn escape() -> Event {
    Event::Ui(egui::Event::Key {
        key: egui::Key::Escape,
        physical_key: Some(egui::Key::Escape),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::default(),
    })
}

#[test]
fn editing_composition_keeps_escape_during_a_layout_change() {
    let mut a = app(true);
    a.resize(1024, 720, 1.25);
    let ctx = a.desk.context.clone();
    let mut value = String::new();
    let mut editor = None;
    let _ = ctx.run(Default::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            let id = egui::Id::new("layout-ime");
            ui.memory_mut(|m| m.request_focus(id));
            ui.add(egui::TextEdit::singleline(&mut value).id(id));
        });
        editor = crate::ime::editor_target(ctx);
    });
    a.desk.sync_editor(editor);
    assert!(a.desk.ime.active());
    a.event(Event::Ui(egui::Event::Ime(egui::ImeEvent::Preedit("拼".into()))));
    a.event(Event::Pointer(point(Source::Finger, Phase::Down, 12)));
    a.event(escape());
    assert!(!a.desk.ime.active());
    assert_eq!(a.layout_input.packets.len(), 1);
    assert!(value.is_empty());
}

#[test]
fn changing_orientation_mid_pinch_accepts_the_next_tap_with_a_reused_id() {
    for android in [true, false] {
        let mut a = app(android);
        a.desk.finger_paint = false;
        let at = a.desk.view.rect.center() * a.desk.ppp;
        for (id, dx) in [(1, -60.), (7, 60.)] {
            a.event(Event::Pointer(Pointer {
                id, x: at.x + dx, y: at.y, ..point(Source::Finger, Phase::Down, 10)
            }));
        }
        assert!(a.desk.input.gesture.active());
        a.resize(720, 1024, 1.);
        assert!(!a.desk.input.gesture.active());
        a.event(Event::Pointer(point(Source::Finger, Phase::Up, 15)));
        a.resize(720, 1024, 1.25);
        a.event(Event::Pointer(Pointer {id: 1, ..point(Source::Finger, Phase::Cancel, 18)}));
        for (phase, t) in [(Phase::Down, 20), (Phase::Up, 21)] {
            a.event(Event::Pointer(Pointer {x: 360., y: 512., ..point(Source::Pen, phase, t)}));
            a.resize(720, 1024, 1.25);
        }
        let _ = a.desk.run(Duration::from_millis(80));
        a.desk.paint.action_results = Some(Default::default());
        let expected = a.desk.view.document(pos2(360., 512.) / a.desk.ppp);
        assert!(a.publish_layout());
        a.desk.finish_ink();
        let log = &a.desk.paint.action_results.as_ref().unwrap().strokes;
        assert_eq!(log.len(), 1);
        let first = log[0].1.points[0];
        assert_eq!((first.x, first.y, first.time_us), (expected.x, expected.y, 20));
        assert!(log[0].1.release && a.desk.editor.can_undo());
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
