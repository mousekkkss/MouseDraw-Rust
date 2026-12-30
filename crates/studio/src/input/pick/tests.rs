use super::*;
use crate::{Event, gesture::Profile, shell::Mode};
use egui::{pos2, vec2};
use mousedraw_canvas::{Tool, rgba16};
use std::{path::PathBuf, time::Duration};

const OLD: [u8; 3] = [222, 39, 57];
const RED: [u8; 3] = [245, 4, 118];
const BLUE: [u8; 3] = [26, 61, 225];
const GREEN: [u8; 3] = [23, 153, 43];

fn setup() -> (Desk, [Pos2; 3]) {
    setup_in(PathBuf::new())
}
fn setup_in(path: PathBuf) -> (Desk, [Pos2; 3]) {
    let mut d = Desk::new(path, true, None);
    d.gallery.open = false;
    d.size = [2560, 1600];
    d.ppp = 2.;
    d.choose_layout(Mode::Float);
    for i in 1..=3 { let _ = d.run(Duration::from_millis(16 * i)); }
    d.controls.apply_profile(Profile::Workbench);
    d.shell.options.sample_side = 1;
    d.shell.options.sample_all = true;
    d.color = OLD;
    d.shell.transparent = true;
    let mid = d.view.rect.center();
    d.view.gesture(mid, mid + vec2(3., 4.), 1.66, 0.25);
    d.view.mirror = true;
    let w = d.editor.doc().width;
    let y = d.editor.doc().height / 2;
    let xs = [w / 2 - 90, w / 2, w / 2 + 90];
    d.editor.edit("测试色块", |doc| {
        for (x, [r, g, b]) in xs.into_iter().zip([RED, BLUE, GREEN]) {
            for row in y-2..=y+2 {
                for col in x-2..=x+2 {
                    doc.active_mut().pixels.row_mut(col, row, w)[0] = rgba16([r, g, b, 255]);
                }
            }
        }
        Ok(())
    }).unwrap();
    let points = xs.map(|x| d.view.screen(pos2(x as f32 + 0.5, y as f32 + 0.5)));
    for p in points { assert!(d.in_canvas(p)); }
    (d, points)
}
fn send(d: &mut Desk, source: Source, id: u64, phase: Phase, pos: Pos2, time_us: u64) {
    d.event(Event::Pointer(Pointer {
        source, id, phase, time_us, x: pos.x * d.ppp, y: pos.y * d.ppp,
        pressure: 0.86, tilt_x: 0.1, tilt_y: 0.2, azimuth: 0.5,
        buttons: if source == Source::Pen { 3 } else { 1 },
    }));
}
fn pen(d: &mut Desk, phase: Phase, pos: Pos2, t: u64) {
    send(d, Source::Pen, 4, phase, pos, t);
}

#[test]
fn single_palette_sample_overrides_pen_only_for_one_contact_and_keeps_the_previous_tool() {
    for source in [Source::Finger, Source::Pen, Source::Mouse] {
        let (mut d, [a,b,c]) = setup();
        d.select_tool(Tool::Eraser);
        d.finger_paint = false;
        let pan = d.view.pan;
        let rev = d.editor.revision();
        let original_background = d.background;
        for background in [true, false] {
            d.arm_palette_pick(background);
            send(&mut d, source, 7, Phase::Down, a, 1);
            assert!(d.input.sampling == Some((source, 7)));
            assert_eq!(d.committed_ink().1, OLD);
            send(&mut d, source, 7, Phase::Move, b, 2);
            send(&mut d, source, 7, Phase::Up, c, 3);
            assert_eq!(d.background, GREEN);
            assert_ne!(d.background, original_background);
            assert_eq!(d.color, if background { OLD } else { GREEN });
            assert_eq!(d.shell.transparent, background);
            assert_eq!(d.tool_id(), 260);
            assert!(d.input.palette_pick.is_none() && d.input.sampling.is_none());
            assert!(!d.input.gesture.active() && !d.editor.drawing());
            assert_eq!(d.editor.revision(), rev);
            assert_eq!(d.view.pan, pan);
        }
        // Ordinary navigation must work again immediately after a valid pick.
        send(&mut d, Source::Finger, 8, Phase::Down, a, 10);
        assert!(d.input.gesture.active() && d.input.sampling.is_none());
        send(&mut d, Source::Finger, 8, Phase::Cancel, a, 15);
    }
}

#[test]
fn a_transparent_sample_preserves_the_last_valid_colour_or_the_original() {
    let (mut d, [a,b,_]) = setup();
    d.shell.options.sample_all = false;
    let blank = a + (b - a) * 0.5;
    assert!(d.in_canvas(blank) && d.sample_color(blank).is_none());
    d.arm_palette_pick(false);
    send(&mut d, Source::Finger, 9, Phase::Down, blank, 1);
    send(&mut d, Source::Finger, 9, Phase::Up, blank, 2);
    assert_eq!(d.color, OLD);
    assert!(d.shell.transparent && d.input.palette_pick.is_none());
    d.arm_palette_pick(false);
    send(&mut d, Source::Finger, 9, Phase::Down, a, 10);
    send(&mut d, Source::Finger, 9, Phase::Move, b, 11);
    send(&mut d, Source::Finger, 9, Phase::Up, blank, 12);
    assert_eq!(d.color, BLUE);
    assert!(!d.shell.transparent && d.input.palette_pick.is_none());
    d.input.picker = true;
    d.input.pick_background = true;
    d.arm_palette_pick(false);
    pen(&mut d, Phase::Down, a, 15);
    pen(&mut d, Phase::Up, a, 16);
    assert!(d.input.picker && d.input.pick_background);
    assert_eq!(d.color, RED);
}

#[test]
fn a_palette_pick_cancels_on_back_pinch_or_focus_loss_without_an_undo() {
    let (mut d, [a,b,_]) = setup();
    let revision = d.editor.revision();
    d.arm_palette_pick(false);
    d.event(Event::Back);
    assert!(d.input.palette_pick.is_none() && !d.gallery.open);
    d.arm_palette_pick(false);
    send(&mut d, Source::Finger, 1, Phase::Down, a, 10);
    send(&mut d, Source::Finger, 2, Phase::Down, b, 20);
    assert!(d.input.gesture.active() && d.input.palette_pick.is_none());
    send(&mut d, Source::Finger, 1, Phase::Up, a, 30);
    send(&mut d, Source::Finger, 2, Phase::Up, b, 40);
    assert!(!d.input.gesture.active());
    assert_eq!(d.editor.revision(), revision);
    assert_eq!(d.color, OLD);
    d.arm_palette_pick(false);
    send(&mut d, Source::Finger, 1, Phase::Down, a, 60);
    assert_eq!(d.color, RED);
    pen(&mut d, Phase::Down, b, 70);
    assert_eq!(d.color, BLUE);
    assert!(d.input.sampling == Some((Source::Pen,4)) && !d.editor.drawing());
    d.event(Event::Focus(false));
    assert!(d.input.palette_pick.is_none() && d.input.pick.is_none() && d.shell.transparent);
    assert_eq!(d.color, OLD);
    assert_eq!(d.editor.revision(), revision);
}

#[test]
fn historical_moves_coalesce_but_the_barrel_lift_is_exact() {
    let (mut d, [a,b,c]) = setup();
    let revision = d.editor.revision();
    pen(&mut d, Phase::Down, a, 1);
    assert_eq!(d.color, RED);
    assert!(!d.shell.transparent);
    for t in 2..=101 {
        pen(&mut d, Phase::Move, if t % 2 == 0 { c } else { b }, t);
    }
    assert_eq!(d.color, RED);
    assert_eq!(d.input.pick.unwrap().pending, Some(b));
    let _ = d.run(Duration::from_millis(64));
    assert_eq!(d.color, BLUE);
    assert_eq!(d.input.pick_feedback, Some((b, OLD, BLUE)));
    pen(&mut d, Phase::Move, a, 102);
    pen(&mut d, Phase::Up, c, 103);
    assert_eq!(d.color, GREEN);
    assert!(d.input.pick.is_none() && d.input.pick_feedback.is_none());
    assert_eq!(d.input.last_pressure, 0.);
    assert_eq!(d.editor.revision(), revision);
}

#[test]
fn crossing_the_floating_toolbar_never_samples_hiding_pixels_or_loses_the_original() {
    let (mut d, [a,b,c]) = setup();
    let toolbar = d.shell.hot.expect("floating colour button").button.center();
    assert!(!d.in_canvas(toolbar));
    pen(&mut d, Phase::Down, a, 1);
    pen(&mut d, Phase::Move, toolbar, 2);
    assert!(d.input.pick_feedback.is_none());
    pen(&mut d, Phase::Move, b, 3);
    d.flush_pick();
    assert_eq!(d.input.pick_feedback, Some((b, OLD, BLUE)));
    pen(&mut d, Phase::Move, c, 4);
    pen(&mut d, Phase::Up, toolbar, 5);
    assert_eq!(d.color, GREEN);
    assert!(!d.shell.palette && d.input.ui.is_none() && d.input.swatch.is_none());
    assert!(d.input.sampling.is_none());
}

#[test]
fn a_rejected_pen_restores_transparent_ink_and_never_accepts_a_late_up() {
    for kind in 0..10 {
        let (mut d, [a,b,c]) = setup();
        let revision = d.editor.revision();
        pen(&mut d, Phase::Down, a, 1);
        pen(&mut d, Phase::Move, b, 2);
        d.flush_pick();
        assert_eq!(d.color, BLUE);
        assert!(d.input.last_pressure > 0.);
        match kind {
            0 => pen(&mut d, Phase::Cancel, c, 3),
            1 => d.event(Event::Back),
            2 => d.event(Event::Focus(false)),
            3 => d.event(Event::Pause),
            4 => d.event(Event::Interrupted),
            5 => d.select_tool(Tool::Smudge),
            6 => pen(&mut d, Phase::Hover, c, 3),
            7 => pen(&mut d, Phase::Leave, c, 3),
            8 => { d.view.radians += 0.4; d.flush_pick(); }
            _ => { d.ppp *= 1.1; d.flush_pick(); }
        }
        assert_eq!(d.color, OLD, "interruption {kind}");
        assert!(d.shell.transparent && d.input.pick_feedback.is_none());
        assert!(d.input.pick.is_none() && d.input.sampling.is_none() && !d.close);
        pen(&mut d, Phase::Up, c, 4);
        assert_eq!(d.color, OLD);
        assert_eq!(d.editor.revision(), revision);
        assert!(!d.editor.drawing() && d.input.ui.is_none());
    }
}

#[test]
fn background_and_foreground_are_independent_on_cancel() {
    let (mut d, [a,b,_]) = setup();
    let before = d.background;
    d.input.picker = true;
    d.input.pick_background = true;
    pen(&mut d, Phase::Down, a, 1);
    assert_eq!(d.background, RED);
    assert_eq!(d.color, OLD);
    pen(&mut d, Phase::Move, b, 2);
    pen(&mut d, Phase::Cancel, Pos2::new(f32::NAN, b.y), 3);
    assert_eq!(d.background, before);
    assert_eq!(d.color, OLD);
    assert!(d.shell.transparent && d.input.pick.is_none());
    assert_eq!(d.input.last_pressure, 0.);
}

#[test]
fn a_forced_settings_save_during_preview_keeps_only_the_confirmed_pair() {
    for background in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let expected;
        {
            let (mut d, [a,b,c]) = setup_in(root.path().to_owned());
            d.input.picker = true;
            d.input.pick_background = background;
            pen(&mut d, Phase::Down, a, 1);
            pen(&mut d, Phase::Up, b, 2);
            expected = [d.color, d.background];
            assert_eq!(expected[usize::from(background)], BLUE);
            pen(&mut d, Phase::Down, c, 3);
            assert_eq!([d.color, d.background][usize::from(background)], GREEN);
            d.save_preferences(true);
            // Dropping a desk also flushes preferences without requiring UP.
        }
        let reopened = Desk::new(root.path().to_owned(), true, None);
        assert_eq!([reopened.color, reopened.background], expected);
    }
}

#[test]
fn a_cancel_or_pinch_during_either_kind_of_long_press_restores_the_swatch() {
    for profile in [Profile::Workbench, Profile::Studio] {
        for draw in [false, true] {
            let (mut d, [a,b,_]) = setup();
            d.controls.apply_profile(profile);
            d.finger_paint = draw;
            let history = d.editor.history().count();
            for pinch in [false, true] {
                send(&mut d, Source::Finger, 1, Phase::Down, a, 1);
                send(&mut d, Source::Finger, 1, Phase::Move, a, 435_000);
                assert_eq!(d.color, RED, "{profile:?}, draw {draw}");
                if pinch {
                    send(&mut d, Source::Finger, 2, Phase::Down, b, 441_000);
                    assert!(d.input.gesture.active());
                    send(&mut d, Source::Finger, 2, Phase::Up, b, 448_000);
                    send(&mut d, Source::Finger, 1, Phase::Up, a, 449_000);
                } else {
                    send(&mut d, Source::Finger, 1, Phase::Cancel, b, 442_000);
                }
                assert_eq!(d.color, OLD);
                assert!(d.shell.transparent && !d.input.gesture.active());
                assert!(d.input.pick.is_none() && d.input.finger_hold.is_none());
                assert_eq!(d.editor.history().count(), history);
                assert!(!d.paint.busy() && !d.editor.drawing());
            }
        }
    }
}
