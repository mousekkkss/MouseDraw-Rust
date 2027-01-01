use super::*;
use mousedraw_canvas::rgba16;
use mousedraw_filters::icc::{Kind, Profile};
use std::sync::Arc;
#[path = "boundary.rs"]
mod boundary;

const ICC: usize = 8 << 20;

// Append a private binary tag to a genuine RGB profile. The time is
// fixed so the unbounded verifier can regenerate all 8 MiB independently.
fn profile() -> Arc<[u8]> {
    let base = Profile::builtin(Kind::Srgb).bytes().unwrap();
    let n = u32::from_be_bytes(base[128..132].try_into().unwrap()) as usize;
    let end = 132 + n * 12;
    let mut bytes = Vec::with_capacity(ICC);
    bytes.extend_from_slice(&base[..end]);
    bytes[..4].copy_from_slice(&(ICC as u32).to_be_bytes());
    bytes[128..132].copy_from_slice(&((n + 1) as u32).to_be_bytes());
    for (i, v) in [2025u16, 1, 2, 3, 4, 5].into_iter().enumerate() {
        bytes[24 + 2*i..26 + 2*i].copy_from_slice(&v.to_be_bytes());
    }
    for item in bytes[132..].chunks_exact_mut(12) {
        let offset = u32::from_be_bytes(item[4..8].try_into().unwrap());
        item[4..8].copy_from_slice(&(offset + 12).to_be_bytes());
    }
    let start = base.len() + 12;
    bytes.extend_from_slice(b"mdpp");
    bytes.extend_from_slice(&(start as u32).to_be_bytes());
    bytes.extend_from_slice(&((ICC - start) as u32).to_be_bytes());
    bytes.extend_from_slice(&base[end..]);
    bytes.extend_from_slice(b"data\0\0\0\0\0\0\0\x01");
    bytes.resize(ICC, 37);
    let result = Arc::<[u8]>::from(bytes);
    Profile::import(result.clone(), "synthetic").unwrap();
    result
}

fn sample(i: usize) -> [u8; 4] {
    let x = (i as u32).wrapping_mul(1664525).wrapping_add(1013904223);
    let [r, g, b, a] = x.to_le_bytes();
    [r, g, b, if i % 31 == 0 { 0 } else { a }]
}

fn scene(side: u32) -> Document {
    let mut doc = Document::new(side, side, Depth::Sixteen).unwrap();
    doc.paper = None;
    let pixels = (0..(side * side) as usize).map(|i| rgba16(sample(i))).collect::<Vec<_>>();
    doc.active_mut().pixels.blit([0, 0], [side, side], &pixels, side);
    doc.assets.insert(interchange::ICC_KEY.into(), profile());
    doc
}

fn inspect(path: &Path, side: u32) {
    let bytes = std::fs::read(path).unwrap();
    let mut rest = &bytes[12..];
    let mut found = 0;
    let expected = profile();
    while !rest.is_empty() {
        let n = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
        if &rest[..4] == b"ICCP" {
            assert!(&rest[8..8 + n] == expected.as_ref(), "changed embedded ICC");
            found += 1;
        }
        rest = &rest[8 + n + (n & 1)..];
    }
    assert_eq!(found, 1);
    let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::WebP)
        .unwrap().into_rgba8();
    assert_eq!(image.dimensions(), (side, side));
    for (i, p) in image.pixels().enumerate() { assert_eq!(p.0, sample(i)); }
}

#[test]
#[ignore = "two WebP sizes, each with a fresh Linux process for the control and the 4 MiB margin"]
fn large_icc() {
    for (name, side, spare) in [
        ("icc_128_control", 128u32, 32usize), ("icc_128_tight", 128, 4),
        ("icc_384_control", 384, 32), ("icc_384_tight", 384, 4),
    ] {
        let pixels = (side * side) as usize;
        let case = boundary::Case {
            test: "tests::postframe::large_icc", name, request: ICC, file: Some("image.webp"),
            pixels, icc: ICC, headroom: pixels * 4 + (spare << 20), allow_refusal: false,
        };
        case.run(|| scene(side), |doc| {
            let target = std::env::current_dir().unwrap().join("image.webp");
            let settings = Settings { format: Format::WebP, embed: true, ..Default::default() };
            match write_file(&target, &doc, &settings, CAP, &Context::standalone()) {
                Ok(report) => {
                    assert_eq!(report.count, 1);
                    assert_eq!(report.bytes, std::fs::metadata(target).unwrap().len());
                    true
                }
                Err(e) => { assert_eq!(e, LIMIT); false }
            }
        }, |path| inspect(path, side));
    }
}
