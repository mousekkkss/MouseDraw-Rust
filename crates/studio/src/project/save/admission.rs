use super::*;
use mousedraw_canvas::Depth;
use mousedraw_workset::{Context, Load};
use std::sync::mpsc;

mod overlap;

fn prepare(root: &Path, count: usize) -> (Desk, Scheduler) {
    let mut desk = Desk::new(root.to_owned(), true, None);
    let pool = Scheduler::new(1, 24, 256 << 20).unwrap();
    desk.resources.pool = Ok(pool.clone());
    desk.projects.recovering_scanned = true;
    desk.thermal = Some(5);
    pool.adapt(Load { thermal: 5, ..Default::default() });
    for i in 0..count {
        let mut project = Project::blank(&desk.projects.root, &desk.projects.store);
        project.title = format!("test-{i}");
        let mut editor = Editor::new(Document::new(32, 24, Depth::Sixteen).unwrap());
        editor.edit("合成色块", |doc| {
            doc.active_mut().pixels.row_mut(0, 0, 32)[0] = [18000 + i as u16, 0, 0, 65535];
            Ok(())
        }).unwrap();
        desk.projects.tabs.push(Tab::background(project, editor, 0.));
    }
    (desk, pool)
}

// The single FIFO worker publishes all earlier writes before the barrier.
fn barrier(pool: &Scheduler) {
    pool.submit(Priority::Save, 1, |_| Ok(())).unwrap().join().unwrap();
}

fn verify(path: &Path, i: usize) {
    let (doc, _) = mds::load(path, &Context::standalone()).unwrap();
    assert_eq!(doc.active_layer().pixels.pixel(0, 0)[0], 18000 + i as u16);
}

#[test]
fn hot_and_low_memory_tabs_rotate_without_losing_journals_or_autosaves() {
    for low in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let (mut desk, pool) = prepare(root.path(), 4);
        if low {
            desk.thermal = Some(0);
            desk.memory = Some((32, 512, true));
            pool.adapt(Load { low_memory: true, ..Default::default() });
        }
        let id = |tab: &Tab| tab.file.key;
        let order: Vec<_> = desk.projects.tabs.iter().map(id).collect();
        for i in 0..4 {
            desk.tick_writes(&pool);
            assert!(matches!(&desk.projects.tabs[i].file.io.log, Some(LogJob::Write(_))));
            assert_eq!(desk.projects.next_write, (i + 1) % 4);
            assert!(desk.projects.tabs[i + 1..].iter().all(|t| t.file.io.waiting_log));
            barrier(&pool);
        }
        desk.tick_writes(&pool);
        for (i, tab) in desk.projects.tabs.iter().enumerate() {
            assert!(!tab.file.io.busy());
            verify(&tab.file.io.log_path, i);
        }
        desk.now = 1.;
        for i in 0..4 {
            desk.tick_writes(&pool);
            assert!(desk.projects.tabs[i].file.io.active.is_some());
            assert!(desk.projects.tabs[i + 1..].iter().all(|t| t.file.io.active.is_none()));
            barrier(&pool);
        }
        for _ in 0..3 {
            desk.tick_writes(&pool);
            barrier(&pool);
        }
        assert!(!desk.projects.io_pending());
        assert!(desk.projects.tabs.iter().map(id).eq(order));
        for (i, tab) in desk.projects.tabs.iter().enumerate() {
            assert!(!tab.dirty());
            verify(tab.file.path.as_ref().unwrap(), i);
        }
    }
}

#[test]
fn blocked_worker_does_not_accumulate_snapshots_or_delay_an_explicit_copy() {
    let root = tempfile::tempdir().unwrap();
    let (mut desk, pool) = prepare(root.path(), 4);
    let (started, wait) = mpsc::channel();
    let (release, block) = mpsc::channel();
    let held = pool.submit(Priority::Interactive, 1, move |_| {
        started.send(()).unwrap();
        block.recv_timeout(Duration::from_secs(10)).unwrap();
        Ok(())
    }).unwrap();
    wait.recv_timeout(Duration::from_secs(5)).unwrap();
    for _ in 0..12 {
        desk.tick_writes(&pool);
        assert_eq!(pool.stats().queued, 1);
        assert!(desk.projects.has_active_save());
    }
    let path = root.path().join("explicit.mds");
    desk.projects.tabs[3].file.io.request(Destination::Named(path.clone(), SaveKind::Copy));
    desk.tick_writes(&pool);
    assert!(desk.projects.tabs[3].file.io.active.is_some());
    assert!(desk.projects.tabs[1].file.io.waiting_log);
    // A discarded revision behind the busy worker must never be resurrected.
    desk.projects.tabs[1].discard();
    desk.tick_writes(&pool);
    assert!(!desk.projects.tabs[1].file.io.busy());
    release.send(()).unwrap();
    held.join().unwrap();
    barrier(&pool);
    verify(&path, 3);
    desk.flush_projects();
    for _ in 0..5 {
        barrier(&pool);
        desk.tick_writes(&pool);
    }
    assert!(!desk.projects.io_pending());
    for (i, tab) in desk.projects.tabs.iter().enumerate() {
        if i == 1 {
            assert!(tab.file.path.is_none() && !tab.file.io.log_path.exists());
        } else {
            verify(tab.file.path.as_ref().unwrap(), i);
        }
    }
}

#[test]
fn thermal_pause_releases_a_queued_idle_compaction_but_keeps_its_stamp() {
    let root = tempfile::tempdir().unwrap();
    let (mut desk, pool) = prepare(root.path(), 1);
    desk.tick_writes(&pool);
    barrier(&pool);
    desk.tick_writes(&pool);
    let io = &mut desk.projects.tabs[0].file.io;
    let version = io.log_base.as_ref().unwrap().revision;
    let task = pool.submit(Priority::Idle, 1, |_| Err("unexpected idle dispatch".into())).unwrap();
    io.log = Some(LogJob::Compact(task, None));
    desk.tick_writes(&pool);
    let io = &desk.projects.tabs[0].file.io;
    assert_eq!(pool.stats().queued, 0);
    assert!(!io.busy() && io.warning().is_none());
    assert_eq!(io.log_base.as_ref().unwrap().revision, version);
    verify(&io.log_path, 0);
}
