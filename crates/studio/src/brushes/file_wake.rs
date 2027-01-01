//! Synthetic files, the real brush worker and the shared completion latch.
use super::*;
use crate::wake::Wake;
use std::{sync::{Arc, Mutex}, time::Duration};

fn samples(root: &Path, count: usize) -> PathBuf {
    let folder = root.join("brushes");
    fs::create_dir_all(&folder).unwrap();
    for i in 0..count {
        let preset = raw_preset(&format!("synthetic-{i}"), Brush::default());
        fs::write(folder.join(format!("{i}.mdbrush")), encode(preset).unwrap()).unwrap();
    }
    folder
}

#[test]
fn each_publication_is_visible_at_wake_including_done_and_disconnect() {
    let dir = tempfile::tempdir().unwrap();
    let folder = samples(dir.path(), 4);
    // Deliberately overprovision this queue so a missing wake fails an
    // assertion instead of blocking the synchronous test worker.
    let (reply, rx) = mpsc::sync_channel(32);
    let rx = Mutex::new(rx);
    let (record, events) = mpsc::channel();
    let wake = Arc::new(Wake::default());
    let weak = Arc::downgrade(&wake);
    wake.bind(Arc::new(move || {
        let _ = record.send(rx.lock().unwrap().try_recv());
        // Model a host that immediately starts a new frame on every wake.
        weak.upgrade().unwrap().begin();
    }));
    let next = || events.try_recv().expect("missing brush notification");
    assert!(matches!(next(), Err(mpsc::TryRecvError::Empty))); // bind
    let (tx, jobs) = mpsc::sync_channel(8);
    let preset = raw_preset("synthetic", Brush::default());
    for job in [
        Job::Load(folder),
        Job::Load(dir.path().join("absent")),
        Job::Import(dir.path().join("absent.mdbrush")),
        Job::Export(dir.path().join("copy.mdbrush"), Box::new(preset.clone())),
        Job::Save(42, Box::new(preset)),
    ] {
        assert!(tx.try_send(job).is_ok());
    }
    drop(tx);
    worker(dir.path().to_owned(), jobs, reply, wake.as_ref().clone());
    for _ in 0..4 {
        assert!(matches!(next(), Ok(Reply::Loaded(items, false)) if items.len() == 1));
    }
    assert!(matches!(next(), Ok(Reply::Done)));
    assert!(matches!(next(), Ok(Reply::Done))); // no files
    assert!(matches!(next(), Ok(Reply::Error(_))));
    assert!(matches!(next(), Ok(Reply::Done)));
    assert!(matches!(next(), Ok(Reply::Written(_))));
    assert!(matches!(next(), Ok(Reply::Done)));
    assert!(matches!(next(), Ok(Reply::Saved(42, Ok(items))) if items.len() == 1));
    assert!(matches!(next(), Ok(Reply::Done)));
    assert!(matches!(next(), Err(mpsc::TryRecvError::Disconnected)));
    assert!(events.try_recv().is_err());
}

#[test]
fn cold_directory_and_follow_up_cross_the_real_bounded_queue_without_polling() {
    for android in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let folder = samples(dir.path(), 37);
        let mut d = Desk::new(dir.path().to_owned(), android, None);
        let original = d.catalogue.items.len();
        d.catalogue.post(Job::Load(folder));
        assert_eq!(d.catalogue.pending, 2);
        let (tx, events) = mpsc::channel();
        d.wake.bind(Arc::new(move || { let _ = tx.send(()); }));
        let mut frames = 0;
        while d.catalogue.busy() {
            // No watchdog or input frames. A timeout is a test failure.
            events.recv_timeout(Duration::from_secs(5)).expect("lost brush wake");
            d.wake.begin();
            d.receive_brushes();
            frames += 1;
            assert!(frames < 100, "unbounded rearming");
        }
        assert!(frames >= 10); // 76 replies at most eight per frame
        assert_eq!(d.catalogue.items.len(), original + 37);
        assert_eq!(d.catalogue.choices.active[0], "base-0");
    }
}

#[test]
fn coalesced_backlog_rearms_only_until_the_last_packet_or_disconnect() {
    for interrupted in [false, true] {
        let mut d = Desk::new(PathBuf::new(), false, None);
        let (reply, rx) = mpsc::sync_channel(17);
        d.catalogue.rx = rx;
        d.catalogue.pending = if interrupted { 18 } else { 17 };
        if interrupted {
            let mut draft = d.catalogue.begin_draft(Tool::Brush, &d.brushes[0]);
            draft.saving = true;
            d.catalogue.draft = Some(draft);
        }
        for _ in 0..17 {
            assert!(reply.try_send(Reply::Done).is_ok());
        }
        drop(reply);
        let (tx, events) = mpsc::channel();
        d.wake.bind(Arc::new(move || { let _ = tx.send(()); }));
        for n in [9, 1, 0] {
            events.try_recv().expect("missing budget continuation");
            d.wake.begin();
            d.receive_brushes();
            assert_eq!(d.catalogue.pending, n + usize::from(interrupted && n != 0));
        }
        if interrupted {
            assert!(!d.catalogue.draft.as_ref().unwrap().saving);
            assert!(!d.message.is_empty());
        }
        d.receive_brushes();
        assert!(events.try_recv().is_err());
    }
}

fn delay(d: &Desk, hz: u32) -> Duration {
    let ctx = egui::Context::default();
    (0..4).map(|_| {
        let input = egui::RawInput { predicted_dt: 1.0 / hz as f32, ..Default::default() };
        ctx.run(input, |ctx| d.brush_wake(ctx))
            .viewport_output[&egui::ViewportId::ROOT].repaint_delay
    }).last().unwrap()
}

#[test]
fn stalled_file_io_has_no_frame_rate_timer_and_a_lost_callback_still_recovers() {
    let mut d = Desk::new(PathBuf::new(), true, None);
    let (reply, rx) = mpsc::sync_channel(1);
    d.catalogue.rx = rx;
    d.catalogue.pending = 1;
    let rates = [60, 90, 120, 144, 240];
    let fallback = rates.map(|hz| delay(&d, hz));
    d.wake.bind(Arc::new(|| {})); // simulate a lost native notification
    d.wake.begin();
    assert!(reply.try_send(Reply::Done).is_ok());
    d.wake.notify();
    for (hz, poll) in rates.into_iter().zip(fallback) {
        let watchdog = delay(&d, hz);
        assert!(poll <= Duration::from_millis(16));
        assert!((Duration::from_millis(200)..=Duration::from_millis(250)).contains(&watchdog));
        println!("brush_wait hz={hz} fallback_us={} watchdog_us={}",
                 poll.as_micros(), watchdog.as_micros());
    }
    d.wake.begin();
    d.receive_brushes();
    assert!(!d.catalogue.busy());
    assert!(delay(&d, 120) > Duration::from_secs(1));
}
