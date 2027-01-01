//! Copy this test alone into either checkout for the same public-API probe.
//! MD_STREAM_PROBE=1 cargo test --release --locked -p mousedraw-gallery --test stream_decode -- --nocapture
use image::{DynamicImage, ImageBuffer, ImageFormat, Rgb, Rgba};
use mousedraw_canvas::{Depth, Document};
use mousedraw_workset::Context;
use std::{fs, hint::black_box, io::Cursor, path::Path, time::Instant};

const CAP: usize = 96 << 20;

fn fixture(format: ImageFormat, w: u32, h: u32) -> (Vec<u8>, DynamicImage) {
    let rgb = |x: u32, y: u32| [(x ^ y) as u8, (x * 41 + y) as u8, (x + 67 * y) as u8];
    let src = match format {
        ImageFormat::Jpeg => DynamicImage::ImageRgb8(ImageBuffer::from_fn(w, h, |x, y| {
            Rgb(rgb(x, y))
        })),
        ImageFormat::WebP => DynamicImage::ImageRgba8(ImageBuffer::from_fn(w, h, |x, y| {
            let [r, g, b] = rgb(x, y);
            Rgba([r, g, b, (x + 3 * y) as u8])
        })),
        ImageFormat::Png => DynamicImage::ImageRgba16(ImageBuffer::from_fn(w, h, |x, y| {
            Rgba([1, (x * 389) as u16, (y * 73) as u16, ((x ^ y) * 127) as u16])
        })),
        _ => unreachable!(),
    };
    let mut out = Cursor::new(Vec::new());
    src.write_to(&mut out, format).unwrap();
    let mut bytes = out.into_inner();
    if format == ImageFormat::Png {
        return (bytes, src);
    }
    // Compare lossy pixels and transparent WebP colours with a contiguous
    // decoder. Rotate the reference explicitly, independent of EXIF parsing.
    let mut expected = image::load_from_memory_with_format(&bytes, format).unwrap();
    if format == ImageFormat::Jpeg {
        let exif = b"\xff\xe1\0\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
        bytes.splice(2..2, exif.iter().copied());
        expected = expected.rotate90();
    }
    (bytes, expected)
}

fn read(index: usize, path: &Path, budget: usize, ctx: &Context) -> Result<Document, String> {
    match index {
        0 => mousedraw_gallery::image_document(path, budget, ctx),
        1 => Ok(mousedraw_interchange::open(path, budget, ctx)?.doc),
        _ => unreachable!(),
    }
}

#[test]
fn streamed_files_preserve_orientation_alpha_colour_and_limits() {
    let probe = std::env::var("MD_STREAM_PROBE").as_deref() == Ok("1");
    let (w, h, rounds) = if probe { (1537, 1025, 21) } else { (151, 97, 0) };
    let ctx = Context::standalone();
    let tmp = tempfile::tempdir().unwrap();
    for format in [ImageFormat::Jpeg, ImageFormat::WebP, ImageFormat::Png] {
        let path = tmp.path().join(format!("{format:?}"));
        let (bytes, reference) = fixture(format, w, h);
        let depth = if format == ImageFormat::Png { Depth::Sixteen } else { Depth::Eight };
        let expected = reference.into_rgba16();
        let (width, height) = expected.dimensions();
        fs::write(&path, &bytes).unwrap();
        let mut samples = [Vec::new(), Vec::new()];
        for round in 0..=rounds {
            // Alternate order. Warm up both routes, and keep all validation,
            // fixture generation and destruction outside measured intervals.
            for position in 0..2 {
                let index = (position + round) % 2;
                let start = Instant::now();
                let doc = black_box(read(index, &path, CAP, &ctx).unwrap());
                let elapsed = start.elapsed().as_micros();
                if round > 0 {
                    samples[index].push(elapsed);
                }
                assert_eq!(doc.depth, depth);
                assert_eq!(doc.dimensions(), [width, height]);
                let pixels = &doc.layers[0].pixels;
                let mut offset = 0;
                for y in 0..height {
                    let mut x = 0;
                    while x < width {
                        let row = pixels.row(x, y, width);
                        let end = offset + row.len() * 4;
                        assert_eq!(row.as_flattened(), &expected.as_raw()[offset..end]);
                        x += row.len() as u32;
                        offset = end;
                    }
                }
                assert_eq!(offset, expected.as_raw().len());
            }
        }
        for (index, times) in samples.iter_mut().enumerate() {
            assert!(read(index, &path, 64 << 10, &ctx).is_err());
            if probe {
                times.sort_unstable();
                let route = ["gallery", "interchange"][index];
                let n = times.len();
                let p95 = times[(n * 95).div_ceil(100) - 1];
                println!("stream_decode {format:?} {route} {width}x{height} bytes={} n={n} p50_us={} p95_us={p95} max_us={}",
                    bytes.len(), times[n / 2], times[n - 1]);
            }
        }
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}
