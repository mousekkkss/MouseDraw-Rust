use super::*;
use crate::Phase;
use std::time::Duration;

fn settle(d: &mut Desk) {
    for _ in 0..3 {
        let _ = d.run(Duration::from_secs_f64(d.now + 0.016));
    }
}

fn desk() -> Desk {
    let mut d = Desk::new(Default::default(), true, None);
    d.gallery.open = false;
    d.size = [2560, 1600];
    d.ppp = 2.;
    d.choose_layout(Mode::Sketch);
    d.finger_paint = true;
    settle(&mut d);
    d
}

fn send(d: &mut Desk, source: Source, phase: Phase, at: Pos2) {
    d.pointer(Pointer {
        source, phase, id: 42, pressure: 0.66,
        x: at.x * d.ppp, y: at.y * d.ppp, tilt_x: 0., tilt_y: 0., azimuth: 0.,
        buttons: u32::from(matches!(phase, Phase::Down | Phase::Move)),
        time_us: (d.now * 1e6) as u64,
    });
}

fn tap(d: &mut Desk, at: Pos2) {
    send(d, Source::Finger, Phase::Down, at);
    let _ = d.run(Duration::from_secs_f64(d.now + 0.016));
    send(d, Source::Finger, Phase::Up, at);
    settle(d);
}

fn target(d: &Desk) -> Pos2 {
    d.input.brush_buttons.sketch_anchor(d.tool, d.frame_count).unwrap().center()
}

fn shelf(d: &Desk) -> Rect {
    assert!(d.brush_open && !d.catalogue.pinned);
    let r = d.context.data_mut(|m| m.get_temp::<Rect>(egui::Id::new("sketch-brush-frame"))).unwrap();
    assert!(d.context.screen_rect().contains_rect(r), "clipped brush shelf {r:?}");
    assert!(!d.in_canvas(r.center()));
    r
}

fn open(d: &mut Desk) {
    let at = target(d);
    tap(d, at);
    assert!(d.brush_open);
    let _ = shelf(d);
}

#[test]
fn active_tool_anchors_shelf_above_or_below_across_rotation_and_split_screen() {
    let mut d = desk();
    open(&mut d);
    for edge in [0., 1.] {
        let header = Some([0.5, edge]);
        d.shell.options.header = header;
        for (w, h) in [(1280, 800), (752, 1024), (768, 1100), (860, 540),
            (384, 740), (740, 384), (320, 450)]
        {
            d.size = [w * 2, h * 2];
            settle(&mut d);
            let r = shelf(&d);
            let bar = d.shell.hot.unwrap().toolbar;
            assert!(if edge == 0. { r.top() >= bar.bottom() + 6. } else { r.bottom() <= bar.top() - 6. },
                "covered toolbar {bar:?} at {w}×{h} with {r:?}");
            assert!(r.height() <= 617. && r.height() >= 220.);
            assert!(r.width() <= 345. && r.width() >= 300.);
            if w >= 752 {
                assert!((r.center().x - target(&d).x).abs() < 1.);
            }
            assert_eq!(d.shell.options.header, header);
        }
    }
    let close = shelf(&d).right_top() + vec2(-24., 20.);
    tap(&mut d, close);
    assert!(!d.brush_open && !d.editor.can_undo());
}

#[test]
fn tapping_bare_paper_closes_first_but_a_stylus_keeps_the_down_sample() {
    let mut d = desk();
    let paper = |d: &Desk| (1..10).map(|i| d.view.rect.center() + vec2(i as f32 * 24., 0.))
        .find(|p| d.in_canvas(*p) && d.view.hit(*p)).unwrap();
    for source in [Source::Finger, Source::Mouse] {
        open(&mut d);
        let at = paper(&d);
        let pan = d.view.pan;
        send(&mut d, source, Phase::Down, at);
        assert!(!d.brush_open && d.input.contact.is_none() && d.input.ui.is_none());
        send(&mut d, source, Phase::Move, at + vec2(22., 31.));
        send(&mut d, source, Phase::Up, at + vec2(28., 36.));
        settle(&mut d);
        assert!(!d.input.gesture.active() && !d.editor.can_undo() && !d.editor.drawing());
        assert_eq!(d.view.pan, pan);
    }
    open(&mut d);
    let at = paper(&d);
    send(&mut d, Source::Pen, Phase::Down, at);
    assert!(!d.brush_open && d.input.contact == Some((Source::Pen, 42)));
    let sample = d.input.last.unwrap();
    assert!((pos2(sample.x, sample.y) - d.view.document(at)).length() < 0.01);
    assert!(sample.pressure > 0.);
    send(&mut d, Source::Pen, Phase::Cancel, at);
    assert!(!d.editor.can_undo());
}

#[test]
fn colour_replaces_only_transient_brush_shelves() {
    let mut d = desk();
    open(&mut d);
    let swatch = d.shell.hot.unwrap().button.center();
    tap(&mut d, swatch);
    assert!(d.shell.palette && !d.brush_open);
    let brush = target(&d);
    tap(&mut d, brush);
    assert!(d.brush_open && !d.shell.palette);
    d.catalogue.pinned = true;
    settle(&mut d);
    let swatch = d.shell.hot.unwrap().button.center();
    tap(&mut d, swatch);
    assert!(d.shell.palette && d.brush_open && d.catalogue.pinned);
    assert!(!d.editor.can_undo());
}

#[test]
fn a_palette_tap_can_be_cancelled_or_pick_once_with_a_finger_in_pen_only_mode() {
    let mut d = desk();
    d.finger_paint = false;
    d.shell.options.sample_all = true;
    d.shell.options.sample_side = 1;
    let original = [12, 127, 186];
    d.color = original;
    d.editor.edit("合成纸色", |doc| {
        doc.paper = Some(mousedraw_canvas::rgba16([91, 23, 165, 255]));
        Ok(())
    }).unwrap();
    let before = d.editor.revision();
    let screen = d.context.screen_rect();
    let bar = d.shell.hot.unwrap().toolbar;
    for cancel in [true, false] {
        let color = d.shell.hot.unwrap().button.center();
        tap(&mut d, color);
        assert!(d.shell.palette);
        let button = d.context.data_mut(|m|
            m.get_temp::<Rect>(egui::Id::new("palette-pipette"))).unwrap();
        tap(&mut d, button.center());
        assert!(!d.shell.palette && d.input.palette_pick.is_some());
        let hint = d.context.data_mut(|m|
            m.get_temp::<Rect>(egui::Id::new("palette-pick-hint"))).unwrap();
        assert!(screen.contains_rect(hint) && !bar.intersects(hint));
        let paper = d.view.rect.center();
        let expected = d.sample_color(paper).unwrap();
        assert_ne!(expected, original);
        tap(&mut d, if cancel { hint.center() } else { paper });
        assert_eq!(d.color, if cancel { original } else { expected });
        assert!(d.input.palette_pick.is_none() && !d.input.picker);
        assert_eq!(d.tool_id(), 259);
        assert_eq!(d.editor.revision(), before);
        assert_eq!(d.shell.hot.unwrap().toolbar, bar);
    }
}

#[test]
fn palette_pipette_uses_the_release_even_when_hover_and_lift_share_a_frame() {
    let mut d = desk();
    d.shell.options.sample_all = true;
    d.shell.options.sample_side = 1;
    d.editor.edit("合成纸色", |doc| {
        doc.paper = Some(mousedraw_canvas::rgba16([88, 116, 143, 255]));
        Ok(())
    }).unwrap();
    let initial = [20, 222, 46];
    d.color = initial;
    let revision = d.editor.revision();
    let swatch = d.shell.hot.unwrap().button.center();
    tap(&mut d, swatch);
    let pip = d.context.data_mut(|m| m.get_temp::<Rect>(egui::Id::new("palette-pipette")))
        .unwrap().center();
    let paper = (1..10).map(|i| d.view.rect.center() - vec2(i as f32 * 36., 0.))
        .find(|p| d.in_canvas(*p) && d.view.hit(*p)).unwrap();
    let want = d.sample_color(paper).unwrap();
    assert_ne!(initial, want);
    for (release, hover, phase) in [
        (paper, paper, Phase::Cancel), (pip, paper, Phase::Up), (paper, pip, Phase::Up)
    ] {
        send(&mut d, Source::Pen, Phase::Down, pip);
        settle(&mut d);
        send(&mut d, Source::Pen, Phase::Move, paper);
        settle(&mut d);
        assert!(d.shell.palette && d.input.ui.is_some());
        assert_eq!(d.color, initial);
        send(&mut d, Source::Pen, phase, release);
        send(&mut d, Source::Pen, Phase::Hover, hover);
        settle(&mut d);
        assert_eq!(d.color, if release == paper && phase == Phase::Up { want } else { initial });
        assert!(!d.input.picker && d.input.ui.is_none());
    }
    assert_eq!(d.editor.revision(), revision);
}

#[test]
fn the_palette_tracks_the_same_strip_even_in_short_landscape_windows() {
    let mut d = desk();
    let swatch = d.shell.hot.unwrap().button.center();
    tap(&mut d, swatch);
    for edge in [0., 1.] {
        d.shell.options.header = Some([0.5, edge]);
        for (w, h) in [(1280, 800), (800, 500), (384, 740), (740, 384), (320, 450)] {
            d.size = [w * 2, h * 2];
            settle(&mut d);
            assert!(d.shell.palette);
            let r = d.context.data_mut(|m|
                m.get_temp::<Rect>(egui::Id::new("sketch-color-frame"))).unwrap();
            let bar = d.shell.hot.unwrap().toolbar;
            assert!(d.context.screen_rect().contains_rect(r) && r.height() <= 555.);
            assert!(if edge == 0. { r.top() > bar.bottom() } else { r.bottom() < bar.top() },
                "palette {r:?} covered the toolbar {bar:?} at {w}×{h}");
        }
    }
    let r = shelf_rect(cell(0., 0., 280., 196.), cell(0., 80., 262., 45.),
        pos2(24., 100.), 102., 554.);
    assert!(r.is_positive() && cell(0., 0., 280., 196.).contains_rect(r));
}
