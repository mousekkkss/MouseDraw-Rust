use super::*;
use crate::gesture::Barrel;
use crate::{Event, Request};
use std::path::PathBuf;

fn desk(profile: Profile) -> Desk {
    let mut d = Desk::new(PathBuf::new(), true, None);
    d.size = [1280, 800];
    for i in 1..=3 { let _ = d.run(Duration::from_millis(i * 16)); }
    d.controls.apply_profile(profile);
    d.finger_paint = true;
    d
}

fn touch(d: &mut Desk, id: u64, phase: Phase, x: f32, time_us: u64) {
    let point = d.view.rect.center() + egui::vec2(x, 0.);
    d.event(Event::Pointer(Pointer {
        source: Source::Finger, id, phase, x: point.x * d.ppp, y: point.y * d.ppp,
        time_us, pressure: 1., tilt_x: 0., tilt_y: 0., azimuth: 0., buttons: 1,
    }));
}

#[test]
fn full_workbench_delays_only_finger_down_and_short_taps_commit_once() {
    let mut d = desk(Profile::Workbench);
    touch(&mut d, 1, Phase::Down, 0., 0);
    touch(&mut d, 1, Phase::Move, 2., 800);
    assert!(d.input.finger_hold.is_some());
    assert!(!d.editor.drawing() && !d.paint.busy());
    touch(&mut d, 1, Phase::Up, 2., 10_000);
    d.finish_ink();
    assert!(d.editor.can_undo());
    assert!(d.editor.doc().stored_tiles() > 0);
    d.undo();
    assert!(!d.editor.can_undo());
}

#[test]
fn historical_hold_and_timer_both_cancel_the_provisional_ink() {
    for (profile, delay) in [(Profile::Workbench, 420_000), (Profile::Studio, 425_000)] {
        let mut d = desk(profile);
        touch(&mut d, 1, Phase::Down, 0., 0);
        assert_eq!(d.editor.drawing(), profile == Profile::Studio);
        touch(&mut d, 1, Phase::Move, 3., delay - 1);
        assert!(d.editor.drawing());
        touch(&mut d, 1, Phase::Move, 3., delay);
        assert_eq!(d.input.sampling, Some((Source::Finger, 1)));
        assert!(!d.editor.drawing());
        touch(&mut d, 1, Phase::Up, 3., delay + 10);
        assert!(d.input.sampling.is_none() && d.input.finger_hold.is_none());
        d.finish_ink();
        assert_eq!(d.editor.doc().stored_tiles(), 0);
        assert!(!d.editor.can_undo());
        touch(&mut d, 2, Phase::Down, 0., 2 * delay);
        d.input.finger_hold.as_mut().unwrap().born = Instant::now() - Duration::from_secs(1);
        let ctx = d.context.clone();
        d.tick_finger_hold(&ctx);
        assert_eq!(d.input.sampling, Some((Source::Finger, 2)));
        touch(&mut d, 2, Phase::Cancel, 0., 4 * delay);
        assert!(d.input.sampling.is_none());
        assert!(!d.editor.can_undo());
    }
}

#[test]
fn leaving_the_hold_area_disarms_sampling_even_after_a_return() {
    let mut d = desk(Profile::Workbench);
    touch(&mut d, 1, Phase::Down, 0., 0);
    touch(&mut d, 1, Phase::Move, 8., 2000);
    assert!(d.input.finger_hold.is_none());
    touch(&mut d, 1, Phase::Move, 0., 600_000);
    assert!(d.input.sampling.is_none() && d.editor.drawing());
    touch(&mut d, 1, Phase::Up, 0., 610_000);
    d.finish_ink();
    assert!(d.editor.can_undo());
}

#[test]
fn second_finger_before_first_mark_enters_navigation_without_a_dot() {
    let mut d = desk(Profile::Workbench);
    let before = d.view.zoom;
    touch(&mut d, 1, Phase::Down, -80., 0);
    touch(&mut d, 2, Phase::Down, 80., 100);
    touch(&mut d, 2, Phase::Move, 160., 200);
    assert!(d.view.zoom > before);
    touch(&mut d, 2, Phase::Up, 160., 300);
    let pan = d.view.pan;
    touch(&mut d, 1, Phase::Move, -78., 350);
    assert_eq!(d.view.pan, pan);
    touch(&mut d, 1, Phase::Move, -52., 400);
    assert_ne!(d.view.pan, pan);
    touch(&mut d, 1, Phase::Up, -52., 450);
    d.finish_ink();
    assert!(!d.editor.can_undo() && !d.paint.busy());
    assert_eq!(d.editor.doc().stored_tiles(), 0);
}

#[test]
fn a_pinch_starts_where_the_finger_is_without_replaying_its_previous_stroke() {
    for profile in [Profile::Auto,Profile::Workbench,Profile::Studio] {
        let mut d=desk(profile);
        touch(&mut d,1,Phase::Down,-20.,0);
        touch(&mut d,1,Phase::Up,-20.,1);
        d.finish_ink();
        let saved=d.editor.revision();
        assert!(d.editor.can_undo());

        for (furthest,end) in [(90.,90.),(80.,1.),(3.,3.)] {
            if furthest==3. && profile!=Profile::Workbench {continue;}
            let pose=(d.view.pan,d.view.zoom,d.view.radians);
            touch(&mut d,1,Phase::Down,0.,1100);
            touch(&mut d,1,Phase::Move,furthest,1500);
            touch(&mut d,1,Phase::Move,end,1600);
            assert!(d.editor.drawing());
            touch(&mut d,2,Phase::Down,-100.,1700);
            assert!(!d.editor.drawing());
            assert_eq!(pose,(d.view.pan,d.view.zoom,d.view.radians));
            touch(&mut d,2,Phase::Up,-100.,1800);
            touch(&mut d,1,Phase::Up,end,1900);
            assert_eq!(pose,(d.view.pan,d.view.zoom,d.view.radians));
            assert_eq!(d.editor.revision(),saved);
            assert!(d.editor.can_undo());
        }
        // A real stationary two-finger tap still invokes Undo.
        touch(&mut d,1,Phase::Down,-60.,3100);
        touch(&mut d,2,Phase::Down,60.,3200);
        touch(&mut d,2,Phase::Up,60.,3300);
        touch(&mut d,1,Phase::Up,-60.,3400);
        assert!(!d.editor.can_undo());
    }
}

#[test]
fn low_id_palm_rejection_keeps_a_real_pinch_and_does_not_recreate_provisional_ink(){
    for profile in [Profile::Auto,Profile::Workbench,Profile::Studio]{
        let mut d=desk(profile);
        let original=(d.view.zoom,d.view.pan,d.view.radians);
        touch(&mut d,7,Phase::Down,-80.,1);
        touch(&mut d,9,Phase::Down,80.,2);
        touch(&mut d,0,Phase::Down,140.,3);
        touch(&mut d,0,Phase::Move,180.,4);
        assert_eq!(original,(d.view.zoom,d.view.pan,d.view.radians));
        touch(&mut d,9,Phase::Move,120.,5);
        assert!((d.view.zoom-original.0*1.25).abs()<0.0001);
        touch(&mut d,0,Phase::Cancel,0.,6);
        assert!(d.input.gesture.contains(7) && d.input.gesture.contains(9));
        touch(&mut d,9,Phase::Move,160.,7);
        assert!((d.view.zoom-original.0*1.5).abs()<0.0001);
        touch(&mut d,9,Phase::Up,160.,8);
        touch(&mut d,7,Phase::Up,-80.,9);
        d.finish_ink();
        assert!(!d.input.gesture.active() && d.input.contact.is_none());
        assert_eq!(d.editor.doc().stored_tiles(),0);
        assert!(!d.editor.can_undo());
    }
}

fn escape(d: &mut Desk) {
    for pressed in [true, false] {
        d.event(Event::Ui(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed, repeat: false, modifiers: Default::default(),
        }));
    }
}

#[test]
fn back_and_escape_end_navigation_before_focus_fullscreen_and_history() {
    for profile in [Profile::Auto, Profile::Workbench, Profile::Studio] {
        let mut d = desk(profile);
        touch(&mut d, 4, Phase::Down, 0., 0);
        touch(&mut d, 4, Phase::Move, 25., 1);
        touch(&mut d, 4, Phase::Up, 28., 2);
        d.finish_ink();
        assert!(d.editor.can_undo());
        let revision = d.editor.revision();
        let project = d.projects.current.key;
        d.finger_paint = false;
        d.focus = true;
        d.shell.fullscreen = true;
        for (t, back) in [(100, true), (200, false)] {
            touch(&mut d, 3, Phase::Down, -55., t);
            touch(&mut d, 5, Phase::Down, 55., t+1);
            assert!(d.input.gesture.active());
            if back { d.event(Event::Back); } else { escape(&mut d); }
            assert!(!d.input.gesture.active());
            touch(&mut d, 3, Phase::Up, -55., t+2);
            touch(&mut d, 5, Phase::Up, 55., t+3);
            assert!(d.focus && d.shell.fullscreen && !d.close && !d.gallery.open);
            assert_eq!(d.editor.revision(), revision);
            assert_eq!(d.projects.current.key, project);
            assert!(d.editor.can_undo());
        }
        touch(&mut d, 3, Phase::Down, -55., 300);
        touch(&mut d, 5, Phase::Down, 55., 301);
        touch(&mut d, 3, Phase::Up, -55., 302);
        touch(&mut d, 5, Phase::Up, 55., 303);
        assert!(!d.editor.can_undo());
    }
}

#[test]
fn a_second_finger_on_the_paper_joins_a_pan_started_in_the_margin() {
    for profile in [Profile::Auto, Profile::Workbench, Profile::Studio] {
        let mut d = desk(profile);
        d.view.fitted = false;
        // The tablet fit reserves the top strip and offsets paper vertically.
        // At 1% scale the whole paper is shorter than that offset. Establish
        // a known manual pose before sending a horizontal pair of contacts.
        d.view.pan = egui::Vec2::ZERO;
        d.view.zoom = 0.01;
        let center = d.view.rect.center();
        assert!(d.view.hit(center));
        assert!(!d.view.hit(center - egui::vec2(130., 0.)));
        touch(&mut d, 1, Phase::Down, -130., 1);
        assert!(d.input.pan.is_some());
        touch(&mut d, 1, Phase::Move, -110., 2);
        assert!((d.view.pan - egui::vec2(20., 0.)).length() < 0.001);
        assert!(!d.view.hit(center - egui::vec2(110., 0.)));
        assert!(d.view.hit(center + egui::vec2(20., 0.)));
        let before = (d.view.zoom, d.view.pan);
        touch(&mut d, 9, Phase::Down, 20., 3);
        assert!(d.input.pan.is_none() && d.input.gesture.contains(1));
        assert!(d.input.gesture.contains(9) && d.input.finger_hold.is_none());
        assert_eq!(before, (d.view.zoom, d.view.pan));
        touch(&mut d, 9, Phase::Move, 85., 4);
        assert!((d.view.zoom - before.0 * 1.5).abs() < 0.0001);
        touch(&mut d, 1, Phase::Up, -110., 5);
        touch(&mut d, 9, Phase::Up, 85., 6);
        assert!(!d.editor.can_undo() && !d.editor.drawing());
        assert!(!d.input.gesture.active() && d.input.pan.is_none());
    }
}

#[test]
fn brush_size_pan_and_rotation_ignore_another_device_using_the_same_id() {
    let mut d = desk(Profile::Workbench);
    let center = d.view.rect.center();
    let mouse = |d: &mut Desk, phase, buttons, x, y| {
        let pos = (center + egui::vec2(x, y)) * d.ppp;
        d.event(Event::Pointer(Pointer {
            source: Source::Mouse, id: 3, phase, buttons, x: pos.x, y: pos.y,
            pressure: 1., tilt_x: 0., tilt_y: 0., azimuth: 0., time_us: 100,
        }));
    };
    mouse(&mut d, Phase::Down, 4, 0., 0.);
    mouse(&mut d, Phase::Move, 4, 30., 0.);
    let pan = d.view.pan;
    touch(&mut d, 3, Phase::Down, 0., 1);
    touch(&mut d, 3, Phase::Move, 110., 2);
    touch(&mut d, 3, Phase::Up, 110., 3);
    assert_eq!(d.view.pan, pan);
    assert!(d.input.pan.is_some() && d.input.contact.is_none());
    mouse(&mut d, Phase::Up, 0, 1800., 0.);
    assert!(d.input.pan.is_none() && d.input.ui.is_none());

    d.raw.modifiers.alt = true;
    d.brush_mut().size = 15.;
    let base = (d.brush().size, d.brush().hardness);
    mouse(&mut d, Phase::Down, 2, 0., 0.);
    mouse(&mut d, Phase::Move, 2, 40., -20.);
    let drag = d.input.resize.as_ref().unwrap();
    let preview = (drag.size, drag.hardness);
    assert_ne!(base, preview);
    touch(&mut d, 3, Phase::Up, 100., 4);
    let drag = d.input.resize.as_ref().unwrap();
    assert_eq!(preview, (drag.size, drag.hardness));
    assert_eq!(base, (d.brush().size, d.brush().hardness));
    d.event(Event::Back);
    assert_eq!(base, (d.brush().size, d.brush().hardness));
    assert!(d.input.resize.is_none());

    d.raw.modifiers.alt = false;
    d.input.turn_tool = true;
    mouse(&mut d, Phase::Down, 1, 50., 0.);
    mouse(&mut d, Phase::Move, 1, 0., 50.);
    touch(&mut d, 3, Phase::Cancel, 0., 5);
    assert!(d.input.turn.is_some() && d.view.radians > 1.5);
    escape(&mut d);
    assert!(d.input.turn.is_none() && d.view.radians.abs() < 0.0001);
    assert!(d.input.turn_tool && !d.editor.can_undo());
}

#[test]
fn diameter_drag_commits_only_the_visible_preview_on_a_matching_release() {
    let mut d = desk(Profile::Auto);
    let at = d.view.rect.center();
    let mouse = |d: &mut Desk, phase, dx, dy| {
        let p = (at + egui::vec2(dx, dy)) * d.ppp;
        d.event(Event::Pointer(Pointer {
            id: 9, source: Source::Mouse, phase, time_us: 10,
            buttons: if matches!(phase,Phase::Down|Phase::Move) { 2 } else { 0 },
            x: p.x, y: p.y, pressure: 1., tilt_x: 0., tilt_y: 0., azimuth: 0.,
        }));
    };
    let base = (15.25, 0.46);
    d.brush_mut().size = base.0;
    d.brush_mut().hardness = base.1;
    d.raw.modifiers.alt = true;
    mouse(&mut d, Phase::Down, 0., 0.);
    mouse(&mut d, Phase::Up, 0., 0.);
    assert_eq!(base, (d.brush().size, d.brush().hardness));
    mouse(&mut d, Phase::Down, 0., 0.);
    mouse(&mut d, Phase::Up, 1800., 120.);
    assert_eq!(base, (d.brush().size, d.brush().hardness));
    mouse(&mut d, Phase::Down, 0., 0.);
    mouse(&mut d, Phase::Move, 0., 0.);
    mouse(&mut d, Phase::Up, 0., 30.);
    assert_eq!(d.brush().size, base.0);
    assert!((d.brush().hardness - (base.1 + 0.2)).abs() < 0.00001);
    d.brush_mut().hardness = base.1;
    for cause in 0..6 {
        d.raw.modifiers.alt = true;
        mouse(&mut d, Phase::Down, 0., 0.);
        mouse(&mut d, Phase::Move, 24., 18.);
        let preview = d.input.resize.as_ref().unwrap();
        assert_ne!(base, (preview.size, preview.hardness));
        assert_eq!(base, (d.brush().size, d.brush().hardness));
        match cause {
            0 => mouse(&mut d, Phase::Cancel, 0., 0.),
            1 => escape(&mut d),
            2 => d.event(Event::Interrupted),
            3 => {
                d.event(Event::Focus(false));
                d.event(Event::Focus(true));
            }
            4 => {
                d.select_tool(Tool::Eraser);
                d.select_tool(Tool::Brush);
            }
            _ => d.catalogue.choices.active[crate::desk::slot(d.tool)] = "synthetic".into(),
        }
        mouse(&mut d, Phase::Up, 24., 18.);
        assert!(d.input.resize.is_none());
        assert_eq!(base, (d.brush().size, d.brush().hardness));
    }
    d.raw.modifiers.alt = true;
    mouse(&mut d, Phase::Down, 0., 0.);
    mouse(&mut d, Phase::Move, 24., 18.);
    let preview = d.input.resize.as_ref().unwrap();
    let accepted = (preview.size, preview.hardness);
    mouse(&mut d, Phase::Up, 1800., 18.);
    assert_eq!(accepted, (d.brush().size, d.brush().hardness));
    assert!(!d.editor.can_undo() && d.input.resize.is_none());
}

#[test]
fn a_second_contact_over_a_control_does_not_end_an_owned_finger_stroke() {
    for profile in [Profile::Auto,Profile::Workbench,Profile::Studio] {
        let mut d=desk(profile);
        let pan=d.view.pan;
        touch(&mut d,1,Phase::Down,0.,1);
        touch(&mut d,1,Phase::Move,50.,2);
        touch(&mut d,2,Phase::Down,1500.,3);
        touch(&mut d,2,Phase::Up,1500.,4);
        assert_eq!(d.input.contact,Some((Source::Finger,1)));
        assert!(d.input.ui.is_none() && !d.input.gesture.active());
        touch(&mut d,1,Phase::Up,80.,5);
        d.finish_ink();
        assert_eq!(d.view.pan,pan);
        assert!(d.editor.can_undo());
    }
}

#[test]
fn cancel_back_rotation_and_tool_change_do_not_replay_waiting_points() {
    let mut d = desk(Profile::Workbench);
    for step in 0..4 {
        d.select_tool(Tool::Brush);
        touch(&mut d, 1, Phase::Down, 0., 0);
        assert!(d.input.finger_hold.is_some());
        match step {
            0 => touch(&mut d, 1, Phase::Cancel, 0., 1),
            1 => d.event(Event::Back),
            2 => d.event(Event::Interrupted),
            _ => d.select_tool(Tool::Eraser),
        }
        assert!(d.input.finger_hold.is_none());
        touch(&mut d, 1, Phase::Up, 0., 10_000);
        assert!(!d.editor.drawing() && !d.editor.can_undo());
    }
}

#[test]
fn ui_and_ruler_contacts_never_join_the_finger_paint_timer() {
    let mut d = desk(Profile::Workbench);
    d.shell.settings = true;
    touch(&mut d, 1, Phase::Down, 0., 1);
    assert!(d.input.finger_hold.is_none());
    touch(&mut d, 1, Phase::Up, 0., 100);
    d.shell.settings = false;
    d.tracing.select(mousedraw_rulers::Tool::Line);
    assert!(!d.touch_can_sample());
    touch(&mut d, 2, Phase::Down, 0., 200);
    assert!(d.input.finger_hold.is_none() && !d.editor.drawing());
    assert!(d.input.gesture.contains(2));
    touch(&mut d, 2, Phase::Up, 0., 300);
    d.tracing.select(mousedraw_rulers::Tool::Off);
    d.selection_restore_tool(Some(335));
    assert!(!d.touch_can_sample());
    d.selection_restore_tool(None);
    assert!(d.touch_can_sample());
}

#[test]
fn pen_barrel_bypasses_pending_touch_and_never_creates_a_phantom_mark() {
    let mut d = desk(Profile::Workbench);
    assert_eq!(d.controls.barrel, Barrel::Pick);
    touch(&mut d, 4, Phase::Down, 0., 0);
    let point = d.view.rect.center() * d.ppp;
    let mut pen = Pointer {
        source: Source::Pen, id: 7, phase: Phase::Down, x: point.x, y: point.y,
        time_us: 1234, pressure: 0.3, tilt_x: 0., tilt_y: 0., azimuth: 0., buttons: 3,
    };
    d.event(Event::Pointer(pen));
    assert!(d.input.finger_hold.is_none());
    assert_eq!(d.input.sampling, Some((Source::Pen, 7)));
    touch(&mut d, 8, Phase::Down, 10., 1300);
    touch(&mut d, 8, Phase::Move, 60., 1500);
    touch(&mut d, 8, Phase::Up, 60., 1650);
    assert!(!d.editor.drawing() && !d.input.gesture.active());
    assert_eq!(d.input.sampling,Some((Source::Pen,7)));
    pen.phase = Phase::Up;
    d.event(Event::Pointer(pen));
    touch(&mut d, 4, Phase::Up, 0., 100_000);
    assert!(!d.editor.can_undo());
    pen.phase = Phase::Down;
    pen.buttons = 1;
    pen.time_us = 101_000;
    d.event(Event::Pointer(pen));
    assert!(d.editor.drawing());
    pen.phase = Phase::Cancel;
    d.event(Event::Pointer(pen));
}

#[test]
fn closing_or_leaving_the_document_only_retracts_provisional_ink() {
    for profile in [Profile::Studio, Profile::Workbench] {
        let mut d = desk(profile);
        touch(&mut d, 1, Phase::Down, 0., 20);
        d.event(Event::Close);
        assert!(d.input.contact.is_none() && d.input.finger_hold.is_none());
        assert!(!d.paint.busy() && !d.editor.can_undo());
        assert_eq!(d.editor.doc().stored_tiles(), 0);

        let mut d = desk(profile);
        touch(&mut d, 2, Phase::Down, 0., 20);
        d.new_project_dialog();
        assert!(d.projects.modal());
        touch(&mut d, 2, Phase::Up, 1., 22);
        assert!(!d.paint.busy() && !d.editor.can_undo());
        assert_eq!(d.editor.doc().stored_tiles(), 0);
        d.event(Event::Back);

        // A completed gesture (including a real movement) belongs to its
        // original document. A late UP cannot start a mark in the new one.
        touch(&mut d, 3, Phase::Down, 0., 1100);
        touch(&mut d, 3, Phase::Move, 24., 1110);
        d.finish_ink();
        let previous = d.projects.current.key;
        assert!(d.editor.can_undo());
        d.open_generated(mousedraw_canvas::Document::new(
            128, 96, mousedraw_canvas::Depth::Sixteen).unwrap(),"合成画布".into());
        assert_ne!(previous,d.projects.current.key);
        touch(&mut d, 3, Phase::Up, 24., 1120);
        assert_eq!(d.editor.doc().stored_tiles(), 0);
        assert!(!d.editor.drawing() && !d.editor.can_undo());
        assert!(d.project_editor(previous).unwrap().can_undo());
    }
}

#[test]
fn sampled_drag_releases_outside_the_canvas_without_a_click_or_an_extra_pixel() {
    for profile in [Profile::Workbench,Profile::Studio] {
        let mut d=desk(profile);
        touch(&mut d,3,Phase::Down,0.,0);
        touch(&mut d,3,Phase::Move,0.,430_000);
        assert_eq!(d.input.sampling,Some((Source::Finger,3)));
        touch(&mut d,3,Phase::Move,22.,450_000);
        let sampled = d.color;
        d.raw.events.clear();
        touch(&mut d,3,Phase::Move,1500.,462_000);
        touch(&mut d,3,Phase::Up,1500.,470_000);
        assert_eq!(d.color,sampled);
        assert!(d.input.sampling.is_none() && d.input.finger_hold.is_none());
        assert!(d.input.ui.is_none() && d.input.pick_feedback.is_none());
        assert!(!d.raw.events.iter().any(|event|matches!(event,
            egui::Event::PointerButton{..} | egui::Event::Touch{..})));
        assert!(!d.editor.can_undo() && !d.paint.busy());
        assert_eq!(d.editor.doc().stored_tiles(),0);
    }
}

#[test]
fn enabled_profile_is_dispatched_to_each_platform_once_per_change() {
    for android in [true,false] {
        let mut d=Desk::new(PathBuf::new(),android,None);
        d.size=[1280,800];
        let _=d.run(Duration::from_millis(64));
        assert!(!d.requests.iter().any(|r|matches!(r,Request::TouchPolicy{..})));
        d.controls.apply_profile(Profile::Studio);
        let _ = d.run(Duration::from_millis(80));
        let _ = d.run(Duration::from_millis(96));
        assert_eq!(d.requests.iter().filter(|r| matches!(r,
            Request::TouchPolicy { profile: 2, palm: true })).count(), 1);
        d.controls.palm_guard = false;
        let _ = d.run(Duration::from_millis(112));
        assert!(d.requests.iter().any(|r| matches!(r, Request::TouchPolicy { profile: 2, palm: false })));
    }
}
