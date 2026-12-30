//! Listing does cheap type checks. Reading, publishing and moving require
//! a complete decode under explicit size limits. A filename is insufficient.
use crate::{CHUNK, CONFLICT, DENIED, Hash, Result, disk::Object, io, names};
use image::{ImageFormat, ImageReader};
use mousedraw_canvas::Document;
use mousedraw_workset::Context;
use sha2::{Digest, Sha256};
use std::io::{BufReader, Cursor, Read, Seek};

pub const MAX_PROJECT: u64 = 1 << 30;
pub const MAX_IMAGE: u64 = 128 << 20;
pub const MAX_BUDGET: usize = 384 << 20;
const BAD: &str = "该文件不是支持的普通图像或完整绘画工程";
const LIMIT: &str = "共享文件展开后超过检查预算，请先导出精简副本";

pub fn size(name: &str, len: u64) -> Result<()> {
    let max = if names::extension(name)? == "mds" {
        MAX_PROJECT
    } else {
        MAX_IMAGE
    };
    if len == 0 || len > max {
        return Err(LIMIT.into());
    }
    Ok(())
}

pub fn checksum(obj: &mut Object, ctx: &Context) -> Result<Hash> {
    obj.file.rewind().map_err(io)?;
    let mut digest = Sha256::new();
    let mut bytes = vec![0; CHUNK];
    let mut count = 0u64;
    let len = obj.len()?;
    loop {
        if count.is_multiple_of(4 << 20) || ctx.cancelled() {
            ctx.checkpoint()?;
        }
        let n = obj.file.read(&mut bytes).map_err(io)?;
        if n == 0 {
            break;
        }
        count += n as u64;
        if count > len {
            return Err(CONFLICT.into());
        }
        digest.update(&bytes[..n]);
    }
    if count != len {
        return Err(CONFLICT.into());
    }
    Ok(digest.finalize().into())
}

fn png(bytes: &[u8]) -> Result<()> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err(BAD.into());
    }
    let mut rest = &bytes[8..];
    while rest.len() >= 12 {
        let size = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
        if size > rest.len() - 12 {
            break;
        }
        let tag = &rest[4..8];
        match tag {
            b"IHDR" | b"PLTE" | b"IDAT" | b"tRNS" | b"sRGB" | b"gAMA" | b"cHRM" | b"pHYs"
            | b"sBIT" | b"bKGD" => {}
            b"IEND" if size == 0 && rest.len() == 12 => return Ok(()),
            _ => return Err(DENIED.into()),
        }
        rest = &rest[size + 12..];
    }
    Err(BAD.into())
}

fn jpeg(bytes: &[u8]) -> Result<()> {
    if !bytes.starts_with(&[255, 216]) {
        return Err(BAD.into());
    }
    let mut pos = 2;
    let mut entropy = false;
    while pos < bytes.len() {
        if bytes[pos] != 255 {
            if entropy {
                pos += 1;
                continue;
            }
            return Err(BAD.into());
        }
        while bytes.get(pos) == Some(&255) {
            pos += 1;
        }
        let tag = *bytes.get(pos).ok_or(BAD)?;
        pos += 1;
        if entropy && matches!(tag, 0 | 208..=215) {
            continue;
        }
        if tag == 217 && pos == bytes.len() {
            return Ok(());
        }
        if bytes.len() - pos < 2 {
            break;
        }
        let size = u16::from_be_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        if size < 2 || size > bytes.len() - pos {
            break;
        }
        let data = &bytes[pos + 2..pos + size];
        match tag {
            224 if data.starts_with(b"JFIF\0") && data.len() == 14 => {}
            238 if data.starts_with(b"Adobe") && data.len() == 12 => {}
            224..=239 | 254 => return Err(DENIED.into()),
            192..=223 => {}
            _ => return Err(BAD.into()),
        }
        entropy = tag == 218;
        pos += size;
    }
    Err(BAD.into())
}

fn webp(bytes: &[u8]) -> Result<()> {
    if bytes.len() < 20
        || &bytes[..4] != b"RIFF"
        || &bytes[8..12] != b"WEBP"
        || u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize != bytes.len() - 8
    {
        return Err(BAD.into());
    }
    let mut rest = &bytes[12..];
    let mut found = false;
    while rest.len() >= 8 {
        let len = u32::from_le_bytes(rest[4..8].try_into().unwrap()) as usize;
        let padded = len.checked_add(len % 2).ok_or(BAD)?;
        if padded > rest.len() - 8 {
            return Err(BAD.into());
        }
        match &rest[..4] {
            b"VP8 " | b"VP8L" if !found => found = true,
            b"VP8X" | b"ALPH" => {}
            _ => return Err(DENIED.into()),
        }
        rest = &rest[padded + 8..];
    }
    if !rest.is_empty() || !found {
        return Err(BAD.into());
    }
    Ok(())
}

fn image_format(bytes: &[u8]) -> Result<ImageFormat> {
    let format = image::guess_format(bytes).map_err(|_| BAD)?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err(DENIED.into());
    }
    Ok(format)
}

fn picture(bytes: &[u8], budget: usize) -> Result<()> {
    if bytes.len() as u64 > MAX_IMAGE {
        return Err(LIMIT.into());
    }
    let format = image_format(bytes)?;
    match format {
        ImageFormat::Png => png(bytes)?,
        ImageFormat::Jpeg => jpeg(bytes)?,
        ImageFormat::WebP => webp(bytes)?,
        _ => return Err(BAD.into()),
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    let available = budget.min(256 << 20);
    if available < 4096 {
        return Err(LIMIT.into());
    }
    limits.max_alloc = Some(available as u64);
    let mut decoder = ImageReader::with_format(Cursor::new(bytes), format);
    decoder.limits(limits);
    decoder.decode().map_err(|e| {
        if matches!(e, image::ImageError::Limits(_)) {
            LIMIT
        } else {
            BAD
        }
    })?;
    Ok(())
}

fn inspect_document(doc: &Document, budget: usize, ctx: &Context) -> Result<()> {
    let mut available = budget;
    let mut spend = |n| -> Result<()> {
        available = available.checked_sub(n).ok_or(LIMIT)?;
        Ok(())
    };
    for plane in doc.planes.values().chain(
        doc.layers
            .iter()
            .flat_map(|l| std::iter::once(&l.pixels).chain(l.mask.iter())),
    ) {
        spend(
            plane
                .len()
                .saturating_mul(mousedraw_canvas::tiles::BYTES + 512),
        )?;
    }
    if let Some(s) = &doc.selection {
        spend(s.bytes())?;
    }
    for bytes in doc.assets.values() {
        spend(bytes.len())?;
    }
    for (key, val) in doc
        .metadata
        .iter()
        .chain(doc.layers.iter().flat_map(|l| l.metadata.iter()))
    {
        spend(key.len().saturating_add(val.len()))?;
    }
    for (name, value) in doc
        .metadata
        .iter()
        .chain(doc.layers.iter().flat_map(|l| l.metadata.iter()))
    {
        if names::sensitive(name) || name.starts_with("mousedraw.recovery.") {
            return Err(DENIED.into());
        }
        if value.len() > available {
            return Err(LIMIT.into());
        }
        let lower = value.to_ascii_lowercase();
        if [
            ".prbr",
            ".przp",
            ".abr\"",
            ".mdbrush",
            "\"apikey\"",
            "\"api_key\"",
            "\"accesstoken\"",
            "\"private_key\"",
            "-----begin private key",
            "\"password\"",
            "bearer ",
        ]
        .iter()
        .any(|needle| lower.contains(*needle))
        {
            return Err(DENIED.into());
        }
    }
    for (name, bytes) in &doc.assets {
        ctx.checkpoint()?;
        if names::sensitive(name) {
            return Err(DENIED.into());
        }
        if !bytes.is_empty() {
            picture(bytes, available)?;
        }
    }
    Ok(())
}

fn decode_error(error: String) -> &'static str {
    if error==mousedraw_legacy::transfer::PRIVATE{return mousedraw_legacy::transfer::PRIVATE;}
    if error.contains("预算") { LIMIT } else { BAD }
}

pub fn inspect(
    obj: &mut Object,
    name: &str,
    full: bool,
    budget: usize,
    ctx: &Context,
) -> Result<()> {
    if obj.folder {
        return Err(DENIED.into());
    }
    let len = obj.len()?;
    size(name, len)?;
    obj.file.rewind().map_err(io)?;
    let mut signature = [0u8; 16];
    obj.file.read_exact(&mut signature).map_err(|_| BAD)?;
    obj.file.rewind().map_err(io)?;
    let ext = names::extension(name)?;
    if ext != "mds" {
        let expected = match ext.as_str() {
            "jpg" | "jpeg" => ImageFormat::Jpeg,
            "png" => ImageFormat::Png,
            "webp" => ImageFormat::WebP,
            _ => return Err(DENIED.into()),
        };
        if image_format(&signature)? != expected {
            return Err(BAD.into());
        }
        if full {
            ctx.checkpoint()?;
            let available = budget.checked_sub(len as usize).ok_or(LIMIT)?;
            let mut bytes = vec![0; len as usize];
            obj.file.read_exact(&mut bytes).map_err(io)?;
            picture(&bytes, available)?;
        }
        return Ok(());
    }
    if &signature[..8] == mousedraw_legacy::MAGIC {
        if budget < 1 << 20 {
            return Err(LIMIT.into());
        }
        let preview = mousedraw_legacy::preview(&obj.path).map_err(decode_error)?;
        if full {
            if !preview.is_empty() {
                picture(&preview, budget.checked_sub(preview.len()).ok_or(LIMIT)?)?;
            }
            drop(preview);
            let imported =
                mousedraw_legacy::read_for_transfer(&mut obj.file, budget, ctx).map_err(decode_error)?;
            inspect_document(&imported.doc, budget, ctx)?;
        }
        return Ok(());
    }
    if &signature[..8] != mousedraw_mds::MAGIC {
        return Err(BAD.into());
    }
    let mut reader = mousedraw_mds::Reader::new_with_limit(BufReader::new(&mut obj.file), budget)
        .map_err(decode_error)?;
    if !full {
        return Ok(());
    }
    let latest = reader.summary().version.generation;
    let mut remaining = 2usize << 30;
    for i in 0..256 {
        ctx.checkpoint()?;
        let summary = reader.summary();
        let required = summary.required_bytes;
        remaining = remaining.checked_sub(required).ok_or(LIMIT)?;
        if required > budget {
            return Err(LIMIT.into());
        }
        reader.visit_manifest(budget,ctx,|text,free|{
            mousedraw_legacy::transfer::serialized(text,free,ctx)
        }).map_err(decode_error)?;
        if summary.has_preview {
            let cover = reader.preview().map_err(decode_error)?;
            picture(&cover, budget.checked_sub(cover.len()).ok_or(LIMIT)?)?;
        }
        let doc = reader.document(budget, ctx).map_err(decode_error)?;
        mousedraw_legacy::transfer::check(None,&doc,budget,ctx)?;
        inspect_document(&doc, budget, ctx)?;
        drop(doc);
        if !reader.previous_with_limit(budget).map_err(decode_error)? {
            break;
        }
        if i == 255 {
            return Err(LIMIT.into());
        }
    }
    drop(reader);
    // Do not transmit an abandoned tail following a previously valid save.
    obj.file.rewind().map_err(io)?;
    let mut at_end = false;
    for _ in 0..2 {
        let mut sector = [0u8; 4096];
        obj.file.read_exact(&mut sector).map_err(|_| BAD)?;
        if sector[256..].iter().any(|&b| b != 0) {
            return Err(DENIED.into());
        }
        let head = &sector[..256];
        if &head[..8] != mousedraw_mds::MAGIC || hash_header(head) != head[224..] {
            continue;
        }
        let version = u64::from_le_bytes(head[8..16].try_into().unwrap());
        let root = u64::from_le_bytes(head[32..40].try_into().unwrap());
        let stored = u32::from_le_bytes(head[40..44].try_into().unwrap());
        at_end |= version == latest && root.checked_add(u64::from(stored)) == Some(len);
    }
    if at_end { Ok(()) } else { Err(BAD.into()) }
}

fn hash_header(head: &[u8]) -> Hash {
    Sha256::digest(&head[..224]).into()
}
