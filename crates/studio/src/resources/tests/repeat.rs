//! Use many references to a tiny exact tile to exercise the real history
//! budget, scheduler, disk validation and cancellation without large images.
use super::*;
use mousedraw_canvas::{Depth, Tile, Tiles, tiles::{EDGE, PIXELS}};
use std::{collections::BTreeSet, sync::Arc};

mod wide;

fn chain(root: &Path) -> Desk {
    let mut d = Desk::new(root.to_owned(), true, None);
    d.event(crate::Event::MemoryBudget { total_mib: 512, available_mib: 192, low: false });
    d.editor = Editor::new(Document::new(16 * EDGE, 10 * EDGE, Depth::Sixteen).unwrap());
    let keys: BTreeSet<_> = (0..160).map(|p| [p % 16, p / 16]).collect();
    for i in 1..=3 {
        let tile = Tile::from_pixels(vec![[i, 23, 65000, 991]; PIXELS]).unwrap();
        let page = Arc::new(tile.compact_rows().unwrap());
        let mut plane = Tiles::default();
        for &key in &keys { plane.set(key, Some(page.clone())); }
        d.editor.edit_plane("paint", plane, keys.clone()).unwrap();
    }
    d.event(crate::Event::MemoryPressure);
    d.poll_resources();
    drain(&mut d);
    assert_eq!(d.editor.parked().count(), 3);
    d
}

fn wait_until(d: &mut Desk, ready: impl Fn(&Desk) -> bool) {
    let start = Instant::now();
    while !ready(d) {
        assert!(d.resources.cold.busy() && start.elapsed() < Duration::from_secs(8),
            "history at {}, {}", d.editor.history_cursor(), d.message);
        d.poll_resources();
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn queued(d: &mut Desk, redo: bool) {
    let first = if redo { 1 } else { 2 };
    d.step_history(redo);
    d.step_history(redo);
    wait_until(d, |d| d.editor.history_cursor() == first);
    assert!(d.resources.cold.reading.is_none());
    assert!(d.resources.cold.saving.is_some());
    assert!(d.resources.cold.repeat.is_some_and(|r| r.redo == redo && r.current(&d.editor)));
}

#[test]
fn repeated_cold_keys_release_the_outgoing_plane_before_the_next_read() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = chain(tmp.path());
    let old = Arc::downgrade(d.editor.doc().current_plane().tile([0, 0]).unwrap());
    queued(&mut d, false);
    assert!(old.upgrade().is_some());
    d.step_history(false);
    wait_until(&mut d, |d| d.resources.cold.reading.is_some());
    assert_eq!(d.editor.history_cursor(), 2);
    assert_eq!(d.editor.history_bytes(), 0);
    assert!(old.upgrade().is_none());
    drain(&mut d);
    assert_eq!(d.editor.history_cursor(), 0);
    assert!(d.editor.doc().current_plane().is_empty());
    queued(&mut d, true);
    d.step_history(true);
    drain(&mut d);
    assert_eq!(d.editor.history_cursor(), 3);
    assert_eq!(d.editor.doc().current_plane().pixel(7, 5), [3, 23, 65000, 991]);
    assert_eq!(d.editor.parked().count(), 3);
    assert!(d.resources.warning.is_empty());
}

#[test]
fn a_queued_key_cancels_on_reversal_pause_or_branch_change() {
    for mode in 0..4 {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = chain(tmp.path());
        queued(&mut d, false);
        d.step_history(false);
        match mode {
            0 => d.step_history(true),
            1 => d.resources.cold.pause(),
            _ => {
                d.editor.add_layer().unwrap();
                if mode == 3 { d.step_history(false); }
            }
        }
        drain(&mut d);
        assert_eq!(d.editor.history_cursor(), if mode == 2 { 3 } else { 2 });
        assert_eq!(d.resources.cold.repetitions, 0);
        assert!(d.resources.cold.repeat.is_none());
        if mode == 0 {
            d.step_history(true);
            drain(&mut d);
            assert_eq!(d.editor.history_cursor(), 3);
        }
    }
}

#[test]
fn failed_or_disabled_writes_never_consume_the_next_cold_key() {
    for mode in 0..3 {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = chain(tmp.path());
        match mode {
            0 => d.resources.limits.path = "relative".into(),
            1 => {
                let file = tmp.path().join("regular-file");
                std::fs::write(&file, b"test").unwrap();
                d.resources.limits.path = file.to_string_lossy().into_owned();
            }
            _ => {
                queued(&mut d, false);
                let mut limits = d.resources.limits.clone();
                limits.scratch = 0;
                d.resources.configure(limits);
            }
        }
        if mode != 2 {
            d.step_history(false);
            d.step_history(false);
        }
        drain(&mut d);
        assert_eq!(d.editor.history_cursor(), 1);
        assert_eq!(d.editor.doc().current_plane().pixel(0, 0)[0], 1);
        assert_eq!(d.resources.warning.is_empty(), mode == 2);
        d.step_history(true);
        d.step_history(true);
        drain(&mut d);
        assert_eq!(d.editor.history_cursor(), 3);
    }
}

#[test]
fn a_full_interactive_queue_keeps_the_repeat_until_a_slot_opens() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = chain(tmp.path());
    queued(&mut d, false);
    let mut limits = d.resources.limits.clone();
    limits.scratch = 0;
    d.resources.configure(limits);
    let pool = Scheduler::new(1, 1, d.resources.limits.bytes()).unwrap();
    d.resources.pool = Ok(pool.clone());
    let (signal, started) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let active = pool.submit(Priority::Interactive, 1, move |_| {
        signal.send(()).unwrap();
        gate.recv_timeout(Duration::from_secs(8)).unwrap();
        Ok(())
    }).unwrap();
    started.recv_timeout(Duration::from_secs(8)).unwrap();
    let a = pool.submit(Priority::Interactive, 1, |_| Ok(())).unwrap();
    let b = pool.submit(Priority::Interactive, 1, |_| Ok(())).unwrap();
    d.poll_resources();
    assert!(pool.stats().rejected > 0);
    assert!(d.resources.cold.repeat.is_some());
    assert!(d.resources.cold.reading.is_none());
    release.send(()).unwrap();
    active.join().unwrap();
    a.join().unwrap();
    b.join().unwrap();
    drain(&mut d);
    assert_eq!(d.editor.history_cursor(), 1);
    assert_eq!(d.editor.doc().current_plane().pixel(0, 0)[0], 1);
}

#[test]
fn a_normal_memory_budget_keeps_the_direct_repeat_path() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = chain(tmp.path());
    d.now += 20.;
    d.event(crate::Event::MemoryBudget { total_mib: 512, available_mib: 400, low: false });
    d.step_history(false);
    d.step_history(false);
    wait_until(&mut d, |d| d.editor.history_cursor() == 2);
    assert!(d.resources.cold.saving.is_none());
    assert!(d.resources.cold.repeat.is_none());
    assert!(d.resources.cold.reading.is_some());
    drain(&mut d);
    assert_eq!(d.editor.history_cursor(), 1);
}
