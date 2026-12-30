use super::*;
use crate::Event;
use std::{path::PathBuf, time::Duration};

fn tablet(path: PathBuf, mode: Mode) -> Desk {
    let mut d = Desk::new(path, true, None);
    d.gallery.open = false;
    d.size = [2560, 1600];
    d.ppp = 2.;
    d.choose_layout(mode);
    d.controls.apply_profile(Profile::Workbench);
    d.shell.options.sample_side = 1;
    d.shell.options.sample_all = true;
    for n in 1..=3 { let _ = d.run(Duration::from_millis(n * 16)); }
    d
}
fn packet(d: &mut Desk, source: Source, phase: Phase, p: Pos2, time_us: u64) {
    d.event(Event::Pointer(Pointer {
        id: 9, source, phase, x: p.x * d.ppp, y: p.y * d.ppp, time_us,
        pressure: 0.72, tilt_x: 0., tilt_y: 0., azimuth: 0., buttons: 1,
    }));
}

fn sketch_slot(d: &Desk, index: usize) -> Pos2 {
    let bar = d.shell.hot.unwrap().toolbar;
    let unit = (bar.width() - 10.) / 6.;
    Pos2::new(bar.left() + 5. + (index as f32 + 0.5) * unit, bar.center().y)
}

#[test]
fn every_sketch_slot_can_lift_the_bar_without_editing_the_tool_or_page() {
    let mut d = tablet(PathBuf::new(), Mode::Sketch);
    let origin = d.shell.hot.unwrap().toolbar;
    let before = d.brushes.clone();
    let color = d.color;
    let revision = d.editor.revision();
    let zoom = d.view.zoom;
    let pan = d.view.pan;
    for index in 0..6 {
        let source = [Source::Finger, Source::Mouse, Source::Pen][index % 3];
        let p = sketch_slot(&d, index);
        let stop = p + vec2(21., 167.);
        let t = 1_000_000 * (index + 1) as u64;
        packet(&mut d, source, Phase::Down, p, t);
        packet(&mut d, source, Phase::Move, p + vec2(1., 2.), t + 399_999);
        packet(&mut d, source, Phase::Move, stop, t + 400_000);
        assert!(d.input.swatch.is_some_and(|c| c.moving_header()), "slot {index}");
        assert!(!d.shell.adjust.dragging() && !d.input.brush_buttons.captured());
        let _ = d.run(Duration::from_micros(t + 410_000));
        let moved = d.shell.hot.unwrap().toolbar;
        assert!((moved.min - origin.min - vec2(21., 167.)).length() < 1.);
        assert_eq!((d.view.zoom, d.view.pan), (zoom, pan));
        packet(&mut d, source, Phase::Cancel, stop, t + 480_000);
        let _ = d.run(Duration::from_micros(t + 490_000));
        assert!(d.input.swatch.is_none() && d.shell.options.header.is_none());
        assert_eq!(d.shell.hot.unwrap().toolbar, origin);
        assert_eq!(d.brushes, before);
        assert_eq!(d.color, color);
        assert!(!d.shell.palette && !d.catalogue.studio && !d.brush_open && !d.shell.adjust.modal());
        assert_eq!(d.tool, mousedraw_canvas::Tool::Brush);
        assert_eq!(d.editor.revision(), revision);
        assert!(!d.editor.drawing());
    }
    let p = sketch_slot(&d, 2);
    let at = p + vec2(-55., 153.);
    packet(&mut d, Source::Pen, Phase::Down, p, 8_000_000);
    packet(&mut d, Source::Pen, Phase::Up, at, 8_510_000);
    assert!(d.shell.options.header.is_some() && d.input.swatch.is_none());
    assert_eq!(d.tool, mousedraw_canvas::Tool::Brush);
    assert_eq!(d.brushes, before);
}

#[test]
fn a_quick_dial_drag_owns_its_contact_even_after_a_long_pause() {
    for source in [Source::Pen, Source::Finger, Source::Mouse] {
        let mut d = tablet(PathBuf::new(), Mode::Sketch);
        let start = sketch_slot(&d, 3);
        let size = d.brush().size;
        let threshold = if source == Source::Finger { 7. } else { 4. };
        packet(&mut d, source, Phase::Down, start, 0);
        packet(&mut d, source, Phase::Move, start + vec2(threshold, 0.), 399_999);
        packet(&mut d, source, Phase::Move, start + vec2(64., 0.), 800_000);
        assert!(d.shell.adjust.dragging() && d.input.swatch.is_none());
        packet(&mut d, source, Phase::Up, start + vec2(55., 0.), 860_000);
        assert!(d.brush().size > size);
        assert!(d.shell.options.header.is_none() && !d.shell.adjust.dragging());
        assert!(!d.editor.drawing() && !d.editor.can_undo());
    }
}

#[test]
fn workbench_hold_outside_sketch_still_picks_and_returning_to_the_button_discards() {
    for mode in [Mode::Tablet, Mode::Float] {
        let mut d = tablet(PathBuf::new(), mode);
        let origin = d.shell.hot.unwrap().button.center();
        let at = d.view.rect.center();
        d.editor.edit("合成纸色", |doc| {
            doc.paper = Some(mousedraw_canvas::rgba16([88, 116, 143, 255]));
            Ok(())
        }).unwrap();
        let want = d.sample_color(at).unwrap();
        let revision = d.editor.revision();
        for source in [Source::Finger, Source::Pen, Source::Mouse] {
            d.color = [20, 222, 46];
            let old = d.color;
            packet(&mut d, source, Phase::Down, origin, 0);
            packet(&mut d, source, Phase::Move, at, 450_000);
            assert!(d.input.swatch.unwrap().intent == Intent::Pick);
            let _ = d.run(Duration::from_millis(460));
            assert_eq!(d.input.swatch.unwrap().preview, Some(want));
            packet(&mut d, source, Phase::Up, origin, 499_000);
            assert_eq!(d.color, old);
            assert!(d.input.swatch.is_none() && !d.shell.palette);
            packet(&mut d, source, Phase::Down, origin, 600_000);
            packet(&mut d, source, Phase::Up, at, 1_310_000);
            assert_eq!(d.color, want);
            assert!(cluster_anchor(&mut d.shell.options, mode, false).is_none());
        }
        assert_eq!(d.editor.revision(), revision);
    }
}

#[test]
fn immediate_drag_is_sticky_and_held_sketch_grip_has_its_own_threshold() {
    let mut d = tablet(PathBuf::new(), Mode::Sketch);
    let origin = d.shell.hot.unwrap().button.center();
    for source in [Source::Mouse, Source::Pen, Source::Finger] {
        let step = if source == Source::Finger { 7. } else { 4. };
        packet(&mut d, source, Phase::Down, origin, 0);
        packet(&mut d, source, Phase::Move, origin + vec2(step-1., 0.), 399_000);
        assert!(d.input.swatch.unwrap().intent == Intent::Tap);
        packet(&mut d, source, Phase::Move, origin + vec2(step, 0.), 399_999);
        packet(&mut d, source, Phase::Move, origin + vec2(34., 73.), 550_000);
        assert!(d.input.swatch.unwrap().intent == Intent::Pick);
        packet(&mut d, source, Phase::Cancel, origin, 610_000);
        packet(&mut d, source, Phase::Down, origin, 700_000);
        packet(&mut d, source, Phase::Move, origin + vec2(2., 0.), 1_100_000);
        assert!(d.input.swatch.unwrap().intent == Intent::Tap);
        packet(&mut d, source, Phase::Move, origin + vec2(3., 0.), 1_100_001);
        assert!(d.input.swatch.unwrap().intent == Intent::Move);
        packet(&mut d, source, Phase::Cancel, origin, 1_300_000);
        assert!(d.shell.options.header.is_none());
    }
    assert!(long_drag(Profile::Workbench, Mode::Tablet, true));
    assert!(long_drag(Profile::Auto, Mode::Tablet, false));
}

#[test]
fn stale_or_interrupted_toolbar_contact_cannot_move_or_commit() {
    for reason in 0..7 {
        let mut d = tablet(PathBuf::new(), Mode::Sketch);
        let origin = d.shell.hot.unwrap().button.center();
        let center = d.view.rect.center();
        let before = d.color;
        packet(&mut d, Source::Pen, Phase::Down, origin, 10);
        packet(&mut d, Source::Pen, Phase::Move, center, 410_000);
        assert!(d.shell.options.header.is_some());
        match reason {
            0 => d.event(Event::Back),
            1 => d.event(Event::Focus(false)),
            2 => d.select_tool(mousedraw_canvas::Tool::Eraser),
            3 => d.choose_layout(Mode::Tablet),
            4 => d.view.radians = 0.7,
            5 => packet(&mut d, Source::Pen, Phase::Cancel, Pos2::new(f32::NAN, 2.), 460_000),
            _ => packet(&mut d, Source::Pen, Phase::Hover, origin, 460_000),
        }
        packet(&mut d, Source::Pen, Phase::Up, center, 480_000);
        assert!(d.input.swatch.is_none() && d.shell.options.header.is_none(), "case {reason}");
        assert!(!d.shell.palette && !d.close);
        assert_eq!(d.color, before);
    }
}

#[test]
fn only_a_completed_drop_persists_the_floating_position() {
    for release in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        {
            let mut d = tablet(temp.path().to_owned(), Mode::Sketch);
            let from = d.shell.hot.unwrap().button.center();
            let at = d.view.rect.center();
            packet(&mut d, Source::Finger, Phase::Down, from, 1);
            packet(&mut d, Source::Finger, Phase::Move, at, 411_000);
            assert!(d.shell.options.header.is_some());
            if release { packet(&mut d, Source::Finger, Phase::Up, at, 640_000); }
            d.save_preferences(true);
        }
        let other = Desk::new(temp.path().to_owned(), true, None);
        assert_eq!(other.shell.options.header.is_some(), release);
    }
}
