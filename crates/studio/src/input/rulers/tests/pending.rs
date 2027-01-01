//! At 6.25% scale even a single logical point of undecided motion spans
//! many document pixels. Only the input and raster paths run in these tests.
use super::*;
use crate::Event;

fn short_contact(ruled: bool) -> Desk {
    let mut d = desk();
    d.editor = Editor::new(Document::new(8192, 8192, Depth::Sixteen).unwrap());
    d.view = crate::View::new([8192, 8192]);
    d.view.layout(egui::Rect::from_min_size(pos2(0., 0.), vec2(640., 432.)));
    d.view.zoom = 1. / 16.;
    d.view.fitted = false;
    d.brush_mut().stabilization = 0.;
    d.brush_mut().adaptive_stabilization = false;
    d.paint.sharing = true;
    if ruled {
        assert!(d.tracing.set_guide(Guide::Line(Line {
            start: [1200., 1024.], end: [7000., 1024.],
        })));
    }
    for (phase, x, dy, time) in [
        (Phase::Down, 4096., 0., 1000),
        (Phase::Move, 4108., 4., 5000),
        (Phase::Move, 4116., 6., 9000),
    ] {
        send(&mut d, Source::Pen, phase, x, 4096. + if ruled { dy } else { 0. }, time);
    }
    assert!(d.input.contact.is_some());
    if ruled {
        let trace = d.input.trace.as_ref().unwrap();
        assert!(trace.paused() && trace.mode().is_none());
    }
    d
}

fn interrupted(how: &str) {
    // Independent oracle: feed the projected coordinates directly, retaining
    // the same three physical samples and no invented pen-up packet.
    let mut reference = short_contact(false);
    reference.finish_ink();
    let expected = reference.editor.doc().current_plane().clone();
    assert!(expected.pixel(4114, 4096)[3] > 0);
    let mut d = short_contact(true);
    match how {
        "focus" => d.event(Event::Focus(false)),
        "pause" => d.event(Event::Pause),
        "interrupt" => d.event(Event::Interrupted),
        "flush" => d.finish_ink(),
        "missing" => {
            send(&mut d, Source::Pen, Phase::Up, f32::NAN, 0., 11000);
            assert!(d.input.trace.is_none() && d.input.contact.is_none());
            d.finish_ink();
        }
        _ => unreachable!(),
    }
    assert!(d.input.trace.is_none() && d.input.contact.is_none());
    assert!(!d.paint.busy() && !d.editor.drawing());
    assert_eq!(d.paint.committed, 1);
    assert_eq!(d.paint.recorded.len(), 1);
    let log = &d.paint.recorded[0].2;
    assert_eq!(log.points, reference.paint.recorded[0].2.points, "{how}");
    assert!(log.up.is_none());
    for redo in [false, true] {
        if redo {
            assert!(d.editor.undo() && !d.editor.can_undo());
            assert!(d.editor.doc().current_plane().is_empty());
            assert!(d.editor.redo() && !d.editor.can_redo());
        }
        let actual = d.editor.doc().current_plane();
        assert_eq!(actual.len(), expected.len());
        for (key, tile) in expected.iter() {
            assert!(actual.tile(key).unwrap().pixels() == tile.pixels(), "{how} {key:?}");
        }
    }
}

#[test]
fn focus_loss_keeps_pending_ruler_samples() { interrupted("focus"); }

#[test]
fn pause_keeps_pending_ruler_samples() { interrupted("pause"); }

#[test]
fn native_interruption_keeps_pending_ruler_samples() { interrupted("interrupt"); }

#[test]
fn forced_flush_keeps_pending_ruler_samples() { interrupted("flush"); }

#[test]
fn missing_up_position_keeps_pending_ruler_samples() { interrupted("missing"); }

#[test]
fn real_lift_is_unique_and_cancel_still_rejects_every_pending_sample() {
    for phase in [Phase::Up, Phase::Cancel] {
        let mut d = short_contact(true);
        send(&mut d, Source::Pen, phase, 4118., 4100., 9800);
        d.finish_ink();
        assert!(d.input.trace.is_none() && d.input.contact.is_none() && !d.paint.busy());
        if phase == Phase::Cancel {
            assert!(!d.editor.can_undo() && d.editor.doc().current_plane().is_empty());
            assert_eq!(d.paint.committed, 0);
            assert!(d.paint.recorded.is_empty());
        } else {
            assert_eq!(d.paint.recorded.len(), 1);
            let log = &d.paint.recorded[0].2;
            assert_eq!(log.points.len(), 3);
            let up = log.up.unwrap();
            assert_eq!((up.x, up.y, up.time_us), (4118., 4096., 9800));
        }
    }
}
