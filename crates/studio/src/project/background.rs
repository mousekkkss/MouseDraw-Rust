//! Advance already authorized saves while the native surface is unavailable.
//! Only the render owner may call this. Never render, load, change tabs,
//! wait for a worker, advance a dialog or create another save request.
use crate::App;
use std::time::Duration;

const GRACE: Duration = Duration::from_secs(5);
const STALLED: Duration = Duration::from_secs(120);

/// Fast polling ends at five seconds. A large save may still be encoding,
/// appending or validating its new blocks. Only its own worker progress
/// extends the slow fallback, never unrelated jobs or a repeated UI poll.
#[derive(Default)]
pub(super) struct WriteWatch {
    previous: Duration,
    advanced: Duration,
}

impl WriteWatch {
    fn next(&mut self, elapsed: Duration, progress: bool) -> Option<Duration> {
        if elapsed < self.previous {
            // The platform restarted its monotonic pause timer.
            self.advanced = Duration::ZERO;
        }
        self.previous = elapsed;
        if progress {
            self.advanced = elapsed;
        }
        if let Some(delay) = next_check(elapsed) {
            return Some(delay);
        }
        let left = STALLED.checked_sub(elapsed.saturating_sub(self.advanced))?;
        if left.is_zero() {
            return None;
        }
        let interval = if elapsed < Duration::from_secs(15) {
            Duration::from_millis(500)
        } else {
            Duration::from_secs(2)
        };
        Some(left.min(interval))
    }
}

fn next_check(elapsed: Duration) -> Option<Duration> {
    let left = GRACE.checked_sub(elapsed)?;
    if left.is_zero() { return None; }
    let ms = match elapsed.as_millis() {
        0..=24 => 8,
        25..=100 => 20,
        101..=360 => 45,
        361..=1100 => 90,
        _ => 200,
    };
    Some(left.min(Duration::from_millis(ms)))
}

impl App {
    /// Use the elapsed wall time since this pause, never the document clock.
    /// A pause at revision N+1 can race an older journal write or a cached
    /// journal resume. Those completions must be polled to launch N+1.
    pub fn service_paused_writes(&mut self, elapsed: Duration) -> Option<Duration> {
        let desk = &mut self.desk;
        if !desk.data.is_absolute() || desk.input.contact.is_some()
            || desk.paint.busy() || desk.editor.drawing()
            || !(desk.projects.io_pending() || desk.projects.any_dirty(&desk.editor))
        {
            desk.projects.write_watch = WriteWatch::default();
            return None;
        }
        let pool = desk.resources.queue().ok()?;
        if !desk.raw.focused {
            // A Pause can arrive before the next frame's poll_resources.
            // The active-contact and paint checks above still protect ink
            // while a transient surface change runs in the foreground.
            pool.set_drawing(false);
        }
        // Leave the user-facing requests in the desk queue for the next
        // ordinary foreground dispatch. In particular do not open a picker.
        // Only the foreground owner advances a pending history cursor.
        desk.pump_writes(&pool, false);
        let projects = &mut desk.projects;
        let (mut pending, mut progress) = projects.current.io.paused_work(Some(&desk.editor), &pool);
        for tab in &mut projects.tabs {
            let (waiting, advanced) = tab.file.io.paused_work(tab.body.editor_mut().as_deref(), &pool);
            pending |= waiting;
            progress |= advanced;
        }
        if !pending {
            projects.write_watch = WriteWatch::default();
            return None;
        }
        projects.write_watch.next(elapsed, progress)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, Phase, Pointer, Source};
    use mousedraw_workset::{Context, Priority};
    use std::sync::mpsc;
    use std::time::Instant;
    mod retirement;

    fn preview(path: &std::path::Path, android: bool) -> App {
        let mut app = App::new(path.to_owned(), android, None);
        app.desk.gallery.open = false;
        app.desk.projects.recovering_scanned = true;
        app.resize(1024, 720, 1.);
        for n in 1..=3 {
            let _ = app.desk.run(Duration::from_millis(n * 16));
        }
        app
    }

    fn edit(app: &mut App, color: u16) {
        app.desk.editor.edit("合成像素", |doc| {
            let width = doc.width;
            doc.active_mut().pixels.row_mut(0, 0, width)[0] = [color, 0, 0, 65535];
            Ok(())
        }).unwrap();
    }

    fn settle(app: &mut App) {
        let start = Instant::now();
        while app.service_paused_writes(start.elapsed()).is_some() {
            std::thread::sleep(Duration::from_millis(4));
        }
        assert!(!app.desk.projects.io_pending(), "{}", app.desk.message);
    }

    #[test]
    fn an_old_save_cannot_hide_the_final_pen_contact_while_no_frames_are_drawn() {
        for android in [true, false] {
            let root = tempfile::tempdir().unwrap();
            let mut app = preview(root.path(), android);
            let pool = app.desk.resources.queue().unwrap();
            let (ready, started) = mpsc::channel();
            let (release, wait) = mpsc::channel();
            // Reserve the scheduler budget without allocating it so that
            // both old writes are verifiably pending when the OS pauses.
            let _block = pool.submit(Priority::Interactive, pool.stats().memory_limit, move |_| {
                ready.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(8)).unwrap();
                Ok(())
            }).unwrap();
            started.recv_timeout(Duration::from_secs(5)).unwrap();
            edit(&mut app, 4700);
            app.desk.save_project();
            app.desk.tick_projects();
            assert!(app.desk.projects.current.io.writing());
            let center = app.desk.view.rect.center();
            for (i, phase) in [Phase::Down, Phase::Move, Phase::Move].into_iter().enumerate() {
                app.event(Event::Pointer(Pointer {
                    id: 8, source: Source::Pen, phase,
                    x: center.x + i as f32 * 12., y: center.y,
                    pressure: 0.8, time_us: 120_000 + 6_000 * i as u64,
                    tilt_x: 0., tilt_y: 0., azimuth: 0., buttons: 1,
                }));
            }
            assert!(app.desk.input.contact.is_some());
            let frames = app.desk.frame_count;
            app.event(Event::Pause);
            assert!(app.desk.input.contact.is_none());
            assert_eq!(app.desk.paint.committed, 1);
            let expected = app.desk.editor.doc().current_plane().clone();
            assert!(app.service_paused_writes(Duration::ZERO).is_some());
            release.send(()).unwrap();
            settle(&mut app);
            assert!(!app.desk.editor.committed_unsaved());
            assert_eq!(app.desk.frame_count, frames);
            let path = app.desk.projects.current.path.as_ref().unwrap();
            let (saved, _) = mousedraw_mds::load(path, &Context::standalone()).unwrap();
            assert_eq!(expected.len(), saved.current_plane().len());
            for (key, tile) in expected.iter() {
                assert_eq!(tile.pixels(), saved.current_plane().tile(key).unwrap().pixels());
            }
            assert!(app.service_paused_writes(Duration::ZERO).is_none());
        }
    }

    #[test]
    fn a_saturated_queue_preserves_the_last_save_without_retrying_discarded_edits() {
        use mousedraw_workset::{Load, Scheduler};

        for (android, discard) in [(true, false), (false, false), (true, true)] {
            let root = tempfile::tempdir().unwrap();
            let mut app = preview(root.path(), android);
            // Isolate the queue from asynchronous initial indexing. Hold the
            // worker budget, then freeze ordinary jobs even after pen-up.
            app.desk.resources = crate::resources::Resources::new(android);
            let pool = app.desk.resources.queue().unwrap();
            let (ready, started) = mpsc::channel();
            let (release, wait) = mpsc::channel();
            let _block = pool.submit(Priority::Interactive, pool.stats().memory_limit, move |_| {
                ready.send(()).unwrap();
                wait.recv_timeout(Duration::from_secs(10)).unwrap();
                Ok(())
            }).unwrap();
            started.recv_timeout(Duration::from_secs(5)).unwrap();
            pool.set_drawing(true);
            pool.adapt(Load { thermal: 5, ..Load::default() });
            let mut idle = Vec::new();
            loop {
                match pool.submit(Priority::Idle, 1, |_| Ok(())) {
                    Ok(t) => idle.push(t),
                    Err(e) => {
                        assert!(Scheduler::queue_full(&e));
                        break;
                    }
                }
                assert!(idle.len() <= 4096);
            }
            // Both admission orders must leave room for the other reserve.
            let order = if android {
                [Priority::Save, Priority::Interactive]
            } else {
                [Priority::Interactive, Priority::Save]
            };
            let _reserved = order.map(|p| pool.submit(p, 1, |_| Ok(())).unwrap());
            assert_eq!(pool.stats().queued, idle.len() + 2);
            assert!(!pool.save_slot_available());
            for p in order {
                assert!(pool.submit(p, 1, |_| Ok(())).is_err());
            }

            edit(&mut app, 0x7979);
            let frame = app.desk.frame_count;
            // An ephemeral session with storage disabled cannot have a
            // pending journal solely because of the previous queue state.
            app.desk.tick_writes(&pool);
            assert!(app.desk.projects.current.io.busy());
            let data = std::mem::take(&mut app.desk.data);
            app.desk.tick_writes(&pool);
            assert!(!app.desk.projects.current.io.busy());
            app.desk.data = data;
            let copy = root.path().join("named.mds");
            app.desk.project_copy(false, false);
            app.desk.project_destination(Some(copy.clone()));
            app.event(Event::Pause);
            app.event(Event::Pause);
            assert!(app.desk.projects.current.io.writing());
            assert!(app.desk.projects.current.io.warning().is_none());
            assert!(app.service_paused_writes(Duration::ZERO).is_some());
            assert!(!pool.stats().drawing);
            if discard {
                app.desk.projects.current.io.confirm_discard(&app.desk.editor);
            }
            release.send(()).unwrap();
            settle(&mut app);
            let file = &app.desk.projects.current;
            assert_eq!(frame, app.desk.frame_count);
            assert_eq!(pool.stats().queued_by_priority[Priority::Idle as usize], idle.len());
            assert!(!file.io.log_path.exists());
            if discard {
                assert!(file.path.is_none());
                assert!(!copy.exists());
            } else {
                let (doc, stamp) = mousedraw_mds::load(file.path.as_ref().unwrap(), &Context::standalone()).unwrap();
                assert_eq!(doc.active_layer().pixels.pixel(0, 0), [0x7979, 0, 0, 65535]);
                assert_eq!(stamp.generation, 1);
                assert_ne!(file.path.as_ref(), Some(&copy));
                let (saved, version) = mousedraw_mds::load(&copy, &Context::standalone()).unwrap();
                assert_eq!(saved.active_layer().pixels.pixel(0, 0), [0x7979, 0, 0, 65535]);
                assert_eq!(version.generation, 1);
            }
        }
    }

    #[test]
    fn a_real_write_failure_is_never_mistaken_for_a_waiting_job() {
        let root = tempfile::tempdir().unwrap();
        let mut app = preview(root.path(), true);
        let blocker = root.path().join("not-a-directory");
        std::fs::write(&blocker, b"keep").unwrap();
        app.desk.projects.current.directory = blocker.clone();
        edit(&mut app, 0x6060);
        app.event(Event::Pause);
        settle(&mut app);
        assert!(app.desk.projects.current.io.failed.is_some());
        assert!(app.desk.projects.current.path.is_none());
        assert!(app.desk.editor.committed_unsaved());
        assert_eq!(std::fs::read(&blocker).unwrap(), b"keep");
        assert!(app.service_paused_writes(Duration::ZERO).is_none());
    }

    #[test]
    fn cancellation_does_not_restore_a_discarded_revision() {
        let root = tempfile::tempdir().unwrap();
        let mut app = preview(root.path(), true);
        edit(&mut app, 9011);
        app.desk.projects.current.io.confirm_discard(&app.desk.editor);
        app.event(Event::Pause);
        settle(&mut app);
        assert!(app.desk.projects.current.path.is_none());
        assert!(!app.desk.projects.current.io.log_path.exists());
    }

    #[test]
    fn maintenance_quiets_down_and_has_a_hard_deadline() {
        let mut age = Duration::ZERO;
        let mut checks = 0;
        while let Some(delay) = next_check(age) {
            assert!(delay > Duration::ZERO);
            age += delay;
            checks += 1;
            assert!(checks < 50);
        }
        assert_eq!(age, GRACE);
        assert!(next_check(Duration::MAX).is_none());
    }

    #[test]
    fn slow_writes_keep_the_original_fast_cadence_and_time_out_only_without_progress() {
        let mut watch = WriteWatch::default();
        let mut age = Duration::ZERO;
        while let Some(delay) = next_check(age) {
            assert_eq!(watch.next(age, false), Some(delay));
            age += delay;
        }
        let mut checks = 0;
        while let Some(delay) = watch.next(age, false) {
            assert!(delay >= Duration::from_millis(500));
            age += delay;
            checks += 1;
            assert!(checks < 80);
        }
        assert_eq!(age, STALLED);
        for secs in [4, 101, 204, 318, 437] {
            assert!(watch.next(Duration::from_secs(secs), true).is_some());
        }
        let deadline = Duration::from_secs(437) + STALLED;
        assert_eq!(watch.next(deadline - Duration::from_millis(10), false),
            Some(Duration::from_millis(10)));
        assert!(watch.next(deadline, false).is_none());
        assert!(watch.next(Duration::MAX, false).is_none());
        assert_eq!(watch.next(Duration::ZERO, false), next_check(Duration::ZERO));
        assert!(watch.next(STALLED, false).is_none());
    }

    #[test]
    fn observing_a_stalled_queue_is_not_progress_or_a_reason_to_discard_the_edit() {
        let root = tempfile::tempdir().unwrap();
        let mut app = preview(root.path(), true);
        let pool = app.desk.resources.queue().unwrap();
        let (began, started) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let task = pool.submit(Priority::Interactive, pool.stats().memory_limit, move |_| {
            began.send(()).unwrap();
            wait.recv_timeout(Duration::from_secs(10)).unwrap();
            Ok(())
        }).unwrap();
        started.recv_timeout(Duration::from_secs(5)).unwrap();
        edit(&mut app, 0x7272);
        app.event(Event::Pause);
        let frames = app.desk.frame_count;
        for age in [Duration::ZERO, GRACE, STALLED - Duration::from_millis(1)] {
            assert!(app.service_paused_writes(age).is_some());
        }
        assert!(app.service_paused_writes(STALLED).is_none());
        assert!(app.service_paused_writes(STALLED + GRACE).is_none());
        assert!(app.desk.editor.committed_unsaved() && app.desk.projects.io_pending());
        assert_eq!(app.desk.frame_count, frames);
        release.send(()).unwrap();
        task.join().unwrap();
        // Polling may restart after a real resume/pause. Timeout did not
        // cancel the authorized requests or mark their data as saved.
        settle(&mut app);
        assert!(!app.desk.editor.committed_unsaved());
        let path = app.desk.projects.current.path.as_ref().unwrap();
        let (doc, _) = mousedraw_mds::load(path, &Context::standalone()).unwrap();
        assert_eq!(doc.active_layer().pixels.pixel(0, 0)[0], 0x7272);
    }
}
