//! Unlike a brush edit already visible on the UI, an undo/redo candidate
//! belongs to the worker and has never been accepted by the user-facing
//! editor when enqueueing fails. It must not become a deferred edit.
use super::*;
use mousedraw_delta::digest;

const LIMIT: usize = 256;
const MARK: [u16; 4] = [391, 11291, 60001, 0];

fn marker(d: &Desk) -> [u16; 4] {
    d.editor.doc().current_plane().pixel(14, 9)
}

fn filled(redo: bool) -> Vec<Desk> {
    let mut ds = connected(1, Policy { mode: Mode::Manual, seconds: 60 });
    poll(&mut ds, |d| converged(d, 0) && d.iter().all(|s| state(s).handoff.eligible.len() == 1));
    // Exercise the real operation limit, not a full UI channel. Short
    // batches keep all sequence numbers distinct and the fixture small.
    let edits = LIMIT - usize::from(redo);
    for n in 1..=edits {
        ds[1].editor.edit("test", |doc| {
            if n == edits {
                doc.active_mut().pixels.row_mut(14, 9, 96)[0] = MARK;
            } else {
                doc.metadata.insert("test:step".into(), Arc::from(n.to_string()));
            }
            Ok(())
        }).unwrap();
        ds[1].submit_lan();
        if n % 6 == 0 || n == edits {
            poll(&mut ds, |d| state(&d[1]).stats.pending == n);
        }
    }
    assert_eq!(marker(&ds[1]), MARK);
    assert_eq!(state(&ds[1]).history, [128, 0]);
    if redo {
        ds[1].undo();
        poll(&mut ds, |d| state(&d[1]).stats.pending == LIMIT
            && state(&d[1]).history == [127, 1] && marker(&d[1]) == [0; 4]);
    }
    assert_eq!(state(&ds[0]).stats.revision, 0);
    assert_eq!(state(&ds[1]).stats.pending, LIMIT);
    assert!(state(&ds[1]).conflict.is_none());
    ds
}

fn refuse(ds: &mut [Desk], redo: bool) {
    let before = digest(ds[1].editor.doc()).unwrap();
    let counts = state(&ds[1]).history;
    let queued = state(&ds[1]).stats.queued_bytes;
    ds[1].lan.hint.clear();
    if redo { ds[1].redo(); } else { ds[1].undo(); }
    poll(ds, |d| d[1].lan.hint.contains("预算"));
    // The error hint precedes the actor's status publication. Use a later
    // control event as a barrier without starting an exchange of edits.
    assert!(ds[0].lan.command(Cmd::Permit(true)));
    poll(ds, |d| state(&d[1]).allowed);
    assert_eq!(state(&ds[1]).history, counts);
    assert_eq!(state(&ds[1]).stats.queued_bytes, queued);
    assert!(state(&ds[1]).conflict.is_none());
    assert_eq!(digest(ds[1].editor.doc()).unwrap(), before);
}

fn flush_committed(ds: &mut [Desk]) {
    let wanted = digest(ds[1].editor.doc()).unwrap();
    assert!(ds[1].lan.command(Cmd::Sync));
    // Let a faulty implementation finish its extra commit as well, so a
    // regression reports the exact revision instead of timing out.
    poll(ds, |d| {
        let n = state(&d[0]).stats.revision;
        n >= LIMIT as u64 && converged(d, n)
    });
    assert_eq!(state(&ds[0]).stats.revision, LIMIT as u64);
    for d in ds {
        assert_eq!(digest(d.editor.doc()).unwrap(), wanted);
    }
}

fn accepted_step(ds: &mut [Desk], redo: bool, revision: u64) {
    let (expected, counts) = if redo { (MARK, [128, 0]) } else { ([0; 4], [127, 1]) };
    if redo { ds[1].redo(); } else { ds[1].undo(); }
    poll(ds, |d| marker(&d[1]) == expected && state(&d[1]).history == counts
        && state(&d[1]).stats.pending == 1);
    assert!(ds[1].lan.command(Cmd::Sync));
    poll(ds, |d| converged(d, revision));
    assert!(ds.iter().all(|d| marker(d) == expected));
    assert_eq!(state(&ds[1]).history, counts);
}

#[test]
fn refusal_does_not_add_an_invisible_pending_history_operation() {
    let mut ds = filled(false);
    refuse(&mut ds, false);
    assert_eq!(state(&ds[1]).stats.pending, LIMIT);
}

#[test]
fn rejected_undo_cannot_remove_the_last_committed_pixel_on_immediate_sync() {
    let mut ds = filled(false);
    refuse(&mut ds, false);
    flush_committed(&mut ds);
    assert_eq!(marker(&ds[0]), MARK);
    accepted_step(&mut ds, false, LIMIT as u64 + 1);
    accepted_step(&mut ds, true, LIMIT as u64 + 2);
}

#[test]
fn rejected_redo_survives_reconnect_as_a_redo_choice_only() {
    let mut ds = filled(true);
    refuse(&mut ds, true);
    let old = state(&ds[0]).devices[0];
    let key = ds[1].projects.current.key;
    assert!(ds[1].lan.command(Cmd::Break));
    poll(&mut ds, |d| state(&d[0]).connected == 1 && state(&d[0]).devices[0] != old
        && d.iter().all(|s| state(s).handoff.eligible.len() == 1));
    assert_eq!(ds[1].projects.current.key, key);
    flush_committed(&mut ds);
    assert_eq!(marker(&ds[0]), [0; 4]);
    assert_eq!(state(&ds[1]).history, [127, 1]);
    accepted_step(&mut ds, true, LIMIT as u64 + 1);
    accepted_step(&mut ds, false, LIMIT as u64 + 2);
}
