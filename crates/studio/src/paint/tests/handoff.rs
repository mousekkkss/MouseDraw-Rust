//! Drive the real queue and refusal state transitions without timing races.
use super::*;

fn spec(size: f32) -> StrokeSpec {
    let mut brush = Brush::studio_default(Tool::Brush);
    brush.size = size;
    StrokeSpec { brush, tool: Tool::Brush, seed: 4, color: [1301, 402, 1123, 65535] }
}

fn start(total: u32, single: bool, compact: bool) -> (Paint, Editor, Receiver<Batch>) {
    let (tx, inbox) = sync_channel(2);
    let (_reply, rx) = sync_channel(2);
    let mut paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
    paint.opening_budget(Some((192, total, false)));
    paint.set_workload(true, single, compact);
    let mut ui = Editor::new(Document::new(32, 32, Depth::Sixteen).unwrap());
    assert!(paint.start(&mut ui, spec(1024.), InkPoint::new(11., 10., 0.61, 1)));
    (paint, ui, inbox)
}

fn refuse(paint: &mut Paint, ui: &mut Editor, batch: &Batch) {
    let mut active = Some((batch.id, Editor::new(ui.raster_source())));
    let p = Lane::refused(&mut active, batch.offset + batch.points.len(), None);
    paint.acknowledge(ui, &mut Timing::default(), p);
    assert!(active.is_none() && batch.ticket.strong_count() == 0);
}

#[test]
fn handoff_follows_the_constrained_front_contact_only() {
    for (total, single, compact, expected) in [
        (512, true, true, true), (1024, true, true, false),
        (512, false, true, false), (512, true, false, false),
    ] {
        let (mut paint, mut ui, inbox) = start(total, single, compact);
        let down = inbox.try_recv().unwrap();
        assert!(!down.owner_handoff);
        assert_eq!(paint.trails[0].handoff.is_some(), expected);
        for (id, sealed) in [(down.id, None), (down.id + 1, Some(false))] {
            let prefix = Packet {
                refused: false, work: None, id, ack: 1, sealed,
                pixels: ui.doc().current_plane().clone(), change: Change::None, completed: Instant::now(),
            };
            paint.acknowledge(&mut ui, &mut Timing::default(), prefix);
            assert_eq!(paint.trails[0].handoff.is_some(), expected);
        }
        paint.cancel(&mut ui);
        assert!(paint.trails.is_empty() && !ui.drawing());
        assert_eq!(down.ticket.strong_count(), 0);
    }
    let (mut paint, mut ui, _inbox) = start(512, true, true);
    paint.disconnect();
    assert!(paint.trails[0].handoff.is_none());
    paint.cancel(&mut ui);
}

#[test]
fn handoff_survives_refusal_and_expires_before_the_next_contact() {
    for fail_again in [false, true] {
        let (mut paint, mut ui, inbox) = start(512, true, true);
        let down = inbox.try_recv().unwrap();
        refuse(&mut paint, &mut ui, &down);
        assert!(paint.trails[0].retry && paint.trails[0].handoff.is_some());
        assert!(inbox.try_recv().unwrap().init.is_none()); // expire old mailbox
        // Changing policy after refusal cannot discard the existing window.
        paint.opening_budget(None);
        let up = InkPoint::new(18., 12., 0., 7000);
        paint.release_at(&mut ui, up, Instant::now());
        let mut retry = inbox.try_recv().unwrap();
        assert!(retry.retry && retry.owner_handoff && retry.end);
        assert_eq!(retry.points, down.points);
        assert_eq!(retry.up, Some(up));
        assert!(paint.start(&mut ui, spec(1024.), InkPoint::new(15., 7., 0.58, 8100)));
        assert_eq!(paint.trails.len(), 2);
        assert!(paint.trails[0].handoff.is_some() && paint.trails[1].handoff.is_none());
        if fail_again {
            refuse(&mut paint, &mut ui, &retry);
            assert!(paint.refused_contact && !ui.can_undo());
        } else {
            let (doc, spec, history) = *retry.init.take().unwrap();
            let mut worker = Editor::new(doc);
            assert!(begin(&mut worker, spec, history));
            worker.publish_raster_only();
            worker.recover_on_release();
            worker.use_owner_handoff();
            for &p in &retry.points { worker.push(p); }
            let changed = commit(&mut worker, retry.up);
            assert!(changed && !worker.stroke_refused());
            paint.acknowledge(&mut ui, &mut Timing::default(), Packet {
                refused: false, work: None, id: retry.id, ack: retry.points.len(),
                pixels: worker.doc().current_plane().clone(), change: worker.take_change(),
                sealed: Some(true), completed: Instant::now(),
            });
            assert_eq!(ui.history_cursor(), 1);
        }
        assert_eq!(paint.trails.len(), 1);
        assert!(paint.trails[0].handoff.is_none() && !paint.trails[0].retry);
        paint.cancel(&mut ui);
        assert!(!ui.drawing() && !paint.busy());
        assert_eq!(ui.history_cursor(), usize::from(!fail_again));
    }
}

#[test]
fn a_trim_during_a_dual_contact_can_protect_its_replay_without_repartitioning() {
    for (total, compact, held) in [(512, true, true), (1024, true, false), (512, false, false)] {
        let (mut p, mut ui, inbox) = start(total, false, compact);
        let down = inbox.try_recv().unwrap();
        assert!(down.parallel && !down.retry && !down.owner_handoff);
        assert!(p.trails[0].handoff.is_none());
        p.protect_active_handoff(&ui);
        p.protect_active_handoff(&ui);
        assert_eq!(p.trails[0].handoff.is_some(), held);
        assert!(p.parallel && !p.trails[0].initial_compact_serial);
        assert_eq!(p.trails[0].in_flight, 1);
        assert!(inbox.try_recv().is_err());
        refuse(&mut p, &mut ui, &down);
        assert!(inbox.try_recv().unwrap().init.is_none());
        p.protect_active_handoff(&ui);
        let up = InkPoint::new(14., 16., 0., 8000);
        p.release_at(&mut ui, up, Instant::now());
        let retry = inbox.try_recv().unwrap();
        assert!(retry.retry && retry.end && !retry.parallel);
        assert_eq!(retry.owner_handoff, held);
        assert_eq!(retry.points, down.points);
        assert_eq!(retry.up, Some(up));
        // Cancel only retracts a pen that is still down. The hardware
        // release must retain this replay and its exact handoff until ack.
        p.cancel(&mut ui);
        p.protect_active_handoff(&ui);
        assert!(ui.drawing() && !ui.can_undo() && p.trails.len() == 1);
        assert_eq!(p.trails[0].handoff.is_some(), held);
        refuse(&mut p, &mut ui, &retry);
        p.protect_active_handoff(&ui);
        assert!(p.refused_contact && !ui.drawing() && !ui.can_undo() && p.trails.is_empty());

        let (mut p, mut ui, inbox) = start(total, false, compact);
        let down = inbox.try_recv().unwrap();
        p.protect_active_handoff(&ui);
        p.cancel(&mut ui);
        assert_eq!(down.ticket.strong_count(), 0);
        assert!(!ui.drawing() && !ui.can_undo() && p.trails.is_empty());
    }
}
