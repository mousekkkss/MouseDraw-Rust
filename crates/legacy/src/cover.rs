use crate::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{DynamicImage, ImageFormat, ImageReader};
use mousedraw_canvas::{rgba8, sample};
use mousedraw_workset::Context;
use std::{
    fs::File,
    io::{Cursor, Read, Seek},
    path::Path,
};

const BAD_COVER: &str = "旧工程封面格式或尺寸无效";

pub fn data_url(value: &Value) -> Vec<u8> {
    let Some(url) = value.as_str() else {
        return vec![];
    };
    for prefix in [
        "data:image/webp;base64,",
        "data:image/jpeg;base64,",
        "data:image/png;base64,",
    ] {
        if let Some(text) = url.strip_prefix(prefix)
            && text.len() <= COVER_LIMIT.div_ceil(3) * 4
        {
            return STANDARD.decode(text).unwrap_or_default();
        }
    }
    vec![]
}

fn format(bytes: &[u8]) -> Result<ImageFormat> {
    let format = image::guess_format(bytes).map_err(|_| BAD_COVER)?;
    if !matches!(
        format,
        ImageFormat::Jpeg | ImageFormat::WebP | ImageFormat::Png
    ) {
        return Err(BAD_COVER.into());
    }
    let (w, h) = ImageReader::with_format(Cursor::new(bytes), format)
        .into_dimensions()
        .map_err(|_| BAD_COVER)?;
    if w == 0 || h == 0 || w > 4096 || h > 4096 || u64::from(w) * u64::from(h) > 4_194_304 {
        return Err(BAD_COVER.into());
    }
    Ok(format)
}

/// Return the original encoded cover, or empty bytes if absent. This checks
/// the MDS directory CRC, not the image planes. Never seek into the payload.
pub fn preview(path: &Path) -> Result<Vec<u8>> {
    let mut file = File::open(path).map_err(io)?;
    read_cover(&mut file,64<<20,None)
}

/// Old thumbnails can precede a vector mask edit. A gallery may use
/// ordinary covers directly. If a mask may be present it must render the
/// checked drawing with read_for_preview(), even for a small thumbnail.
pub fn gallery_cover(file:&mut File,budget:usize,ctx:&Context)->Result<Vec<u8>>{
    ctx.checkpoint()?;
    file.rewind().map_err(io)?;
    read_cover(file,budget,Some(ctx))
}

#[derive(Default)]
struct Probe{
    at:usize,
    backslash:bool,
    found:bool,
}

impl Probe{
    // Retain the partial key across the fixed-size CRC blocks. A Unicode
    // escape may spell part of the key and needs the full JSON parser.
    fn inspect(&mut self,bytes:&[u8]){
        const KEY:&[u8]=b"\"vectorMask\"";
        if self.found{return;}
        for &byte in bytes{
            if self.backslash&&byte==b'u'{self.found=true;return;}
            self.backslash=byte==b'\\';
            if byte==KEY[self.at]{
                self.at+=1;
                if self.at==KEY.len(){self.found=true;return;}
            }else{
                self.at=usize::from(byte==KEY[0]);
            }
        }
    }
}

fn read_cover(file:&mut File,budget:usize,ctx:Option<&Context>)->Result<Vec<u8>>{
    let total = file.metadata().map_err(io)?.len();
    let mut head = [0; HEADER];
    file.read_exact(&mut head).map_err(io)?;
    let bytes = if &head[..8] == MAGIC {
        let dword = |i| u32::from_le_bytes(head[i..i + 4].try_into().unwrap()) as usize;
        let len = dword(8);
        let count = dword(20);
        if count > COVER_LIMIT || len < HEADER + count + 2 || len > HEAD_LIMIT || len as u64 > total
        {
            return Err(INVALID.into());
        }
        if count.saturating_add(8192)>budget{return Err(BUDGET.into());}
        let mut cover = vec![0; count];
        file.read_exact(&mut cover).map_err(io)?;
        let mut crc = crc32fast::Hasher::new();
        crc.update(&head[16..]);
        crc.update(&cover);
        let mut scratch = [0; 8192];
        let mut left = len - count - HEADER;
        let mut remaining=dword(16);
        if ctx.is_some()&&!(2..=left).contains(&remaining){return Err(INVALID.into());}
        let mut probe=Probe::default();
        while left > 0 {
            let n = left.min(scratch.len());
            file.read_exact(&mut scratch[..n]).map_err(io)?;
            if let Some(ctx)=ctx{
                ctx.checkpoint()?;
                let text=remaining.min(n);
                probe.inspect(&scratch[..text]);
                remaining-=text;
            }
            crc.update(&scratch[..n]);
            left -= n;
        }
        if crc.finalize() != dword(12) as u32 {
            return Err("MDS 封面目录校验失败".into());
        }
        if probe.found{return Ok(Vec::new());}
        cover
    } else if &head[..8] == MDRAW {
        file.rewind().map_err(io)?;
        let dir=directory::open(file, total, false, &mut Budget(budget))?;
        if ctx.is_some()&&["layers","groups"].iter().any(|&key|{
            dir.root[key].as_array().is_some_and(|rows|rows.iter().any(|row|
                !row["vectorMask"].is_null()&&row["vectorMaskEnabled"]!=false))
        }){return Ok(Vec::new());}
        dir.cover
    } else {
        return Err(INVALID.into());
    };
    if bytes.len() > COVER_LIMIT {
        return Err(BAD_COVER.into());
    }
    if !bytes.is_empty() {
        format(&bytes)?;
    }
    Ok(bytes)
}

pub fn make(doc: &Document, supplied: &[u8], limit:usize, ctx: &Context) -> Result<Vec<u8>> {
    for layer in &doc.layers{
        ctx.checkpoint()?;
        if !layer.metadata.contains_key(mousedraw_canvas::vector_mask::BASE)
            && let Some(row)=layer.metadata.get(manifest::ROW)
            && (row.contains("\"vectorMask\"")||row.contains("\\u"))
        {
            // Compatibility export accepts logical MDS 1 records before
            // projection. Leave the optional cover empty in that case.
            let mut budget=Budget(limit/2);
            directory::reserve_json(row.as_bytes(),&mut budget)?;
            if mousedraw_paths::layer_mask(layer)?.is_some_and(|m|m.enabled){return Ok(Vec::new());}
        }
    }
    let image = if supplied.is_empty() {
        // A thumbnail is only ever synthesized from the immutable drawing.
        let scale = doc.width.max(doc.height).div_ceil(256);
        let w = doc.width.div_ceil(scale);
        let h = doc.height.div_ceil(scale);
        let mut pixels = image::RgbaImage::new(w, h);
        for y in 0..h {
            ctx.checkpoint()?;
            let v = ((y * 2 + 1) * doc.height) / (2 * h);
            for x in 0..w {
                let u = ((x * 2 + 1) * doc.width) / (2 * w);
                pixels.put_pixel(x, y, image::Rgba(rgba8(sample(doc, u, v, true))));
            }
        }
        DynamicImage::ImageRgba8(pixels)
    } else {
        if supplied.len() > HEAD_LIMIT {
            return Err(BAD_COVER.into());
        }
        let format = format(supplied)?;
        let mut reader = ImageReader::with_format(Cursor::new(supplied), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(((limit/2)as u64).min(64<<20));
        reader.limits(limits);
        let original = reader.decode().map_err(|_| BAD_COVER)?;
        if format != ImageFormat::Png && supplied.len() <= COVER_LIMIT {
            return Ok(supplied.to_owned());
        }
        if original.width().max(original.height()) > 384 {
            original.thumbnail(384, 384)
        } else {
            original
        }
    };
    let mut output = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image.into_rgba8())
        .write_to(&mut output, ImageFormat::WebP)
        .map_err(|_| BAD_COVER)?;
    let bytes = output.into_inner();
    if bytes.len() > COVER_LIMIT {
        return Err(BAD_COVER.into());
    }
    Ok(bytes)
}
