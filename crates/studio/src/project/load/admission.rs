//! Distinguish time spent waiting on a live recovery scan from decoding.
//! The scan and selected file both use the regular pool and MDS readers.
use super::*;
use mousedraw_canvas::Depth;
use mousedraw_workset::Load;
use std::{sync::mpsc, time::Instant};

#[test]
#[ignore = "release contention on a synthetic project and recovery bank"]
fn selected_document_after_recovery() {
    let count: usize = std::env::var("MD_RECOVERY_COUNT").unwrap().parse().unwrap();
    assert!(matches!(count, 64 | 128 | 256));
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("recovery");
    fs::create_dir(&store).unwrap();
    let ctx = Context::standalone();
    let mut small = Document::new(128, 128, Depth::Sixteen).unwrap();
    small.metadata.insert("mousedraw.recovery.title".into(), "\"sample\"".into());
    let seed = store.join("0.mds");
    mds::checkpoint(&seed, &small, None, 8, &ctx).unwrap();
    for i in 1..count {
        fs::copy(&seed, store.join(format!("{i}.mds"))).unwrap();
    }
    let file = dir.path().join("selected.mds");
    let doc = crate::paint::layered_fixture(4096, 48, Depth::Eight, false, 0);
    let stamp = mds::save(&file, &doc, None, 1, &ctx).unwrap().stamp;
    drop(doc);
    let limit = 512 << 20;
    let pool = Scheduler::new(3, 8, limit).unwrap();
    pool.set_parallel_limits(Some((160 << 20, 1)));
    for rep in 0..3 {
        for thermal in [0, 2, 3] {
            pool.adapt(Load { thermal, ..Default::default() });
            for busy in [false, true] {
                let (go, wait) = mpsc::sync_channel(0);
                let (signal, ready) = mpsc::sync_channel(0);
                let root = store.clone();
                let budget = limit.min(mds::HISTORY_RESERVATION);
                let task = pool.submit(Priority::Background, budget, move |ctx| {
                    signal.send(()).unwrap();
                    wait.recv_timeout(Duration::from_secs(10)).unwrap();
                    scan(root, budget, ctx)
                }).unwrap();
                ready.recv_timeout(Duration::from_secs(10)).unwrap();
                let start = Instant::now();
                let submit = || {
                    let path = file.clone();
                    pool.submit(Priority::Interactive, limit, move |ctx| {
                        let read_at = Instant::now();
                        read(path, ReadMode::Library, limit, ctx).map(|result| (read_at, result))
                    }).unwrap()
                };
                let open = busy.then(&submit);
                if busy {
                    assert_eq!(pool.stats().queued, 1);
                }
                go.send(()).unwrap();
                let scans = task.join().unwrap();
                let scan_us = start.elapsed().as_micros();
                let (read_at, opened) = open.unwrap_or_else(submit).join().unwrap();
                let finish = Instant::now();
                assert_eq!(scans.len(), count);
                assert!(scans.iter().all(|v| v.title == "sample"));
                assert_eq!(opened.doc.dimensions(), [4096; 2]);
                assert_eq!(opened.doc.layers.len(), 48);
                assert_eq!(opened.base.unwrap().digest(), stamp.digest());
                println!("recovery_admit {count} {thermal} {rep} {busy} {scan_us} {} {}",
                    read_at.duration_since(start).as_micros(),
                    finish.duration_since(read_at).as_micros());
            }
        }
    }
}

#[test]
fn earlier_editable_versions_fit_the_same_budget_without_rebinding_the_original() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("versions.mds");
    let ctx = Context::standalone();
    let limit = 12 << 20;
    let mut doc = Document::new(16_384, 8192, Depth::Sixteen).unwrap();
    // Distinct pages, each with independent hidden RGB, sharing no pixel blob.
    for x in 0..128u32 {
        let pixels = &mut doc.active_mut().pixels;
        pixels.row_mut(128*x, 0, 16_384)[0] = [37, 1001 + x as u16, 15953, 0];
        pixels.row_mut(128*x, 1, 16_384)[0] = [1, 133, 50_091, 47_901];
    }
    let base = mds::checkpoint(&path, &doc, None, 1, &ctx).unwrap().stamp;
    doc.active_mut().pixels.row_mut(0, 0, 16_384)[0] = [19, 9, 23977, 1];
    let latest = mds::checkpoint(&path, &doc, Some(&base), 2, &ctx).unwrap().stamp;
    drop(doc);
    let originals = fs::read(&path).unwrap();
    let current = read(path.clone(), ReadMode::Library, limit, &ctx).unwrap();
    assert_eq!(current.base.unwrap().digest(), latest.digest());
    assert_eq!(current.doc.current_plane().pixel(0, 0), [19, 9, 23977, 1]);
    assert!(mds::load_version_with_limit(&path, 1, limit, &ctx).is_err());
    let mut copy = read(path.clone(), ReadMode::Version(1), limit, &ctx).unwrap();
    assert!(copy.base.is_none());
    for x in 0..128u32 {
        assert_eq!(copy.doc.current_plane().pixel(128*x, 0), [37, 1001 + x as u16, 15953, 0]);
        assert_eq!(copy.doc.current_plane().pixel(128*x, 1), [1, 133, 50_091, 47_901]);
    }
    copy.doc.active_mut().pixels.row_mut(0, 0, 16_384)[0] = [49, 2, 0, 17];
    let saved = dir.path().join("copy.mds");
    mds::checkpoint(&saved, &copy.doc, None, 3, &ctx).unwrap();
    let reopened = read(saved, ReadMode::Library, limit, &ctx).unwrap();
    assert_eq!(reopened.doc.current_plane().pixel(0, 0), [49, 2, 0, 17]);
    assert!(read(path.clone(), ReadMode::Version(1), 1024, &ctx).is_err());
    assert!(read(path.clone(), ReadMode::Version(3), limit, &ctx).is_err());
    assert!(originals == fs::read(&path).unwrap());
    assert_eq!(mds::stamp(&path).unwrap().digest(), latest.digest());
}

const BOX_LIMIT: usize = 12 << 20;
const BOX_AREA: [i32; 4] = [8, 17, 96, 128];

fn boxed_versions(path: &std::path::Path, ctx: &Context, large: bool) -> mds::Stamp {
    // The logical 16 MiB of RGBA cannot fit. Two short rows per page
    // leave room for the editable directory and the real box parser.
    let mut doc = Document::new(16_384, 8192, Depth::Sixteen).unwrap();
    for x in 0..128u32 {
        let pixels = &mut doc.active_mut().pixels;
        pixels.row_mut(128*x, 0, 16_384)[0] = [37, 1001 + x as u16, 15953, 0];
        pixels.row_mut(128*x, 1, 16_384)[0] = [1, 133, 50_091, 47_901];
    }
    if large {
        // A legal passive extension with many short entries. The JSON
        // check fits 12 MiB in isolation but not beside the source text.
        let samples = "0,".repeat(144_000);
        let root = format!(r#"{{"extra":{{"boxes":[],"samples":[{samples}0]}}}}"#);
        doc.metadata.insert("mds1.root".into(), root.into());
    } else {
        let mut project = mousedraw_refine::Project::default();
        let mut frame = mousedraw_refine::Frame::new(BOX_AREA);
        frame.id = "fixture".into();
        project.boxes.push(frame);
        project.write_with_limit(&mut doc, BOX_LIMIT, ctx).unwrap();
    }
    doc.metadata.insert("mousedraw.recovery.title".into(), r#""Box fixture""#.into());
    let base = mds::checkpoint(path, &doc, None, 1, ctx).unwrap().stamp;
    doc.active_mut().pixels.row_mut(0, 0, 16_384)[0] = [19, 9, 23977, 1];
    mds::checkpoint(path, &doc, Some(&base), 2, ctx).unwrap().stamp
}

fn boxed_open(mode: ReadMode) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("boxes.mds");
    let ctx = Context::standalone();
    let latest = boxed_versions(&path, &ctx, false);
    let original = fs::read(&path).unwrap();
    assert!(mds::load_with_limit(&path, BOX_LIMIT, &ctx).is_err());
    assert!(mds::load_version_with_limit(&path, 1, BOX_LIMIT, &ctx).is_err());
    // Prove admission by the native codec before going through the UI's
    // post-load checks, including the independent historical path.
    let decoded = match mode {
        ReadMode::Version(n) => mds::load_version_for_editing(&path, n, BOX_LIMIT, &ctx).unwrap(),
        _ => mds::load_for_editing(&path, BOX_LIMIT, &ctx).unwrap().0,
    };
    let root = decoded.metadata["mds1.root"].clone();
    drop(decoded);
    let opened = read(path.clone(), mode, BOX_LIMIT, &ctx).unwrap();
    assert_eq!(opened.base.as_ref(), (mode == ReadMode::Library).then_some(&latest));
    assert_eq!(opened.doc.metadata["mds1.root"], root);
    assert_eq!(opened.doc.metadata.contains_key("mousedraw.recovery.title"), mode != ReadMode::Resume);
    let project = mousedraw_refine::Project::read_with_limit(&opened.doc, BOX_LIMIT, &ctx).unwrap();
    assert_eq!(project.boxes.len(), 1);
    assert_eq!(project.boxes[0].id, "fixture");
    assert_eq!(project.boxes[0].area, BOX_AREA);
    for x in 0..128u32 {
        let expected = if x == 0 && mode != ReadMode::Version(1) {
            [19, 9, 23977, 1]
        } else {
            [37, 1001 + x as u16, 15953, 0]
        };
        assert_eq!(opened.doc.current_plane().pixel(128*x, 0), expected);
        assert_eq!(opened.doc.current_plane().pixel(128*x, 1), [1, 133, 50_091, 47_901]);
    }
    assert!(original == fs::read(&path).unwrap());
}

#[test]
fn boxed_library_keeps_the_current_stamp() { boxed_open(ReadMode::Library); }

#[test]
fn boxed_resume_keeps_an_independent_draft() { boxed_open(ReadMode::Resume); }

#[test]
fn boxed_version_keeps_the_earlier_revision() { boxed_open(ReadMode::Version(1)); }

#[test]
fn boxed_guard_reserves_the_resident_document_before_parsing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("many-nodes.mds");
    let ctx = Context::standalone();
    let latest = boxed_versions(&path, &ctx, true);
    let original = fs::read(&path).unwrap();
    let mut doc = mds::load_for_editing(&path, BOX_LIMIT, &ctx).unwrap().0;
    mousedraw_refine::sanitize_with_limit(&mut doc, BOX_LIMIT, &ctx).unwrap();
    let less = BOX_LIMIT - doc.metadata["mds1.root"].len();
    let reason = mousedraw_refine::sanitize_with_limit(&mut doc, less, &ctx).unwrap_err();
    drop(doc);
    for mode in [ReadMode::Library, ReadMode::Resume, ReadMode::Version(1)] {
        let err = read(path.clone(), mode, BOX_LIMIT, &ctx).err().expect("over budget");
        assert_eq!(err, reason);
    }
    assert_eq!(mds::stamp(&path).unwrap(), latest);
    assert!(original == fs::read(&path).unwrap());
}

#[test]
fn boxed_postload_accounting_does_not_relax_external_or_expanded_reads() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("local-only.mds");
    let ctx = Context::standalone();
    let latest = boxed_versions(&path, &ctx, false);
    let mut doc = mds::load_for_editing(&path, BOX_LIMIT, &ctx).unwrap().0;
    let bytes = || doc.current_plane().iter().map(|(_, tile)| tile.buffer_bytes()).sum::<usize>();
    let before = bytes();
    let local = mds::editable_postload_charge(&doc, BOX_LIMIT, &ctx).unwrap();
    assert!(local >= before && local < BOX_LIMIT);
    assert!(mds::document_charge(&doc, BOX_LIMIT, &ctx).unwrap() >= BOX_LIMIT);
    assert_eq!(bytes(), before);
    let strict = mousedraw_interchange::guard_native(&mut doc, BOX_LIMIT, &ctx).unwrap_err();
    assert_eq!(read(path.clone(), ReadMode::Import, BOX_LIMIT, &ctx).err(), Some(strict));
    assert!(mds::recover_with_limit(&path, BOX_LIMIT, &ctx).is_err());
    // A real expanded read must not receive the same discount.
    drop(doc);
    let (mut raw, _) = mds::load_with_limit(&path, 64 << 20, &ctx).unwrap();
    let width = raw.width;
    for x in 0..128u32 {
        // Writable pages have raw backing even if this worker preferred
        // compact storage on load. Preserve every existing sample.
        let pixel = raw.current_plane().pixel(128*x, 0);
        raw.active_mut().pixels.row_mut(128*x, 0, width)[0] = pixel;
    }
    assert!(mds::editable_postload_charge(&raw, BOX_LIMIT, &ctx).unwrap() >= BOX_LIMIT);
    assert!(mousedraw_interchange::guard_local_editable(&mut raw, BOX_LIMIT, &ctx).is_err());
    assert_eq!(mds::stamp(&path).unwrap(), latest);
}

mod spot;
