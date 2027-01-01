use super::*;
#[path = "address.rs"]
mod address;

fn recover() {
    let doc = example();
    let small = preview(&doc, &Settings::default(), 135, CAP, &Context::standalone()).unwrap();
    assert_eq!([small.width, small.height], doc.dimensions());
    assert_eq!(small.rgba[..4], rgba8([6, 7, 8, 0]));
    assert_eq!(small.rgba[small.rgba.len()-4..], rgba8([17, 333, 61512, 17361]));
}

#[test]
#[ignore = "Linux RLIMIT_AS in fresh subprocesses, one encoder per process"]
fn compressed_refusal() {
    let test = "tests::reserve::compressed_refusal";
    for (case, format, w, h, stride) in [
        ("jpeg", Format::Jpeg, 8192, 8192, 3),
        ("webp", Format::WebP, 4096, 3072, 4),
    ] {
        address::isolated(test, case, w as usize * h as usize * stride, || {
            let mut doc = Document::new(w, h, Depth::Sixteen).unwrap();
            doc.paper = None;
            let settings = Settings { format, ..Default::default() };
            let path = std::env::current_dir().unwrap().join(format!("image.{}", format.extension()));
            // The hard *operation* budget admits the normal full frame.
            // Only the process address limit prevents its reservation.
            let result = write_file(&path, &doc, &settings, 512 << 20, &Context::standalone());
            assert_eq!(result.err().as_deref(), Some(LIMIT));
            assert!(!path.exists());
            recover();
        });
    }
}

#[test]
#[ignore = "Linux RLIMIT_AS in a fresh preview process"]
fn preview_refusal() {
    address::isolated("tests::reserve::preview_refusal", "preview", 16 << 20, || {
        let doc = Document::new(2048, 2048, Depth::Sixteen).unwrap();
        let result = preview(&doc, &Settings::default(), 2048, CAP, &Context::standalone());
        assert_eq!(result.err().as_deref(), Some(LIMIT));
        recover();
    });
}
