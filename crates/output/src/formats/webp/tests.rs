use super::*;
#[cfg(target_os = "linux")]
mod external;
use mousedraw_canvas::rgba16;
use mousedraw_workset::{Priority, Scheduler};
use std::{
    io::Cursor,
    sync::{Arc, atomic::{AtomicBool, Ordering}},
};

fn sample(i: usize) -> Pixel {
    let x = (i as u32).wrapping_mul(1962262399).wrapping_add(392923);
    let mut p = (x ^ x.rotate_left(11)).to_le_bytes();
    if i % 19 == 0 { p[3] = 0; }
    if i % 23 == 0 { p[3] = 255; }
    p
}

fn inspect(data: &[u8], size: Coord, original: &[Pixel], icc: &[u8], xmp: &[u8]) {
    assert_eq!(&data[..4], b"RIFF");
    assert_eq!(u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize, data.len() - 8);
    assert_eq!(&data[8..12], b"WEBP");
    let alpha = original.iter().any(|p| p[3] != 255);
    let mut rest = &data[12..];
    let mut next = |name: &[u8; 4]| {
        let current = rest;
        assert_eq!(&current[..4], name);
        let n = u32::from_le_bytes(current[4..8].try_into().unwrap()) as usize;
        let bytes = &current[8..8 + n];
        if n & 1 != 0 { assert_eq!(current[8 + n], 0); }
        rest = &current[8 + n + (n & 1)..];
        bytes
    };
    if !icc.is_empty() || !xmp.is_empty() {
        let ext = next(b"VP8X");
        assert_eq!(ext.len(), 10);
        assert_eq!(ext[0], u8::from(alpha) * 16 + u8::from(!icc.is_empty()) * 32
            + u8::from(!xmp.is_empty()) * 4);
        assert_eq!(&ext[1..4], &[0; 3]);
        assert_eq!(&ext[4..7], &(size[0] - 1).to_le_bytes()[..3]);
        assert_eq!(&ext[7..], &(size[1] - 1).to_le_bytes()[..3]);
    }
    if !icc.is_empty() { assert_eq!(next(b"ICCP"), icc); }
    let vp8l = next(b"VP8L");
    assert_eq!(vp8l[0], 0x2f);
    assert_eq!(vp8l[4] >> 4, u8::from(alpha));
    if !xmp.is_empty() { assert_eq!(next(b"XMP "), xmp); }
    assert!(rest.is_empty());
    let decoded = image::load_from_memory_with_format(data, image::ImageFormat::WebP)
        .unwrap().into_rgba8();
    assert_eq!([decoded.width(), decoded.height()], size);
    let first_change = decoded.as_raw().chunks_exact(4).zip(original)
        .position(|(got, expected)| got != expected);
    assert_eq!(first_change, None, "decoded RGBA changed at {size:?}");
}

fn roundtrip(size: Coord, original: &[Pixel], xmp: &[u8]) -> usize {
    let mut pixels = original.to_vec();
    let mut data = Vec::new();
    encode(&mut data, size, &mut pixels, &[], xmp, &Context::standalone()).unwrap();
    inspect(&data, size, original, &[], xmp);
    data.len()
}

#[test]
fn transparent_rgb_maximum_edges_odd_rows_and_predictor_boundaries() {
    for pixel in [[0, 0, 0, 255], [139, 213, 91, 0], [0; 4], [255; 4], [255, 0, 127, 1]] {
        roundtrip([1, 1], &[pixel], &[]);
        roundtrip([1, 1], &[pixel], b"<a/> ");
    }
    for [w, h] in [[1, 16384], [16384, 1], [3, 2], [257, 131], [513, 517]] {
        let src = (0..(w * h) as usize).map(sample).collect::<Vec<_>>();
        roundtrip([w, h], &src, &[]);
    }
}

#[test]
fn long_runs_repeated_tiles_and_multiple_full_length_references_are_compact() {
    let solid = vec![[0, 0, 0, 255]; 8193];
    assert!(roundtrip([8193, 1], &solid, &[]) < 128);
    let repeated: Vec<_> = (0..2049 * 25).map(|i| sample(i % 73)).collect();
    assert!(roundtrip([2049, 25], &repeated, &[]) < 4096);
    let vertical: Vec<_> = (0..517 * 80).map(|i| sample(i % 517)).collect();
    assert!(roundtrip([517, 80], &vertical, &[]) < 4096);
}

#[test]
fn all_copy_lengths_and_distance_edges_round_trip_within_their_alphabets() {
    for n in (1..=4096).chain([4097, 8192, 65536, 524289, 786432, 786433, 1048576]) {
        let p = prefix(n);
        assert!(p.index < if n <= 4096 { 24 } else { 40 });
        let back = if p.index < 4 {
            p.index + 1
        } else {
            let width = (p.index - 2) >> 1;
            assert_eq!(p.bits as usize, width);
            ((2 + (p.index & 1)) << width) + p.extra as usize + 1
        };
        assert_eq!(back, n);
    }
}

#[test]
fn scheduled_webp_preserves_icc_xmp_hidden_pixels_and_normal_admission() {
    use mousedraw_filters::icc::{Kind, Profile};
    let size = [143, 81];
    let src: Vec<_> = (0..(size[0] * size[1]) as usize).map(sample).collect();
    let words: Vec<_> = src.iter().copied().map(rgba16).collect();
    let mut doc = Document::new(size[0], size[1], Depth::Sixteen).unwrap();
    doc.paper = None;
    doc.active_mut().pixels.blit([0, 0], size, &words, size[0]);
    let icc = Profile::builtin(Kind::P3).bytes().unwrap();
    doc.assets.insert(interchange::ICC_KEY.to_owned(), icc.clone());
    let s = Settings {
        format: Format::WebP, embed: true, rights: "sample & <test>".to_owned(),
        contact: "校样".to_owned(), ..Default::default()
    };
    let xmp = metadata(&s);
    let cap = 64 << 20;
    let pool = Scheduler::new(1, 4, cap).unwrap();
    pool.set_parallel_limits(Some((48 << 20, 1)));
    let encoded = pool.submit(Priority::Background, cap, move |ctx| {
        assert!(bounded(ctx, words.len() * 4));
        let mut file = Cursor::new(Vec::new());
        crate::write(&mut file, &doc, &s, cap, ctx)?;
        Ok(file.into_inner())
    }).unwrap().join().unwrap();
    inspect(&encoded, size, &src, &icc, xmp.as_bytes());
    let mut expected = Vec::new();
    encode(&mut expected, size, &mut src.clone(), &icc, xmp.as_bytes(), &Context::standalone()).unwrap();
    assert!(encoded == expected);
    assert!(!bounded(&Context::standalone(), 4));
}

#[test]
fn rejected_shape_cancellation_and_midstream_write_failure_are_visible() {
    struct Stop {
        bytes: usize,
        flag: Option<Arc<AtomicBool>>,
    }
    impl Write for Stop {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            if self.bytes >= 1024 {
                if let Some(flag) = &self.flag { flag.store(true, Ordering::Release); }
                else { return Err(io::Error::other("synthetic disk full")); }
            }
            let count = data.len().min(257);
            self.bytes += count;
            Ok(count)
        }
        fn flush(&mut self) -> io::Result<()> { Ok(()) }
    }
    for size in [[0, 1], [1, 0], [1, 2], [16385, 1]] {
        let mut data = Vec::new();
        assert_eq!(encode(&mut data, size, &mut [[0; 4]], &[], &[], &Context::standalone())
            .unwrap_err(), LIMIT);
        assert!(data.is_empty());
    }
    for cancel in [true, false] {
        let flag = Arc::new(AtomicBool::new(false));
        let ctx = Context::from_stop(flag.clone());
        let mut out = Stop { bytes: 0, flag: cancel.then_some(flag) };
        let mut pixels: Vec<_> = (0..512 * 257).map(sample).collect();
        let error = encode(&mut out, [512, 257], &mut pixels, &[], &[], &ctx).unwrap_err();
        assert!(out.bytes >= 1024);
        if cancel { assert_eq!(error, ctx.checkpoint().unwrap_err()); }
        else { assert!(error.contains("synthetic disk full")); }
    }
}
