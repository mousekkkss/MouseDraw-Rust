//! MDMAT v1. Directory listing touches only descriptors; the original and
//! its checksum are checked before import, export, placement and sampling.
use super::{
    Kind, LIMIT, MIB, Meta, Result, SIDE,
    catalog::{unique_tags, valid},
    clean, dimensions, guard, new_id,
};
use image::{DynamicImage, ImageFormat, ImageReader, Limits};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};

const MAGIC: &[u8; 8] = b"MDMAT\x1a01";
const HEADER: usize = 24;
pub(crate) const CONTAINER: usize = HEADER + 2 * MIB + LIMIT;
const CORRUPT: &str = "素材数据损坏或长度不一致";
const THUMB_SIDE: u32 = 2048;

pub struct Material {
    pub meta: Meta,
    pub(crate) original: Vec<u8>,
    pub(crate) thumb: Vec<u8>,
}

fn probe(data: &[u8], original: bool) -> Result<[u32; 2]> {
    let kind = image::guess_format(data).map_err(|_| "无法识别图像格式")?;
    if original && kind != ImageFormat::Png {
        return Err("素材内部图像需要是 PNG".into());
    }
    let (w, h) = ImageReader::with_format(Cursor::new(data), kind)
        .into_dimensions()
        .map_err(|_| "无法读取素材图像尺寸")?;
    dimensions(w, h)?;
    Ok([w, h])
}
pub(crate) fn decode(data: &[u8], budget: usize) -> Result<DynamicImage> {
    let [w, h] = probe(data, false)?;
    let pixels = dimensions(w, h)?;
    guard(pixels * 10, budget)?;
    let mut reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .map_err(|_| "无法读取图像")?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(w);
    limits.max_image_height = Some(h);
    limits.max_alloc = Some(budget.min(320 * MIB) as u64);
    reader.limits(limits);
    let image = reader.decode().map_err(|_| "图像解码失败或内存不足")?;
    if [image.width(), image.height()] != [w, h] {
        return Err(CORRUPT.into());
    }
    Ok(image)
}
pub(crate) fn png(image: &DynamicImage) -> Result<Vec<u8>> {
    let mut body = Cursor::new(Vec::new());
    image
        .write_to(&mut body, ImageFormat::Png)
        .map_err(|_| "无法编码素材 PNG")?;
    let bytes = body.into_inner();
    if bytes.len() > LIMIT {
        return Err("素材 PNG 超过 64 MiB".into());
    }
    Ok(bytes)
}
fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn fields(header: &[u8], actual: usize) -> Result<[usize; 3]> {
    if header.len() < HEADER || &header[..8] != MAGIC {
        return Err("无法识别素材文件版本".into());
    }
    let at = |i| u32::from_le_bytes(header[i..i + 4].try_into().unwrap()) as usize;
    let (meta, thumb, body) = (at(8), at(12), at(16));
    if !(1..=MIB).contains(&meta)
        || !(1..=MIB).contains(&thumb)
        || !(1..=LIMIT).contains(&body)
        || HEADER + meta + thumb + body != actual
    {
        return Err(CORRUPT.into());
    }
    Ok([meta, thumb, body])
}

fn descriptor(data: &[u8], bytes: usize) -> Result<Meta> {
    let mut m: Meta = serde_json::from_slice(data).map_err(|_| "素材描述不完整")?;
    dimensions(m.width, m.height)?;
    if !valid(&m.id)
        || m.kind == Kind::Brush
        || m.bytes != bytes
        || !(1..=THUMB_SIDE).contains(&m.preview_width)
        || !(1..=THUMB_SIDE).contains(&m.preview_height)
        || m.sha256.len() != 64
        || !m.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("素材属性异常".into());
    }
    m.name = clean(&m.name);
    if m.name.is_empty() {
        return Err("素材名称为空".into());
    }
    m.original = clean(&m.original);
    m.set = clean(&m.set);
    m.category = clean(&m.category);
    m.tags = unique_tags(m.tags.iter().map(String::as_str));
    if !matches!(m.format.as_str(), "gray" | "mask" | "mono" | "rgba") {
        m.format = "rgba".into();
    }
    if let Some(extra @ (Kind::Paper | Kind::Pattern)) = m.native_kind.take() {
        m.kind = extra;
    }
    if let Some(g) = &m.geometry
        && (g.get("width").and_then(|v| v.as_u64()) != Some(u64::from(m.width))
            || g.get("height").and_then(|v| v.as_u64()) != Some(u64::from(m.height)))
    {
        return Err("分格模板与素材尺寸不一致".into());
    }
    Ok(m)
}

/// Only a bounded prefix is needed for a directory or thumbnail request.
pub(crate) fn prefix(
    mut source: impl Read,
    len: usize,
    with_thumb: bool,
) -> Result<(Meta, Vec<u8>)> {
    let mut header = [0; HEADER];
    source.read_exact(&mut header).map_err(|_| CORRUPT)?;
    let [n, p, b] = fields(&header, len)?;
    let mut data = vec![0; n];
    source.read_exact(&mut data).map_err(|_| CORRUPT)?;
    let meta = descriptor(&data, b)?;
    let thumb = if with_thumb {
        let mut thumb = vec![0; p];
        source.read_exact(&mut thumb).map_err(|_| CORRUPT)?;
        if probe(&thumb, true)? != [meta.preview_width, meta.preview_height] {
            return Err(CORRUPT.into());
        }
        thumb
    } else {
        Vec::new()
    };
    Ok((meta, thumb))
}

impl Material {
    pub fn from_bytes(name: &str, kind: Kind, raw: Vec<u8>, budget: usize) -> Result<Self> {
        if raw.len() > LIMIT {
            return Err("原始图像超过 64 MiB".into());
        }
        let image = decode(&raw, budget.saturating_sub(raw.len()))?;
        let original = (image::guess_format(&raw).ok() == Some(ImageFormat::Png)).then_some(raw);
        Self::build(name, kind, image, original)
    }
    pub fn from_image(name: &str, kind: Kind, image: DynamicImage) -> Result<Self> {
        Self::build(name, kind, image, None)
    }
    fn build(name: &str, kind: Kind, image: DynamicImage, source: Option<Vec<u8>>) -> Result<Self> {
        let name = clean(name);
        if name.is_empty() || kind == Kind::Brush {
            return Err("请填写有效素材名称并选择图像分类".into());
        }
        let (w, h) = (image.width(), image.height());
        dimensions(w, h)?;
        let preview = if w.max(h) > 300 {
            image.thumbnail(300, 300).into_rgba8()
        } else {
            image.to_rgba8()
        };
        let size = preview.dimensions();
        let mut light = 0_u64;
        let mut dark = 0_u64;
        let mut clear = false;
        for p in preview.pixels() {
            let [r, g, b, a] = p.0;
            let y = (u64::from(r) * 54 + u64::from(g) * 183 + u64::from(b) * 19) / 256;
            light += (255 - y) * u64::from(a);
            dark += y.abs_diff(62) * u64::from(a);
            clear |= a < 235;
        }
        let thumb = png(&DynamicImage::ImageRgba8(preview))?;
        let original = match source {
            Some(v) => v,
            None => png(&image)?,
        };
        let meta = Meta {
            id: new_id()?,
            original: name.clone(),
            name,
            kind,
            category: kind.name().into(),
            set: "自建".into(),
            width: w,
            height: h,
            preview_width: size.0,
            preview_height: size.1,
            preview_dark: clear && dark * 100 > light * 103,
            format: "rgba".into(),
            sha256: digest(&original),
            bytes: original.len(),
            ..Meta::default()
        };
        Ok(Self {
            meta,
            original,
            thumb,
        })
    }
    pub fn image(&self, budget: usize) -> Result<DynamicImage> {
        decode(
            &self.original,
            budget.saturating_sub(self.original.len() + self.thumb.len()),
        )
    }
    pub fn original(&self) -> &[u8] {
        &self.original
    }
    pub fn decode(mut bytes: Vec<u8>) -> Result<Self> {
        let [n, p, b] = fields(&bytes, bytes.len())?;
        let crc = u32::from_le_bytes(bytes[20..24].try_into().unwrap());
        if crc != crc32fast::hash(&bytes[HEADER..]) {
            return Err("素材 CRC 校验失败".into());
        }
        let meta = descriptor(&bytes[HEADER..HEADER + n], b)?;
        let thumb = bytes[HEADER + n..HEADER + n + p].to_vec();
        bytes.copy_within(HEADER + n + p.., 0);
        bytes.truncate(b);
        if probe(&bytes, true)? != [meta.width, meta.height]
            || probe(&thumb, true)? != [meta.preview_width, meta.preview_height]
        {
            return Err("素材图像与描述尺寸不一致".into());
        }
        if digest(&bytes) != meta.sha256 {
            return Err("素材原图校验失败".into());
        }
        Ok(Self {
            meta,
            original: bytes,
            thumb,
        })
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut m = self.meta.clone();
        if matches!(m.kind, Kind::Paper | Kind::Pattern) {
            m.native_kind = Some(m.kind);
            m.kind = if m.kind == Kind::Paper {
                Kind::Texture
            } else {
                Kind::Image
            };
        }
        let json = serde_json::to_vec(&m).map_err(|_| "素材信息编码失败")?;
        if json.len() > MIB || self.thumb.len() > MIB || self.original.len() > LIMIT {
            return Err("素材或缩略图过大".into());
        }
        let valid = descriptor(&json, self.original.len())?;
        if valid.sha256 != digest(&self.original)
            || probe(&self.original, true)? != [valid.width, valid.height]
            || probe(&self.thumb, true)? != [valid.preview_width, valid.preview_height]
        {
            return Err(CORRUPT.into());
        }
        let mut result =
            Vec::with_capacity(HEADER + json.len() + self.thumb.len() + self.original.len());
        result.extend_from_slice(MAGIC);
        for n in [json.len(), self.thumb.len(), self.original.len(), 0] {
            result.extend_from_slice(&(n as u32).to_le_bytes());
        }
        result.extend_from_slice(&json);
        result.extend_from_slice(&self.thumb);
        result.extend_from_slice(&self.original);
        let crc = crc32fast::hash(&result[HEADER..]);
        result[20..24].copy_from_slice(&crc.to_le_bytes());
        Ok(result)
    }
}
