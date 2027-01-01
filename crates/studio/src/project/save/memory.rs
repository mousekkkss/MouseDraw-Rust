//! Exercise the scheduler's real queue eviction and recovery from memory
//! refusals before a durable commit. No operating-system limits are changed.
use super::*;
use mousedraw_canvas::Depth;
use mousedraw_workset::Context;
use std::sync::mpsc;

mod failures;
mod history;
mod journal;
mod paused;
mod pause_pressure;
mod retry;

thread_local! {
    static REFUSALS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn refuse_snapshot() -> bool {
    let left = REFUSALS.get();
    if left == 0 { return false; }
    REFUSALS.set(left - 1);
    true
}

fn prepare(root: &Path) -> (Desk, Scheduler) {
    let mut desk = Desk::new(root.to_owned(), true, None);
    let pool = Scheduler::new(1, 16, 64 << 20).unwrap();
    desk.resources.pool = Ok(pool.clone());
    desk.projects.recovering_scanned = true;
    desk.editor = Editor::new(Document::new(48, 32, Depth::Sixteen).unwrap());
    // The cheap upper bound accounts for worst-case JSON escapes. The
    // worker's precise estimate fits at 16 MiB for this all-ASCII value.
    let text: Arc<str> = format!("\"{}\"", "x".repeat(448 << 10)).into();
    desk.editor.edit("合成工程", move |doc| {
        doc.metadata.insert("test.note".into(), text);
        doc.active_mut().pixels.row_mut(0, 0, 48)[2] = [32109, 0, 0, 65535];
        Ok(())
    }).unwrap();
    assert!(mds::save_reservation(desk.editor.doc(), None) > 16 << 20);
    desk.tick_writes(&pool);
    barrier(&pool);
    desk.tick_writes(&pool);
    assert!(desk.projects.current.io.log_base.is_some());
    (desk, pool)
}

fn barrier(pool: &Scheduler) {
    pool.submit(Priority::Save, 1, |_| Ok(())).unwrap().join().unwrap();
}

#[test]
fn a_journal_below_the_minimum_preserves_the_previous_commit_then_retries() {
    let root = tempfile::tempdir().unwrap();
    let (mut desk, pool) = prepare(root.path());
    desk.projects.current.io.embedded = true;
    let path = desk.projects.current.io.log_path.clone();
    let initial = fs::read(&path).unwrap();
    let old = mds::stamp(&path).unwrap();
    desk.editor.edit("合成草稿", |doc| {
        doc.active_mut().pixels.row_mut(0, 0, 48)[2] = [301, 27, 61713, 0];
        Ok(())
    }).unwrap();
    // A bare clamp on the submission path would overwrite the last
    // journal even though the worker lacks the minimum reservation.
    pool.set_memory_limit(7 << 20);
    desk.tick_writes(&pool);
    barrier(&pool);
    desk.tick_writes(&pool);
    let io = &desk.projects.current.io;
    assert!(io.log_warning.as_deref().is_some_and(|m| m.contains("内存额度")));
    assert!(io.failed.is_none() && !io.busy());
    assert_eq!(io.log_base.as_ref(), Some(&old));
    let retry = io.log_retry;
    assert_eq!(retry, desk.now + RETRY_SECONDS);
    assert_eq!(fs::read(&path).unwrap(), initial);
    pool.set_memory_limit(12 << 20);
    desk.now = retry - 0.01;
    desk.tick_writes(&pool);
    assert!(!desk.projects.current.io.busy());
    desk.now = retry;
    desk.tick_writes(&pool);
    barrier(&pool);
    desk.tick_writes(&pool);
    assert!(desk.projects.current.io.warning().is_none());
    let (saved, stamp) = mds::load(&path, &Context::standalone()).unwrap();
    assert_eq!(stamp.revision, desk.editor.revision());
    assert_eq!(saved.current_plane().pixel(2, 0), [301, 27, 61713, 0]);
    assert!(desk.editor.committed_unsaved());
}

#[test]
fn refusing_both_live_captures_keeps_old_files_and_retries_the_committed_plane() {
    let root = tempfile::tempdir().unwrap();
    let (mut desk, pool) = prepare(root.path());
    let path = root.path().join("original.mds");
    let journal = desk.projects.current.io.log_path.clone();
    let ctx = Context::standalone();
    let old = desk.editor.revision();
    let saved = mds::save(&path, desk.editor.doc(), None, old, &ctx).unwrap();
    desk.projects.current.path = Some(path.clone());
    desk.projects.current.base = Some(saved.stamp);
    desk.editor.saved_revision(old);
    desk.editor.edit("已提交", |doc| {
        doc.active_mut().pixels.row_mut(0, 0, 48)[2] = [49001, 13, 17, 65535];
        Ok(())
    }).unwrap();
    let committed = desk.editor.revision();
    assert!(desk.editor.begin(mousedraw_canvas::StrokeSpec {
        brush: Default::default(), tool: mousedraw_canvas::Tool::Brush,
        color: [302, 119, 449, 65535], seed: 7,
    }));
    desk.editor.push(mousedraw_canvas::InkPoint::new(24.5, 19.5, 1., 1));
    assert_ne!(desk.editor.doc().current_plane().pixel(24, 19), [0; 4]);

    // A long stroke makes the main autosave due even while controlled.
    desk.now = 10.;
    REFUSALS.set(2);
    desk.tick_writes(&pool);
    assert_eq!(REFUSALS.get(), 0);
    let io = &desk.projects.current.io;
    let retry = desk.now + RETRY_SECONDS;
    assert_eq!(io.auto_retry, Some(retry));
    assert_eq!(io.log_retry, retry);
    assert!(io.log_warning.is_some() && io.failed.is_some() && !io.busy());
    desk.now = retry - 0.01;
    desk.tick_writes(&pool);
    assert!(!desk.projects.current.io.busy());
    for file in [&path, &journal] {
        let (doc, stamp) = mds::load(file, &ctx).unwrap();
        assert_eq!((stamp.generation, stamp.revision), (1, old));
        assert_eq!(doc.current_plane().pixel(2, 0)[0], 32109);
    }
    assert!(desk.editor.drawing() && desk.editor.committed_unsaved());
    assert_eq!(desk.projects.current.base.as_ref().unwrap().revision, old);
    assert_eq!(desk.projects.current.io.log_base.as_ref().unwrap().revision, old);

    desk.now = retry;
    desk.tick_writes(&pool);
    assert!(desk.projects.current.io.active.as_ref().unwrap().automatic);
    assert!(matches!(desk.projects.current.io.log, Some(LogJob::Write(_))));
    barrier(&pool);
    // Inspect both commits before polling can retire the journal.
    for file in [&path, &journal] {
        let (doc, stamp) = mds::load(file, &ctx).unwrap();
        assert_eq!((stamp.generation, stamp.revision), (2, committed));
        assert_eq!(doc.current_plane().pixel(2, 0), [49001, 13, 17, 65535]);
        assert_eq!(doc.current_plane().pixel(24, 19), [0; 4]);
    }
    assert!(desk.editor.end());
    desk.tick_writes(&pool);
    assert!(desk.editor.unsaved());
    assert!(desk.projects.current.io.warning().is_none());
    assert_eq!(desk.projects.current.base.as_ref().unwrap().revision, committed);
    desk.now += 1.;
    for _ in 0..4 {
        barrier(&pool);
        desk.tick_writes(&pool);
    }
    assert!(!desk.editor.unsaved());
    let (doc, stamp) = mds::load(&path, &ctx).unwrap();
    assert_eq!((stamp.generation, stamp.revision), (3, desk.editor.revision()));
    assert_eq!(doc.current_plane().pixel(24, 19), desk.editor.doc().current_plane().pixel(24, 19));
}

#[test]
fn only_proven_uncommitted_automatic_refusals_recapture_the_latest_revision() {
    const REFUSED: &str = "内存不足，未提交新修订。请释放空间后重试";
    assert!(mds::save_allocation_refused(REFUSED));
    for (automatic, error, retry) in [
        (true, REFUSED, true),
        (false, REFUSED, false),
        (true, "后台任务已取消", false),
        (true, "保存冲突，工程已在别处更改", false),
        (true, "磁盘写入失败，未提交新修订", false),
    ] {
        let root = tempfile::tempdir().unwrap();
        let (mut desk, pool) = prepare(root.path());
        // A worker result without an admission marker also covers a
        // previously reissued library save. Never guess from a substring.
        let task = pool.submit(Priority::Save, 1, move |_| Err(error.to_owned())).unwrap();
        desk.projects.current.io.active = Some(WriteJob {
            kind: Destination::Library, automatic, revision: desk.editor.revision(),
            task, bytes: 1, compact_retry: None, admission: None,
        });
        barrier(&pool);
        desk.now = 1.;
        desk.tick_writes(&pool);
        assert_eq!(desk.projects.current.io.auto_retry.is_some(), retry);
        assert!(desk.projects.current.io.failed.is_some());
        desk.editor.edit("等待时的新笔迹", |doc| {
            doc.active_mut().pixels.row_mut(0, 0, 48)[2] = [51821, 11, 29, 65535];
            Ok(())
        }).unwrap();
        desk.now = 2.;
        desk.tick_writes(&pool);
        barrier(&pool);
        desk.now = 1. + RETRY_SECONDS - 0.01;
        desk.tick_writes(&pool);
        assert!(!desk.projects.current.io.writing());
        desk.now += 20.;
        desk.tick_writes(&pool);
        assert_eq!(desk.projects.current.io.writing(), retry);
        if retry {
            barrier(&pool);
            desk.tick_writes(&pool);
            assert!(!desk.editor.unsaved());
            let path = desk.projects.current.path.as_ref().unwrap();
            let (doc, stamp) = mds::load(path, &Context::standalone()).unwrap();
            assert_eq!((stamp.generation, stamp.revision), (1, desk.editor.revision()));
            assert_eq!(doc.current_plane().pixel(2, 0)[0], 51821);
            barrier(&pool);
        } else {
            assert!(desk.projects.current.io.failed.is_some() && desk.editor.unsaved());
            assert!(desk.projects.current.path.is_none());
        }
    }
}

#[test]
fn refused_save_as_never_replays_its_path_or_consumes_a_following_copy() {
    let root = tempfile::tempdir().unwrap();
    let (mut desk, pool) = prepare(root.path());
    let failed = root.path().join("first.mds");
    let next = root.path().join("second.mds");
    let io = &mut desk.projects.current.io;
    io.request(Destination::Named(failed.clone(), SaveKind::As));
    io.request(Destination::Named(next.clone(), SaveKind::Copy));
    REFUSALS.set(1);
    desk.tick_writes(&pool);
    assert_eq!(REFUSALS.get(), 0);
    let io = &desk.projects.current.io;
    assert!(io.failed.is_some() && io.auto_retry.is_none());
    assert_eq!(io.queued.len(), 1);
    desk.tick_writes(&pool);
    barrier(&pool);
    desk.now += 30.;
    desk.tick_writes(&pool);
    assert!(desk.editor.unsaved() && !desk.projects.current.io.writing());
    assert!(!failed.exists() && desk.projects.current.path.is_none());
    let (doc, _) = mds::load(&next, &Context::standalone()).unwrap();
    assert_eq!(doc.current_plane().pixel(2, 0)[0], 32109);
}

fn block(pool: &Scheduler) -> impl FnOnce() {
    let (began, wait) = mpsc::channel();
    let (resume, gate) = mpsc::channel();
    let task = pool.submit(Priority::Interactive, 1, move |_| {
        began.send(()).unwrap();
        gate.recv_timeout(Duration::from_secs(10)).unwrap();
        Ok(())
    }).unwrap();
    wait.recv_timeout(Duration::from_secs(5)).unwrap();
    move || {
        resume.send(()).unwrap();
        task.join().unwrap();
    }
}

#[test]
fn unstarted_autosave_or_save_as_uses_the_new_limit_once() {
    for automatic in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let (mut desk, pool) = prepare(root.path());
        let release = block(&pool);
        let picked = root.path().join("user-chosen.mds");
        if automatic {
            desk.now = 1.;
        } else {
            desk.projects.current.io.request(Destination::Named(picked.clone(), SaveKind::As));
        }
        desk.tick_writes(&pool);
        let job = desk.projects.current.io.active.as_ref().unwrap();
        assert!(job.admission.is_some());
        assert_eq!(job.automatic, automatic);
        pool.set_memory_limit(16 << 20);
        assert!(job.task.is_finished() && !job.admission.as_ref().unwrap().entered.load(Ordering::Acquire));
        desk.tick_writes(&pool);
        assert!(desk.projects.current.io.active.as_ref().unwrap().admission.is_none());
        assert_eq!(pool.stats().queued, 1);
        release();
        for _ in 0..3 {
            barrier(&pool);
            desk.tick_writes(&pool);
        }
        let file = &desk.projects.current;
        assert!(!desk.editor.unsaved() && !file.io.busy(), "{}", desk.message);
        assert!(file.io.failed.is_none());
        let path = file.path.as_ref().unwrap();
        assert_eq!(*path == picked, !automatic);
        let (doc, stamp) = mds::load(path, &Context::standalone()).unwrap();
        assert_eq!(stamp.generation, 1);
        assert_eq!(doc.active_layer().pixels.pixel(2, 0)[0], 32109);
    }
}

#[test]
fn pause_between_eviction_and_poll_keeps_one_flush_and_never_hides_newer_ink() {
    for evicted in [false, true] {
        for changed in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let (mut desk, pool) = prepare(root.path());
            let release = block(&pool);
            desk.now = 1.;
            desk.tick_writes(&pool);
            let job = desk.projects.current.io.active.as_ref().unwrap();
            assert!(job.admission.is_some() && job.automatic);
            if evicted {
                pool.set_memory_limit(16 << 20);
                assert!(job.task.is_finished());
            }
            if changed {
                desk.editor.edit("暂停前末笔", |doc| {
                    doc.active_mut().pixels.row_mut(0, 0, 48)[2] = [45555, 0, 0, 65535];
                    Ok(())
                }).unwrap();
            }
            // The real lifecycle entry queues Library before polling the
            // previous ticket. Do not give it an intervening frame.
            desk.flush_projects();
            if evicted {
                let io = &desk.projects.current.io;
                assert!(io.queued.is_empty() && io.reissue.is_none());
                let job = io.active.as_ref().unwrap();
                assert!(job.admission.is_some() && !job.automatic);
            }
            release();
            for _ in 0..5 {
                barrier(&pool);
                desk.tick_writes(&pool);
            }
            let file = &desk.projects.current;
            assert!(!desk.editor.unsaved() && !file.io.busy(), "{}", desk.message);
            let (doc, stamp) = mds::load(file.path.as_ref().unwrap(), &Context::standalone()).unwrap();
            assert_eq!(stamp.generation, if changed && !evicted { 2 } else { 1 });
            assert_eq!(stamp.revision, desk.editor.revision());
            assert_eq!(doc.active_layer().pixels.pixel(2, 0)[0],
                if changed { 45555 } else { 32109 });
        }
    }
}

#[test]
fn cancelled_named_copy_cannot_follow_a_new_revision_or_a_discard() {
    for discard in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let (mut desk, pool) = prepare(root.path());
        let release = block(&pool);
        let copy = root.path().join("old-revision.mds");
        desk.projects.current.io.request(Destination::Named(copy.clone(), SaveKind::Copy));
        desk.tick_writes(&pool);
        pool.set_memory_limit(16 << 20);
        if discard {
            desk.projects.current.io.confirm_discard(&desk.editor);
        } else {
            desk.editor.edit("新修订", |doc| {
                doc.active_mut().pixels.row_mut(0, 0, 48)[2] = [32555, 0, 0, 65535];
                Ok(())
            }).unwrap();
        }
        desk.tick_writes(&pool);
        assert!(!desk.projects.current.io.writing());
        release();
        barrier(&pool);
        desk.tick_writes(&pool);
        assert!(!copy.exists());
        assert!(desk.projects.current.path.is_none());
        assert!(desk.projects.current.io.failed.is_none());
        assert!(desk.editor.unsaved());
    }
}

#[test]
fn second_eviction_or_a_real_io_failure_does_not_loop() {
    for existing in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let (mut desk, pool) = prepare(root.path());
        let copy = root.path().join("existing.mds");
        if existing { fs::write(&copy, b"protected").unwrap(); }
        let release = block(&pool);
        desk.projects.current.io.request(Destination::Named(copy.clone(), SaveKind::Copy));
        desk.tick_writes(&pool);
        if existing {
            release();
            barrier(&pool);
            let job = desk.projects.current.io.active.as_ref().unwrap();
            assert!(job.admission.as_ref().unwrap().entered.load(Ordering::Acquire));
            pool.set_memory_limit(16 << 20);
        } else {
            pool.set_memory_limit(16 << 20);
            desk.tick_writes(&pool);
            pool.set_memory_limit(12 << 20);
            release();
        }
        for _ in 0..4 {
            desk.now += 15.;
            desk.tick_writes(&pool);
            assert!(desk.projects.current.io.failed.is_some());
            assert!(!desk.projects.current.io.writing());
            assert!(desk.editor.unsaved());
        }
        if existing {
            assert_eq!(fs::read(copy).unwrap(), b"protected");
        } else {
            assert!(!copy.exists());
        }
    }
}
