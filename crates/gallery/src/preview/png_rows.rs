//! Plain PNG previews use bounded row buffers. Alpha-weighted box samples
//! prevent hidden color under a transparent pixel from bleeding at the edges.
//! Interlaced pictures and animation still use the general image decoder.
use super::{BAD, BUDGET, Context, DynamicImage, Info, Picture, Result, io, scaled};
use image::metadata::Orientation;
use png::{BitDepth, ColorType};
use std::{
    fs::File,
    io::{BufReader, Read, Seek},
    ops::Range,
};

type Sum = [u64; 5];
fn add_row<const CHANNELS: usize, const WIDE: bool>(
    row: &[u8],
    ranges: &[Range<usize>],
    bins: &mut [Sum],
) {
    let sample_bytes = if WIDE { 2 } else { 1 };
    let stride = CHANNELS * sample_bytes;
    for (range, sum) in ranges.iter().zip(bins) {
        for pixel in row[range.clone()].chunks_exact(stride) {
            let value = |n: usize| {
                if WIDE {
                    u16::from_be_bytes([pixel[n * 2], pixel[n * 2 + 1]]) as u64
                } else {
                    pixel[n] as u64
                }
            };
            let alpha = if CHANNELS == 2 || CHANNELS == 4 {
                value(CHANNELS - 1)
            } else if WIDE {
                65535
            } else {
                255
            };
            let red = value(0) * alpha;
            sum[0] += red;
            if CHANNELS > 2 {
                sum[1] += value(1) * alpha;
                sum[2] += value(2) * alpha;
            } else {
                sum[1] += red;
                sum[2] += red;
            }
            sum[3] += alpha;
        }
        sum[4] += (range.len() / stride) as u64;
    }
}
fn pixels(bins: &[Sum], out: &mut [u8], unit: u64) {
    for (sum, dst) in bins.iter().zip(out.chunks_exact_mut(4)) {
        if sum[3] == 0 {
            continue;
        }
        let rgb = sum[3] * unit;
        let alpha = sum[4] * unit;
        for i in 0..3 {
            dst[i] = ((sum[i] + rgb / 2) / rgb) as u8;
        }
        dst[3] = ((sum[3] + alpha / 2) / alpha) as u8;
    }
}

pub(super) fn thumbnail(
    file: &mut File,
    edge: u32,
    available: usize,
    ctx: &Context,
) -> Result<Option<Picture>> {
    let mut signature = [0; 29];
    let full = file.read_exact(&mut signature).is_ok();
    file.rewind().map_err(io)?;
    if !full || &signature[..8] != b"\x89PNG\r\n\x1a\n" || signature[28] != 0 {
        return Ok(None);
    }
    let decode_limit = (available / 2).min(12 << 20);
    let mut limits = png::Limits::default();
    limits.bytes = decode_limit;
    let mut decoder = png::Decoder::new_with_limits(BufReader::new(file), limits);
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(png::Transformations::EXPAND);
    let header = decoder.read_header_info().map_err(|_| BAD)?;
    let (w, h) = (header.width, header.height);
    if w == 0 || h == 0 || w > 65536 || h > 65536 || u64::from(w) * u64::from(h) > (1 << 28) {
        return Err(BUDGET.into());
    }
    if header.interlaced {
        return Ok(None);
    }
    let mut reader = decoder.read_info().map_err(|_| BAD)?;
    if reader.info().animation_control.is_some() {
        return Ok(None);
    }
    let [width, height] = scaled(w, h, edge);
    let (channels, depth) = reader.output_color_type();
    let rotate = reader
        .info()
        .exif_metadata
        .as_deref()
        .and_then(Orientation::from_exif_chunk)
        .unwrap_or(Orientation::NoTransforms);
    let turns = matches!(
        rotate,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    let count = match channels {
        ColorType::Grayscale => 1,
        ColorType::GrayscaleAlpha => 2,
        ColorType::Rgb => 3,
        ColorType::Rgba => 4,
        ColorType::Indexed => return Err(BAD.into()),
    };
    let wide = match depth {
        BitDepth::Eight => false,
        BitDepth::Sixteen => true,
        _ => return Err(BAD.into()),
    };
    let stride = if wide { 2 * count } else { count };
    let bytes = (width * height * 4) as usize;
    let extra = if turns { bytes } else { 0 };
    let scratch = (size_of::<Sum>() + size_of::<Range<usize>>()) * width as usize;
    if decode_limit + extra + scratch + (128 << 10) > available {
        return Err(BUDGET.into());
    }
    let ranges: Vec<_> = (0..width)
        .map(|x| {
            let a = (x * w / width) as usize * stride;
            let b = ((x + 1) * w / width) as usize * stride;
            a..b
        })
        .collect();
    let mut bins = vec![[0; 5]; width as usize];
    let mut rgba = vec![0; bytes];
    let mut source_y = 0;
    for (y, out) in rgba.chunks_exact_mut(width as usize * 4).enumerate() {
        bins.fill([0; 5]);
        let bottom = (y as u32 + 1) * h / height;
        while source_y < bottom {
            if source_y % 32 == 0 {
                ctx.checkpoint()?;
            }
            let row = reader.next_row().map_err(|_| BAD)?.ok_or(BAD)?;
            let data = row.data();
            if data.len() != w as usize * stride {
                return Err(BAD.into());
            }
            match (count, wide) {
                (1, false) => add_row::<1, false>(data, &ranges, &mut bins),
                (2, false) => add_row::<2, false>(data, &ranges, &mut bins),
                (3, false) => add_row::<3, false>(data, &ranges, &mut bins),
                (4, false) => add_row::<4, false>(data, &ranges, &mut bins),
                (1, true) => add_row::<1, true>(data, &ranges, &mut bins),
                (2, true) => add_row::<2, true>(data, &ranges, &mut bins),
                (3, true) => add_row::<3, true>(data, &ranges, &mut bins),
                (4, true) => add_row::<4, true>(data, &ranges, &mut bins),
                _ => return Err(BAD.into()),
            }
            source_y += 1;
        }
        pixels(&bins, out, if wide { 257 } else { 1 });
    }
    reader.finish().map_err(|_| BAD)?;
    ctx.checkpoint()?;
    let info = Info {
        width: if turns { h } else { w },
        height: if turns { w } else { h },
        layers: 1,
        dpi: 0.,
    };
    if matches!(rotate, Orientation::NoTransforms) {
        return Ok(Some(Picture {
            info,
            width,
            height,
            rgba,
        }));
    }
    let mut image =
        DynamicImage::ImageRgba8(image::RgbaImage::from_raw(width, height, rgba).ok_or(BAD)?);
    image.apply_orientation(rotate);
    let (width, height) = (image.width(), image.height());
    Ok(Some(Picture {
        info,
        width,
        height,
        rgba: image.into_rgba8().into_raw(),
    }))
}
