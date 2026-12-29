use super::*;
use std::time::Instant;
fn drain(d: &mut Desk) {
    let start = Instant::now();
    while d.resources.cold.busy() {
        d.poll_resources();
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "history task stalled"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
}
#[test]
fn old_steps_survive_while_the_document_stays_editable() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(tmp.path().to_owned(), false, None);
    d.editor
        .edit("色点", |doc| {
            doc.active_mut().pixels.row_mut(16, 31, 1920)[0] = [99, 88, 77, 65535];
            Ok(())
        })
        .unwrap();
    for _ in 0..6 {
        d.editor.add_layer().unwrap();
    }
    for _ in 0..2 {
        d.resources.begin_spill(&d.editor, &d.data, false).unwrap();
        drain(&mut d);
    }
    assert_eq!(d.resources.cold.older.len(), 2);
    for _ in 0..5 {
        d.undo();
    }
    d.undo();
    assert!(d.resources.cold.busy());
    d.undo();
    drain(&mut d);
    assert_eq!(d.editor.revision(), 0);
    assert_eq!(d.editor.doc().stored_tiles(), 0);
    d.redo();
    assert_eq!(
        d.editor.doc().active_layer().pixels.pixel(16, 31),
        [99, 88, 77, 65535]
    );
    assert!(!d.resources.cold.busy());
}
#[test]
fn disk_budget_failure_keeps_the_original_state() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(tmp.path().to_owned(), true, None);
    for _ in 0..5 {
        d.editor.add_layer().unwrap();
    }
    d.resources.limits.path = "relative".into();
    assert!(d.resources.begin_spill(&d.editor, &d.data, false).is_err());
    assert!(d.editor.parked().next().is_none());
    assert!(d.editor.undo());
    assert_eq!(d.editor.doc().layers.len(), 5);
}
#[test]
fn interrupted_thaw_cannot_overwrite_newer_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let mut d = Desk::new(tmp.path().to_owned(), false, None);
    for _ in 0..5 {
        d.editor.add_layer().unwrap();
    }
    d.resources.begin_spill(&d.editor, &d.data, false).unwrap();
    drain(&mut d);
    for _ in 0..5 {
        d.undo();
    }
    assert!(d.resources.cold.reading.is_some());
    d.editor.add_layer().unwrap();
    let wanted = d.editor.revision();
    drain(&mut d);
    assert_eq!(d.editor.revision(), wanted);
    assert!(!d.editor.can_redo());
}
#[test]
fn android_does_not_share_or_honor_external_scratch_paths() {
    let mut b = Budget::default_for(true);
    b.path = "/custom".into();
    b.ram = 0;
    b.steps = 50000;
    let b = b.validated(true);
    assert_eq!((b.ram, b.steps), (128, 2048));
    assert!(b.path.is_empty());
}
