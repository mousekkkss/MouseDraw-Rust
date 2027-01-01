//! No display or timer. Publish exact replies into the two normal slots
//! while the Android frame owner waits for a simulated surface.
use super::*;
use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

fn setup(depth: Depth) -> (crate::App, Editor, Receiver<Batch>, SyncSender<Packet>) {
    let mut app = crate::App::new(Default::default(), true, None);
    let (tx, work) = sync_channel(2);
    let (reply, rx) = sync_channel(2);
    let d = &mut app.desk;
    d.wake = Default::default();
    d.paint = Paint::with_lane(Some(Lane { tx, rx, redirect: None }));
    d.paint.sharing = true;
    d.editor = Editor::new(Document::new(160, 40, depth).unwrap());
    let worker = Editor::new(d.editor.doc().clone());
    (app, worker, work, reply)
}

// Two consecutive native packets can arrive much closer together than
// their original pen timestamps. Keep acquisition held throughout. The
// packet gate sees a deterministic 446 us, independent of host CPU speed.
fn short_history(count: usize, down_in_flight: bool) {
    let (mut app, mut raster, work, reply) = setup(Depth::Sixteen);
    let mut direct = Editor::new(raster.doc().clone());
    let now = Instant::now();
    app.intake.held = Some((now, now));
    let d = &mut app.desk;
    assert!(d.paint.start(&mut d.editor, contact(false), point(0)));
    let down = work.try_recv().unwrap();
    let submitted = d.paint.trails[0].submitted.unwrap();
    if !down_in_flight {
        assert!(reply.try_send(execute(&mut raster, &down)).is_ok());
        app.worker_ready(|| {});
    }
    assert_eq!(app.begin_pointer_batch(count), count >= 6);
    let d = &mut app.desk;
    let samples: Vec<_> = (1..=count as u64).map(point).collect();
    for &p in &samples {
        d.paint.point(&mut d.editor, p);
    }
    assert!(work.try_recv().is_err());
    assert_eq!(d.paint.trails[0].in_flight, usize::from(down_in_flight));
    d.paint.packet_complete(&mut d.editor, &mut d.timing, submitted + Duration::from_micros(446));
    if down_in_flight {
        // There is still a real prefix wake to refill this slot. Preserve
        // the small-packet throttle, including the single-move case.
        assert!(work.try_recv().is_err());
        assert!(reply.try_send(execute(&mut raster, &down)).is_ok());
        app.worker_ready(|| {});
    }
    // Otherwise no reply, next point, or display frame is guaranteed.
    let moves = work.try_recv().expect("an idle writer must receive the complete native history");
    assert_eq!((moves.id, moves.offset), (down.id, 1));
    assert_eq!(moves.points, samples);
    assert!(!moves.end && moves.up.is_none() && work.try_recv().is_err());
    assert!(reply.try_send(execute(&mut raster, &moves)).is_ok());
    app.worker_ready(|| {});
    assert!(app.frame_pending() && !app.desk.editor.can_undo());
    assert_eq!(app.desk.paint.backlog(), 0);
    same_plane(&app.desk.editor, &raster);

    let up = InkPoint::new(samples.last().unwrap().x + 3., 21., 0., 80_000);
    let d = &mut app.desk;
    d.paint.release_at(&mut d.editor, up, Instant::now());
    let end = work.try_recv().unwrap();
    assert_eq!((end.id, end.offset), (down.id, count + 1));
    assert!(end.end && end.points.is_empty() && end.up == Some(up));
    assert!(reply.try_send(execute(&mut raster, &end)).is_ok());
    app.worker_ready(|| {});
    assert!(app.frame_pending() && app.desk.editor.drawing());
    assert!(app.desk.paint.recorded.is_empty() && work.try_recv().is_err());
    app.intake.held = None;
    let d = &mut app.desk;
    d.paint.poll(&mut d.editor, &mut d.timing);
    assert_eq!((d.paint.committed, d.paint.recorded.len()), (1, 1));
    let full: Vec<_> = std::iter::once(point(0)).chain(samples).collect();
    assert_eq!(d.paint.recorded[0].2.points, full);
    assert_eq!(d.paint.recorded[0].2.up, Some(up));
    assert!(direct.begin(contact(false)));
    for p in full { direct.push(p); }
    assert!(direct.end_at(up));
    same_plane(&d.editor, &direct);
    assert!(d.editor.undo() && d.editor.doc().current_plane().is_empty() && !d.editor.can_undo());
    assert!(d.editor.redo() && !d.editor.can_redo());
    same_plane(&d.editor, &direct);
}

#[test]
fn six_moves_after_a_fast_down_do_not_wait_for_a_held_surface() {
    short_history(6, false);
}

#[test]
fn seven_moves_after_a_fast_down_do_not_wait_for_a_held_surface() {
    short_history(7, false);
}

#[test]
fn outstanding_down_preserves_the_submillisecond_gate_and_supplies_the_next_wake() {
    for count in [1, 6, 7] {
        short_history(count, true);
    }
}

#[test]
fn only_moves_deferred_together_can_bypass_the_gate_on_an_idle_writer() {
    // (depth, native records, actual moves). A missing record stands for
    // one event handled by the UI before reaching the painting tool.
    for (depth, records, actual) in [
        (Depth::Sixteen, 1, 1),
        (Depth::Sixteen, 6, 5),
        (Depth::Sixteen, 7, 6),
        (Depth::Eight, 7, 7),
    ] {
        let (mut app, mut raster, work, reply) = setup(depth);
        let held = Instant::now();
        app.intake.held = Some((held, held));
        let d = &mut app.desk;
        let mut spec = contact(false);
        spec.brush = Brush {
            size: 13., opacity: 1., stabilization: 0., ..Brush::studio_default(Tool::Brush)
        };
        assert!(d.paint.start(&mut d.editor, spec, point(0)));
        let down = work.try_recv().unwrap();
        let start = d.paint.trails[0].submitted.unwrap();
        assert!(reply.try_send(execute(&mut raster, &down)).is_ok());
        app.worker_ready(|| {});
        let d = &mut app.desk;
        assert!(d.paint.trails[0].display.predict);
        assert_eq!(d.paint.trails[0].in_flight, 0);
        // Accumulate exactly seven pending moves in every arm. Neither
        // old singles nor the native record count prove coalescing.
        for i in 1..=7 - actual {
            assert!(!d.paint.begin_native_history(1));
            d.paint.point(&mut d.editor, point(i));
            d.paint.packet_complete(&mut d.editor, &mut d.timing, start + Duration::from_micros(i * 50));
            assert!(work.try_recv().is_err());
        }
        assert_eq!(d.paint.begin_native_history(records), records >= 6);
        for i in 8 - actual..=7 { d.paint.point(&mut d.editor, point(i)); }
        assert!(work.try_recv().is_err());
        let preview = d.paint.trails[0].display.dabs.clone();
        assert!(!preview.is_empty());
        d.paint.packet_complete(&mut d.editor, &mut d.timing, start + Duration::from_micros(446));
        if depth != Depth::Sixteen || actual < 6 {
            assert!(work.try_recv().is_err());
            d.paint.packet_complete(&mut d.editor, &mut d.timing, start + Duration::from_millis(1));
        }
        let moves = work.try_recv().unwrap();
        assert_eq!(moves.points, (1..=7).map(point).collect::<Vec<_>>());
        assert_eq!(d.paint.trails[0].display.dabs, preview);
        assert!(work.try_recv().is_err());
        d.paint.cancel(&mut d.editor);
        assert!(!d.paint.busy() && !d.editor.can_undo());
    }
}

#[test]
fn coalesced_history_for_the_next_pen_waits_for_its_predecessors_pixels() {
    let (mut app, mut raster, work, reply) = setup(Depth::Sixteen);
    let held = Instant::now();
    app.intake.held = Some((held, held));
    let d = &mut app.desk;
    let mut direct = Editor::new(raster.doc().clone());
    assert!(d.paint.start(&mut d.editor, contact(false), point(0)));
    let down = work.try_recv().unwrap();
    d.paint.release_at(&mut d.editor, point(1), Instant::now());
    let end = work.try_recv().unwrap();
    assert!(end.end && end.up == Some(point(1)));
    let submitted = d.paint.trails[0].submitted.unwrap();
    assert!(d.paint.start(&mut d.editor, contact(true), point(0)));
    assert!(d.paint.begin_native_history(6));
    for i in 1..=6 { d.paint.point(&mut d.editor, point(i)); }
    d.paint.packet_complete(&mut d.editor, &mut d.timing, submitted + Duration::from_micros(446));
    assert!(work.try_recv().is_err() && d.paint.queued_contact());
    assert!(reply.try_send(execute(&mut raster, &down)).is_ok());
    assert!(reply.try_send(execute(&mut raster, &end)).is_ok());
    app.worker_ready(|| {});
    let next = work.try_recv().unwrap();
    assert_ne!(next.id, down.id);
    assert_eq!((next.offset, next.end), (0, false));
    assert_eq!(next.points, (0..=6).map(point).collect::<Vec<_>>());
    assert!(work.try_recv().is_err());
    assert_eq!(app.desk.paint.committed, 1);
    assert!(reply.try_send(execute(&mut raster, &next)).is_ok());
    app.worker_ready(|| {});
    let d = &mut app.desk;
    d.paint.release_at(&mut d.editor, point(7), Instant::now());
    let up = work.try_recv().unwrap();
    assert!(up.end && up.up == Some(point(7)) && up.points.is_empty());
    assert!(reply.try_send(execute(&mut raster, &up)).is_ok());
    app.worker_ready(|| {});
    assert_eq!(app.desk.paint.committed, 1);
    app.intake.held = None;
    let d = &mut app.desk;
    d.paint.poll(&mut d.editor, &mut d.timing);
    assert_eq!((d.paint.committed, d.paint.recorded.len()), (2, 2));
    assert!(direct.begin(contact(false)));
    direct.push(point(0));
    assert!(direct.end_at(point(1)));
    let first = Editor::new(direct.doc().clone());
    assert!(direct.begin(contact(true)));
    for i in 0..=6 { direct.push(point(i)); }
    assert!(direct.end_at(point(7)));
    same_plane(&d.editor, &direct);
    assert!(d.editor.undo());
    same_plane(&d.editor, &first);
}

#[test]
fn blocked_android_frame_consumes_only_prefixes_and_preserves_the_real_up() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        let (mut app, mut raster, work, reply) = setup(depth);
        let mut direct = Editor::new(raster.doc().clone());
        let d = &mut app.desk;
        assert!(d.paint.start(&mut d.editor, contact(false), point(0)));
        let down = work.try_recv().unwrap();
        assert!(reply.try_send(execute(&mut raster, &down)).is_ok());
        // No held frame: the single contact still coalesces until poll.
        app.worker_ready(|| panic!("ordinary wake should stay coalesced"));
        assert_eq!(app.desk.paint.backlog(), 1);
        let now = Instant::now();
        app.intake.held = Some((now, now));
        let mut armed = 0;
        app.worker_ready(|| armed += 1);
        assert_eq!(armed, 1);
        assert_eq!(app.desk.paint.backlog(), 0);
        same_plane(&app.desk.editor, &raster);

        let d = &mut app.desk;
        for i in 1..=4 { d.paint.point(&mut d.editor, point(i)); }
        d.paint.release_at(&mut d.editor, point(5), Instant::now());
        let moves = work.try_recv().unwrap();
        let end = work.try_recv().unwrap();
        assert!(!moves.end && end.end && end.up == Some(point(5)));
        let prefix = execute(&mut raster, &moves);
        let ack = prefix.ack;
        assert!(reply.try_send(prefix).is_ok());
        assert!(reply.try_send(execute(&mut raster, &end)).is_ok());
        // Both packets are waiting. Neither this nor another worker's
        // notification may end the last stroke between frame boundaries.
        for _ in 0..2 {
            app.worker_ready(|| armed += 1);
            assert!(app.frame_pending());
            let d = &app.desk;
            let t = &d.paint.trails[0];
            assert_eq!((t.ack, t.in_flight), (ack, 1));
            assert!(d.editor.drawing() && !d.editor.can_undo());
            assert!(d.paint.recorded.is_empty() && d.paint.committed == 0);
            assert!(work.try_recv().is_err());
        }
        assert_eq!(armed, 3);
        app.intake.held = None;
        let d = &mut app.desk;
        d.paint.poll(&mut d.editor, &mut d.timing);
        assert_eq!((d.paint.committed, d.paint.recorded.len()), (1, 1));
        assert_eq!(d.paint.recorded[0].2.points, (0..5).map(point).collect::<Vec<_>>());
        assert_eq!(d.paint.recorded[0].2.up, Some(point(5)));
        assert!(direct.begin(contact(false)));
        for i in 0..5 { direct.push(point(i)); }
        assert!(direct.end_at(point(5)));
        same_plane(&d.editor, &direct);
        assert!(d.editor.undo() && !d.editor.can_undo());
        assert!(d.editor.doc().current_plane().is_empty());
    }
}

#[test]
fn a_followup_during_rearm_refills_once_and_cancellation_discards_the_prefix() {
    let (mut app, mut raster, work, reply) = setup(Depth::Sixteen);
    let now = Instant::now();
    app.intake.held = Some((now, now));
    let d = &mut app.desk;
    let wakes = Arc::new(AtomicUsize::new(0));
    let count = wakes.clone();
    let signal = d.wake.clone();
    signal.bind(Arc::new(move || { count.fetch_add(1, Ordering::Relaxed); }));
    signal.begin();
    assert!(d.paint.start(&mut d.editor, contact(true), point(0)));
    for i in 1..=6 { d.paint.point(&mut d.editor, point(i)); }
    let first = work.try_recv().unwrap();
    let second = work.try_recv().unwrap();
    assert!(reply.try_send(execute(&mut raster, &first)).is_ok());
    signal.notify();
    app.worker_ready(|| {
        assert!(reply.try_send(execute(&mut raster, &second)).is_ok());
        signal.notify(); // coalesced with the previous callback
    });
    let tail = work.try_recv().unwrap();
    assert_eq!(tail.points, [point(5), point(6)]);
    assert_eq!(app.desk.paint.trails[0].ack, 5);
    assert_eq!(wakes.load(Ordering::Relaxed), 2); // bind and first packet
    assert!(reply.try_send(execute(&mut raster, &tail)).is_ok());
    signal.notify();
    signal.notify();
    app.worker_ready(|| {});
    assert_eq!(wakes.load(Ordering::Relaxed), 3);
    assert!(work.try_recv().is_err());
    let d = &mut app.desk;
    assert_eq!(d.paint.backlog(), 0);
    same_plane(&d.editor, &raster);
    d.paint.cancel(&mut d.editor);
    assert!(tail.ticket.upgrade().is_none());
    assert!(d.editor.doc().current_plane().is_empty());
    assert!(!d.paint.busy() && !d.editor.can_undo());
}
