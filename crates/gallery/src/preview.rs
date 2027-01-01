use crate::{BUDGET, Card, Kind, Result, io, studies};
mod png_rows;
use image::{DynamicImage, ImageDecoder, ImageReader, metadata::Orientation};
use mousedraw_canvas::{Depth, Document, EDGE, Layer, rgba8};
use mousedraw_workset::{Context, buffered_input};
use std::{
    fs::File,
    io::{BufRead, BufReader, Cursor, Read, Seek},
    path::Path,
};

const BAD: &str = "无法解码这张图片，或格式尚不支持";
#[derive(Clone, Debug, Default)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub layers: usize,
    pub dpi: f32,
}
pub struct Picture {
    pub info: Info,
    pub width: u32,
    pub height: u32,
    /// Unassociated, sRGB RGBA8 for upload to the UI texture cache.
    pub rgba: Vec<u8>,
}
fn scaled(w: u32, h: u32, edge: u32) -> [u32; 2] {
    let span = w.max(h).max(1);
    let side = edge.min(span);
    [w, h].map(|n| {
        ((u64::from(n) * u64::from(side) + u64::from(span / 2)) / u64::from(span)).max(1) as u32
    })
}

fn image<R: BufRead + Seek>(
    source: R,
    budget: usize,
    document: bool,
    ctx: &Context,
) -> Result<(DynamicImage, Orientation)> {
    ctx.checkpoint()?;
    let mut reader = ImageReader::new(source).with_guessed_format().map_err(io)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(65_536);
    limits.max_image_height = Some(65_536);
    limits.max_alloc = Some(budget as u64);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| BAD)?;
    let (w, h) = decoder.dimensions();
    let pixels = u64::from(w) * u64::from(h);
    let stride = if decoder.color_type().bits_per_pixel() > 32
        || decoder.color_type().bits_per_pixel() > 8 * decoder.color_type().channel_count() as u16
    {
        8
    } else {
        4
    };
    let body = pixels.saturating_mul(stride);
    if decoder.total_bytes().saturating_add(body) > budget as u64 {
        return Err(BUDGET.into());
    }
    if document {
        let tiles = u64::from(w.div_ceil(EDGE)) * u64::from(h.div_ceil(EDGE));
        if tiles * (mousedraw_canvas::tiles::BYTES + 512) as u64 + body > budget as u64 {
            return Err(BUDGET.into());
        }
    }
    let rotation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let result = DynamicImage::from_decoder(decoder).map_err(|_| BAD)?;
    Ok((result, rotation))
}

// Release the compressed source before a rotation can allocate another
// pixel buffer. The decode itself can then use the shared borrowed readers.
fn orient((mut result, rotation): (DynamicImage, Orientation), ctx: &Context) -> Result<DynamicImage> {
    ctx.checkpoint()?;
    result.apply_orientation(rotation);
    Ok(result)
}

pub(crate) fn layer<F: Fn(usize) -> [u16; 4]>(
    layer: &mut Layer,
    size: [u32; 2],
    color: F,
    ctx: &Context,
) -> Result<()> {
    let [width, height] = size;
    for y in 0..height {
        if y % 16 == 0 {
            ctx.checkpoint()?;
        }
        let mut x = 0;
        while x < width {
            let n = (width - x).min(EDGE);
            let base = y as usize * width as usize + x as usize;
            if (0..n as usize).any(|i| color(base + i) != [0; 4]) {
                let row = layer.pixels.row_mut(x, y, width);
                for (i, part) in row.iter_mut().enumerate() {
                    *part = color(base + i);
                }
            }
            x += n;
        }
    }
    Ok(())
}

/// Decode by signature, including Android picker files without an extension.
/// Never flatten against paper or discard low bits in 16-bit images.
pub fn image_document(path: &Path, budget: usize, ctx: &Context) -> Result<Document> {
    let mut file = File::open(path).map_err(io)?;
    let decoded = image(buffered_input(&mut file), budget, true, ctx)?;
    drop(file);
    let image = orient(decoded, ctx)?;
    let size = [image.width(), image.height()];
    let high = image.color().bits_per_pixel() > 8 * image.color().channel_count() as u16;
    let mut doc = Document::new(
        size[0],
        size[1],
        if high { Depth::Sixteen } else { Depth::Eight },
    )?;
    doc.paper = None;
    let layer_ref = doc.active_mut();
    layer_ref.name = "原图".into();
    if high {
        let data = image.into_rgba16().into_raw();
        layer(
            layer_ref,
            size,
            |i| std::array::from_fn(|c| data[4 * i + c]),
            ctx,
        )?;
    } else {
        let data = image.into_rgba8().into_raw();
        layer(
            layer_ref,
            size,
            |i| std::array::from_fn(|c| u16::from(data[4 * i + c]) * 257),
            ctx,
        )?;
    }
    doc.validate()?;
    Ok(doc)
}

fn picture(image: DynamicImage, edge: u32, mut info: Info) -> Picture {
    if info.width == 0 || info.height == 0 {
        info.width = image.width();
        info.height = image.height();
    }
    let rgba = if image.width().max(image.height()) > edge {
        image.thumbnail(edge, edge).into_rgba8()
    } else {
        image.into_rgba8()
    };
    Picture {
        info,
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    }
}

fn render(doc: Document, edge: u32, ctx: &Context) -> Result<Picture> {
    let info = Info {
        width: doc.width,
        height: doc.height,
        layers: doc.layers.len(),
        dpi: doc.dpi,
    };
    let [width, height] = scaled(doc.width, doc.height, edge);
    let mut rgba = vec![0; 4 * width as usize * height as usize];
    let src =
        |i: u32, n: u32, size: u32| ((2 * i + 1) as u64 * size as u64 / (2 * n) as u64) as u32;
    // Large sparse pages are sampled only where the destination has a
    // texel. Ordinary pages are flattened tile-by-tile to avoid allocating
    // a full canvas-sized temporary image.
    if doc.width.max(doc.height) > edge * 4 {
        for y in 0..height {
            if y % 4 == 0 {
                ctx.checkpoint()?;
            }
            let sy = src(y, height, doc.height);
            for x in 0..width {
                let p = rgba8(mousedraw_canvas::sample(
                    &doc,
                    src(x, width, doc.width),
                    sy,
                    true,
                ));
                let i = (y * width + x) as usize * 4;
                rgba[i..i + 4].copy_from_slice(&p);
            }
        }
    } else {
        let mut y = 0;
        while y < height {
            let ty = src(y, height, doc.height) / EDGE;
            let mut end_y = y + 1;
            while end_y < height && src(end_y, height, doc.height) / EDGE == ty {
                end_y += 1;
            }
            let mut x = 0;
            while x < width {
                ctx.checkpoint()?;
                let tx = src(x, width, doc.width) / EDGE;
                let mut end_x = x + 1;
                while end_x < width && src(end_x, width, doc.width) / EDGE == tx {
                    end_x += 1;
                }
                let tile = mousedraw_canvas::flatten_tile(&doc, [tx, ty], true);
                for j in y..end_y {
                    let row = (src(j, height, doc.height) % EDGE) * EDGE;
                    for i in x..end_x {
                        let p = rgba8(tile[(row + src(i, width, doc.width) % EDGE) as usize]);
                        let at = (j * width + i) as usize * 4;
                        rgba[at..at + 4].copy_from_slice(&p);
                    }
                }
                x = end_x;
            }
            y = end_y;
        }
    }
    Ok(Picture {
        info,
        width,
        height,
        rgba,
    })
}

fn cover(bytes: Vec<u8>, info: Info, edge: u32, budget: usize, ctx: &Context) -> Result<Picture> {
    let allowed = budget.checked_sub(bytes.len()).ok_or(BUDGET)?;
    let decoded = image(Cursor::new(bytes.as_slice()), allowed, false, ctx)?;
    drop(bytes);
    let img = orient(decoded, ctx)?;
    Ok(picture(img, edge, info))
}

#[test]
fn borrowed_cover_and_file_readers_honour_the_same_exif_rotation() {
    let ctx = Context::standalone();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
        .encode(&[17, 33, 41, 194, 191, 178], 2, 1, image::ExtendedColorType::Rgb8)
        .unwrap();
    // Synthetic APP1 with a single little-endian orientation tag (90°).
    let exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0";
    let mut data = jpeg[..2].to_vec();
    data.extend_from_slice(&[0xff, 0xe1]);
    data.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    data.extend_from_slice(exif);
    data.extend_from_slice(&jpeg[2..]);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("synthetic.jpg");
    std::fs::write(&path, &data).unwrap();
    let doc = image_document(&path, 4 << 20, &ctx).unwrap();
    assert_eq!(doc.dimensions(), [1, 2]);
    assert!(cover(data.clone(), Info::default(), 64, data.len() - 1, &ctx).is_err());
    let preview = cover(data, Info::default(), 64, 4 << 20, &ctx).unwrap();
    assert_eq!([preview.width, preview.height], [1, 2]);
    for y in 0..2 {
        let expected = rgba8(doc.active_layer().pixels.pixel(0, y));
        assert_eq!(&preview.rgba[y as usize * 4..][..4], &expected);
    }
}

/// Read version headers through the checked file handle only. Keep both
/// the current and previous manifest within the worker's reservation.
pub fn history(
    root: &Path,
    card: &Card,
    budget: usize,
    ctx: &Context,
) -> Result<Vec<mousedraw_mds::Version>> {
    ctx.checkpoint()?;
    if card.kind != Kind::Project || crate::extension(&card.path) != "mds" {
        return Err("请选择 MDS 2 工程".into());
    }
    let file = card.read(root)?;
    let mut head = [0_u8; 8];
    let mut input = BufReader::new(&file);
    input.read_exact(&mut head).map_err(io)?;
    if &head == mousedraw_legacy::MAGIC {
        return Err("旧版 MDS 没有内嵌修订。打开并保存为 MDS 2 后可在此查看历史。".into());
    }
    input.rewind().map_err(io)?;
    let free=budget.saturating_sub(input.capacity());
    let list=mousedraw_mds::history_from(input,free,ctx)?;
    card.matches(&file.metadata().map_err(io)?)?;
    card.matches(&std::fs::symlink_metadata(root.join(&card.path)).map_err(io)?)?;
    Ok(list)
}

pub fn thumbnail(
    root: &Path,
    card: &Card,
    edge: u32,
    budget: usize,
    ctx: &Context,
) -> Result<Picture> {
    let c = card.source();
    let edge = edge.clamp(48, 1920);
    let available = budget
        .checked_sub(edge as usize * edge as usize * 4)
        .ok_or(BUDGET)?;
    if let Kind::Study(i) = c.kind {
        return studies::thumbnail(i, edge, available, ctx);
    }
    if !c.previewable() {
        return Err(BAD.into());
    }
    let mut file = c.read(root)?;
    let result = if c.kind == Kind::Project && crate::extension(&c.path) == "clip" {
        // A gallery read never touches the editable layer tree or pulls
        // external files. Missing previews leave explicit import available.
        let bytes = mousedraw_interchange::clip::preview(&mut file, available, ctx)?;
        cover(bytes, Info::default(), edge, available, ctx)?
    } else if c.kind == Kind::Picture {
        if let Some(picture) = png_rows::thumbnail(&mut file, edge, available, ctx)? {
            picture
        } else {
            file.rewind().map_err(io)?;
            let img = orient(image(buffered_input(&mut file), available, false, ctx)?, ctx)?;
            picture(
                img,
                edge,
                Info {
                    layers: 1,
                    ..Default::default()
                },
            )
        }
    } else {
        let mut head = [0u8; 48];
        file.read_exact(&mut head).map_err(io)?;
        file.rewind().map_err(io)?;
        if &head[..8] == mousedraw_legacy::MAGIC || &head[..8] == mousedraw_legacy::MDRAW {
            let word = |at: usize| u16::from_le_bytes([head[at], head[at + 1]]) as u32;
            let info = if &head[..8] == mousedraw_legacy::MAGIC {
                Info {
                    width: word(36),
                    height: word(38),
                    layers: word(44) as usize,
                    dpi: f32::from_le_bytes(head[40..44].try_into().unwrap()),
                }
            } else {
                Info::default()
            };
            let bytes = mousedraw_legacy::gallery_cover(&mut file,available,ctx)?;
            if edge > 384 || bytes.is_empty() {
                let remaining=available.checked_sub(bytes.len()).ok_or(BUDGET)?;
                match mousedraw_legacy::read_for_preview(&mut file,remaining,ctx){
                    Ok(doc) => render(doc, edge, ctx)?,
                    Err(_) if !bytes.is_empty() => {
                        ctx.checkpoint()?;
                        cover(bytes,info,edge,available,ctx)?
                    }
                    Err(e) => return Err(e),
                }
            } else {
                cover(bytes, info, edge, available, ctx)?
            }
        } else {
            let mut reader =
                mousedraw_mds::Reader::new_with_limit(BufReader::new(&file), available)?;
            let details = reader.summary();
            let info = Info {
                width: details.width,
                height: details.height,
                layers: details.layers.len(),
                dpi: details.dpi,
            };
            if reader.needs_mask_projection(available,ctx)? {
                // Some previously embedded MDS 2 copies have paths without
                // cached coverage. Their original cover can be unmasked.
                let mut doc=reader.document(available,ctx)?;
                drop(reader);
                let charge=mousedraw_mds::document_charge(&doc,available,ctx)?;
                let free=available.checked_sub(charge).ok_or(BUDGET)?;
                mousedraw_legacy::complete_masks(&mut doc,false,free,ctx)?;
                render(doc,edge,ctx)?
            } else if edge <= 384 && details.has_preview {
                cover(reader.preview()?, info, edge, available, ctx)?
            } else {
                match reader.preview_pixels(edge, budget, ctx) {
                    Ok(([width, height], rgba)) => Picture {
                        width,
                        height,
                        info,
                        rgba,
                    },
                    Err(_) if details.has_preview => {
                        ctx.checkpoint()?;
                        cover(reader.preview()?, info, edge, available, ctx)?
                    }
                    Err(e) => return Err(e),
                }
            }
        }
    };
    ctx.checkpoint()?;
    c.matches(&file.metadata().map_err(io)?)?;
    c.matches(&std::fs::symlink_metadata(root.join(&c.path)).map_err(io)?)?;
    Ok(result)
}
