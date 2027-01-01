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
