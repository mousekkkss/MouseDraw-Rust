use super::*;
use crate::palette::bounded;
use std::sync::atomic::{AtomicBool, Ordering};

// Compression and IDAT boundaries can vary between the PNG crate's two
// encoders. Require byte-identical metadata and every unpacked index.
fn envelope(data: &[u8]) -> Vec<u8> {
    let mut out = data[..8].to_vec();
    let mut rest = &data[8..];
    while !rest.is_empty() {
        let n = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        let (chunk, after) = rest.split_at(n + 12);
        if &chunk[4..8] != b"IDAT" { out.extend_from_slice(chunk); }
        rest = after;
    }
    out
}

pub(super) fn identical(a: &[u8], b: &[u8]) {
    assert_eq!(envelope(a), envelope(b));
    let mut x = png::Decoder::new(Cursor::new(a)).read_info().unwrap();
    let mut y = png::Decoder::new(Cursor::new(b)).read_info().unwrap();
    assert_eq!(x.info().color_type, png::ColorType::Indexed);
    for _ in 0..x.info().height {
        assert_eq!(x.next_row().unwrap().unwrap().data(), y.next_row().unwrap().unwrap().data());
    }
    x.finish().unwrap();
    y.finish().unwrap();
}

fn force(doc: &Document, s: &Settings, keep: bool) {
    let ctx = Context::standalone();
    let mut out = Vec::new();
    bounded::write(&mut out, doc, s, CAP, dimensions(doc, s, &ctx).unwrap(), &ctx,
        keep.then_some(CAP)).unwrap();
    assert_eq!(bounded::PASSES.with(std::cell::Cell::get), if keep { 1 } else { 2 });
    identical(&output(doc, s, CAP).unwrap(), &out);
}

#[test]
fn exact_palette_switch_and_icc_keep_the_complete_png_envelope() {
    let s = Settings { indexed: true, ..Default::default() };
    for n in [0, 1, 7, 255, 256, 257, 258] {
        let doc = few(n);
        for keep in [false, true] { force(&doc, &s, keep); }
    }
    let mut doc = fixture([319, 255], 3);
    use mousedraw_filters::icc::{Kind, Profile};
    doc.assets.insert(interchange::ICC_KEY.into(), Profile::builtin(Kind::P3).bytes().unwrap());
    let s = Settings { embed: true, rights: "proof <&>".into(), contact: "sample".into(),
        image: Some([47, 32]), canvas: Some([51, 29]), area: Some([-7, 13, 331, 250]), ..s };
    for keep in [false, true] { force(&doc, &s, keep); }
}

#[test]
fn automatic_one_and_two_passes_keep_the_off_stride_transition_and_error_rows() {
    let mut doc = fixture([1031, 523], 1);
    // Sample step 2, odd row length. The first reduced pixel lands at
    // offset 257 and aliases the first entry of the exact prefix.
    for i in 0..258 {
        let p = if i == 257 { [5, 3, 7, 9] } else { [i as u8, (i >> 8) as u8, 0, 31] };
        doc.active_mut().pixels.row_mut(i, 0, 1031)[0] = rgba16(p);
    }
    for dither in [true, false] {
        let s = Settings { indexed: true, dither, ..Default::default() };
        bounded::PASSES.with(|n| n.set(0));
        let ordinary = output(&doc, &s, CAP).unwrap();
        assert_eq!(bounded::PASSES.with(std::cell::Cell::get), 0);
        for (mib, passes) in [(23, 1), (21, 2)] {
            let limited = output(&doc, &s, mib << 20).unwrap();
            assert_eq!(bounded::PASSES.with(std::cell::Cell::get), passes);
            identical(&ordinary, &limited);
        }
        assert_eq!(output(&doc, &s, 20 << 20).unwrap_err(), LIMIT);
        let gif = Settings { format: Format::Gif, ..s };
        assert_eq!(output(&doc, &gif, 21 << 20).unwrap_err(), LIMIT);
    }
}

struct Interrupted<'a> {
    file: &'a mut File,
    written: usize,
    cancel: Option<Arc<AtomicBool>>,
}
impl Write for Interrupted<'_> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.written >= 2048 {
            match &self.cancel {
                Some(flag) => flag.store(true, Ordering::Release),
                None => return Err(std::io::Error::other("synthetic disk full")),
            }
        }
        let n = self.file.write(data)?;
        self.written += n;
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> { self.file.flush() }
}

#[test]
fn interrupted_index_stream_propagates_failure_and_existing_files_are_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.png");
    std::fs::write(&path, b"existing").unwrap();
    let doc = fixture([1031, 523], 1);
    let s = Settings { indexed: true, dither: false, ..Default::default() };
    let cap = 21 << 20;
    assert!(crate::write_file(&path, &doc, &s, cap, &Context::standalone()).is_err());
    for cancel in [false, true] {
        let flag = Arc::new(AtomicBool::new(false));
        let ctx = Context::from_stop(flag.clone());
        let mut tmp = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        let mut out = Interrupted { file: tmp.as_file_mut(), written: 0, cancel: cancel.then_some(flag) };
        let result = crate::palette::write(&mut out, &doc, &s, cap, &ctx);
        assert!(out.written >= 2048 && result.is_err());
        if cancel { assert_eq!(result.unwrap_err(), ctx.checkpoint().unwrap_err()); }
        drop(tmp);
        assert_eq!(std::fs::read(&path).unwrap(), b"existing");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
