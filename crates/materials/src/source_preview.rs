//! Locally imported catalogue thumbnails. A collection's image belongs to its
//! indexed entry, never to a title or a pathname taken from an archive.
use super::{Context, MIB, Material, Preview, Result, codec, guard};
use image::{DynamicImage, ImageFormat, ImageReader, RgbaImage};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, Metadata},
    io::{Cursor, ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

const CAP: usize = 8 * MIB;
const MAX: u32 = 1024;
const SIGNATURE: &[u8; 8] = b"MDPRV\x1a01";
const HEADER: usize = SIGNATURE.len() + 32;
const CORRUPT: &str = "素材预览图无效或已损坏";
const INVALID: &str = "请提供不超过 8 MiB、单边不超过 4096 且总面积不超过 4 Mi 像素的 PNG、JPEG 或 WebP 预览";
const IO: &str = "不能读写此本机素材预览";
const CONFLICT: &str = "这支笔刷已有不同的预览图，保留先前的预览";

fn key_parts(key: &str) -> Result<(&str, Option<u32>)> {
    let (hash, index) = match key.split_once('-') {
        Some((hash, suffix))
            if suffix.len() <= 10
                && (suffix == "0" || !suffix.starts_with('0'))
                && suffix.bytes().all(|b| b.is_ascii_digit()) =>
        {
            (hash, Some(suffix.parse::<u32>().map_err(|_| CORRUPT)?))
        }
        Some(_) => return Err(CORRUPT.into()),
        None => (key, None),
    };
    if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
        return Err(CORRUPT.into());
    }
    Ok((hash, index))
}

fn linked(meta: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

fn directory(root: &Path, write: bool) -> Result<Option<PathBuf>> {
    let dir = root.join("previews");
    for path in [root, dir.as_path()] {
        if write {
            match fs::create_dir(path) {
                Err(e) if e.kind() != ErrorKind::AlreadyExists => return Err(IO.into()),
                _ => {}
            }
        }
        match fs::symlink_metadata(path) {
            Ok(m) if m.is_dir() && !linked(&m) => {}
            Err(e) if !write && e.kind() == ErrorKind::NotFound => return Ok(None),
            _ => return Err(IO.into()),
        }
    }
    Ok(Some(dir))
}

fn stamp(key: &str, png: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(SIGNATURE)
        .chain_update(key.as_bytes())
        .chain_update(png)
        .finalize()
        .into()
}

fn existing(path: &Path) -> Result<Option<(File, usize)>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() && !linked(&meta) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        _ => return Err(IO.into()),
    }
    let file = File::open(path).map_err(|_| IO)?;
    let size = file.metadata().map_err(|_| IO)?.len();
    if size <= HEADER as u64 || size > (HEADER + CAP) as u64 {
        return Err(CORRUPT.into());
    }
    Ok(Some((file, size as usize - HEADER)))
}

fn source(bytes: &[u8], side: u32, budget: usize, ctx: &Context) -> Result<RgbaImage> {
    ctx.checkpoint()?;
    if bytes.len() > CAP {
        return Err(INVALID.into());
    }
    guard(bytes.len() + MIB / 2, budget)?;
    let format = image::guess_format(bytes).map_err(|_| CORRUPT)?;
    if !matches!(format, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP) {
        return Err(INVALID.into());
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some((budget - bytes.len()).min(64 * MIB) as u64);
    reader.limits(limits);
    let (w, h) = reader.into_dimensions().map_err(|_| CORRUPT)?;
    if w == 0 || h == 0 || w > 4096 || h > 4096 || w * h > 4 * MIB as u32 {
        return Err(INVALID.into());
    }
    let output = (w.min(side) * h.min(side)) as usize;
    guard(bytes.len() + (w * h) as usize * 10 + output * 8 + MIB / 2, budget)?;
    let image = codec::decode(bytes, budget - bytes.len())?;
    ctx.checkpoint()?;
    let reduced = scale(image.into_rgba8(), side);
    ctx.checkpoint()?;
    Ok(reduced)
}

// Thumbnail filtering on straight RGB would mix hidden colours into the edge
// of a translucent nib. Weight the colour by coverage only during resampling.
pub(crate) fn scale(mut image: RgbaImage, side: u32) -> RgbaImage {
    if image.width().max(image.height()) <= side {
        return image;
    }
    for p in image.pixels_mut() {
        let a = u16::from(p[3]);
        for c in &mut p.0[..3] {
            *c = ((u16::from(*c) * a + 127) / 255) as u8;
        }
    }
    let mut small = DynamicImage::ImageRgba8(image).thumbnail(side, side).into_rgba8();
    for p in small.pixels_mut() {
        let a = u16::from(p[3]);
        if a != 0 {
            for c in &mut p.0[..3] {
                *c = ((u16::from(*c) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    small
}

pub(crate) fn light_ink(rgba: &[u8]) -> bool {
    let (mut light, mut dark, mut clear) = (0u64, 0u64, false);
    for p in rgba.chunks_exact(4) {
        let y = (u64::from(p[0]) * 54 + u64::from(p[1]) * 183 + u64::from(p[2]) * 19) / 256;
        let a = u64::from(p[3]);
        light += (255 - y) * a;
        dark += y.abs_diff(62) * a;
        clear |= a < 235;
    }
    clear && dark * 100 > light * 103
}

impl Preview {
    pub fn needs_dark_background(&self) -> bool {
        light_ink(&self.pixels)
    }
}

impl Material {
    /// Only the thumbnail and its descriptor change. The original image,
    /// checksum, material ID, placement dimensions and tags remain intact.
    pub fn set_legacy_preview(
        &mut self, bytes: &[u8], dark: Option<bool>, budget: usize, ctx: &Context,
    ) -> Result<()> {
        let image = source(bytes, 300, budget, ctx)?;
        let (w, h) = image.dimensions();
        let dark = dark.unwrap_or_else(|| light_ink(image.as_raw()));
        let png = codec::png(&DynamicImage::ImageRgba8(image))?;
        if png.len() > MIB {
            return Err(INVALID.into());
        }
        ctx.checkpoint()?;
        self.thumb = png;
        self.meta.preview_width = w;
        self.meta.preview_height = h;
        self.meta.preview_dark = dark;
        Ok(())
    }
}

/// Validated pixel data only. No EXIF, paths, executable content, or brush
/// parameters are copied into this cache. Multiple pack keys may share it.
pub struct PreparedPreview {
    png: Vec<u8>,
}

impl PreparedPreview {
    pub fn new(bytes: &[u8], budget: usize, ctx: &Context) -> Result<Self> {
        let image = source(bytes, MAX, budget, ctx)?;
        let png = codec::png(&DynamicImage::ImageRgba8(image))?;
        if png.len() > CAP {
            return Err(INVALID.into());
        }
        ctx.checkpoint()?;
        Ok(Self { png })
    }
    pub fn memory(&self) -> usize {
        self.png.capacity()
    }
    /// Accept the lowercase SHA-256 of a single brush file or the exact
    /// "<pack SHA-256>-<zero-based entry>" key used by the brush catalogue.
    pub fn store(&self, data: &Path, key: &str, ctx: &Context) -> Result<()> {
        ctx.checkpoint()?;
        key_parts(key)?;
        if data.as_os_str().is_empty() {
            return Err(IO.into());
        }
        let dir = directory(&data.join("materials"), true)?.ok_or(IO)?;
        let path = dir.join(format!("{key}.preview"));
        let digest = stamp(key, &self.png);
        if let Some((mut file, size)) = existing(&path)? {
            let mut header = [0; HEADER];
            file.read_exact(&mut header).map_err(|_| IO)?;
            if size != self.png.len() || &header[..8] != SIGNATURE || header[8..] != digest {
                return Err(CONFLICT.into());
            }
            let mut scratch = [0; 16 * 1024];
            for chunk in self.png.chunks(scratch.len()) {
                ctx.checkpoint()?;
                file.read_exact(&mut scratch[..chunk.len()]).map_err(|_| IO)?;
                if &scratch[..chunk.len()] != chunk {
                    return Err(CONFLICT.into());
                }
            }
            return Ok(());
        }
        let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|_| IO)?;
        temp.write_all(SIGNATURE).map_err(|_| IO)?;
        temp.write_all(&digest).map_err(|_| IO)?;
        for block in self.png.chunks(64 * 1024) {
            ctx.checkpoint()?;
            temp.write_all(block).map_err(|_| IO)?;
        }
        temp.as_file().sync_all().map_err(|_| IO)?;
        ctx.checkpoint()?;
        temp.persist_noclobber(path).map_err(|_| CONFLICT)?;
        Ok(())
    }
}

pub fn save_legacy_preview(
    data: &Path, key: &str, bytes: &[u8], budget: usize, ctx: &Context,
) -> Result<()> {
    key_parts(key)?;
    PreparedPreview::new(bytes, budget, ctx)?.store(data, key, ctx)
}

pub(crate) fn read(
    root: &Path, key: &str, side: u32, budget: usize, ctx: &Context,
) -> Result<Option<Preview>> {
    ctx.checkpoint()?;
    let (hash, index) = key_parts(key)?;
    let Some(dir) = directory(root, false)? else {
        return Ok(None);
    };
    let mut id = key;
    let mut entry = existing(&dir.join(format!("{id}.preview")))?;
    // A standalone file occupies slot 0. Never reuse its image for other
    // entries in a bundle, even if their display names coincide.
    if entry.is_none() && index == Some(0) {
        id = hash;
        entry = existing(&dir.join(format!("{id}.preview")))?;
    }
    let Some((mut file, size)) = entry else {
        return Ok(None);
    };
    guard(size + MIB / 2, budget)?;
    let mut header = [0; HEADER];
    file.read_exact(&mut header).map_err(|_| IO)?;
    let mut bytes = vec![0; size];
    for block in bytes.chunks_mut(64 * 1024) {
        ctx.checkpoint()?;
        file.read_exact(block).map_err(|_| IO)?;
    }
    if &header[..8] != SIGNATURE || header[8..] != stamp(id, &bytes) {
        return Err(CORRUPT.into());
    }
    let image = codec::decode(&bytes, budget - size)?;
    if image.width().max(image.height()) > MAX {
        return Err(CORRUPT.into());
    }
    drop(bytes);
    ctx.checkpoint()?;
    let reduced = scale(image.into_rgba8(), side.clamp(1, MAX));
    Ok(Some(Preview::render(DynamicImage::ImageRgba8(reduced), MAX)))
}

#[cfg(test)]
mod tests;
