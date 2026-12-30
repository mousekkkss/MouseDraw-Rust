//! Exercise the scheduler's real queue eviction. A lower ceiling is only
//! grounds for another attempt if the original writer never entered.
use super::*;
use mousedraw_canvas::Depth;
use mousedraw_workset::Context;
use std::sync::mpsc;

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
        assert_eq!(job.admission.as_ref().unwrap().automatic, automatic);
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
            assert!(job.admission.as_ref().unwrap().automatic);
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
                assert!(!io.active.as_ref().unwrap().admission.as_ref().unwrap().automatic);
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
