use super::*;
use crate::{App, Event};

fn session(root: &Path) -> (App, Scheduler) {
    let mut app = App::new(root.to_owned(), true, None);
    let pool = Scheduler::new(1, 16, 64 << 20).unwrap();
    let desk = &mut app.desk;
    desk.resources.pool = Ok(pool.clone());
    desk.projects.recovering_scanned = true;
    desk.projects.current.io.embedded = true;
    desk.editor = Editor::new(Document::new(48, 32, Depth::Sixteen).unwrap());
    (app, pool)
}

fn edit(editor: &mut Editor, word: u16) {
    editor.edit("合成笔迹", |doc| {
        doc.active_mut().pixels.row_mut(0, 0, 48)[3] = [word, 5, 71, 0];
        Ok(())
    }).unwrap();
}

#[test]
fn a_second_snapshot_denial_stops_until_the_normal_foreground_deadline() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, pool) = session(root.path());
    edit(&mut app.desk.editor, 31001);
    REFUSALS.set(3);
    app.event(Event::Pause);
    assert_eq!(REFUSALS.get(), 2);
    assert!(app.service_paused_writes(Duration::ZERO).is_some());
    for age in [6, 12, 120] {
        assert!(app.service_paused_writes(Duration::from_secs(age)).is_none());
    }
    assert_eq!(REFUSALS.replace(0), 1);
    let io = &app.desk.projects.current.io;
    assert!(!io.busy() && !io.log_path.exists() && io.warning().is_some());
    let retry = io.log_retry;
    assert_eq!(retry, app.desk.now + RETRY_SECONDS);
    app.event(Event::Resume);
    app.desk.now = retry - 0.01;
    app.desk.tick_writes(&pool);
    assert!(!app.desk.projects.current.io.busy());
    app.desk.now = retry;
    app.desk.tick_writes(&pool);
    barrier(&pool);
    app.desk.tick_writes(&pool);
    let io = &app.desk.projects.current.io;
    assert!(io.warning().is_none());
    assert_eq!(mds::stamp(&io.log_path).unwrap().revision, app.desk.editor.revision());
}

#[test]
fn an_unchanged_directory_limit_is_not_a_reason_to_loop_while_paused() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, pool) = session(root.path());
    edit(&mut app.desk.editor, 9001);
    pool.set_memory_limit(7 << 20);
    app.event(Event::Pause);
    barrier(&pool);
    for age in [0, 6, 120] {
        assert!(app.service_paused_writes(Duration::from_secs(age)).is_none());
        let io = &app.desk.projects.current.io;
        assert!(!io.busy() && !io.log_path.exists() && io.warning().is_some());
    }
}

#[test]
fn a_background_journal_evicted_before_dispatch_captures_the_newest_revision_once() {
    let root = tempfile::tempdir().unwrap();
    let (mut app, pool) = session(root.path());
    let p = &mut app.desk.projects;
    let mut file = Project::blank(&p.root, &p.store);
    file.io.embedded = true;
    let path = file.io.log_path.clone();
    let mut editor = Editor::new(Document::new(48, 32, Depth::Sixteen).unwrap());
    edit(&mut editor, 9301);
    p.tabs.push(Tab::background(file, editor, 0.));
    app.desk.tick_writes(&pool);
    barrier(&pool);
    app.desk.tick_writes(&pool);
    let first = mds::stamp(&path).unwrap();
    let release = block(&pool);
    edit(app.desk.projects.tabs[0].body.editor_mut().unwrap(), 31002);
    app.desk.tick_writes(&pool);
    assert_eq!(pool.stats().queued_by_priority[Priority::Save as usize], 1);
    pool.set_memory_limit(7 << 20);
    pool.set_memory_limit(64 << 20);
    release();
    let editor = app.desk.projects.tabs[0].body.editor_mut().unwrap();
    edit(editor, 61003);
    let latest = editor.revision();
    app.event(Event::Pause);
    assert_eq!(mds::stamp(&path).unwrap(), first);
    assert!(app.service_paused_writes(Duration::ZERO).is_some());
    assert!(app.service_paused_writes(Duration::from_secs(6)).is_some());
    barrier(&pool);
    assert!(app.service_paused_writes(Duration::from_secs(7)).is_none());
    let tab = &app.desk.projects.tabs[0];
    assert!(tab.dirty() && tab.file.io.warning().is_none());
    let (doc, saved) = mds::load(&path, &Context::standalone()).unwrap();
    assert_eq!((saved.generation, saved.revision), (first.generation + 1, latest));
    assert_eq!(doc.current_plane().pixel(3, 0), [61003, 5, 71, 0]);
}
