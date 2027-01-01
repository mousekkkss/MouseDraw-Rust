//! A pause can be the last event delivered before the host destroys
//! the application. Only the pause age advances after that event.
use super::*;
use crate::{App, Event};

const OLD: [u16; 4] = [913, 2, 0, 65535];
const NEW: [u16; 4] = [51077, 13, 62918, 0];

fn edit(app: &mut App, pixel: [u16; 4]) {
    app.desk.editor.edit("合成笔迹", |doc| {
        doc.active_mut().pixels.row_mut(0, 0, 48)[2] = pixel;
        Ok(())
    }).unwrap();
}

fn session(root: &Path, embedded: bool) -> (App, Scheduler) {
    let mut app = App::new(root.to_owned(), embedded, None);
    let pool = Scheduler::new(1, 16, 64 << 20).unwrap();
    let desk = &mut app.desk;
    desk.resources.pool = Ok(pool.clone());
    desk.projects.recovering_scanned = true;
    desk.projects.current.io.embedded = embedded;
    desk.editor = Editor::new(Document::new(48, 32, Depth::Sixteen).unwrap());
    // The ordinary project's main destination really is unwritable.
    // The child has no library save by design.
    let blocked = root.join("not-a-folder");
    fs::write(&blocked, b"keep").unwrap();
    desk.projects.current.directory = blocked;
    (app, pool)
}

fn recover_after_refusal(embedded: bool, limited: bool) {
    let root = tempfile::tempdir().unwrap();
    let (mut app, pool) = session(root.path(), embedded);
    let path = app.desk.projects.current.io.log_path.clone();
    edit(&mut app, OLD);
    app.desk.tick_writes(&pool);
    barrier(&pool);
    app.desk.tick_writes(&pool);
    let first = mds::stamp(&path).unwrap();
    edit(&mut app, NEW);
    let revision = app.desk.editor.revision();
    assert_ne!(first.revision, revision);
    if limited {
        pool.set_memory_limit(7 << 20);
    } else {
        REFUSALS.set(1);
    }
    app.desk.tick_writes(&pool);
    barrier(&pool);
    app.desk.tick_writes(&pool);
    assert_eq!(REFUSALS.get(), 0);
    let io = &app.desk.projects.current.io;
    assert!(io.log_warning.is_some() && io.log_retry > app.desk.now);
    assert_eq!(mds::stamp(&path).unwrap(), first);
    pool.set_memory_limit(64 << 20);
    let frames = app.desk.frame_count;
    let now = app.desk.now;
    app.event(Event::Pause);
    let mut age = Duration::ZERO;
    let mut done = false;
    for _ in 0..12 {
        barrier(&pool);
        let Some(wait) = app.service_paused_writes(age) else {
            done = true;
            break;
        };
        assert!(!wait.is_zero());
        age += wait.max(Duration::from_secs(6));
    }
    assert!(done, "paused writer did not settle");
    assert_eq!((app.desk.now, app.desk.frame_count), (now, frames));
    assert!(app.desk.editor.committed_unsaved());
    let file = &app.desk.projects.current;
    assert!(file.path.is_none());
    assert_eq!(file.io.failed.is_some(), !embedded);
    assert_eq!(fs::read(&file.directory).unwrap(), b"keep");
    drop((app, pool));
    let ctx = Context::standalone();
    let (saved, stamp) = mds::load_for_editing(&path, 16 << 20, &ctx).unwrap();
    assert_eq!((stamp.generation, stamp.revision), (2, revision));
    assert_eq!(saved.current_plane().pixel(2, 0), NEW);
    let old = mds::load_version_with_limit(&path, 1, 16 << 20, &ctx).unwrap();
    assert_eq!(old.current_plane().pixel(2, 0), OLD);
}

#[test]
fn embedded_draft_survives_one_refused_snapshot_before_pause() {
    recover_after_refusal(true, false);
}

#[test]
fn recovering_the_memory_allowance_before_pause_keeps_the_latest_child() {
    recover_after_refusal(true, true);
}

#[test]
fn failed_library_flush_can_still_recover_the_last_local_edit() {
    recover_after_refusal(false, false);
}

#[test]
fn an_unwritable_journal_does_not_start_a_background_retry_loop() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, pool) = session(root.path(), true);
    let file = &mut app.desk.projects.current;
    file.io.log_path = file.directory.join("journal.mds");
    edit(&mut app, NEW);
    app.event(Event::Pause);
    barrier(&pool);
    for seconds in [0, 6, 120] {
        assert!(app.service_paused_writes(Duration::from_secs(seconds)).is_none());
        let io = &app.desk.projects.current.io;
        assert!(io.log_warning.is_some() && !io.busy());
        assert!(app.desk.editor.unsaved());
    }
    assert_eq!(fs::read(root.path().join("not-a-folder")).unwrap(), b"keep");
}
