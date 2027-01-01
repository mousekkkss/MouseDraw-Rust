//! Exercise the platform picker round trip, not just the internal writer.
//! Neither the private Android destination nor a Windows Save As path is
//! a safe destination for an earlier, still visible history revision.
use super::*;
use crate::Request;

fn open_picker(app: &mut App, change_path: bool) {
    app.desk.project_copy(false, change_path);
    assert!(app.take_requests().iter().any(|r| matches!(r, Request::SaveAs { .. })));
}

fn pick(app: &mut App, path: &Path, change_path: bool) {
    open_picker(app, change_path);
    app.event(Event::SavePath(Some(path.to_owned())));
}

fn pause_writes(app: &mut App) -> PathBuf {
    let frames = app.desk.frame_count;
    let start = Instant::now();
    while app.service_paused_writes(start.elapsed()).is_some() {
        assert!(start.elapsed() < Duration::from_secs(12), "paused on a picker request");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(app.desk.frame_count, frames);
    assert_eq!(app.desk.editor.revision(), 2);
    assert!(!app.desk.editor.unsaved());
    assert!(!app.take_requests().iter().any(|r| matches!(r, Request::Share(_))));
    let path = app.desk.projects.current.path.clone().unwrap();
    verify(&path, 2);
    path
}

fn idle(d: &mut Desk) {
    let start = Instant::now();
    loop {
        d.poll_resources();
        d.tick_projects();
        if !d.resources.cold.busy() && !d.projects.current.io.busy() { break; }
        assert!(start.elapsed() < Duration::from_secs(12), "{}", d.message);
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn android_destination_returned_either_side_of_pause_is_shared_only_after_undo() {
    for late in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let mut app = fixture(root.path(), true, true);
        let copy = root.path().join("private-copy.mds");
        undo(&mut app.desk);
        open_picker(&mut app, false);
        if late { app.event(Event::Pause); }
        app.event(Event::SavePath(Some(copy.clone())));
        if !late {
            app.desk.tick_projects();
            app.event(Event::Pause);
        }
        let visible = pause_writes(&mut app);
        assert!(!copy.exists());
        app.event(Event::Resume);
        settle(&mut app.desk, 1);
        verify(&copy, 1);
        verify(&visible, 2);
        assert_eq!(app.take_requests().into_iter().filter(
            |r| matches!(r, Request::Share(p) if p == &copy)
        ).count(), 1);
    }
}

#[test]
fn windows_pause_cannot_redirect_the_visible_checkpoint_or_consume_a_following_copy() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture(root.path(), false, false);
    app.desk.redo();
    app.desk.save_project();
    settle(&mut app.desk, 3);
    let original = app.desk.projects.current.path.clone().unwrap();
    app.desk.undo();
    undo(&mut app.desk);
    let named = root.path().join("selected.mds");
    let copy = root.path().join("another.mds");
    pick(&mut app, &named, true);
    pick(&mut app, &copy, false);
    app.desk.save_project();
    app.event(Event::Pause);
    assert_eq!(pause_writes(&mut app), original);
    assert!(!named.exists() && !copy.exists());
    app.event(Event::Resume);
    settle(&mut app.desk, 1);
    assert_eq!(app.desk.projects.current.path.as_ref(), Some(&named));
    verify(&original, 2);
    verify(&named, 1);
    verify(&copy, 1);
    assert!(!app.desk.editor.unsaved());
}

#[test]
fn a_cancelled_picker_or_no_resume_never_exports_the_old_revision() {
    for cancelled in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let mut app = fixture(root.path(), true, false);
        let copy = root.path().join("cancelled.mds");
        undo(&mut app.desk);
        open_picker(&mut app, false);
        app.event(Event::SavePath((!cancelled).then(|| copy.clone())));
        app.event(Event::Pause);
        let visible = pause_writes(&mut app);
        if cancelled {
            app.event(Event::Resume);
            settle(&mut app.desk, 1);
        }
        drop(app);
        verify(&visible, 2);
        assert!(!copy.exists());
    }
}

#[test]
fn rejecting_a_selected_directory_after_resume_keeps_the_last_checkpoint() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture(root.path(), true, false);
    let blocked = root.path().join("not-a-directory");
    fs::write(&blocked, b"keep").unwrap();
    let copy = blocked.join("copy.mds");
    undo(&mut app.desk);
    pick(&mut app, &copy, false);
    app.event(Event::Pause);
    let visible = pause_writes(&mut app);
    assert!(app.desk.projects.current.io.failed.is_none());
    app.event(Event::Resume);
    idle(&mut app.desk);
    assert_eq!(app.desk.editor.revision(), 1);
    assert!(app.desk.projects.current.io.failed.is_some());
    assert!(app.desk.editor.committed_unsaved());
    assert_eq!(fs::read(&blocked).unwrap(), b"keep");
    assert!(!copy.exists());
    verify(&visible, 2);
}

#[test]
fn a_refused_read_rejects_only_the_following_destination_then_allows_a_fresh_choice() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture(root.path(), false, true);
    let prior = root.path().join("before.mds");
    let after = root.path().join("after.mds");
    pick(&mut app, &prior, false);
    let target = app.desk.editor.waiting_for(false).unwrap();
    undo(&mut app.desk);
    pick(&mut app, &after, false);
    app.desk.tick_projects();
    app.event(Event::MemoryBudget { total_mib: 512, available_mib: 0, low: true });
    idle(&mut app.desk);
    assert_eq!(app.desk.editor.waiting_for(false), Some(target));
    assert_eq!(app.desk.editor.revision(), 2);
    verify(&prior, 2);
    assert!(!after.exists());
    let io = &app.desk.projects.current.io;
    assert!(io.failed.is_some() || ["另存", "副本", "重新选择"].iter()
        .any(|s| app.desk.message.contains(*s)), "{}", app.desk.message);
    app.event(Event::MemoryBudget { total_mib: 512, available_mib: 256, low: true });
    undo(&mut app.desk);
    pick(&mut app, &after, false);
    settle(&mut app.desk, 1);
    verify(&after, 1);
    verify(&prior, 2);
}

#[test]
fn intentionally_reversing_the_key_allows_a_copy_of_the_visible_cursor() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture(root.path(), false, true);
    let copy = root.path().join("reversed.mds");
    undo(&mut app.desk);
    pick(&mut app, &copy, false);
    app.desk.tick_projects();
    app.desk.redo();
    settle(&mut app.desk, 2);
    verify(&copy, 2);
}
