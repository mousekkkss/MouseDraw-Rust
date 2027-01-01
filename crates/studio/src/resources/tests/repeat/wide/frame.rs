//! The second key arrives one resource tick after a hot swap. The save
//! worker may already be done, but the owner has not polled its receipt.
use super::*;

fn frame(d: &mut Desk) -> HistoryId {
    let outgoing = d.editor.cold_snapshot(0).unwrap().0;
    d.event(budget(256, false));
    d.poll_resources();
    let cold = &d.resources.cold;
    let write = cold.saving.as_ref().expect("between-key spill");
    assert_eq!(write.id, outgoing);
    assert!(write.expedited && !write.early && write.before_read.is_none());
    assert!(cold.notice().is_some() && cold.reading.is_none() && cold.repeat.is_none());
    outgoing
}

fn join(d: &mut Desk, redo: bool) -> HistoryId {
    let outgoing = frame(d);
    let jobs = submissions(d);
    cold_key(d, redo);
    assert_eq!(submissions(d), jobs, "no duplicate write or overlapping read");
    let cold = &d.resources.cold;
    let write = cold.saving.as_ref().unwrap();
    assert_eq!(write.id, outgoing);
    assert!(write.before_read == cold.repeat && cold.notice().is_none());
    outgoing
}

#[test]
fn wide_cold_one_frame_joins_the_exact_write_in_both_directions() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = fixture(tmp.path(), true, PAGES);
    for redo in [false, true] {
        let old = hot_key(&mut d, redo);
        let target = d.editor.waiting_for(redo).unwrap();
        let outgoing = join(&mut d, redo);
        assert!(old.upgrade().is_some());
        // Keep the last step hot when we reach the far end.
        d.event(budget(256, true));
        for _ in 2..LAST { d.step_history(redo); }
        wait_until(&mut d, |d| d.resources.cold.reading.is_some());
        assert_eq!(d.resources.cold.reading.as_ref().unwrap().id, target);
        assert_eq!(d.editor.waiting_for(!redo), Some(outgoing));
        assert!(old.upgrade().is_none());
        assert_eq!(d.editor.history_bytes(), 0);
        check(&d, if redo { 1 } else { LAST - 1 });
        drain(&mut d);
        check(&d, if redo { LAST } else { 0 });
        assert_eq!(d.resources.cold.repetitions, 0);
        assert!(d.resources.warning.is_empty() && d.message.is_empty());
    }
}

#[test]
fn wide_cold_one_frame_rechecks_reversal_alarm_and_scratch_before_parking() {
    for mode in 0..4 {
        let tmp = tempfile::tempdir().unwrap();
        let mut d = fixture(tmp.path(), true, PAGES);
        let old = hot_key(&mut d, false);
        let target = d.editor.waiting_for(false).unwrap();
        join(&mut d, false);
        if mode < 2 {
            d.step_history(false);
            if mode == 0 {
                d.step_history(true);
                d.event(budget(256, true));
            } else {
                d.event(budget(0, true));
            }
            drain(&mut d);
            check(&d, LAST - 1);
            assert_eq!(d.editor.waiting_for(false), Some(target));
            assert_eq!(d.resources.cold.repetitions, 0);
            assert!(d.editor.waiting_for(true).is_none() && old.upgrade().is_some());
            if mode == 1 { assert!(d.message.contains("系统可用内存过低")); }
            d.step_history(true);
            check(&d, LAST);
        } else {
            if mode == 2 {
                let mut limits = d.resources.limits.clone();
                limits.scratch = 0;
                d.resources.configure(limits);
            } else {
                // Only the compact target fits. Keep the raw reverse step hot.
                d.event(budget(32, true));
            }
            wait_until(&mut d, |d| d.resources.cold.reading.is_some());
            assert_eq!(d.resources.cold.reading.as_ref().unwrap().id, target);
            assert!(d.editor.waiting_for(true).is_none() && old.upgrade().is_some());
            assert_eq!(d.editor.history_bytes(), 96 * MIB);
            d.event(budget(256, true));
            drain(&mut d);
            check(&d, LAST - 2);
        }
    }
}

#[test]
fn wide_cold_one_frame_exchanged_identity_does_not_delay_the_read() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = fixture(tmp.path(), false, PAGES);
    let old = hot_key(&mut d, false);
    let target = d.editor.waiting_for(false).unwrap();
    let stale = frame(&mut d);
    // The revision and even the outgoing pixels are the same after two
    // hot exchanges. The old receipt no longer proves the resident entry.
    d.step_history(true);
    check(&d, LAST);
    d.step_history(false);
    check(&d, LAST - 1);
    assert_ne!(d.editor.cold_snapshot(0).unwrap().0, stale);
    d.step_history(false);
    assert!(d.resources.cold.repeat.is_none() && old.upgrade().is_some());
    assert_eq!(d.resources.cold.reading.as_ref().unwrap().id, target);
    d.event(budget(256, true));
    drain(&mut d);
    check(&d, LAST - 2);
    assert!(d.resources.cold.archive(stale).is_none());
}
