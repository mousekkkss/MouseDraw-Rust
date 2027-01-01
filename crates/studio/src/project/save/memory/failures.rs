//! Cross-version tests for automatic library saves after an independent
//! copy failed or a worker refused the pre-commit directory budget.
use super::*;

const FINAL: [u16; 4] = [60601, 947, 65113, 65535];

fn settle(desk: &mut Desk, pool: &Scheduler) {
    // prepare() installs a one-worker scheduler. Each barrier follows
    // every save submitted on the preceding pass, without advancing time.
    for _ in 0..6 {
        desk.tick_writes(pool);
        if !desk.projects.current.io.busy() {
            return;
        }
        barrier(pool);
    }
    panic!("pending work did not settle: {}", desk.message);
}

fn existing(root: &Path) -> (Desk, Scheduler, PathBuf, mds::Stamp) {
    let (mut desk, pool) = prepare(root);
    desk.projects.current.io.request(Destination::Library);
    settle(&mut desk, &pool);
    assert!(!desk.editor.unsaved());
    let file = &desk.projects.current;
    let path = file.path.clone().unwrap();
    let stamp = file.base.clone().unwrap();
    assert_eq!(stamp.generation, 1);
    (desk, pool, path, stamp)
}

fn next_edit(desk: &mut Desk) {
    desk.editor.edit("下一笔", |doc| {
        doc.active_mut().pixels.row_mut(0, 0, 48)[2] = FINAL;
        Ok(())
    }).unwrap();
}

fn assert_resumed(desk: &mut Desk, pool: &Scheduler, path: &Path) -> Document {
    // No explicit save, tab change, gallery return or pause flush here.
    settle(desk, pool);
    desk.now += FORCE_AFTER + RETRY_SECONDS + 1.;
    settle(desk, pool);
    let (saved, stamp) = mds::load(path, &Context::standalone()).unwrap();
    assert_eq!(stamp.generation, 2, "automatic saving stayed disabled: {}", desk.message);
    assert_eq!(stamp.revision, desk.editor.revision());
    assert_eq!(saved.current_plane().pixel(2, 0), FINAL);
    assert_eq!(desk.projects.current.path.as_deref(), Some(path));
    assert!(!desk.editor.unsaved());
    assert!(!desk.projects.current.io.log_path.exists());
    saved
}

fn independent_copy(kind: SaveKind, refuse_snapshot: bool) {
    let root = tempfile::tempdir().unwrap();
    let (mut desk, pool, original, before) = existing(root.path());
    let copy = root.path().join("copy.mds");
    if refuse_snapshot {
        REFUSALS.set(1);
    } else {
        fs::write(&copy, b"existing file").unwrap();
    }
    desk.projects.current.io.request(Destination::Named(copy.clone(), kind));
    settle(&mut desk, &pool);
    assert_eq!(REFUSALS.get(), 0);
    assert!(desk.projects.current.io.warning().is_some() || !desk.message.is_empty());
    assert_eq!(mds::stamp(&original).unwrap(), before);
    if !refuse_snapshot {
        assert_eq!(fs::read(&copy).unwrap(), b"existing file");
        // Even if this synthetic name becomes available, the program
        // must not replay the user's one-off copy request.
        fs::remove_file(&copy).unwrap();
    }
    assert!(!copy.exists());
    next_edit(&mut desk);
    assert_resumed(&mut desk, &pool, &original);
    assert!(!copy.exists());
}

#[test]
fn a_failed_native_copy_cannot_block_the_next_edit_of_the_original() {
    independent_copy(SaveKind::Copy, false);
}

#[test]
fn a_failed_compatibility_copy_cannot_block_the_next_edit_of_the_original() {
    independent_copy(SaveKind::Legacy, false);
}

#[test]
fn a_refused_copy_snapshot_cannot_block_the_next_edit_of_the_original() {
    independent_copy(SaveKind::Copy, true);
}

fn budget_case(edit_after_failure: bool) {
    let root = tempfile::tempdir().unwrap();
    let (mut desk, pool, original, before) = existing(root.path());
    pool.set_memory_limit(16 << 20);
    let large: Arc<str> = format!("\"{}\"", "x".repeat(3 << 20)).into();
    desk.editor.edit("附加说明", |doc| {
        doc.metadata.insert("test.large".into(), large.clone());
        Ok(())
    }).unwrap();
    if !edit_after_failure {
        next_edit(&mut desk);
    }
    let pending = desk.editor.revision();
    settle(&mut desk, &pool);
    desk.now += FORCE_AFTER + 1.;
    desk.tick_writes(&pool);
    assert!(desk.projects.current.io.active.as_ref().unwrap().automatic);
    settle(&mut desk, &pool);
    assert!(desk.editor.unsaved());
    assert_eq!(mds::stamp(&original).unwrap(), before);
    let file = &desk.projects.current;
    assert!(file.io.warning().is_some_and(|s| s.contains("内存额度")));
    let (log, revision) = mds::load(&file.io.log_path, &Context::standalone()).unwrap();
    assert_eq!(revision.revision, pending);
    assert_eq!(log.metadata["test.large"], large);
    desk.now += RETRY_SECONDS - 0.01;
    desk.tick_writes(&pool);
    assert!(!desk.projects.current.io.writing());
    pool.set_memory_limit(24 << 20);
    if edit_after_failure {
        next_edit(&mut desk);
    }
    let saved = assert_resumed(&mut desk, &pool, &original);
    assert_eq!(saved.metadata["test.large"], large);
    assert!(!saved.metadata.contains_key("mousedraw.recovery.title"));
}

#[test]
fn the_automatic_writer_rechecks_a_precommit_budget_failure_after_memory_returns() {
    budget_case(false);
}

#[test]
fn the_automatic_writer_captures_the_latest_revision_after_memory_returns() {
    budget_case(true);
}
