//! Fail only the cover's first scratch request. Temporary files and samples
//! are generated here. Never change the process-wide allocator or disk quota.
use super::*;
use crate::write::{Capture, Cover};
use std::sync::atomic::{AtomicBool, Ordering};

fn capture(at: u64, disk: Option<&Path>) -> Capture<'_> {
    Capture {
        at, disk, version: write::version(1, 1), previous: None, prior: None,
        cover: Cover::Generate,
    }
}

#[test]
fn streamed_cover_matches_the_original_compositor_with_clipping_and_partial_masks() {
    let dir = tempdir().unwrap();
    let ctx = Context::standalone();
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut doc = Document::new(513, 197, depth).unwrap();
        doc.paper = (depth == Depth::Sixteen).then_some([131, 59901, 33973, 21769]);
        let mut top = Layer::empty(2, "clipped");
        top.opacity = 57113;
        top.fill_opacity = 39981;
        top.blend = Blend::Multiply;
        top.clip = true;
        top.mask = Some(Tiles::default());
        top.mask_default = 51793;
        top.mask_density = 45191;
        top.mask_enabled = true;
        for y in 0..197 {
            for x in [0, 127, 128, 235, 255, 384, 512] {
                let alpha = ((x + y) % 256) as u16 * 257;
                doc.active_mut().pixels.row_mut(x, y, 513)[0] = [257, 7967, 65535, alpha];
                top.pixels.row_mut(x, y, 513)[0] = [65535, 16705, 514, !alpha];
                if x == 128 {
                    top.mask.as_mut().unwrap().row_mut(x, y, 513)[0] = [0, 0, 0, alpha];
                }
            }
        }
        doc.layers.push(top);
        let normal = thumbnail::render(&doc, &ctx).unwrap().unwrap();
        let expected = image::load_from_memory(&normal).unwrap().to_rgba8();
        let path = dir.path().join(format!("flat-{depth:?}.mds"));
        let (result, requests) = limited(0, || save(&path, &doc, None, 1, &ctx));
        let saved = result.unwrap();
        let png = preview(&path).unwrap();
        assert_eq!(requests, [png.len()]);
        assert_eq!(saved.stats.written_bytes, saved.stamp.len());
        assert_eq!(saved.stamp.head.preview.unwrap().digest, block::digest(block::THUMB, &png));
        assert_eq!(image::load_from_memory(&png).unwrap().to_rgba8(), expected);
        assert_same(&doc, &load(&path, &ctx).unwrap().0);
    }
}

#[test]
fn groups_styles_and_feather_refuse_instead_of_saving_a_flattened_approximation() {
    let ctx = Context::standalone();
    let dir = tempdir().unwrap();
    let mut styled = Document::new(127, 97, Depth::Sixteen).unwrap();
    styled.active_mut().pixels.row_mut(12, 17, 127)[0] = [65535; 4];
    let mut feathered = styled.clone();
    styled.active_mut().metadata.insert(mousedraw_canvas::effect::OLD_ROW.into(),
        r##"{"style":{"items":[{"id":"s","kind":"stroke","size":7,"side":"outside","color":"#32BD5D"}]}}"##.into());
    assert!(mousedraw_canvas::style::present(&styled));
    let row = feathered.active_mut();
    row.mask = Some(Tiles::default());
    row.mask_enabled = true;
    row.set_mask_feather(3.25).unwrap();
    assert_ne!(row.mask_halo(), 0);
    for (index, doc) in [scene(), styled, feathered].into_iter().enumerate() {
        let path = dir.path().join(format!("unsupported-{index}.mds"));
        let base = checkpoint(&path, &doc, None, 1, &ctx).unwrap().stamp;
        let bytes = fs::read(&path).unwrap();
        let (status, requests) = limited(0, || save(&path, &doc, Some(&base), 2, &ctx));
        assert_eq!(requests.len(), 1);
        assert_eq!(status.err().unwrap(), write::LOW_MEMORY);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert_eq!(stamp(&path).unwrap(), base);
        assert_same(&doc, &load(&path, &ctx).unwrap().0);
    }
}

#[test]
fn fragments_and_interruption_preserve_shifted_offsets_digest_and_readback_checks() {
    #[derive(Default)]
    struct Fragments {
        data: Vec<u8>,
        interrupted: bool,
    }
    impl Write for Fragments {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if !self.interrupted {
                self.interrupted = true;
                return Err(std::io::ErrorKind::Interrupted.into());
            }
            if self.data.len() < PNG { assert!(bytes.len() <= 384 * 4 + 6); }
            let n = bytes.len().min(37);
            self.data.extend_from_slice(&bytes[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    const PNG: usize = 384 * (384 * 4 + 6) + 63;
    let ctx = Context::standalone();
    let mut doc = Document::new(4096, 4096, Depth::Sixteen).unwrap();
    doc.paper = Some([9573, 54223, 119, 32197]);
    let shift = (1_u64 << 34) + 17;
    let mut sink = Fragments::default();
    let (result, attempts) = limited(0, || write::stage(&mut sink, &doc, capture(shift, None), &ctx));
    let staged = result.unwrap();
    assert_eq!(attempts, [PNG]);
    let preview = staged.head.preview.unwrap();
    assert_eq!((preview.at, preview.kind, preview.codec), (shift, block::THUMB, 0));
    assert_eq!((preview.raw as usize, preview.stored as usize), (PNG, PNG));
    assert_eq!(preview.end().unwrap(), staged.head.root.at);
    assert_eq!(staged.stats.encoded_blocks, 2);
    assert_eq!(staged.stats.encoded_tiles, 0);
    let mut data = sink.data;
    assert_eq!(staged.stats.written_bytes, data.len() as u64);
    assert_eq!(staged.head.root.end().unwrap(), shift + data.len() as u64);
    assert_eq!(preview.digest, block::digest(block::THUMB, &data[..PNG]));
    staged.verify(&mut Cursor::new(&data), shift, &ctx).unwrap();
    assert_eq!(staged.verify(&mut Cursor::new(&data), shift + 1, &ctx).unwrap_err(), INVALID);
    for offset in [0, 40, 43, block::RAW_WINDOW, PNG - 20, PNG - 1] {
        data[offset] ^= 1;
        assert_eq!(staged.verify(&mut Cursor::new(&data), shift, &ctx).unwrap_err(), DAMAGED);
        data[offset] ^= 1;
        assert_eq!(staged.verify(&mut Cursor::new(&data[..offset]), shift, &ctx).unwrap_err(), DAMAGED);
    }
    staged.verify(&mut Cursor::new(&data), shift, &ctx).unwrap();

    let dir = tempdir().unwrap();
    let absent = dir.path().join("not-created");
    for (case, plan) in [
        ("offset overlapping a commit slot", capture(START - 1, None)),
        ("overflowing cover end", capture(u64::MAX - PNG as u64 + 1, None)),
        ("missing staging directory", capture(START, Some(&absent))),
    ] {
        let mut dst = Vec::new();
        let (status, _) = limited(0, || write::stage(&mut dst, &doc, plan, &ctx));
        assert!(status.is_err(), "accepted {case}");
        assert!(dst.is_empty(), "wrote {} bytes before rejecting {case}", dst.len());
    }
}

#[test]
fn staging_checks_the_actual_directory_before_writing_a_tile_or_streaming_a_cover() {
    let dir = tempdir().unwrap();
    let ctx = Context::standalone();
    let mut doc = Document::new(53, 19, Depth::Sixteen).unwrap();
    doc.active_mut().pixels.row_mut(0, 0, 53)[0] = [727, 101, 311, 451];
    let existing = dir.path().join("ordinary-file");
    fs::write(&existing, b"unchanged").unwrap();
    let missing = dir.path().join("missing");
    let stage = |path: &Path| {
        let mut dst = Vec::new();
        let (status, attempts) = limited(0, ||
            write::stage(&mut dst, &doc, capture(START, Some(path)), &ctx));
        (status, attempts, dst)
    };
    for (case, path) in [("missing", &missing), ("regular file", &existing)] {
        let (status, attempts, dst) = stage(path);
        assert!(status.is_err(), "accepted {case} as staging directory");
        assert!(dst.is_empty(), "wrote a tile for {case}");
        assert!(attempts.is_empty(), "reached the cover for {case}");
    }
    assert!(!missing.try_exists().unwrap());
    assert_eq!(fs::read(&existing).unwrap(), b"unchanged");
    let (status, attempts, dst) = stage(dir.path());
    let staged = status.unwrap();
    assert_eq!(attempts, [19 * (53 * 4 + 6) + 63]);
    assert_eq!(staged.stats.encoded_tiles, 1);
    staged.verify(&mut Cursor::new(dst), START, &ctx).unwrap();
}

#[test]
fn full_zero_and_cancelled_streams_never_issue_a_commit_slot() {
    struct Sink {
        data: Cursor<Vec<u8>>,
        remaining: usize,
        stop: Option<Arc<AtomicBool>>,
        full: bool,
    }
    impl Seek for Sink {
        fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> { self.data.seek(pos) }
    }
    impl Write for Sink {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self.remaining == 0 {
                assert!(self.stop.is_none(), "continued writing after cancellation");
                if self.full { return Err(std::io::ErrorKind::StorageFull.into()); }
                return Ok(0);
            }
            let n = bytes.len().min(self.remaining);
            self.data.write_all(&bytes[..n])?;
            self.remaining -= n;
            if self.remaining == 0 && let Some(stop) = &self.stop {
                stop.store(true, Ordering::Release);
            }
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    let doc = Document::new(53, 19, Depth::Eight).unwrap();
    let png = 19 * (4 * 53 + 6) + 63;
    for (cut, full, cancel) in [(9, true, false), (53, false, false), (73, false, true),
                                 (png - 1, true, false), (png, false, true)] {
        let stop = Arc::new(AtomicBool::new(false));
        let ctx = Context::from_stop(stop.clone());
        let mut sink = Sink { data: Cursor::default(), remaining: cut, full, stop: cancel.then_some(stop) };
        let (result, requests) = limited(0, ||
            write_snapshot(&mut sink, &doc, 3, snapshot_reservation(&doc), &ctx));
        assert_eq!(requests, [png]);
        assert_eq!(result.unwrap_err(), if cancel { ctx.checkpoint().unwrap_err() } else { DISK.into() });
        let bytes = sink.data.into_inner();
        assert_eq!(bytes.len(), START as usize + cut);
        assert!(bytes[..START as usize].iter().all(|&b| b == 0));
        assert!(Head::read(&mut Cursor::new(bytes)).is_err());
    }
}
