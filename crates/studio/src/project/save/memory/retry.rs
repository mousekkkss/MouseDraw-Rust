//! Automatic recovery may submit a new library job only. Exercise the
//! actual scheduler, durable files and an independent one-off destination.
use super::*;

fn drain(desk: &mut Desk, pool: &Scheduler) {
    for _ in 0..8 {
        desk.tick_writes(pool);
        if !desk.projects.current.io.busy() {
            return;
        }
        barrier(pool);
    }
    panic!("outstanding writes: {}", desk.message);
}

fn pending_original(root: &Path) -> (Desk, Scheduler, PathBuf, mds::Stamp) {
    let (mut desk, pool) = prepare(root);
    desk.projects.current.io.request(Destination::Library);
    drain(&mut desk, &pool);
    assert!(!desk.editor.unsaved());
    let original = desk.projects.current.path.clone().unwrap();
    let stamp = mds::stamp(&original).unwrap();
    desk.editor.edit("下一笔", |doc| {
        doc.active_mut().pixels.row_mut(0, 0, 48)[2] = [60011, 17, 22, 65535];
        Ok(())
    }).unwrap();
    drain(&mut desk, &pool);
    assert!(desk.editor.committed_unsaved());
    (desk, pool, original, stamp)
}

#[test]
fn failed_copy_of_a_dirty_stamped_original_needs_no_extra_pen_contact() {
    let root = tempfile::tempdir().unwrap();
    let (mut desk, pool, original, before) = pending_original(root.path());
    let path = root.path().join("copy.mds");
    fs::write(&path, b"protected").unwrap();
    desk.projects.current.io.request(Destination::Named(path.clone(), SaveKind::Copy));
    drain(&mut desk, &pool);
    let rev = desk.editor.revision();
    let retry = desk.now + RETRY_SECONDS;
    desk.now = retry - 0.01;
    desk.tick_writes(&pool);
    assert_eq!(mds::stamp(&original).unwrap(), before);
    assert!(!desk.projects.current.io.busy());
    assert!(desk.projects.current.io.warning().is_some());
    desk.now = retry;
    desk.tick_writes(&pool);
    let job = desk.projects.current.io.active.as_ref().unwrap();
    assert!(job.automatic && matches!(job.kind, Destination::Library));
    drain(&mut desk, &pool);
    let (doc, stamp) = mds::load(&original, &Context::standalone()).unwrap();
    assert_eq!((stamp.generation, stamp.revision), (2, rev));
    assert_eq!(doc.current_plane().pixel(2, 0), [60011, 17, 22, 65535]);
    assert_eq!(fs::read(&path).unwrap(), b"protected");
    assert!(!desk.editor.unsaved());
}

#[test]
fn successful_and_failed_copies_both_preserve_a_main_file_conflict() {
    let root = tempfile::tempdir().unwrap();
    let (mut desk, pool, original, before) = pending_original(root.path());
    let ctx = Context::standalone();
    let (other, _) = mds::load(&original, &ctx).unwrap();
    let external = mds::save(&original, &other, Some(&before), 9000, &ctx).unwrap().stamp;
    desk.now += FORCE_AFTER + 1.;
    drain(&mut desk, &pool);
    let conflict = desk.projects.current.io.failed.clone().unwrap();
    assert!(desk.projects.current.io.auto_retry.is_none());
    let path = root.path().join("copy.mds");
    for collision in [false, true] {
        desk.projects.current.io.request(Destination::Named(path.clone(), SaveKind::Copy));
        assert_eq!(desk.projects.current.io.failed.as_ref(), Some(&conflict));
        drain(&mut desk, &pool);
        assert_eq!(desk.projects.current.io.failed.as_ref(), Some(&conflict));
        assert_eq!(mds::stamp(&path).unwrap().generation, 1);
        if collision {
            assert!(desk.message.contains("保存失败"));
        }
        desk.editor.edit("新内容", |doc| {
            doc.active_mut().pixels.row_mut(0, 0, 48)[2][1] += 1;
            Ok(())
        }).unwrap();
        drain(&mut desk, &pool);
        desk.now += FORCE_AFTER + RETRY_SECONDS + 1.;
        desk.tick_writes(&pool);
        assert!(!desk.projects.current.io.writing());
        assert_eq!(mds::stamp(&original).unwrap(), external);
        assert!(desk.editor.unsaved());
    }
    let (doc, stamp) = mds::load(&desk.projects.current.io.log_path, &ctx).unwrap();
    assert_eq!(stamp.revision, desk.editor.revision());
    assert_eq!(doc.current_plane().pixel(2, 0), [60011, 19, 22, 65535]);
}

#[test]
fn directory_budget_waits_for_a_real_change_and_never_replays_save_as() {
    for library in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let (mut desk, pool) = prepare(root.path());
        // The pre-existing recovery journal is current. Only the main
        // writer needs to check its 16 MiB minimum on this attempt.
        let chosen = root.path().join("new.mds");
        pool.set_memory_limit(12 << 20);
        desk.projects.current.io.request(if library {
            Destination::Library
        } else {
            Destination::Named(chosen.clone(), SaveKind::As)
        });
        drain(&mut desk, &pool);
        let rejection = desk.projects.current.io.failed.clone().unwrap();
        let log = mds::stamp(&desk.projects.current.io.log_path).unwrap();
        let at = desk.projects.current.io.auto_retry;
        assert_eq!(at.is_some(), library);
        for bytes in [12, 11, 12, 12] {
            pool.set_memory_limit(bytes << 20);
            desk.now += FORCE_AFTER + RETRY_SECONDS + 1.;
            desk.tick_writes(&pool);
            let io = &desk.projects.current.io;
            assert!(!io.busy() && io.failed.as_ref() == Some(&rejection));
            assert_eq!(io.auto_retry, at);
            assert_eq!(mds::stamp(&io.log_path).unwrap(), log);
            assert!(io.next_wake(desk.now, 650, false) > 0.);
        }
        pool.set_memory_limit(16 << 20);
        drain(&mut desk, &pool);
        assert_eq!(desk.editor.unsaved(), !library);
        assert_eq!(desk.projects.current.path.is_some(), library);
        assert!(!chosen.exists());
    }
}

#[test]
fn reissued_library_save_uses_actual_reservation_even_when_memory_returns_before_poll() {
    let root = tempfile::tempdir().unwrap();
    let (mut desk, pool) = prepare(root.path());
    let release = block(&pool);
    desk.now = 1.;
    desk.tick_writes(&pool);
    pool.set_memory_limit(12 << 20);
    desk.tick_writes(&pool);
    let second = desk.projects.current.io.active.as_ref().unwrap();
    assert!(second.admission.is_none() && second.automatic);
    assert_eq!(second.bytes, 12 << 20);
    release();
    barrier(&pool);
    pool.set_memory_limit(16 << 20);
    desk.tick_writes(&pool);
    let retry = desk.now + RETRY_SECONDS;
    assert_eq!(desk.projects.current.io.auto_retry, Some(retry));
    desk.now = retry - 0.01;
    desk.tick_writes(&pool);
    assert!(!desk.projects.current.io.writing());
    desk.now = retry;
    drain(&mut desk, &pool);
    assert!(!desk.editor.unsaved());
    assert_eq!(desk.projects.current.base.as_ref().unwrap().generation, 1);
}

#[test]
fn removing_a_large_field_allows_the_same_budget_to_save_and_preserves_the_log_until_then() {
    let root = tempfile::tempdir().unwrap();
    let (mut desk, pool) = prepare(root.path());
    pool.set_memory_limit(16 << 20);
    let large: Arc<str> = format!("\"{}\"", "x".repeat(3 << 20)).into();
    desk.editor.edit("附加说明", |doc| {
        doc.metadata.insert("test.big".into(), large.clone());
        Ok(())
    }).unwrap();
    drain(&mut desk, &pool);
    desk.now += FORCE_AFTER + 1.;
    drain(&mut desk, &pool);
    let retry = desk.projects.current.io.auto_retry.unwrap();
    let journal = desk.projects.current.io.log_path.clone();
    let ctx = Context::standalone();
    assert_eq!(mds::load(&journal, &ctx).unwrap().0.metadata["test.big"], large);
    desk.editor.edit("缩小工程", |doc| {
        doc.metadata.remove("test.big");
        Ok(())
    }).unwrap();
    drain(&mut desk, &pool);
    assert!(desk.editor.unsaved());
    assert_eq!(mds::stamp(&journal).unwrap().revision, desk.editor.revision());
    desk.now = retry;
    drain(&mut desk, &pool);
    let path = desk.projects.current.path.as_ref().unwrap();
    let (doc, stamp) = mds::load(path, &ctx).unwrap();
    assert_eq!(stamp.revision, desk.editor.revision());
    assert!(!doc.metadata.contains_key("test.big"));
    assert!(!desk.editor.unsaved());
}

#[test]
fn directory_limit_is_an_exact_precommit_refusal() {
    let root = tempfile::tempdir().unwrap();
    let doc = Document::new(2, 2, Depth::Sixteen).unwrap();
    let path = root.path().join("new.mds");
    let err = mds::save_with_limit(&path, &doc, None, 1, 1, &Context::standalone()).err().unwrap();
    assert!(!path.exists());
    assert!(mds::save_needs_more_memory(&err));
    assert!(!mds::save_allocation_refused(&err));
    assert!(!mds::compact_needs_more_memory(&err));
    assert!(!mds::save_needs_more_memory(&format!("磁盘错误 {err}")));
    assert!(!mds::save_needs_more_memory(&format!("{err}，请重新打开")));
}
