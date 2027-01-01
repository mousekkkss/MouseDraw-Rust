use super::*;
use mousedraw_canvas::{Depth, Selection, Tiles};
use mousedraw_workset::Context;
use std::collections::BTreeSet;

const CAP: usize = 64 << 20;

fn paint(editor: &mut Editor, n: u16) {
    let mut t = Tiles::default();
    t.row_mut(7, 4, 8192)[0] = match editor.doc().depth {
        Depth::Eight => [n * 257, 257, 197 * 257, 0],
        Depth::Sixteen => [0, 0, 0, 16265 + n],
    };
    editor.edit_plane("paint", t, BTreeSet::from([[0, 0]])).unwrap();
}

fn editor(depth: Depth) -> Editor {
    let mut doc = Document::new(8192, 8192, depth).unwrap();
    doc.active_mut().mask = Some(Tiles::default());
    doc.edit_mask = depth == Depth::Sixteen;
    doc.selection = Some(Selection::new(doc.dimensions(), 42651));
    doc.assets.insert("attachment".into(), vec![3, 2, 1].into());
    doc.active_mut().name = "稿".into();
    Editor::new(doc)
}

#[test]
fn refused_active_copy_and_mid_run_failure_keep_all_originals() {
    let dir = tempfile::tempdir().unwrap();
    let spool = Spool::new(dir.path(), CAP as u64).unwrap();
    let mut e = editor(Depth::Sixteen);
    let before = e.doc().current_plane().token();
    assert!(source(&e, |_| None).is_err());
    assert!(before.matches(e.doc().current_plane()));
    for n in 1..=4 { paint(&mut e, n); }
    let bytes = e.history_bytes();
    for refused in 0..4 {
        let Source::History(batch) = source(&e, |_| panic!("copied active document")).unwrap()
            else { panic!("missing history"); };
        let docs = batch.enumerate().map(|(i, (id, held))| {
            if i == refused { return Err(String::from("directory refused")); }
            assert!(i < refused, "materialized past a refusal");
            Ok((id, held.try_into_document().unwrap()))
        });
        let result = spool.freeze_owned_run(docs, None, CAP, &Context::standalone());
        assert_eq!(result.err().as_deref(), Some("directory refused"));
        assert_eq!(spool.used_bytes(), 0);
        assert_eq!(e.history_bytes(), bytes);
        assert_eq!(e.parked().count(), 0);
        assert_eq!(e.doc().current_plane().pixel(7, 4)[3], 16269);
    }
    for _ in 0..4 { assert!(e.undo()); }
    assert!(before.matches(e.doc().current_plane()));
    for _ in 0..4 { assert!(e.redo()); }
    assert_eq!(e.doc().current_plane().pixel(7, 4)[3], 16269);
}

fn drain(pool: &Scheduler, lane: Priority) {
    pool.submit(lane, 1, |_| Ok(())).unwrap().join().unwrap();
}

#[test]
fn sleeping_tabs_keep_ordered_neighbours_single_edits_and_the_active_sheet() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        let dir = tempfile::tempdir().unwrap();
        let desk = Desk::new(dir.path().to_owned(), true, None);
        let file = Project::blank(&desk.projects.root, &desk.projects.store);
        let pool = Scheduler::new(1, 8, CAP).unwrap();
        let spool = Spool::new(dir.path(), CAP as u64).unwrap();
        let mut e = editor(depth);
        let pixel = |e: &Editor| e.doc().current_plane().pixel(7, 4);
        let mut expected = vec![pixel(&e)];
        for n in 1..=3 {
            paint(&mut e, n);
            expected.push(pixel(&e));
        }
        e.edit("rename", |doc| {
            doc.active_mut().name = "完成".into();
            Ok(())
        }).unwrap();
        e.saved_revision(e.revision());
        let mut tab = Tab::background(file, e, 0.);
        let freeze = |tab: &mut Tab| {
            tab.freeze(&pool, dir.path().to_owned(), Some(spool.clone()), CAP as u64, true).unwrap();
            drain(&pool, Priority::Background);
        };
        // A budget reduction before publication must release the entire run.
        freeze(&mut tab);
        assert!(tab.accept(0).is_err());
        assert!(tab.cold.older.is_empty());
        assert_eq!(tab.body.editor_mut().unwrap().parked().count(), 0);
        for count in [3, 4] {
            freeze(&mut tab);
            assert!(tab.accept(CAP).unwrap().is_some());
            assert_eq!(tab.body.editor_mut().unwrap().parked().count(), count);
            assert_eq!(tab.cold.older.len(), count);
        }
        freeze(&mut tab);
        assert!(tab.accept(CAP).unwrap().is_some());
        assert!(!tab.resident());
        if !tab.hydrate(&pool, CAP, &desk.projects.journal_cache).unwrap() {
            drain(&pool, Priority::Interactive);
            assert!(tab.hydrate(&pool, CAP, &desk.projects.journal_cache).unwrap());
        }
        let e = tab.body.editor_mut().unwrap();
        assert!(!e.unsaved());
        assert_eq!(e.doc().active_layer().name, "完成");
        assert_eq!(pixel(e), expected[3]);
        for i in (0..4).rev() {
            let id = e.waiting_for(false).unwrap();
            let saved = tab.cold.older.remove(&id).unwrap();
            let doc = saved.thaw_with_limit(&Context::standalone(), CAP).unwrap();
            assert!(e.resume_history(false, id, doc).unwrap());
            assert_eq!(e.doc().active_layer().name, "稿");
            assert_eq!(e.doc().edit_mask, depth == Depth::Sixteen);
            assert_eq!(e.doc().selection.as_ref().unwrap().base(), 42651);
            assert_eq!(&*e.doc().assets["attachment"], &[3, 2, 1]);
            assert_eq!(pixel(e), expected[i]);
        }
        for _ in 0..4 { assert!(e.redo()); }
        assert_eq!(e.doc().active_layer().name, "完成");
        assert_eq!(pixel(e), expected[3]);
        assert!(!e.unsaved());

        // An old receipt must not evict even a clean, suspendable editor
        // when a new revision was saved before the receipt was consumed.
        e.clear_history().unwrap();
        freeze(&mut tab);
        let e = tab.body.editor_mut().unwrap();
        paint(e, 7);
        e.clear_history().unwrap();
        e.saved_revision(e.revision());
        let changed = pixel(e);
        assert_ne!(changed, expected[3]);
        assert!(e.suspendable() && !e.unsaved());
        assert!(tab.accept(CAP).unwrap().is_some());
        assert_eq!(pixel(tab.body.editor_mut().unwrap()), changed);
    }
}

#[test]
fn the_first_autosave_after_resuming_a_tab_reuses_only_unchanged_planes() {
    let dir = tempfile::tempdir().unwrap();
    let desk = Desk::new(dir.path().to_owned(), true, None);
    let mut file = Project::blank(&desk.projects.root, &desk.projects.store);
    let path = dir.path().join("tab.mds");
    let ctx = Context::standalone();
    let pool = Scheduler::new(1, 8, CAP).unwrap();
    let mut doc = Document::new(8192, 8192, Depth::Sixteen).unwrap();
    let hidden = [817, 36025, 11, 0];
    doc.active_mut().pixels.row_mut(7, 4, 8192)[0] = hidden;
    let mut mask = Tiles::default();
    mask.row_mut(129, 7, 8192)[0] = [0, 0, 0, 16267];
    doc.active_mut().mask = Some(mask);
    let editor = Editor::new(doc);
    file.base = Some(mds::save(&path, editor.doc(), None, editor.revision(), &ctx).unwrap().stamp);
    file.path = Some(path.clone());
    let mut tab = Tab::background(file, editor, 0.);
    tab.freeze(&pool, dir.path().to_owned(), None, CAP as u64, true).unwrap();
    drain(&pool, Priority::Background);
    assert!(tab.accept(CAP).unwrap().is_some() && !tab.resident());
    let cache = &desk.projects.journal_cache;
    assert!(tab.hydrate(&pool, 1, cache).is_err() && !tab.resident());
    if !tab.hydrate(&pool, CAP, cache).unwrap() {
        drain(&pool, Priority::Interactive);
        assert!(tab.hydrate(&pool, CAP, cache).unwrap());
    }
    let editor = tab.body.editor_mut().unwrap();
    assert_eq!(editor.doc().current_plane().pixel(7, 4), hidden);
    editor.edit("low bit", |d| {
        d.active_mut().pixels.row_mut(7, 4, 8192)[0][0] ^= 1;
        Ok(())
    }).unwrap();
    let saved = mds::save(&path, editor.doc(), tab.file.base.as_ref(), editor.revision(), &ctx).unwrap();
    assert_eq!((saved.stats.shared_planes, saved.stats.shared_tiles, saved.stats.encoded_tiles), (1, 1, 1));
    let (read, stamp) = mds::load(path, &ctx).unwrap();
    assert_eq!(stamp, saved.stamp);
    assert_eq!(read.current_plane().pixel(7, 4), [816, 36025, 11, 0]);
    assert_eq!(read.active_layer().mask.as_ref().unwrap().pixel(129, 7)[3], 16267);
    assert!(editor.undo());
    assert_eq!(editor.doc().current_plane().pixel(7, 4), hidden);
}
