//! A command following Undo can enter the same dispatch as the key.
//! Do not poll history until the save owner has seen that command. A fast
//! disk may have finished already, but only the owner can move the cursor.
use super::*;
use crate::{App, Event};
use mousedraw_canvas::{Tile, Tiles, tiles::{EDGE, PIXELS}};
use mousedraw_workset::Spool;

mod boundaries;
mod picker;

fn color(revision: u16) -> [u16; 4] {
    [211 + revision, 53681, 37, if revision == 1 { 0 } else { 4873 }]
}

fn fixture(root: &Path, android: bool, wide: bool) -> App {
    let mut app = App::new(root.to_owned(), android, None);
    let d = &mut app.desk;
    d.gallery.open = false;
    d.raw.focused = true;
    d.projects.recovering_scanned = true;
    d.resources.pool = Ok(Scheduler::new(1, 16, 256 << 20).unwrap());
    d.event(Event::MemoryBudget { total_mib: 512, available_mib: 256, low: true });
    d.editor = Editor::new(Document::new(32 * EDGE, 24 * EDGE, Depth::Sixteen).unwrap());
    d.poll_resources();
    let path = d.resources.limits.root(root).unwrap();
    let disk = Spool::new(&path, 128 << 20).unwrap();
    for i in 1..=3 {
        // Two small cold destinations and one hot step. A shared uniform
        // tile can exercise the 96 MiB spill gate without a large fixture.
        let page = Arc::new(Tile::from_pixels(vec![color(i); PIXELS]).unwrap());
        let mut plane = Tiles::default();
        let count = if i == 3 && wide { 768u32 } else { 1 };
        let dirty = (0..count).map(|n| [n % 32, n / 32]).collect::<std::collections::BTreeSet<_>>();
        for &key in &dirty { plane.set(key, Some(page.clone())); }
        d.editor.edit_plane("paint", plane, dirty).unwrap();
        if i < 3 {
            let (id, snapshot) = d.editor.cold_snapshot(0).unwrap();
            let archive = disk.freeze_snapshot(snapshot, None, 128 << 20, &Context::standalone()).unwrap();
            d.resources.cold.accept(&mut d.editor, id, archive);
        }
    }
    d.resources.spool = Some((path, disk));
    d.undo();
    assert_eq!(d.editor.revision(), 2);
    assert!(d.editor.waiting_for(false).is_some() && !d.resources.cold.busy());
    app
}

fn undo(d: &mut Desk) {
    d.undo();
    assert!(d.resources.cold.busy());
    assert_eq!(d.editor.revision(), 2);
}

fn settle(d: &mut Desk, revision: u64) {
    let start = Instant::now();
    // Keep the document clock frozen: no later autosave can repair an
    // explicit request which took the wrong snapshot or disappeared.
    loop {
        d.poll_resources();
        d.tick_projects();
        if !d.resources.cold.busy() && !d.projects.current.io.busy() { break; }
        assert!(start.elapsed() < Duration::from_secs(12), "{}", d.message);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(d.editor.revision(), revision, "{}", d.message);
    assert!(d.projects.current.io.failed.is_none(), "{}", d.message);
}

fn verify(path: &Path, revision: u64) {
    let (saved, stamp) = mds::load(path, &Context::standalone()).unwrap();
    assert_eq!(stamp.revision, revision);
    assert_eq!(saved.current_plane().len(), 1);
    let p = saved.current_plane().tile([0, 0]).unwrap();
    assert!(p.pixels().iter().all(|&v| v == color(revision as u16)));
}

#[test]
fn copy_after_a_wide_undo_reopens_at_the_requested_cursor() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture(root.path(), true, true);
    let d = &mut app.desk;
    let copy = root.path().join("copy.mds");
    undo(d);
    d.project_copy(false, false);
    d.project_destination(Some(copy.clone()));
    d.tick_projects();
    assert!(d.projects.current.io.writing());
    settle(d, 1);
    verify(&copy, 1);
    assert!(d.projects.current.path.is_none() && d.editor.committed_unsaved());
}

#[test]
fn explicit_save_after_a_cold_read_reopens_at_the_requested_cursor() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture(root.path(), false, false);
    let d = &mut app.desk;
    undo(d);
    d.save_project();
    d.tick_projects();
    settle(d, 1);
    verify(d.projects.current.path.as_ref().unwrap(), 1);
    assert!(!d.editor.unsaved());
}

#[test]
fn an_unpolled_older_save_cannot_consume_the_request_after_undo() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture(root.path(), false, true);
    let d = &mut app.desk;
    d.save_project();
    d.tick_projects();
    barrier(&d.resources.queue().unwrap());
    let previous = d.projects.current.io.active.as_ref().unwrap();
    assert!(previous.task.is_finished() && previous.revision == 2);
    undo(d);
    d.save_project();
    d.tick_projects();
    settle(d, 1);
    verify(d.projects.current.path.as_ref().unwrap(), 1);
    assert!(!d.editor.unsaved());
}

#[test]
fn reversing_a_pending_undo_unblocks_the_save_at_the_unchanged_cursor() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture(root.path(), false, true);
    let d = &mut app.desk;
    undo(d);
    d.save_project();
    d.tick_projects();
    d.redo();
    settle(d, 2);
    verify(d.projects.current.path.as_ref().unwrap(), 2);
    assert!(!d.editor.unsaved());
}

#[test]
fn pause_saves_the_visible_revision_without_waiting_for_a_history_poll() {
    let root = tempfile::tempdir().unwrap();
    let mut app = fixture(root.path(), true, true);
    undo(&mut app.desk);
    let frames = app.desk.frame_count;
    app.event(Event::Pause);
    let start = Instant::now();
    while app.service_paused_writes(start.elapsed()).is_some() {
        assert!(start.elapsed() < Duration::from_secs(12));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(app.desk.frame_count, frames);
    assert!(app.desk.resources.cold.busy() && !app.desk.editor.unsaved());
    verify(app.desk.projects.current.path.as_ref().unwrap(), 2);
    app.event(Event::Resume);
    settle(&mut app.desk, 1);
    assert!(app.desk.editor.committed_unsaved());
}
