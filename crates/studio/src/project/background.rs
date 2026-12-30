//! Advance already authorized saves while the native surface is unavailable.
//! Only the render owner may call this. Never render, load, change tabs,
//! wait for a worker, advance a dialog or create another save request.
use crate::App;
use std::time::Duration;

const GRACE: Duration = Duration::from_secs(5);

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
            return None;
        }
        let pool = desk.resources.queue().ok()?;
        // Leave the user-facing requests in the desk queue for the next
        // ordinary foreground dispatch. In particular do not open a picker.
        desk.tick_writes(&pool);
        if !desk.projects.io_pending() { return None; }
        next_check(elapsed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Event, Phase, Pointer, Source};
    use mousedraw_workset::{Context, Priority};
    use std::sync::mpsc;
    use std::time::Instant;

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
    fn cancellation_does_not_restore_a_discarded_revision() {
        let root = tempfile::tempdir().unwrap();
        let mut app = preview(root.path(), true);
        edit(&mut app, 9011);
        app.desk.projects.current.io.discard = true;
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
}
