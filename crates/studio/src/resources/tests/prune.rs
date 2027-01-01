use super::*;
use mousedraw_canvas::Depth;
use mousedraw_workset::Context;
use std::cell::Cell;

// Count actual reservation requests on this test thread, independent of
// scheduler activity. Impossible capacities exercise both failure paths.
thread_local! {
    static WORK: Cell<(usize, usize, usize)> = const { Cell::new((0, 0, 0)) };
    static NEXT: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
}

pub(super) fn reset() {
    WORK.set((0, 0, 0));
}

pub(super) fn work() -> (usize, usize, usize) {
    WORK.get()
}

pub(in crate::resources) fn reservation(parked: usize, stale: usize) -> (usize, usize) {
    let (calls, keys, archives) = work();
    WORK.set((calls + 1, keys + parked, archives + stale));
    NEXT.take().unwrap_or((parked, stale))
}

#[test]
fn pruning_preserves_pending_redo_and_the_remaining_undo_chain() {
    let temp = tempfile::tempdir().unwrap();
    let spool = Spool::new(temp.path(), 8 << 20).unwrap();
    let ctx = Context::standalone();
    let mut editor = Editor::new(Document::new(64, 64, Depth::Sixteen).unwrap());
    let mut cold = ColdHistory::default();
    for _ in 0..3 {
        editor.add_layer().unwrap();
        let (id, doc) = editor.cold_candidate(0).unwrap();
        cold.accept(&mut editor, id, spool.freeze(&doc, &ctx).unwrap());
    }
    let ids: Vec<_> = editor.parked().collect();
    let undo = ids[2];
    let doc = cold.older[&undo].thaw(&ctx).unwrap();
    assert!(editor.resume_history(false, undo, doc).unwrap());
    assert_eq!(editor.doc().layers.len(), 3);

    // The pen worker has already parked the reverse step. The directory
    // still holds the consumed undo instead, despite the matching counts.
    let (redo, doc) = editor.cold_candidate(0).unwrap();
    let ready = park::Ready::default();
    assert!(ready.set(spool.freeze(&doc, &ctx).unwrap()).is_ok());
    cold.pending = Some(park::Pending::new(redo, ready));
    assert!(!cold.notice().unwrap().poll(&mut editor));
    let expected = [ids[0], ids[1], redo];
    assert!(editor.parked().eq(expected));
    assert_eq!(cold.older.len(), expected.len());
    for refused in [(usize::MAX, 1), (3, usize::MAX)] {
        NEXT.set(Some(refused));
        assert!(cold.take_expired(&editor).is_empty());
        assert!(NEXT.take().is_none());
        assert!(ids.iter().all(|id| cold.older.contains_key(id)));
        assert!(cold.archive(redo).is_some());
    }
    reset();
    let expired = cold.take_expired(&editor);
    assert_eq!(work(), (1, 3, 1));
    assert_eq!(expired.len(), 1);
    assert_eq!(expired[0].thaw(&ctx).unwrap().layers.len(), 3);
    assert!(!cold.older.contains_key(&undo));
    assert!(editor.parked().eq(expected));
    for _ in 0..64 {
        assert_eq!(cold.take_expired(&editor).capacity(), 0);
    }
    assert_eq!(work(), (1, 3, 1));

    cold.take_spill();
    let doc = cold.older[&redo].thaw(&ctx).unwrap();
    assert!(editor.resume_history(true, redo, doc).unwrap());
    assert_eq!(editor.doc().layers.len(), 4);
    assert_eq!(cold.take_expired(&editor).len(), 1);
    assert!(editor.undo());
    for (id, layers) in [(ids[1], 2), (ids[0], 1)] {
        assert_eq!(editor.waiting_for(false), Some(id));
        let doc = cold.older[&id].thaw(&ctx).unwrap();
        assert!(editor.resume_history(false, id, doc).unwrap());
        assert_eq!(editor.doc().layers.len(), layers);
    }
    assert_eq!(cold.take_expired(&editor).len(), 2);
    assert!(cold.older.is_empty());

    // A new edit discards all three parked redo steps in one batch.
    for _ in 0..3 {
        let (id, doc) = editor.cold_candidate(0).unwrap();
        cold.accept(&mut editor, id, spool.freeze(&doc, &ctx).unwrap());
    }
    editor.add_layer().unwrap();
    let (branch, doc) = editor.cold_candidate(0).unwrap();
    cold.accept(&mut editor, branch, spool.freeze(&doc, &ctx).unwrap());
    assert!(!editor.can_redo());
    assert_eq!(cold.take_expired(&editor).len(), 3);
    assert_eq!(cold.older.len(), 1);
    assert_eq!(editor.waiting_for(false), Some(branch));
    assert_eq!(cold.older[&branch].thaw(&ctx).unwrap().layers.len(), 1);
}
