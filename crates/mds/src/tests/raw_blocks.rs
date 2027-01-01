//! Synthetic pressure at the Snappy reservation only. No allocator changes
//! or process-wide limits are needed to exercise the on-disk fallback.
use super::*;
use crate::block::{BLOB, PART, RAW_WINDOW, ROOT, digest};
use crate::write::{Capture, Cover};
use std::{
    cell::Cell,
    sync::atomic::{AtomicBool, Ordering},
};

thread_local! {
    static PACK_LIMIT: Cell<usize> = const { Cell::new(usize::MAX) };
}

pub(crate) fn packed_request(n: usize) -> usize {
    if n > PACK_LIMIT.get() { usize::MAX } else { n }
}

pub(crate) fn packed_limit<T>(limit: usize, run: impl FnOnce() -> T) -> T {
    struct Restore(usize);
    impl Drop for Restore {
        fn drop(&mut self) { PACK_LIMIT.set(self.0); }
    }
    let _restore = Restore(PACK_LIMIT.replace(limit));
    run()
}

pub(crate) fn attached() -> Document {
    let mut doc = Document::new(17, 13, Depth::Sixteen).unwrap();
    // Identical full parts plus a partial final part below one I/O window.
    let data = (0..2 * PART + 12347).map(|i| (i as u8).wrapping_mul(47)).collect();
    doc.assets.insert("source".into(), data);
    doc
}

#[test]
fn compression_only_falls_back_on_allocation_failure_and_keeps_exact_part_identity() {
    let dir = tempdir().unwrap();
    let ctx = Context::standalone();
    let doc = attached();
    let max = snap::raw::max_compress_len(PART);
    for (i, (limit, codecs)) in [
        (max, [1, 1, 1]), (max - 1, [0, 0, 1]), (8192, [0, 0, 0]),
    ].into_iter().enumerate() {
        let path = dir.path().join(format!("version-{i}.mds"));
        let saved = packed_limit(limit, || save_with_limit(&path, &doc, None, 1, 16 << 20, &ctx)).unwrap();
        let parts = &saved.stamp.cache.as_ref().unwrap().assets["source"].parts.parts;
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0], parts[1]);
        assert!(saved.stats.deduplicated_blocks >= 1);
        let file = fs::read(&path).unwrap();
        assert_eq!(file.len() as u64, saved.stats.written_bytes);
        for ((part, bytes), codec) in parts.iter().zip(doc.assets["source"].chunks(PART)).zip(codecs) {
            assert_eq!(part.codec, codec);
            assert_eq!(part.digest, digest(BLOB, bytes));
            assert_eq!(part.raw as usize, bytes.len());
            if codec == 0 {
                assert_eq!(part.stored, part.raw);
                assert_eq!(&file[part.at as usize..part.end().unwrap() as usize], bytes);
            } else {
                assert!(part.stored < part.raw);
            }
        }
        let (reopened, base) = load(&path, &ctx).unwrap();
        assert_eq!(base, saved.stamp);
        assert_same(&doc, &reopened);
        let next = checkpoint_log(&path, &reopened, Some(&base), 2, &ctx).unwrap();
        assert_eq!(next.stats.shared_assets, 1);
        assert_same(&doc, &load(&path, &ctx).unwrap().0);
        assert_same(&doc, &load_version(&path, 1, &ctx).unwrap());
    }
}

#[test]
fn uncompressed_large_manifest_and_tiles_round_trip_without_bypassing_output_limits() {
    let ctx = Context::standalone();
    let mut doc = scene();
    doc.metadata.insert("large".into(), "abc".repeat(63115).into());
    let normal = encode_embedded(&doc, 1 << 20, &ctx).unwrap();
    let raw = packed_limit(8192, || encode_embedded(&doc, 4 << 20, &ctx)).unwrap();
    let head = Head::read(&mut Cursor::new(&raw)).unwrap();
    assert_eq!(head.root.codec, 0);
    assert!(head.root.raw as usize > mousedraw_canvas::tiles::BYTES);
    assert!(raw.len() > normal.len());
    assert_same(&doc, &decode(&raw, &ctx).unwrap());
    let refused = packed_limit(8192, || encode_embedded(&doc, normal.len(), &ctx));
    assert!(refused.unwrap_err().contains("内存预算"));
}

#[test]
fn raw_verification_checks_range_length_codec_and_the_type_prefix() {
    let ctx = Context::standalone();
    let data = vec![47; RAW_WINDOW + 7];
    let len = data.len() as u32;
    let block = Block {
        at: START + 97, stored: len, raw: len, codec: 0, kind: BLOB, digest: digest(BLOB, &data),
    };
    let end = block.end().unwrap();
    let mut window = [0; RAW_WINDOW];
    let mut input = Cursor::new(&data);
    for (bad, origin, upper) in [
        (Block { at: START - 1, ..block }, 0, end),
        (Block { at: u64::MAX, ..block }, 0, u64::MAX),
        (Block { stored: len - 1, ..block }, 0, end),
        (Block { stored: 0, raw: 0, ..block }, 0, end),
        (Block { stored: PART as u32 + 1, raw: PART as u32 + 1, ..block }, 0, u64::MAX),
        (Block { codec: 1, stored: len - 1, ..block }, 0, end),
        (Block { kind: 0, ..block }, 0, end),
        (block, block.at + 1, end),
        (block, block.at, end - 1),
    ] {
        assert_eq!(bad.verify_raw(&mut input, origin, upper, &mut window, &ctx).unwrap_err(), INVALID);
        assert_eq!(input.position(), 0);
    }
    let wrong_kind = Block { kind: ROOT, ..block };
    assert_eq!(wrong_kind.verify_raw(&mut input, block.at, end, &mut window, &ctx).unwrap_err(), DAMAGED);
    block.verify_raw(&mut input, block.at, end, &mut window, &ctx).unwrap();
    assert_eq!(input.position(), data.len() as u64);
}

fn capture(at: u64) -> Capture<'static> {
    Capture {
        at, version: write::version(1, 1), previous: None, prior: None,
        cover: Cover::Skip, disk: None,
    }
}

#[test]
fn shifted_readback_is_bounded_and_detects_damage_short_reads_and_cancellation() {
    struct Source<'a> {
        input: Cursor<&'a [u8]>,
        stop: Option<Arc<AtomicBool>>,
    }
    impl Seek for Source<'_> {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> { self.input.seek(pos) }
    }
    impl Read for Source<'_> {
        fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
            assert!(bytes.len() <= RAW_WINDOW);
            // Deliberately short reads even on the happy path.
            let n = bytes.len().min(2813);
            let n = self.input.read(&mut bytes[..n])?;
            if let Some(stop) = &self.stop { stop.store(true, Ordering::Release); }
            Ok(n)
        }
    }
    let ctx = Context::standalone();
    let doc = attached();
    let mut bytes = vec![5; 23];
    let shift = (1u64 << 34) + 17;
    let start = shift + bytes.len() as u64;
    let staged = packed_limit(8192, || write::stage(&mut bytes, &doc, capture(start), &ctx)).unwrap();
    let first = staged.cache.assets["source"].parts.parts[0];
    assert_eq!((first.at, first.codec), (start, 0));
    let mut source = Source { input: Cursor::new(&bytes), stop: None };
    staged.verify(&mut source, shift, &ctx).unwrap();
    assert_eq!(source.input.position(), bytes.len() as u64);
    assert_eq!(staged.verify(&mut source, start + 1, &ctx).unwrap_err(), INVALID);
    let stop = Arc::new(AtomicBool::new(false));
    let cancelled = Context::from_stop(stop.clone());
    source.stop = Some(stop);
    let err = staged.verify(&mut source, shift, &cancelled).unwrap_err();
    assert_eq!(err, cancelled.checkpoint().unwrap_err());
    assert_eq!(source.input.position(), 23 + RAW_WINDOW as u64);

    for off in [0, RAW_WINDOW - 1, RAW_WINDOW, PART / 2, PART - 1, PART + 12346] {
        let offset = 23 + off;
        bytes[offset] ^= 1;
        assert_eq!(staged.verify(&mut Cursor::new(&bytes), shift, &ctx).unwrap_err(), DAMAGED);
        bytes[offset] ^= 1;
        let mut truncated = Cursor::new(&bytes[..offset]);
        assert_eq!(staged.verify(&mut truncated, shift, &ctx).unwrap_err(), DAMAGED);
    }
    staged.verify(&mut Cursor::new(&bytes), shift, &ctx).unwrap();
}

#[test]
fn a_cancelled_or_full_raw_sink_never_produces_a_complete_stage() {
    struct Sink {
        accepted: usize,
        stop: Option<Arc<AtomicBool>>,
    }
    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            assert!(bytes.len() <= RAW_WINDOW);
            if self.accepted != 0 {
                return Err(std::io::ErrorKind::StorageFull.into());
            }
            self.accepted += bytes.len();
            if let Some(stop) = &self.stop { stop.store(true, Ordering::Release); }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let doc = attached();
    for cancel in [false, true] {
        let stop = Arc::new(AtomicBool::new(false));
        let ctx = Context::from_stop(stop.clone());
        let mut sink = Sink { accepted: 0, stop: cancel.then_some(stop) };
        let status = packed_limit(8192, || write::stage(&mut sink, &doc, capture(START), &ctx));
        assert_eq!(sink.accepted, RAW_WINDOW);
        let err = status.err().unwrap();
        if cancel { assert_eq!(err, ctx.checkpoint().unwrap_err()); }
        else { assert_eq!(err, DISK); }
    }
}
