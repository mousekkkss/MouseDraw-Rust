//! Observe only the render owner's directory copies. A selected denial is
//! passed to the copy site, never to the allocator or a different thread.
use super::*;
use std::cell::Cell;

thread_local! {
    static OBSERVER: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
}

pub(in crate::interchange::smart) fn directory_refused() -> bool {
    let Some((attempts, denied)) = OBSERVER.get() else { return false; };
    OBSERVER.set(Some((attempts + 1, denied)));
    attempts + 1 == denied
}

fn observe(denied: usize, operation: impl FnOnce()) -> usize {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) { OBSERVER.set(None); }
    }
    let _reset = Reset;
    assert!(OBSERVER.replace(Some((0, denied))).is_none());
    operation();
    OBSERVER.get().unwrap().0
}

// Construct an actual embedded source within another embedded source.
// Every directory has independent history and its own editor identity.
fn nested(root: &Path) -> (Desk, [u64; 3]) {
    let (mut d, inner) = desk(root.to_owned());
    let nested = d.editor.doc().clone();
    let ctx = Work::standalone();
    let input = smart::Source::from_document(nested.clone(), "Middle", CAP, &ctx).unwrap();
    let mut main = scene(15);
    let outer = smart::place(&mut main, input, smart::Fit::Actual, false, CAP, &ctx).unwrap();
    d.editor = Editor::new(main);
    let parent = d.projects.current.key;
    let mut state = std::mem::take(&mut d.interchange);
    state.smart.sessions.open(&mut d, outer, "Middle".into(), nested).unwrap();
    let middle = d.projects.current.key;
    state.smart.sessions.open(&mut d, inner, "Child".into(), scene(901)).unwrap();
    let child = d.projects.current.key;
    d.interchange = state;
    (d, [child, middle, parent])
}

fn changed(root: &Path) -> (Desk, [u64; 3], Vec<u8>) {
    let (mut d, keys) = nested(root);
    ink(&mut d, 61203);
    until(&mut d, |d| !d.projects.current.io.busy() && d.projects.current.io.log_path.exists());
    let log = fs::read(&d.projects.current.io.log_path).unwrap();
    (d, keys, log)
}

fn protected(d: &mut Desk, [child, middle, parent]: [u64; 3], before: &[u8]) {
    assert_eq!(d.projects.current.key, child);
    assert!(!d.interchange.smart.busy());
    assert!(d.editor.unsaved() && d.editor.can_undo());
    assert_eq!(red(d.editor.doc()), 61203);
    assert_eq!(fs::read(&d.projects.current.io.log_path).unwrap(), before);
    for key in [middle, parent] {
        let editor = d.project_editor(key).unwrap();
        assert_eq!(editor.revision(), 0);
        assert!(!editor.unsaved() && !editor.can_undo());
        assert_eq!(red(editor.doc()), 901);
    }
}

fn saved(d: &mut Desk, parent: u64) {
    until(d, |d| !d.interchange.busy() && !d.editor.unsaved()
        && !d.projects.current.io.busy());
    let path = d.projects.tabs.iter().find(|t| t.file.key == parent)
        .unwrap().file.path.as_ref().unwrap();
    let (mut doc, _) = mousedraw_mds::load(path, &Work::standalone()).unwrap();
    for _ in 0..2 {
        assert_eq!(red(&doc), 61203);
        doc = smart::source(&doc, doc.active, CAP, &Work::standalone()).unwrap().doc;
    }
    assert_eq!(red(&doc), 61203);
}

fn refuse_save(n: usize) {
    let dir = tempfile::tempdir().unwrap();
    let (mut d, keys, before) = changed(dir.path());
    let calls = observe(n, || assert!(d.smart_save()));
    assert!(d.interchange.problem.as_deref().is_some_and(|m| m.contains("内存")),
        "directory {n} was refused, but {calls} snapshots were attempted without a memory warning");
    assert_eq!(calls, n);
    protected(&mut d, keys, &before);
    assert!(d.interchange_back());
    assert!(d.smart_save());
    saved(&mut d, keys[2]);
}

#[test]
fn child_snapshot_denial_is_atomic() { refuse_save(1); }

#[test]
fn middle_snapshot_denial_is_atomic() { refuse_save(2); }

#[test]
fn root_snapshot_denial_is_atomic() { refuse_save(3); }

#[test]
fn refused_return_keeps_the_open_draft_and_only_closes_on_a_new_request() {
    let dir = tempfile::tempdir().unwrap();
    let (mut d, keys, before) = changed(dir.path());
    let calls = observe(3, || assert!(d.smart_back()));
    assert!(d.interchange.problem.as_deref().is_some_and(|m| m.contains("内存")));
    assert_eq!(calls, 3);
    protected(&mut d, keys, &before);
    assert!(d.interchange_back());
    assert!(d.smart_back());
    until(&mut d, |d| !d.interchange.busy() && d.projects.current.key == keys[1]);
    assert!(!d.interchange.smart_child(keys[0]));
    assert_eq!(red(d.editor.doc()), 61203);
}

#[test]
fn clean_save_and_return_never_request_a_directory_copy() {
    let dir = tempfile::tempdir().unwrap();
    let (mut d, keys) = nested(dir.path());
    assert_eq!(observe(1, || assert!(d.smart_save())), 0);
    assert!(d.interchange.problem.is_none());
    assert_eq!(observe(1, || assert!(d.smart_back())), 0);
    until(&mut d, |d| !d.interchange.busy() && d.projects.current.key == keys[1]);
    assert_eq!(red(d.editor.doc()), 901);
}

#[test]
fn automatic_capture_backs_off_then_retries_without_a_new_stroke() {
    let dir = tempfile::tempdir().unwrap();
    let (mut d, keys, before) = changed(dir.path());
    d.now += 5.;
    let calls = observe(2, || d.tick_interchange());
    assert_eq!(calls, 2);
    assert!(d.interchange.problem.is_none());
    protected(&mut d, keys, &before);
    d.now += 0.25;
    assert_eq!(observe(1, || d.tick_interchange()), 0);
    protected(&mut d, keys, &before);
    d.now += 10.;
    assert_eq!(observe(usize::MAX, || d.tick_interchange()), 3);
    saved(&mut d, keys[2]);
}

#[test]
fn repeated_denial_stops_automatic_work_but_manual_save_can_recover() {
    let dir = tempfile::tempdir().unwrap();
    let (mut d, keys, before) = changed(dir.path());
    d.now += 5.;
    assert_eq!(observe(1, || d.tick_interchange()), 1);
    assert!(d.interchange.problem.is_none());
    d.now += 6.;
    assert_eq!(observe(3, || d.tick_interchange()), 3);
    assert!(d.interchange.problem.as_deref().is_some_and(|s| s.contains("内存")));
    assert!(d.interchange_back());
    for _ in 0..3 {
        d.now += 60.;
        assert_eq!(observe(usize::MAX, || d.tick_interchange()), 0);
        assert!(d.interchange.problem.is_none());
    }
    protected(&mut d, keys, &before);
    assert!(d.smart_save());
    saved(&mut d, keys[2]);
}

#[test]
fn changed_ancestor_during_backoff_is_a_conflict_and_never_retried() {
    let dir = tempfile::tempdir().unwrap();
    let (mut d, keys, before) = changed(dir.path());
    d.now += 5.;
    assert_eq!(observe(2, || d.tick_interchange()), 2);
    let parent = d.project_editor(keys[2]).unwrap();
    parent.edit("修改父工程", |doc| {
        doc.active_mut().name = "新图层名".into();
        Ok(())
    }).unwrap();
    let revision = parent.revision();
    d.now += 6.;
    assert_eq!(observe(usize::MAX, || d.tick_interchange()), 2);
    assert!(d.interchange.problem.as_deref().is_some_and(|s| s.contains("已变化")));
    assert!(d.interchange_back());
    d.now += 60.;
    assert_eq!(observe(usize::MAX, || d.tick_interchange()), 0);
    assert!(d.editor.unsaved() && d.editor.can_undo());
    assert_eq!(red(d.editor.doc()), 61203);
    assert_eq!(fs::read(&d.projects.current.io.log_path).unwrap(), before);
    assert_eq!(d.project_editor(keys[1]).unwrap().revision(), 0);
    let parent = d.project_editor(keys[2]).unwrap();
    assert_eq!(parent.revision(), revision);
    assert_eq!(parent.doc().active_layer().name, "新图层名");
    assert_eq!(red(parent.doc()), 901);
}
