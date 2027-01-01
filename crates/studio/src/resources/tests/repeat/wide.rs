//! Only the newest step is hot. A second key may arrive before even one
//! resource tick, including after the OS withdraws a memory alarm.
use super::*;
use std::sync::Weak;

mod frame;

const PAGES: u32 = 768;
const LAST: usize = 5;

fn budget(free: u32, low: bool) -> crate::Event {
    crate::Event::MemoryBudget { total_mib: 512, available_mib: free, low }
}

fn color(i: usize) -> [u16; 4] {
    [571 + i as u16, 31137, 63009, if i == 2 { 0 } else { 53213 }]
}

fn fixture(root: &Path, mobile: bool, pages: u32) -> Desk {
    let mut d = Desk::new(root.to_owned(), mobile, None);
    d.event(budget(256, true));
    let keys: BTreeSet<_> = (0..pages).map(|i| [i % 32, i / 32]).collect();
    let plane = |i| {
        // Dirty keys cost 128 KiB each. Use one independent page per
        // revision, keeping the last one raw for an asymmetric read budget.
        let tile = Tile::from_pixels(vec![color(i); PIXELS]).unwrap();
        let page = Arc::new(if i == LAST { tile } else { tile.compact_rows().unwrap() });
        let mut pixels = Tiles::default();
        for &key in &keys { pixels.set(key, Some(page.clone())); }
        pixels
    };
    let mut doc = Document::new(32 * EDGE, 24 * EDGE, Depth::Sixteen).unwrap();
    doc.active_mut().pixels = plane(0);
    d.editor = Editor::new(doc);
    d.poll_resources();
    for i in 1..=LAST {
        d.editor.edit_plane("paint", plane(i), keys.clone()).unwrap();
    }
    d.poll_resources();
    drain(&mut d);
    assert!(d.resources.warning.is_empty());
    assert_eq!(d.editor.history_len(), LAST + 1);
    assert_eq!(d.editor.parked().count(), LAST - 1);
    assert_eq!(d.editor.history_bytes(), pages as usize * mousedraw_canvas::tiles::BYTES);
    d
}

fn check(d: &Desk, cursor: usize) {
    assert_eq!(d.editor.history_len(), LAST + 1);
    assert_eq!(d.editor.history_cursor(), cursor, "{}", d.message);
    assert_eq!(d.editor.revision(), cursor as u64);
    let plane = d.editor.doc().current_plane();
    assert_eq!(plane.len(), PAGES as usize);
    assert!(plane.iter().all(|(_, page)| page.pixel(0) == color(cursor)));
}

fn watch(d: &Desk) -> Weak<Tile> {
    Arc::downgrade(d.editor.doc().current_plane().tile([0, 0]).unwrap())
}

fn submissions(d: &Desk) -> (u64, u64) {
    let s = d.resources.queue().unwrap().stats();
    (s.completed + s.cancelled + (s.queued + s.running) as u64, s.rejected)
}

fn hot_key(d: &mut Desk, redo: bool) -> Weak<Tile> {
    let old = watch(d);
    assert!(d.editor.waiting_for(redo).is_none());
    d.step_history(redo);
    check(d, if redo { 1 } else { LAST - 1 });
    assert_eq!(d.editor.history_bytes(), 96 * MIB);
    assert!(d.editor.waiting_for(redo).is_some() && !d.resources.cold.busy());
    old
}

fn cold_key(d: &mut Desk, redo: bool) {
    let target = d.editor.waiting_for(redo).unwrap();
    let outgoing = d.editor.cold_snapshot(0).unwrap().0;
    d.step_history(redo);
    let cold = &d.resources.cold;
    assert!(cold.reading.is_none());
    assert_eq!(cold.saving.as_ref().unwrap().id, outgoing);
    assert!(cold.repeat.is_some_and(|s| s.id == target && s.redo == redo && s.current(&d.editor)));
}

#[test]
fn wide_cold_keys_release_each_outgoing_plane_before_reading_in_both_directions() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = fixture(tmp.path(), true, PAGES);
    for redo in [false, true] {
        let mut old = hot_key(&mut d, redo);
        cold_key(&mut d, redo); // No intervening frame.
        assert!(old.upgrade().is_some());
        for _ in 2..LAST { d.step_history(redo); }
        for n in 1..LAST {
            let cursor = if redo { n } else { LAST - n };
            wait_until(&mut d, |d| {
                d.resources.cold.reading.is_some() && d.editor.history_cursor() == cursor
            });
            check(&d, cursor);
            let read = d.resources.cold.reading.as_ref().unwrap();
            assert_eq!(read.redo, redo);
            assert_eq!(d.editor.waiting_for(redo), Some(read.id));
            assert_eq!(d.editor.history_bytes(), 0);
            assert!(old.upgrade().is_none(), "outgoing plane held at {cursor}");
            old = watch(&d);
        }
        drain(&mut d);
        check(&d, if redo { LAST } else { 0 });
        assert!(d.resources.warning.is_empty() && d.message.is_empty());
        assert_eq!(d.resources.cold.repetitions, 0);
    }
}

#[test]
fn wide_cold_zero_free_refuses_without_a_job_then_retries_the_same_key_before_a_frame() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = fixture(tmp.path(), true, PAGES);
    d.event(budget(0, true));
    let old = hot_key(&mut d, false);
    let target = d.editor.waiting_for(false).unwrap();
    let parked: Vec<_> = d.editor.parked().collect();
    let before = submissions(&d);
    d.step_history(false);
    assert!(d.message.contains("系统可用内存过低") && !d.resources.cold.busy());
    assert_eq!(submissions(&d), before);
    assert_eq!(d.editor.waiting_for(false), Some(target));
    assert!(d.editor.parked().eq(parked));
    assert_eq!(d.editor.history_bytes(), 96 * MIB);
    check(&d, LAST - 1);
    d.event(budget(341, false));
    cold_key(&mut d, false);
    assert_eq!(submissions(&d), (before.0 + 1, before.1));
    assert!(old.upgrade().is_some());
    wait_until(&mut d, |d| d.resources.cold.reading.is_some());
    assert_eq!(d.resources.cold.reading.as_ref().unwrap().id, target);
    assert!(old.upgrade().is_none());
    drain(&mut d);
    check(&d, LAST - 2);
}

#[test]
fn wide_cold_reversal_or_new_alarm_keeps_the_hot_original() {
    for reverse in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = fixture(tmp.path(), true, PAGES);
        let old = hot_key(&mut d, false);
        let target = d.editor.waiting_for(false).unwrap();
        cold_key(&mut d, false);
        d.step_history(false);
        if reverse { d.step_history(true); } else { d.event(budget(0, true)); }
        drain(&mut d);
        check(&d, LAST - 1);
        assert_eq!(d.editor.waiting_for(false), Some(target));
        assert_eq!(d.resources.cold.repetitions, 0);
        assert!(d.editor.waiting_for(true).is_none() && old.upgrade().is_some());
        if !reverse { assert!(d.message.contains("系统可用内存过低")); }
        d.step_history(true);
        check(&d, LAST);
    }
}

#[test]
fn wide_cold_reversing_twice_before_a_frame_reuses_the_pending_write() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = fixture(tmp.path(), true, PAGES);
    let old = hot_key(&mut d, false);
    let target = d.editor.waiting_for(false).unwrap();
    cold_key(&mut d, false);
    let outgoing = d.resources.cold.saving.as_ref().unwrap().id;
    let jobs = submissions(&d);
    // The first reversal cancels the queued undo. Before its verified
    // receipt can be polled, the user requests that same undo again.
    d.step_history(true);
    assert!(d.resources.cold.repeat.is_none() && d.resources.cold.reading.is_none());
    d.step_history(false);
    assert!(d.resources.cold.reading.is_none(), "read started over the pending write");
    assert_eq!(submissions(&d), jobs);
    assert_eq!(d.resources.cold.saving.as_ref().unwrap().id, outgoing);
    assert!(d.resources.cold.repeat.is_some_and(|s| {
        !s.redo && s.id == target && s.current(&d.editor)
    }));
    assert_eq!(d.resources.cold.repetitions, 0);
    assert!(old.upgrade().is_some());
    check(&d, LAST - 1);
    wait_until(&mut d, |d| d.resources.cold.reading.is_some());
    assert_eq!(d.resources.cold.reading.as_ref().unwrap().id, target);
    assert_eq!(d.editor.waiting_for(true), Some(outgoing));
    assert!(old.upgrade().is_none());
    drain(&mut d);
    check(&d, LAST - 2);
}

#[test]
fn wide_cold_read_still_runs_if_the_write_fails_or_the_reverse_read_no_longer_fits() {
    for mode in 0..4 {
        let tmp = tempfile::tempdir().unwrap();
        // The desktop RAM-only history policy allows both 96 MiB steps
        // after scratch is switched off. Keep the same 512 MiB OS report.
        let mut d = fixture(tmp.path(), mode != 2, PAGES);
        let old = hot_key(&mut d, false);
        let target = d.editor.waiting_for(false).unwrap();
        match mode {
            0 => {
                d.resources.limits.path = "relative".into();
                d.step_history(false);
            }
            1 => {
                let file = tmp.path().join("not-a-directory");
                std::fs::write(&file, b"x").unwrap();
                d.resources.limits.path = file.to_string_lossy().into_owned();
                cold_key(&mut d, false);
            }
            2 => {
                cold_key(&mut d, false);
                let mut limits = d.resources.limits.clone();
                limits.scratch = 0;
                d.resources.configure(limits);
            }
            _ => {
                cold_key(&mut d, false);
                // The target is compact. Its raw predecessor on the other
                // side would exceed half of the new available memory.
                assert!(d.resources.cold.archive(target).unwrap()
                    .history_read(d.editor.doc()).restore_bytes() <= 15 * MIB);
                assert!(old.upgrade().unwrap().restore_payload_bytes() * PAGES as usize > 15 * MIB);
                d.event(budget(32, true));
            }
        }
        wait_until(&mut d, |d| d.resources.cold.reading.is_some());
        assert_eq!(d.resources.cold.reading.as_ref().unwrap().id, target);
        assert!(old.upgrade().is_some() && d.editor.waiting_for(true).is_none());
        assert_eq!(d.editor.history_bytes(), 96 * MIB);
        // The original is still hot at the read boundary. Restore the
        // budget before it can become a non-adjacent ordinary spill.
        if mode == 3 { d.event(budget(256, true)); }
        drain(&mut d);
        check(&d, LAST - 2);
        for cursor in LAST - 1..=LAST {
            d.step_history(true);
            drain(&mut d);
            check(&d, cursor);
        }
    }
}

#[test]
fn wide_cold_android_disabling_scratch_preserves_the_pending_undo_and_timeline() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = fixture(tmp.path(), true, PAGES);
    let old = hot_key(&mut d, false);
    let target = d.editor.waiting_for(false).unwrap();
    let parked: Vec<_> = d.editor.parked().collect();
    cold_key(&mut d, false);
    // Android's default 88 MiB hot target is smaller than this one hot
    // step. Turning off future writes must not erase verified cold steps.
    assert!(d.history_tools.hot_limit(d.android) < d.editor.history_bytes());
    let mut limits = d.resources.limits.clone();
    limits.scratch = 0;
    d.resources.configure(limits);
    d.poll_resources();
    assert_eq!(d.editor.waiting_for(false), Some(target), "queued undo was trimmed");
    assert!(d.editor.parked().eq(parked.iter().copied()));
    assert!(parked.iter().all(|&id| d.resources.cold.archive(id).is_some()));
    assert!(d.resources.cold.saving.is_none() && old.upgrade().is_some());
    check(&d, LAST - 1);
    let read = d.resources.cold.reading.as_ref().expect("the existing key must resume");
    assert!(!read.redo && read.id == target);
    drain(&mut d);
    d.poll_resources();
    check(&d, LAST - 2);
    assert!(!d.resources.cold.busy() && d.resources.cold.repetitions == 0);
    assert_eq!(d.editor.parked().count(), parked.len() - 1);
    // Every older archive was already verified. Reheat the entire chain
    // without any new writes, including the poll after the last cold ID
    // vanishes. The five resident steps together still fit the RAM cap.
    for cursor in (0..LAST - 2).rev() {
        assert_eq!(d.editor.waiting_for(false), Some(parked[cursor]));
        d.step_history(false);
        let read = d.resources.cold.reading.as_ref().unwrap();
        assert!(!read.redo && read.id == parked[cursor]);
        drain(&mut d);
        d.poll_resources();
        check(&d, cursor);
        assert_eq!(d.editor.parked().count(), cursor);
    }
    assert_eq!(d.editor.history_bytes(), LAST * 96 * MIB);
    assert!(d.editor.history_bytes() <= d.resources.limits.bytes());
    for cursor in 1..=LAST {
        assert!(d.editor.waiting_for(true).is_none());
        d.step_history(true);
        d.poll_resources();
        check(&d, cursor);
        assert!(!d.resources.cold.busy() && d.editor.parked().next().is_none());
    }
    assert!(!d.editor.can_redo() && d.resources.warning.is_empty());
}

#[test]
fn wide_cold_boundary_keeps_small_steps_and_larger_devices_on_the_direct_path() {
    for (total_mib, pages) in [(512, PAGES - 1), (1024, PAGES)] {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = fixture(tmp.path(), true, pages);
        d.event(crate::Event::MemoryBudget { total_mib, available_mib: 256, low: true });
        d.step_history(false);
        assert_eq!(d.editor.history_cursor(), LAST - 1);
        d.step_history(false);
        assert!(d.resources.cold.reading.is_some());
        assert!(d.resources.cold.saving.is_none() && d.resources.cold.repeat.is_none());
        drain(&mut d);
        assert_eq!(d.editor.history_cursor(), LAST - 2);
    }
}
