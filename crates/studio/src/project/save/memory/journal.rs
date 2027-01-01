//! The journal is the only durable destination for an embedded editor.
//! Keep the fixture small by reducing only the scheduler's allowance.
use super::*;

const CAP: usize = 12 << 20;
const LAST: [u16; 4] = [1881, 173, 61527, 0];

fn save_only_journal(mut desk: Desk, pool: Scheduler, generation: u64) {
    desk.projects.current.io.embedded = true;
    pool.set_memory_limit(CAP);
    let io = &desk.projects.current.io;
    let path = io.log_path.clone();
    let note = desk.editor.doc().metadata["test.note"].clone();
    let revision = desk.editor.revision();
    assert!(mds::log_reservation(desk.editor.doc(), io.log_base.as_ref()) > CAP);
    assert_eq!(io.log_base.is_some(), generation > 1);

    desk.tick_writes(&pool);
    barrier(&pool);
    desk.tick_writes(&pool);
    let io = &desk.projects.current.io;
    assert!(io.warning().is_none(), "journal was refused: {:?}", io.warning());
    assert!(!io.busy() && desk.projects.current.path.is_none());
    assert!(desk.editor.committed_unsaved());
    assert_eq!(io.log_base.as_ref().unwrap().revision, revision);
    drop(desk);
    drop(pool);

    let ctx = Context::standalone();
    let (saved, stamp) = mds::load_for_editing(&path, CAP, &ctx).unwrap();
    assert_eq!((stamp.generation, stamp.revision), (generation, revision));
    assert_eq!(saved.metadata["test.note"], note);
    assert!(saved.metadata.contains_key("mousedraw.recovery.title"));
    assert_eq!(saved.current_plane().pixel(2, 0), LAST);
    if generation > 1 {
        let prior = mds::load_version_with_limit(&path, 1, CAP, &ctx).unwrap();
        assert_eq!(prior.current_plane().pixel(2, 0), [32109, 0, 0, 65535]);
    }
}

#[test]
fn first_checkpoint_fits_despite_the_worst_case_json_bound() {
    let root = tempfile::tempdir().unwrap();
    let mut desk = Desk::new(root.path().to_owned(), true, None);
    let pool = Scheduler::new(1, 16, CAP).unwrap();
    desk.resources.pool = Ok(pool.clone());
    desk.projects.recovering_scanned = true;
    desk.editor = Editor::new(Document::new(48, 32, Depth::Sixteen).unwrap());
    desk.editor.edit("合成草稿", |doc| {
        doc.metadata.insert("test.note".into(), format!("\"{}\"", "a".repeat(448 << 10)).into());
        doc.active_mut().pixels.row_mut(0, 0, 48)[2] = LAST;
        Ok(())
    }).unwrap();
    save_only_journal(desk, pool, 1);
}

#[test]
fn next_checkpoint_keeps_the_latest_draft_after_a_budget_reduction() {
    let root = tempfile::tempdir().unwrap();
    let (mut desk, pool) = prepare(root.path());
    desk.editor.edit("合成改动", |doc| {
        doc.active_mut().pixels.row_mut(0, 0, 48)[2] = LAST;
        Ok(())
    }).unwrap();
    save_only_journal(desk, pool, 2);
}
