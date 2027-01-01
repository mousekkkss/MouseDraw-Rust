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
