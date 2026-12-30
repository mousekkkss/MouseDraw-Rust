use super::*;
use crate::Event;
use mousedraw_ink::{Brush, TipShape};
use std::time::Duration;

fn desk() -> Desk {
    let mut d = Desk::new(Default::default(), true, None);
    d.size = [1920, 1200];
    d.ppp = 1.5;
    for n in 1..=3 { let _ = d.run(Duration::from_millis(16 * n)); }
    d.view.fitted = false;
    d.view.zoom = 2.;
    d.shell.options.brush_outline = Some(true);
    d.controls.hover = true;
    for (tool, size, ratio, shape) in [
        (Tool::Brush, 40., 0.5, TipShape::Rectangle),
        (Tool::Eraser, 26., 1., TipShape::Diamond),
        (Tool::Smudge, 14., 1., TipShape::Round),
    ] {
        d.brushes[slot(tool)] = Brush {
            size, ratio, shape, angle: 0.57, pressure_size: false, ..Default::default()
        };
    }
    d
}

fn packet(d: &mut Desk, source: Source, phase: Phase, buttons: u32, t: u64) {
    let at = d.view.rect.center() * d.ppp;
    d.event(Event::Pointer(Pointer {
        id: 7, source, phase, buttons, time_us: t,
        x: at.x, y: at.y, tilt_x: 0.35, tilt_y: -0.28, azimuth: -0.71,
        pressure: 0.62,
    }));
}

#[test]
fn hover_reprojects_around_the_real_pen_without_pressure_or_history() {
    let mut d = desk();
    let revision = d.editor.revision();
    let center = d.view.rect.center();
    for mirrored in [false, true] {
        d.view.radians = 0.89;
        d.view.mirror = mirrored;
        d.brush_mut().follow_azimuth = false;
        d.brush_mut().angle = 0.57;
        packet(&mut d, Source::Pen, Phase::Hover, 0, 100);
        let (axes, angle, shape) = d.screen_tip(center);
        assert_eq!(shape, DabShape::Rectangle);
        assert_eq!(axes, [40., 20.]);
        let offset = if mirrored { -0.57 } else { 0.57 };
        assert!((angle - (0.89 + offset)).abs() < 1e-5);
        d.brush_mut().follow_azimuth = true;
        d.brush_mut().angle = 0.;
        let (_, angle, _) = d.screen_tip(center);
        // Both axes coincide after a half-turn.
        assert!((angle + 0.71).sin().abs() < 1e-5);
        assert_eq!(d.input.last_pressure, 0.);
        assert!(d.show_outline());
        d.controls.hover = false;
        assert!(!d.show_outline());
        d.controls.hover = true;
    }
    packet(&mut d, Source::Pen, Phase::Leave, 0, 200);
    assert!(d.input.hover.is_none() && d.input.nib.is_none());
    assert_eq!(d.editor.revision(), revision);
    assert!(!d.paint.busy() && !d.editor.drawing());
}

#[test]
fn a_late_finger_tail_does_not_replace_a_new_tip_or_feed_a_widget() {
    let mut d = desk();
    d.finger_paint = false;
    packet(&mut d, Source::Finger, Phase::Down, 1, 10);
    assert!(d.input.gesture.active());
    d.event(Event::Interrupted);
    assert!(!d.input.gesture.active());
    packet(&mut d, Source::Pen, Phase::Hover, 0, 20);
    let at = d.input.hover.unwrap();
    let tip = d.screen_tip(at);
    assert!(d.input.hovering_pen);
    d.raw.events.clear();
    for phase in [Phase::Move, Phase::Cancel, Phase::Up] {
        d.event(Event::Pointer(Pointer {
            id: 7, source: Source::Finger, phase, buttons: 0, time_us: 21,
            x: 4., y: 7., pressure: 1., tilt_x: 0., tilt_y: 0., azimuth: 0.,
        }));
        assert!(d.input.hovering_pen && d.input.hover == Some(at));
        assert_eq!(d.screen_tip(at), tip);
    }
    assert!(d.raw.events.is_empty() && d.input.ui.is_none());
    assert!(!d.editor.can_undo());
}

#[test]
fn dialog_release_and_cancel_keep_their_own_touch_and_button_pairs() {
    let mut d = desk();
    d.shell.settings = true;
    for (phase, expected) in [(Phase::Up, egui::TouchPhase::End),
                              (Phase::Cancel, egui::TouchPhase::Cancel)] {
        d.raw.events.clear();
        packet(&mut d, Source::Finger, Phase::Down, 1, 10);
        packet(&mut d, Source::Finger, Phase::Move, 1, 20);
        packet(&mut d, Source::Finger, phase, 0, 30);
        assert!(d.input.ui.is_none());
        let touch = d.raw.events.iter().filter_map(|e| match e {
            egui::Event::Touch {phase, ..} => Some(*phase),
            _ => None,
        }).collect::<Vec<_>>();
        assert_eq!(touch, [egui::TouchPhase::Start, egui::TouchPhase::Move, expected]);
        let buttons = d.raw.events.iter().filter_map(|e| match e {
            egui::Event::PointerButton {pressed, ..} => Some(*pressed),
            _ => None,
        }).collect::<Vec<_>>();
        assert_eq!(buttons, [true, false]);
        assert!(matches!(d.raw.events.last(), Some(egui::Event::PointerGone)));
    }
}

#[test]
fn a_malformed_widget_lift_cancels_only_its_owner_and_never_blocks_the_next_tap() {
    let mut d=desk();
    d.shell.settings=true;
    d.shell.palette=true;
    for source in [Source::Finger,Source::Pen,Source::Mouse] {
        d.raw.events.clear();
        packet(&mut d,source,Phase::Down,1,50);
        let mut lost=Pointer {
            id:6,source,phase:Phase::Up,x:f32::NAN,y:12.,pressure:0.,
            buttons:0,tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:55,
        };
        d.event(Event::Pointer(lost));
        assert!(d.input.ui.is_some());
        lost.id=7;
        d.event(Event::Pointer(lost));
        assert!(d.input.ui.is_none());
        let end=d.input.palette_packets.last().unwrap();
        assert!(end.phase==Phase::Cancel&&end.x.is_finite()&&end.y.is_finite());
        assert!(d.raw.events.iter().any(|e|matches!(e,
            egui::Event::PointerButton{pressed:false,pos,..} if pos.x<0.&&pos.y<0.)));
        packet(&mut d,source,Phase::Down,1,56);
        packet(&mut d,source,Phase::Up,0,57);
        assert!(d.input.ui.is_none());
        assert!(d.input.palette_packets.last().unwrap().phase==Phase::Up);
    }
}

#[test]
fn a_broken_up_stops_an_airbrush_at_its_real_samples_but_cancel_discards_them() {
    for phase in [Phase::Up,Phase::Cancel] {
        let mut d=desk();
        d.brush_mut().airbrush_hz=30.;
        packet(&mut d, Source::Pen, Phase::Down, 1, 100);
        packet(&mut d, Source::Pen, Phase::Move, 1, 2100);
        let lost=Pointer {
            id:7,source:Source::Pen,phase,x:f32::NAN,y:12.,pressure:0.,
            buttons:0,tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:3100,
        };
        d.event(Event::Pointer(Pointer {id:6,..lost}));
        d.event(Event::Pointer(Pointer {phase:Phase::Leave,..lost}));
        assert!(d.input.contact.is_some()&&d.input.spray.is_some());
        d.event(Event::Pointer(lost));
        assert!(d.input.contact.is_none()&&d.input.spray.is_none()&&d.input.hover.is_none());
        d.finish_ink();
        assert_eq!(d.editor.can_undo(),phase==Phase::Up);
        assert_eq!(d.editor.doc().stored_tiles()>0,phase==Phase::Up);
        packet(&mut d, Source::Pen, Phase::Down, 1, 4100);
        packet(&mut d, Source::Pen, Phase::Up, 0, 5100);
        d.finish_ink();
        assert!(d.editor.can_undo());
    }
}

#[test]
fn preview_keeps_raw_samples_but_hover_cannot_move_the_button_release() {
    use egui::Event as Ui;
    let mut d = desk();
    d.shell.settings = true;
    d.shell.palette = true;
    d.raw.focused = true;
    for end in [Phase::Up, Phase::Cancel] {
        d.raw.events.clear();
        d.input.palette_packets.clear();
        packet(&mut d, Source::Pen, Phase::Down, 1, 100);
        packet(&mut d, Source::Pen, Phase::Move, 1, 105);
        packet(&mut d, Source::Pen, end, 0, 110);
        for (i, x) in [42., 60.].into_iter().enumerate() {
            d.event(Event::Pointer(Pointer {
                id: 7, source: Source::Pen, phase: Phase::Hover,
                x, y: 75., time_us: 111 + i as u64, pressure: 0.,
                tilt_x: 0.4, tilt_y: -0.2, azimuth: -0.5, buttons: 0,
            }));
        }
        assert!(d.input.hovering_pen && d.input.ui.is_none());
        let raw = d.take_frame_input();
        let lift = raw.events.iter().rev().find_map(|event| match event {
            Ui::PointerButton { pressed: false, pos, .. } => Some(*pos),
            _ => None,
        }).unwrap();
        assert_eq!(end == Phase::Up, d.view.rect.contains(lift));
        let final_move = raw.events.iter().rev().find_map(|event| match event {
            Ui::PointerMoved(at) => Some(*at), _ => None,
        });
        assert_eq!(final_move, Some(lift));
        assert_eq!(d.input.palette_packets.iter().map(|p| p.time_us).collect::<Vec<_>>(), [100, 105, 110]);
        d.input.palette_packets.clear();
        let after = d.take_frame_input();
        assert!(matches!(&after.events[..], [Ui::PointerMoved(_), Ui::PointerMoved(at)]
            if *at == Pos2::new(40., 50.)));
        assert!(d.raw.events.is_empty());
    }
}

#[test]
fn preview_never_defers_text_or_another_contact_with_a_hover() {
    use egui::Event as Ui;
    let mut d = desk();
    d.shell.settings = true;
    d.shell.palette = true;
    d.raw.events.clear();
    packet(&mut d, Source::Pen, Phase::Down, 1, 100);
    packet(&mut d, Source::Pen, Phase::Up, 0, 101);
    packet(&mut d, Source::Pen, Phase::Hover, 0, 102);
    d.raw.events.push(Ui::Text("字".into()));
    let first = d.take_frame_input();
    assert!(matches!(first.events.last(), Some(Ui::Text(s)) if s == "字"));
    assert!(d.raw.events.is_empty());
    d.input.palette_packets.clear();
    packet(&mut d, Source::Pen, Phase::Down, 1, 110);
    packet(&mut d, Source::Pen, Phase::Up, 0, 111);
    packet(&mut d, Source::Pen, Phase::Hover, 0, 112);
    packet(&mut d, Source::Pen, Phase::Down, 1, 113);
    let second = d.take_frame_input();
    assert!(matches!(second.events.last(), Some(Ui::PointerButton {pressed: true, ..})));
    assert_eq!(d.input.palette_packets.iter().map(|p| p.time_us).collect::<Vec<_>>(), [110,111,113]);
    assert!(d.raw.events.is_empty() && d.input.ui.is_some());
}

#[test]
fn a_finger_lift_leaves_ink_with_no_stale_outline() {
    let mut d = desk();
    d.finger_paint = true;
    for profile in [crate::gesture::Profile::Auto, crate::gesture::Profile::Workbench,
                    crate::gesture::Profile::Studio] {
        d.controls.apply_profile(profile);
        packet(&mut d, Source::Finger, Phase::Down, 1, 10);
        packet(&mut d, Source::Finger, Phase::Up, 0, 20);
        d.finish_ink();
        assert!(d.input.hover.is_none() && d.input.nib.is_none());
        assert!(d.editor.can_undo() && d.editor.doc().stored_tiles() > 0);
        d.undo();
    }
}

#[test]
fn inverted_end_and_secondary_button_take_priority_over_the_primary_tool() {
    let mut d = desk();
    let center = d.view.rect.center();
    d.controls.barrel = Barrel::Smudge;
    for (source, buttons, radius, shape) in [
        (Source::Pen, 2, 14., DabShape::Round),
        (Source::Pen, 10, 26., DabShape::Diamond),
        (Source::Eraser, 2, 26., DabShape::Diamond),
        (Source::Pen, 0, 40., DabShape::Rectangle),
    ] {
        packet(&mut d, source, Phase::Hover, buttons, 100);
        let (axes, _, actual) = d.screen_tip(center);
        assert_eq!(axes[0], radius);
        assert_eq!(actual, shape);
    }
    d.controls.barrel = Barrel::Erase;
    packet(&mut d, Source::Pen, Phase::Down, 3, 101);
    assert_eq!(d.input.contact, Some((Source::Pen, 7)));
    assert_eq!(d.screen_tip(center).0, [26.; 2]);
    packet(&mut d, Source::Pen, Phase::Move, 1, 102);
    assert_eq!(d.screen_tip(center).0, [26.; 2]);
    packet(&mut d, Source::Pen, Phase::Cancel, 0, 103);
    assert_eq!(d.input.last_pressure, 0.);
    assert!(d.input.nib.is_none() && d.input.contact.is_none());
    assert!(!d.editor.can_undo() && !d.paint.busy());
    packet(&mut d, Source::Pen, Phase::Hover, 0, 104);
    assert_eq!(d.screen_tip(center).0, [40., 20.]);
    d.event(Event::Focus(false));
    assert!(d.input.nib.is_none() && d.input.hover.is_none());
}
