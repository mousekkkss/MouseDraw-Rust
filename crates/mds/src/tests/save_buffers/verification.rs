//! Refuse one actual growth of the raw or encoded block workspace. This
//! affects only the calling thread and never changes read or commit limits.
use super::*;
use crate::block::{BLOB, ROOT};
use std::cell::Cell;

thread_local! {
    static REFUSE: Cell<Option<(u8, bool, usize)>> = const { Cell::new(None) };
}

pub(crate) fn request(kind: u8, packed: bool, additional: usize) -> usize {
    if let Some((target, encoded, skip)) = REFUSE.get()
        && (kind, packed) == (target, encoded)
    {
        if skip == 0 {
            REFUSE.set(None);
            return usize::MAX;
        }
        REFUSE.set(Some((kind, packed, skip - 1)));
    }
    additional
}

fn refuse<T>(kind: u8, packed: bool, skip: usize, run: impl FnOnce() -> Result<T>) -> String {
    struct Clear;
    impl Drop for Clear {
        fn drop(&mut self) { REFUSE.set(None); }
    }
    assert!(REFUSE.replace(Some((kind, packed, skip))).is_none());
    let _clear = Clear;
    let result = run();
    assert!(REFUSE.get().is_none(), "expected block allocation was never attempted");
    result.err().expect("unexpected success after refusal")
}

fn seed() -> Document {
    let mut doc = Document::new(33, 13, Depth::Sixteen).unwrap();
    doc.metadata.insert("fixture".into(), format!(r#""{}""#, "z".repeat(1500)).into());
    doc
}

fn submit(
    journal: bool, path: &Path, doc: &Document, base: Option<&Stamp>, ctx: &Context,
) -> Result<Saved> {
    if journal {
        checkpoint_log_with_limit(path, doc, base, 8, log_reservation(doc, base), ctx)
    } else {
        save_with_limit(path, doc, base, 8, save_reservation(doc, base), ctx)
    }
}

#[test]
fn both_manifest_guards_can_retry_without_marking_reads_as_saves() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("stable.mds");
    let ctx = Context::standalone();
    let doc = seed();
    let base = checkpoint(&path, &doc, None, 7, &ctx).unwrap().stamp;
    assert_eq!(base.head.root.codec, 1);
    let original = fs::read(&path).unwrap();
    let mut edit = doc.clone();
    edit.active_mut().pixels.row_mut(0, 0, 33)[0] = [119, 3, 23, 0];
    for packed in [false, true] {
        for journal in [false, true] {
            // The unlocked preflight and locked publication each read
            // the previous manifest from scratch.
            for skip in [0, 1] {
                let error = refuse(ROOT, packed, skip,
                    || submit(journal, &path, &edit, Some(&base), &ctx));
                assert!(save_allocation_refused(&error), "{error}");
                assert!(!save_needs_more_memory(&error));
                assert_eq!(fs::read(&path).unwrap(), original);
                assert_eq!(stamp(&path).unwrap(), base);
            }
        }
        for error in [
            refuse(ROOT, packed, 0, || load_for_editing(&path, LIMIT, &ctx)),
            refuse(ROOT, packed, 0, || recover(&path, &ctx)),
        ] {
            assert_eq!(error, BUDGET);
            assert!(!save_allocation_refused(&error));
        }
    }
    let saved = submit(false, &path, &edit, Some(&base), &ctx).unwrap();
    assert_eq!((saved.stamp.generation, saved.stamp.revision), (2, 8));
    assert_same(&edit, &load(&path, &ctx).unwrap().0);
    assert_same(&doc, &load_version(&path, 1, &ctx).unwrap());
}

#[test]
fn compressed_page_and_large_attachment_refusals_preserve_the_old_commit_or_no_file() {
    let ctx = Context::standalone();
    let doc = seed();
    let mut edit = doc.clone();
    edit.active_mut().pixels.row_mut(3, 8, 33)[0] = [19, 501, 54321, 0];
    edit.assets.insert("large".into(), vec![97u8; 180_000].into());
    for journal in [false, true] {
        for append in [false, true] {
            let dir = tempdir().unwrap();
            let path = dir.path().join("edit.mds");
            let base = append.then(|| checkpoint(&path, &doc, None, 7, &ctx).unwrap().stamp);
            let original = base.as_ref().map(|_| fs::read(&path).unwrap());
            let save = || submit(journal, &path, &edit, base.as_ref(), &ctx);
            for kind in [RGBA, BLOB] {
                let error = refuse(kind, true, 0, save);
                assert!(save_allocation_refused(&error), "{error}");
                assert_eq!(fs::read_dir(dir.path()).unwrap().count(), usize::from(append));
                if let Some(before) = &original {
                    assert_eq!(&fs::read(&path).unwrap(), before);
                    assert_eq!(stamp(&path).unwrap(), *base.as_ref().unwrap());
                    assert_same(&doc, &load(&path, &ctx).unwrap().0);
                } else {
                    assert!(!path.exists());
                }
            }
            let saved = save().unwrap();
            assert_eq!((saved.stamp.generation, saved.stamp.revision), (if append { 2 } else { 1 }, 8));
            assert_same(&edit, &load(&path, &ctx).unwrap().0);
            if append { assert_same(&doc, &load_version(&path, 1, &ctx).unwrap()); }
        }
    }
}

#[test]
fn limits_conflicts_bad_blocks_and_cancellation_do_not_become_allocation_retries() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("guard.mds");
    let ctx = Context::standalone();
    let doc = seed();
    let old = checkpoint(&path, &doc, None, 7, &ctx).unwrap().stamp;
    let base = submit(false, &path, &doc, Some(&old), &ctx).unwrap().stamp;
    let before = fs::read(&path).unwrap();
    let limit = save_with_limit(&path, &doc, Some(&base), 9, 0, &ctx).err().unwrap();
    assert!(save_needs_more_memory(&limit));
    let conflict = submit(false, &path, &doc, Some(&old), &ctx).err().unwrap();
    assert_eq!(conflict, CONFLICT);
    let stopped = Context::from_stop(Arc::new(std::sync::atomic::AtomicBool::new(true)));
    let cancelled = submit(false, &path, &doc, Some(&base), &stopped).err().unwrap();
    assert_eq!(cancelled, stopped.checkpoint().unwrap_err());
    assert_eq!(fs::read(&path).unwrap(), before);

    let root = base.head.root;
    let mut invalid = root;
    invalid.stored = 0;
    let format = invalid.read_with_refusal(&mut Cursor::new(&before), write::LOW_MEMORY).unwrap_err();
    assert_eq!(format, INVALID);
    let cut = &before[..root.end().unwrap() as usize - 1];
    let damaged = root.read_with_refusal(&mut Cursor::new(cut), write::LOW_MEMORY).unwrap_err();
    assert_eq!(damaged, DAMAGED);
    for error in [limit, conflict, cancelled, format, damaged] {
        assert!(!save_allocation_refused(&error), "{error}");
    }
    assert_eq!(stamp(&path).unwrap(), base);
}
