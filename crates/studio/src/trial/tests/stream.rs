use super::*;
use std::sync::Arc;

#[test]
fn streaming_is_explicit_and_exclusive_to_generated_layers() {
    let (_temp, data) = setup();
    let root = data.join("bench");
    assert_eq!(source::owner_clock(&root, true), Some(false));
    assert_eq!(source::owner_clock(&root, false), Some(false));
    let flag = root.join("stream");
    fs::write(&flag, b"1").unwrap();
    assert_eq!(source::owner_clock(&root, true), None);
    fs::write(&flag, b"").unwrap();
    assert_eq!(source::owner_clock(&root, true), Some(true));
    assert_eq!(source::owner_clock(&root, false), None);
    fs::write(root.join("ready"), b"1").unwrap();
    assert!(Trial::open(&data, true).is_none());
}

#[test]
fn a_late_owner_gets_one_signal_for_an_entire_due_prefix() {
    let (tx, rx) = mpsc::channel();
    let wake: playback::Notify = Arc::new(move || {
        let _ = tx.send(thread::current().id());
    });
    let mut clock = playback::Stream::default();
    let now = Instant::now();
    assert!(clock.arm(now, None).is_err());
    clock.arm(now + Duration::from_secs(60), Some(&wake)).unwrap();
    clock.set(None);
    assert!(rx.try_recv().is_err());
    for _ in 0..2 {
        clock.arm(now, Some(&wake)).unwrap();
        let id = rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_ne!(id, thread::current().id());
        assert!(rx.try_recv().is_err());
    }
    let mut report = json!({});
    clock.report(&mut report);
    assert_eq!(report["stream_signals"], 2);
    assert_eq!(report["stream_samples"], 0);
}

#[test]
fn held_socket_delivery_keeps_the_ordered_path_and_never_presents_or_advances_the_trial() {
    let (_temp, data) = setup();
    let root = data.join("bench");
    fs::write(root.join("scenario"), b"layers").unwrap();
    fs::write(root.join("stream"), b"").unwrap();
    fs::write(root.join("ready"), b"1").unwrap();
    let mut app = App::new(data, true, None);
    app.resize(1280, 800, 1.);
    app.event(crate::Event::Focus(true));
    app.desk.gallery.open = false;
    for _ in 0..3 {
        let _ = app.desk.run(app.start.elapsed());
        app.publish_layout();
    }
    let frame = app.desk.frame_count;
    let submitted = app.frame_submissions();
    let mut trial = app.trial.take().unwrap();
    trial.sheet = 1;
    trial.line = 0;
    // All deadlines precede now. Select packet cuts explicitly, including
    // a wake one microsecond early and a duplicate of the same fd event.
    let origin = Instant::now() - Duration::from_millis(300);
    let at = |us| origin + Duration::from_micros(us);
    trial.step = Step::Drawing { origin, next: 0 };
    let expected = (0..=LAST).fold(0, |key, i| {
        let us = 1024 * 300_000 + i * STEP + 1_000_000;
        playback::generated_path(key, pointer(&app.desk, 0, i, us))
    });
    assert_eq!(trial.deliver_due(&mut app, origin), Ok(1));
    assert_eq!(trial.held_packet(&mut app, at(STEP - 1)), Ok(false));
    assert_eq!(trial.held_packet(&mut app, at(7 * STEP)), Ok(true));
    assert_eq!(trial.held_packet(&mut app, at(7 * STEP)), Ok(false));
    assert_eq!(trial.counts.samples, 8);
    let (tx, rx) = mpsc::channel();
    let notify: playback::Notify = Arc::new(move || { let _ = tx.send(()); });
    app.trial = Some(trial);
    // Even a late packet cannot enter an ordinary, non-held frame.
    app.worker_ready(|| {});
    assert_eq!(app.trial.as_ref().unwrap().counts.samples, 8);
    app.intake.held = Some((origin, origin));
    app.trial.as_mut().unwrap().arm_stream(Some(&notify)).unwrap();
    rx.recv_timeout(Duration::from_secs(5)).unwrap();
    for _ in 0..2 {
        app.worker_ready(|| {});
    }
    let t = app.trial.as_ref().unwrap();
    assert_eq!(t.counts.samples, LAST + 1);
    assert_eq!(t.counts.generated_paths, [expected]);
    assert!(matches!(t.step, Step::Settle(lift) if lift == at(LAST * STEP)));
    assert_eq!(t.counts.commits, 0);
    assert_eq!(app.desk.frame_count, frame);
    assert_eq!(app.frame_submissions(), submitted);
    assert!(app.frame_pending());
    assert!(rx.try_recv().is_err());
    app.cancel_intake();
    app.stop_trial("interrupted");
    let report: Value = serde_json::from_slice(&fs::read(root.join("result.json")).unwrap()).unwrap();
    assert_eq!(report["playback_clock"], "synthetic_monotonic_owner_wake_us");
    assert_eq!(report["stream_signals"], 1);
    assert_eq!(report["stream_wakes"], 2);
    assert_eq!(report["stream_samples"], LAST);
    assert_eq!(report["stream_by_phase"], json!([[2,40],[0,0],[0,0],[0,0]]));
}
