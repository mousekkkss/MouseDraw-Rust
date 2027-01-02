//! Same logical samples as mousedraw-mds::tests::selection_history. Count
//! requests at the file boundary, including validation, independently of OS
//! caching. These are application bytes, not physical media measurements.
use super::*;
use std::time::Instant;

fn timed<T>(op: impl FnOnce() -> T) -> (Counts, u128, T) {
    let start = Instant::now();
    let (io, result) = count(op);
    (io, start.elapsed().as_micros(), result)
}

fn memory() -> [usize; 4] {
    let status = fs::read_to_string("/proc/self/status").unwrap();
    ["VmRSS:", "VmHWM:", "VmSize:", "VmPeak:"].map(|field| {
        status.lines().find_map(|s| s.strip_prefix(field)).unwrap()
            .split_ascii_whitespace().next().unwrap().parse().unwrap()
    })
}

#[test]
#[ignore = "one MD_A16_EDGE and MD_A16_MODE per isolated Linux process"]
fn a16_spool_counts() {
    let edge = std::env::var("MD_A16_EDGE").unwrap().parse::<u32>().unwrap();
    let mode = std::env::var("MD_A16_MODE").unwrap();
    let mode = mode.as_str();
    assert!(MODES.contains(&mode));
    assert!(matches!(edge, 4096 | 8192)
        || edge == 16384 && matches!(mode, "repeat" | "four" | "pixel"));
    let tmp = tempdir().unwrap();
    let spool = Spool::new(tmp.path(), 512 << 20).unwrap();
    let ctx = Context::standalone();
    let doc = fixture(edge, mode);
    let logical = pages(edge);
    let charge = logical * PIXELS * 2;
    let unique = distinct(edge, mode);
    let source = physical(&doc);
    assert_eq!(source, if matches!(mode, "split" | "invert") { logical } else { unique });
    let crc = check(&doc, edge, mode);
    let [start_rss, _, start_vm, _] = memory();
    let (first, freeze_us, archive) = timed(|| {
        spool.freeze_history(&doc, None, charge, &ctx).unwrap()
    });
    let disk = spool.used_bytes();
    assert_eq!(first.writes, unique);
    assert_eq!(first.written, disk);
    assert_eq!(archive.disk_bytes(), disk);
    assert_eq!(archive.page_count(), logical);
    assert_eq!(archive.restore_bytes(), charge);
    assert_eq!(archive.raw_bytes(), charge);
    let (next, again_us, again) = timed(|| {
        spool.freeze_history(&doc, Some(&archive), charge, &ctx).unwrap()
    });
    assert_eq!(again.disk_bytes(), disk);
    assert_eq!(again.restore_bytes(), charge);
    assert_eq!(spool.used_bytes(), disk);
    assert!(archive.0.pages.0.selection.iter().zip(&again.0.pages.0.selection)
        .all(|((a, record), (b, saved))| a == b && record.same_record(saved)));
    let (live, live_us, restored) = timed(|| {
        let request = again.history_read(&doc);
        assert_eq!(request.restore_bytes(), charge);
        spool.restore_history(request, &ctx, charge).unwrap()
    });
    let same = usize::from(doc.selection.as_ref().unwrap().same(restored.selection.as_ref().unwrap()));
    assert_eq!(check(&restored, edge, mode), crc);
    let weak = Arc::downgrade(doc.selection.as_ref().unwrap().shared_pages().next().unwrap().1);
    drop((doc, restored, again));
    assert!(weak.upgrade().is_none());
    let (cold, cold_us, restored) = timed(|| archive.thaw_with_limit(&ctx, charge).unwrap());
    let decoded = physical(&restored);
    assert_eq!(decoded, unique);
    assert_eq!(check(&restored, edge, mode), crc);
    for io in [first, next, live, cold] {
        // A fresh operation may only reuse a verified physical record
        // within this call. Every distinct block must still be read.
        assert!((unique..=logical).contains(&io.reads), "{io:?}");
        assert!(io.read_bytes >= disk);
    }
    for io in [next, live, cold] { assert_eq!((io.writes, io.written), (0, 0)); }
    assert_eq!((live.captures, cold.captures), (0, 0));
    drop((restored, archive));
    spool.collect();
    assert_eq!(spool.used_bytes(), 0);
    assert!(lock(&spool.disk.blocks).is_empty());
    let [_, peak_rss, _, peak_vm] = memory();
    eprintln!(
        "a16_spool edge={edge} mode={mode} pages={logical} source={source} decoded={decoded} \
         crc={crc} charge={charge} disk={disk} same_root={same} writes={} written={} \
         captures={} reads={} read_bytes={} again_captures={} again_reads={} again_bytes={} \
         live_reads={} live_bytes={} cold_reads={} cold_bytes={} \
         freeze_us={freeze_us} again_us={again_us} live_us={live_us} cold_us={cold_us} \
         start_rss_kib={start_rss} peak_rss_kib={peak_rss} start_vm_kib={start_vm} peak_vm_kib={peak_vm}",
        first.writes, first.written, first.captures, first.reads, first.read_bytes,
        next.captures, next.reads, next.read_bytes, live.reads, live.read_bytes,
        cold.reads, cold.read_bytes,
    );
}
