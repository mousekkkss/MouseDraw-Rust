//! Failures must be observable even by a caller writing directly into a
//! stream, not just hidden by the temporary-file commit.
use super::*;

#[cfg(target_os = "linux")]
#[path = "boundary.rs"]
mod boundary;

fn check_preflight(format: Format, container: usize) {
    let mut doc = Document::new(257, 2, Depth::Sixteen).unwrap();
    doc.paper = None;
    doc.active_mut().pixels.row_mut(256, 1, 257)[0] = [65521, 777, 2, 0];
    let settings = Settings { format, ..Default::default() };
    let ctx = Context::standalone();
    // The container's allowance fits. The shared renderer needs precisely
    // one byte more for its two 16-bit scanlines and fixed overhead.
    let budget = container + (256 << 10) + 2 * 257 * 8;
    let mut sink = Cursor::new(Vec::new());
    let error = write(&mut sink, &doc, &settings, budget - 1, &ctx).unwrap_err();
    assert_eq!(error, LIMIT);
    assert_eq!(sink.position(), 0);
    assert!(sink.get_ref().is_empty());

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(format!("image.{}", format.extension()));
    assert_eq!(write_file(&path, &doc, &settings, budget - 1, &ctx).err().as_deref(), Some(LIMIT));
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    write_file(&path, &doc, &settings, budget, &ctx).unwrap();
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    let fresh = interchange::open(&path, CAP, &ctx).unwrap().doc;
    assert_eq!(fresh.depth, Depth::Sixteen);
    assert_eq!(fresh.layers[0].pixels.pixel(256, 1), [65521, 777, 2, 0]);
}

#[test]
fn png_short_row_budget_does_not_write_a_header() {
    check_preflight(Format::Png, (1 << 20) + 257 * 64);
}

#[test]
fn tiff_short_row_budget_does_not_write_a_header() {
    check_preflight(Format::Tiff, (2 << 20) + 257 * 32 * 16);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "isolated Linux address-space refusal of an 8K TIFF strip"]
fn tiff_strip_pressure() {
    let case = boundary::Case {
        test: "tests::row_buffers::tiff_strip_pressure",
        name: "tiff_strip_tight",
        headroom: 1 << 20,
        request: 8192 * 32 * 8,
        file: Some("image.tiff"),
        allow_refusal: true,
        pixels: 8192 * 33,
        icc: 0,
    };
    case.run(
        || Document::new(8192, 33, Depth::Sixteen).unwrap(),
        |doc| {
            let target = std::env::current_dir().unwrap().join("image.tiff");
            let s = Settings { format: Format::Tiff, ..Default::default() };
            let error = write_file(&target, &doc, &s, CAP, &Context::standalone()).err();
            assert_eq!(error.as_deref(), Some(LIMIT));
            assert!(!target.exists());
            false
        },
        |_| unreachable!(),
    );
}
