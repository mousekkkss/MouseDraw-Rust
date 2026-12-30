//! These tests use logical positions obtained from the actual toolbar layout.
//! They go through the same physical event boundary as both platform bridges.
use super::*;
use crate::shell::{Mode, Theme};
use egui::{Pos2, vec2};
use mousedraw_canvas::{Tool, rgba16};

fn inject(d: &mut Desk, source: Source, phase: Phase, at: Pos2, time: u64) {
    d.event(pointer(35, source, phase, at.x * d.ppp, at.y * d.ppp, time));
}
fn cycle(d: &mut Desk) {
    let _ = d.run(Duration::from_secs_f64(d.now + 1. / 120.));
}
fn touch_desktop(mode: Mode) -> Desk {
    let mut d = desk(true, [2560, 1600]);
    d.ppp = 2.;
    d.choose_layout(mode);
    settle(&mut d);
    d
}
fn set_target(d: &mut Desk, color: [u8; 3]) -> Pos2 {
    d.editor
        .edit("取样色块", |doc| {
            let rgba = rgba16([color[0], color[1], color[2], 255]);
            let width = doc.width;
            for y in 502..538 {
                doc.active_mut().pixels.row_mut(820, y, width)[..26].fill(rgba);
            }
            Ok(())
        })
        .unwrap();
    let mid = d.view.rect.center();
    d.view.gesture(mid, mid + vec2(56., -44.), 1.23, 0.37);
    d.view.mirror = true;
    d.view.screen(pos2(834.3, 521.7))
}
#[test]
fn disc_immediately_samples_without_switching_tools_or_drawing() {
    for mode in [Mode::Sketch, Mode::Tablet, Mode::Float] {
        let mut d = touch_desktop(mode);
        let want = [11, 137, 255];
        let sample = set_target(&mut d, want);
        let rev = d.editor.revision();
        let states = d.editor.history().count();
        let seed = d.seed;
        for (source, tool) in [
            (Source::Mouse, Tool::Smudge),
            (Source::Pen, Tool::Brush),
            (Source::Finger, Tool::Eraser),
        ] {
            d.select_tool(tool);
            d.finger_paint = true;
            let before = [199, 21, 147];
            d.color = before;
            cycle(&mut d);
            let target = d.shell.hot.expect("no toolbar color");
            let start = target.button.center();
            assert!(target.screen.contains(start));
            inject(&mut d, source, Phase::Down, start, 100);
            assert!(d.input.swatch.is_some(), "{mode:?} {source:?} {start:?}");
            for i in 1..=20 {
                let q = start.lerp(sample, i as f32 / 20.);
                inject(&mut d, source, Phase::Move, q, 100 + i * 3700);
            }
            cycle(&mut d);
            assert_eq!(d.color, before);
            assert_eq!(d.sample_color(sample), Some(want));
            assert!(d.input.contact.is_none());
            inject(&mut d, source, Phase::Up, sample, 85_100);
            assert_eq!(d.color, want, "{mode:?} {source:?} {sample:?}");
            assert_eq!(d.tool, tool);
            assert!(!d.input.picker && d.input.swatch.is_none() && !d.editor.drawing());
            assert_eq!(d.editor.revision(), rev);
            assert_eq!(d.editor.history().count(), states);
            assert_eq!(d.seed, seed);
            assert!(!d.shell.palette);
        }
    }
}

#[test]
fn sketch_smudge_slot_still_opens_settings_on_tap() {
    let mut d = touch_desktop(Mode::Sketch);
    d.select_tool(Tool::Smudge);
    cycle(&mut d);
    let at = d.shell.hot.unwrap().button.center();
    let before = d.color;
    inject(&mut d, Source::Finger, Phase::Down, at, 100);
    inject(&mut d, Source::Finger, Phase::Up, at, 35_100);
    assert!(d.catalogue.studio && !d.shell.palette);
    assert_eq!(d.color, before);
    assert_eq!(d.tool, Tool::Smudge);
    assert_eq!(d.editor.revision(), 0);
}

#[test]
fn disc_release_requires_valid_color_and_pointer_ownership() {
    for mode in [Mode::Tablet, Mode::Float, Mode::Sketch] {
        let mut d = touch_desktop(mode);
        let p = set_target(&mut d, [30, 216, 68]);
        let before = d.color;
        let rev = d.editor.revision();
        let outside = pos2(-100., -100.);
        for invalid in 0..6 {
            cycle(&mut d);
            let t = d.shell.hot.unwrap();
            let start = t.button.center();
            inject(&mut d, Source::Pen, Phase::Down, start, 100);
            inject(&mut d, Source::Pen, Phase::Move, p, 8000);
            cycle(&mut d);
            assert!(d.input.swatch.is_some());
            match invalid {
                0 => inject(&mut d, Source::Pen, Phase::Up, t.toolbar.center(), 9000),
                1 => inject(&mut d, Source::Pen, Phase::Cancel, p, 9000),
                2 => inject(&mut d, Source::Pen, Phase::Up, outside, 9000),
                3 => {
                    d.event(Event::Focus(false));
                    d.event(Event::Focus(true));
                }
                4 => {
                    inject(&mut d, Source::Finger, Phase::Up, p, 8500);
                    assert!(d.input.swatch.is_some());
                    d.event(Event::Interrupted);
                }
                _ => {
                    d.shell.options.sample_all = false;
                    let q = d.view.screen(pos2(952., 540.));
                    assert!(d.sample_color(q).is_none());
                    inject(&mut d, Source::Pen, Phase::Up, q, 9000);
                }
            }
            assert_eq!(d.color, before, "{mode:?} {invalid}");
            assert_eq!(d.editor.revision(), rev);
            assert!(!d.shell.palette && d.input.swatch.is_none());
        }
    }
}

#[test]
fn color_tap_opens_palette_but_hold_moves_the_whole_toolbar() {
    for mode in [Mode::Tablet, Mode::Float, Mode::Sketch] {
        let mut d = touch_desktop(mode);
        let before = d.color;
        let init = d.shell.hot.unwrap().button.center();
        inject(&mut d, Source::Finger, Phase::Down, init, 0);
        inject(
            &mut d,
            Source::Finger,
            Phase::Up,
            init + vec2(2., 1.),
            31_000,
        );
        assert!(d.shell.palette);
        d.shell.palette = false;
        let dest = d.view.rect.center();
        inject(&mut d, Source::Finger, Phase::Down, init, 99_000);
        inject(&mut d, Source::Finger, Phase::Move, dest, 499_000);
        cycle(&mut d);
        inject(&mut d, Source::Finger, Phase::Cancel, dest, 560_000);
        cycle(&mut d);
        assert!(d.shell.hot.unwrap().button.center().distance(init) < 1.);
        inject(&mut d, Source::Pen, Phase::Down, init, 800_000);
        inject(&mut d, Source::Pen, Phase::Up, dest, 1_340_000);
        cycle(&mut d);
        cycle(&mut d);
        let new = d.shell.hot.unwrap();
        assert!(
            new.button.center().distance(init) > 120.,
            "{mode:?} {init:?} {:?}",
            new.button
        );
        assert!(new.screen.expand(1.).contains_rect(new.toolbar));
        assert_eq!(before, d.color);
        assert_eq!(d.editor.revision(), 0);
        assert!(!d.shell.palette);
    }
}

#[test]
fn pipette_feedback_uses_original_color_until_up_and_is_independent_of_outline() {
    let mut d = touch_desktop(Mode::Tablet);
    let color = [88, 193, 37];
    let p = set_target(&mut d, color);
    let foreground = d.color;
    let background = d.background;
    let rev = d.editor.revision();
    assert!(!d.show_outline());
    d.input.picker = true;
    d.input.pick_background = true;
    inject(&mut d, Source::Pen, Phase::Down, p, 800);
    assert_eq!(d.input.pick_feedback, Some((p, background, color)));
    let q = d.view.screen(pos2(837., 525.));
    inject(&mut d, Source::Pen, Phase::Move, q, 1500);
    cycle(&mut d);
    assert_eq!(d.input.pick_feedback, Some((q, background, color)));
    assert_eq!(d.background, color);
    assert_eq!(d.color, foreground);
    inject(&mut d, Source::Pen, Phase::Up, q, 4100);
    assert!(d.input.pick_feedback.is_none());
    assert_eq!(d.editor.revision(), rev);
}

#[test]
fn cursor_outline_defaults_by_platform_and_persists_over_tools() {
    for android in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        {
            let mut d = Desk::new(dir.path().to_owned(), android, None);
            assert_eq!(d.show_outline(), !android);
            d.shell.options.brush_outline = Some(android);
            d.shell.options.theme = Theme::Graphite;
            d.shell.options.layout = Mode::Float;
            d.shell.options.sample_side = 5;
            d.save_preferences(true);
        }
        let mut d = Desk::new(dir.path().to_owned(), android, None);
        assert_eq!(d.shell.options.sample_side, 5);
        assert_eq!(d.shell.options.theme, Theme::Graphite);
        assert_eq!(d.shell.options.layout, Mode::Float);
        for t in [Tool::Brush, Tool::Eraser, Tool::Smudge] {
            d.select_tool(t);
            d.input.hovering_pen = true;
            assert_eq!(d.show_outline(), android);
            d.controls.hover = false;
            assert!(!d.show_outline());
            d.input.hovering_pen = false;
            assert_eq!(d.show_outline(), android);
            d.controls.hover = true;
        }
    }
}
#[test]
fn transformed_multisample_respects_alpha_active_plane_and_paper() {
    let mut d = touch_desktop(Mode::Tablet);
    let p = set_target(&mut d, [6, 55, 120]);
    d.editor.add_layer().unwrap();
    d.editor
        .edit("半透明点", |doc| {
            let w = doc.width;
            doc.active_mut().pixels.row_mut(834, 521, w)[0] = [65535, 0, 257, 32768];
            Ok(())
        })
        .unwrap();
    d.shell.options.sample_side = 3;
    d.shell.options.sample_all = false;
    assert_eq!(d.sample_color(p), Some([255, 0, 1]));
    d.shell.options.sample_all = true;
    let result = d.sample_color(p).unwrap();
    assert!(
        result[0] > 6 && result[0] < 30 && result[1] > 50 && result[2] > 108,
        "{result:?}"
    );
    d.shell.options.sample_side = 1;
    let merged = d.sample_color(p).unwrap();
    assert!(merged[0] > 124 && merged[0] < 135);
    let far = d.view.screen(pos2(1100., 550.));
    assert_eq!(d.sample_color(far), Some([255; 3]));
    d.shell.options.sample_all = false;
    assert_eq!(d.sample_color(far), None);
}

#[test]
fn all_workspaces_keep_fitted_paper_and_interaction_after_rotation() {
    let mut d = desk(false, [1280, 800]);
    for size in [
        [1280, 800],
        [800, 1280],
        [430, 700],
        [900, 488],
        [1660, 940],
        [320, 560],
    ] {
        for mode in Mode::ALL {
            d.interrupt();
            d.size = size;
            d.choose_layout(mode);
            d.view.fitted = true;
            cycle(&mut d);
            cycle(&mut d);
            let v = d.view;
            let frame = v.rect.expand(0.75);
            assert!(frame.is_positive() && v.zoom.is_finite());
            for corner in v.corners(Pos2::ZERO, v.size.to_pos2()) {
                assert!(
                    frame.contains(corner),
                    "{size:?} {mode:?} {:?} {corner:?}",
                    v.rect
                );
            }
            if let Some(t) = d.shell.hot {
                assert!(
                    t.screen.expand(2.).contains(t.button.center()),
                    "{mode:?} {:?}",
                    t.button
                );
            }
            d.view
                .gesture(v.rect.center(), v.rect.center() + vec2(7., -12.), 2., 0.23);
            let pan = d.view.pan;
            let zoom = d.view.zoom;
            cycle(&mut d);
            assert_eq!(d.view.pan, pan);
            assert_eq!(d.view.zoom, zoom);
        }
    }
}
