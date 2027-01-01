//! Exercise the RenderLoop contract: a positive delay keeps the native
//! writer owner alive, while no delay permits destroy() during retirement.
//! Advance the pause age directly. No GPU, actual five-second sleep or
//! artificial memory allocation is needed.
use super::*;

const OLD: u16 = 0x3434;
const FINAL: u16 = 0x7979;

fn block(app: &App) -> impl FnOnce() + use<> {
    let pool = app.desk.resources.queue().unwrap();
    let (began, started) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let task = pool.submit(Priority::Interactive, pool.stats().memory_limit, move |_| {
        began.send(()).unwrap();
        wait.recv_timeout(Duration::from_secs(15)).unwrap();
        Ok(())
    }).unwrap();
    started.recv_timeout(Duration::from_secs(5)).unwrap();
    move || {
        release.send(()).unwrap();
        task.join().unwrap();
        drop(pool);
    }
}

fn two_edits(app: &mut App) -> u64 {
    edit(app, OLD);
    app.desk.save_project();
    app.desk.tick_projects();
    assert!(app.desk.projects.io_pending());
    let old = app.desk.editor.revision();
    edit(app, FINAL);
    app.event(Event::Pause);
    let latest = app.desk.editor.revision();
    assert_ne!(old, latest);
    assert!(app.desk.projects.io_pending());
    latest
}

fn settle_late(app: &mut App, age: Duration) {
    let frames = app.desk.frame_count;
    let start = Instant::now();
    while let Some(delay) = app.service_paused_writes(age + start.elapsed()) {
        assert!(!delay.is_zero());
        assert!(start.elapsed() < Duration::from_secs(10), "write service did not settle");
        std::thread::sleep(Duration::from_millis(4));
    }
    assert_eq!(frames, app.desk.frame_count);
    assert!(!app.desk.projects.io_pending(), "pending writers lost their continuation");
}

fn assert_latest(path: &std::path::Path, revision: u64) {
    let (doc, stamp) = mousedraw_mds::load(path, &Context::standalone())
        .expect("destroy allowed before a recovery point was durable");
    assert_eq!(stamp.revision, revision);
    assert_eq!(doc.active_layer().pixels.pixel(0, 0), [FINAL, 0, 0, 65535]);
}

#[test]
fn delayed_pause_can_schedule_the_final_generation_without_drawing_another_frame() {
    let root = tempfile::tempdir().unwrap();
    let mut app = preview(root.path(), true);
    let release = block(&app);
    let latest = two_edits(&mut app);
    let frames = app.desk.frame_count;
    let next = app.service_paused_writes(Duration::from_secs(5));
    release();
    assert!(next.is_some(), "five seconds is not proof that the queue drained");
    settle_late(&mut app, Duration::from_secs(6));
    assert_eq!(frames, app.desk.frame_count);
    assert!(!app.desk.editor.unsaved());
    let path = app.desk.projects.current.path.clone().unwrap();
    drop(app);
    assert_latest(&path, latest);
    let before = mousedraw_mds::load_version(&path, 1, &Context::standalone()).unwrap();
    assert_eq!(before.active_layer().pixels.pixel(0, 0), [OLD, 0, 0, 65535]);
}

fn retire_with_recovery(embedded: bool) {
    let root = tempfile::tempdir().unwrap();
    let mut app = preview(root.path(), true);
    let blocked = root.path().join("not-a-library");
    std::fs::write(&blocked, b"keep").unwrap();
    app.desk.projects.current.directory = blocked.clone();
    app.desk.projects.current.io.embedded = embedded;
    let recovery = app.desk.projects.current.io.log_path.clone();
    let release = block(&app);
    let latest = two_edits(&mut app);
    let age = Duration::from_secs(6);
    if app.service_paused_writes(age).is_none() {
        // Equivalent to serviceWrites() calling destroy() on its owner
        // thread while both snapshots are still waiting for admission.
        drop(app);
        release();
    } else {
        release();
        settle_late(&mut app, age);
        assert!(app.desk.editor.committed_unsaved());
        assert!(app.desk.projects.current.path.is_none());
        assert_eq!(app.desk.projects.current.io.failed.is_some(), !embedded);
        drop(app);
    }
    assert_eq!(std::fs::read(blocked).unwrap(), b"keep");
    assert_latest(&recovery, latest);
}

#[test]
fn retirement_keeps_the_newest_embedded_draft_when_the_journal_is_the_only_writer() {
    retire_with_recovery(true);
}

#[test]
fn retirement_waits_for_recovery_even_after_a_hard_library_failure() {
    retire_with_recovery(false);
}

#[test]
fn two_real_destination_failures_do_not_keep_the_owner_alive_forever() {
    let root = tempfile::tempdir().unwrap();
    let mut app = preview(root.path(), true);
    let blocked = root.path().join("not-a-directory");
    std::fs::write(&blocked, b"keep").unwrap();
    app.desk.projects.current.directory = blocked.clone();
    app.desk.projects.current.io.log_path = blocked.join("test.mds");
    edit(&mut app, FINAL);
    app.event(Event::Pause);
    settle(&mut app);
    let io = &app.desk.projects.current.io;
    assert!(io.failed.is_some() && !io.busy());
    assert!(app.desk.editor.unsaved());
    assert!(app.service_paused_writes(Duration::from_secs(6)).is_none());
    assert_eq!(std::fs::read(blocked).unwrap(), b"keep");
}
