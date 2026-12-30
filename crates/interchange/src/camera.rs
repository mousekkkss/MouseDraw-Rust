//! Native sensor import. The raw file is opened from an immutable buffer, never
//! from a path embedded in metadata. Keep the recipe and original associated
//! with the layer, so later processing can start from the sensor again.
use super::{Context, Depth, Document, EDGE, Imported, Layer, ORIGINAL_KEY, Result, Tiles, tiles};
use flashraw::{
    Backend, CancelToken, CorruptionPolicy, DecodeOptions, FlashRaw, FrameSource, Limits,
    OutputFormat,
};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Seek, SeekFrom},
    sync::Arc,
};
mod probe;
#[cfg(test)]
mod tests;
pub use probe::{EXTENSIONS, detected_extension, extension};

const MODEL: &str = "interchange.camera.v1";
const MAX_FILE: u64 = 512 << 20;
const EMBED: u64 = 128 << 20;
const PIXELS: u64 = 67_108_864;
const SIDE: u32 = 16_384;
const BUDGET: &str = "相机原稿超出工作内存，请释放其他工程或提高工作内存预算";
const BAD: &str = "无法严格解码相机原始数据，请检查机型、压缩方式和文件完整性";
const SOURCE: &str = "未找到匹配的相机原稿，请重新导入原始文件";

macro_rules! choices {
    ($name:ident,$default:ident,$($rest:ident),+) => {
        #[derive(Debug,Clone,Copy,Serialize,Deserialize,Default,PartialEq,Eq)]
        #[serde(rename_all="kebab-case")]
        pub enum $name { #[default] $default, $($rest),+ }
    };
}
choices!(Method, Auto, Bilinear, Ahd, EdgeAware, Rcd);
choices!(Balance, AsShot, Auto, Daylight);
choices!(Highlights, Reconstruct, Clip, Neutral, Blend);
choices!(Denoise, Off, Low, Medium, High);

#[derive(Debug, Clone, Copy, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct Recipe {
    pub demosaic: Method,
    pub white_balance: Balance,
    pub highlights: Highlights,
    pub noise_reduction: Denoise,
    pub chromatic_aberration: bool,
    pub apply_gain_table_map: bool,
    /// Compensation before the first integer conversion, in hundredths of EV.
    pub compensation: i16,
}
impl Recipe {
    fn check(self) -> Result<Self> {
        if !(-500..=500).contains(&self.compensation) {
            return Err("原稿曝光补偿应在 ±5 EV 之间".into());
        }
        Ok(self)
    }
    fn options(self, limits: Limits, ctx: &Context) -> Result<DecodeOptions> {
        use flashraw::{
            Demosaic as M, Highlights as H, NoiseReduction as N, WhiteBalanceMode as W,
        };
        self.check()?;
        let mut o = DecodeOptions::new(OutputFormat::LinearRgbF32);
        o.backend = Backend::Cpu;
        o.limits = limits;
        o.crop = true;
        o.corruption_policy = CorruptionPolicy::Strict;
        o.preview_fallback = false;
        o.cancel = Some(CancelToken::from_flag(ctx.cancel_signal()));
        o.demosaic = match self.demosaic {
            Method::Auto => M::Auto,
            Method::Bilinear => M::Bilinear,
            Method::Ahd => M::Ahd,
            Method::EdgeAware => M::EdgeAware,
            Method::Rcd => M::Rcd,
        };
        o.white_balance = match self.white_balance {
            Balance::AsShot => W::AsShot,
            Balance::Auto => W::Auto,
            Balance::Daylight => W::Daylight,
        };
        o.highlights = match self.highlights {
            Highlights::Reconstruct => H::Reconstruct,
            Highlights::Clip => H::Clip,
            Highlights::Neutral => H::Neutral,
            Highlights::Blend => H::Blend,
        };
        o.noise_reduction = match self.noise_reduction {
            Denoise::Off => N::Off,
            Denoise::Low => N::Low,
            Denoise::Medium => N::Medium,
            Denoise::High => N::High,
        };
        o.chromatic_aberration = self.chromatic_aberration;
        o.apply_gain_table_map = self.apply_gain_table_map;
        Ok(o)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Report {
    pub size: [u32; 2],
    pub format: String,
    pub bits: u8,
    pub camera: String,
    pub exposure: String,
    pub bayer: bool,
    pub mosaic: bool,
    pub gain_map: bool,
    pub orientation: u8,
    pub black: f32,
    pub white: u32,
    pub multipliers: Option<[f32; 3]>,
    pub recipe: Recipe,
    pub embedded: bool,
    pub warnings: usize,
    digest: String,
}
fn safe_label(s: &str) -> String {
    s.chars()
        .filter(|v| {
            !v.is_control() && !matches!(*v,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .take(96)
        .collect()
}
fn digest(data: &[u8], ctx: &Context) -> Result<String> {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for chunk in data.chunks(1 << 20) {
        ctx.checkpoint()?;
        hasher.update(chunk);
    }
    Ok(format!("{:x}", hasher.finalize()))
}
fn exposure(e: &flashraw::ExposureInfo) -> String {
    let mut parts = Vec::with_capacity(4);
    if let Some(iso) = e.iso.filter(|v| *v > 0) {
        parts.push(format!("ISO {iso}"))
    }
    if let Some(f) = e.f_number.filter(|v| (0.1..=256.).contains(v)) {
        parts.push(format!("f/{f:.1}"))
    }
    if let Some(s) = e.exposure_time.filter(|v| (0.0000001..=1e6).contains(v)) {
        parts.push(if s < 0.5 {
            format!("1/{:.0} s", 1. / s)
        } else {
            format!("{s:.2} s")
        });
    }
    if let Some(f) = e.focal_length.filter(|v| (0.1..=1e5).contains(v)) {
        parts.push(format!("{f:.1} mm"))
    }
    parts.join(" · ")
}

pub fn report(layer: &Layer) -> Option<Report> {
    let stored = layer.metadata.get(MODEL)?;
    if stored.len() > 4096 {
        return None;
    }
    let r = serde_json::from_str::<Report>(stored).ok()?;
    dimensions(r.size).ok()?;
    r.recipe.check().ok()?;
    if r.camera != safe_label(&r.camera)
        || r.format != safe_label(&r.format)
        || r.exposure != safe_label(&r.exposure)
        || !(1..=8).contains(&r.orientation)
        || r.digest.len() != 64
        || !r.digest.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    Some(r)
}
pub fn attach(layer: &mut Layer, r: &Report) -> Result<()> {
    let json = serde_json::to_string(r).map_err(|_| BAD)?;
    if json.len() > 4096 {
        return Err(BAD.into());
    }
    layer.metadata.insert(MODEL.into(), json.into());
    if r.embedded {
        layer.metadata.insert(
            "interchange.source".into(),
            serde_json::json!(ORIGINAL_KEY).to_string().into(),
        );
    }
    Ok(())
}

/// Arc storage is shared with the editor, its undo snapshots and in-flight jobs.
/// Do not accept a mutable path, a different attachment, or an unverified layer.
#[derive(Clone)]
pub struct Source {
    bytes: Arc<[u8]>,
    info: Report,
}
impl Source {
    pub fn for_layer(doc: &Document, layer: &Layer) -> Option<Self> {
        let info = report(layer)?;
        if !info.embedded || info.size != doc.dimensions() || doc.depth != Depth::Sixteen {
            return None;
        }
        let bytes = doc.assets.get(ORIGINAL_KEY)?;
        if bytes.len() as u64 > EMBED || bytes.len() < 8 {
            return None;
        }
        Some(Self {
            bytes: bytes.clone(),
            info,
        })
    }
    pub fn info(&self) -> &Report {
        &self.info
    }
    pub fn decode(&self, recipe: Recipe, budget: usize, ctx: &Context) -> Result<Frame> {
        ctx.checkpoint()?;
        if digest(&self.bytes, ctx)? != self.info.digest {
            return Err(SOURCE.into());
        }
        let mut output = develop(&self.bytes, recipe, budget, ctx)?;
        if output.info.size != self.info.size {
            return Err(SOURCE.into());
        }
        output.info.digest = self.info.digest.clone();
        output.info.embedded = true;
        Ok(output)
    }
}
pub struct Frame {
    pub pixels: Tiles,
    pub info: Report,
}

fn dimensions([w, h]: [u32; 2]) -> Result<u64> {
    let n = u64::from(w) * u64::from(h);
    if n == 0 || w > SIDE || h > SIDE || n > PIXELS {
        return Err("相机原稿最长边为 16384 像素，总计不超过 6710 万像素".into());
    }
    Ok(n)
}
fn estimate(size: [u32; 2]) -> Result<usize> {
    let count = dimensions(size)?;
    let pages = u64::from(size[0].div_ceil(EDGE)) * u64::from(size[1].div_ceil(EDGE));
    usize::try_from((pages * (tiles::BYTES + 512) as u64 + 12 * count).max(28 * count) + (2 << 20))
        .map_err(|_| BUDGET.into())
}
fn limits(budget: usize) -> Result<Limits> {
    if budget < 3 << 20 {
        return Err(BUDGET.into());
    }
    Ok(Limits::default()
        .with_max_dimension(SIDE)
        .with_max_output_pixels(PIXELS.min(budget as u64 / 12))
        .with_max_samples((PIXELS * 4).min(budget as u64 / 2))
        .with_max_memory(budget as u64))
}
fn reason(err: flashraw::Error, ctx: &Context) -> String {
    if let Err(e) = ctx.checkpoint() {
        return e;
    }
    match err {
        flashraw::Error::LimitExceeded(_) => BUDGET.into(),
        _ => BAD.into(),
    }
}

// Map displayed rows to source offsets so the expensive tile lookup is once
// per span rather than once per channel. No rotated float copy is necessary.
fn index(x: u32, y: u32, [w, h]: [u32; 2], o: u8) -> usize {
    let (u, v) = match o {
        2 => (w - 1 - x, y),
        3 => (w - 1 - x, h - 1 - y),
        4 => (x, h - 1 - y),
        5 => (y, x),
        6 => (y, h - 1 - x),
        7 => (w - 1 - y, h - 1 - x),
        8 => (w - 1 - y, x),
        _ => (x, y),
    };
    (v * w + u) as usize * 3
}
fn channel(v: f32, gain: f64) -> u16 {
    let x = (v as f64 * gain).clamp(0., 1.);
    let srgb = if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1. / 2.4) - 0.055
    };
    (srgb * 65535.).round() as u16
}
fn convert(
    rgb: &[f32],
    size: [u32; 2],
    orientation: u8,
    ev: i16,
    budget: usize,
    ctx: &Context,
) -> Result<Tiles> {
    let count = dimensions(size)?;
    if rgb.len() as u64 != 3 * count || !(1..=8).contains(&orientation) {
        return Err(BAD.into());
    }
    let [w, h] = if orientation >= 5 {
        [size[1], size[0]]
    } else {
        size
    };
    if estimate([w, h])? > budget {
        return Err(BUDGET.into());
    }
    let gain = (f64::from(ev) / 100.).exp2();
    let mut out = Tiles::default();
    for y in 0..h {
        if y % 16 == 0 {
            ctx.checkpoint()?;
        }
        let mut x = 0;
        while x < w {
            let row = out.row_mut(x, y, w);
            for dst in row {
                let i = index(x, y, size, orientation);
                let [r, g, b] = [rgb[i], rgb[i + 1], rgb[i + 2]];
                if !(r.is_finite() && g.is_finite() && b.is_finite()) {
                    return Err(BAD.into());
                }
                *dst = [channel(r, gain), channel(g, gain), channel(b, gain), 65535];
                x += 1;
            }
        }
    }
    Ok(out)
}

fn develop(bytes: &[u8], recipe: Recipe, budget: usize, ctx: &Context) -> Result<Frame> {
    ctx.checkpoint()?;
    let limits = limits(budget)?;
    let file = FlashRaw::open_with(bytes, limits).map_err(|e| reason(e, ctx))?;
    let meta = file.metadata();
    let area = [meta.width, meta.height];
    if estimate(area)? > budget {
        return Err(BUDGET.into());
    }
    let cfa = file.frame_info().cfa.as_ref();
    let bayer = cfa.is_some_and(|c| c.is_bayer());
    let gain_map = meta
        .dng
        .as_ref()
        .is_some_and(|d| d.gain_table_map.is_some());
    let mut recipe = recipe.check()?;
    if !bayer {
        if cfa.is_none() || matches!(recipe.demosaic, Method::Ahd | Method::Rcd) {
            recipe.demosaic = Method::Auto;
        }
        recipe.chromatic_aberration = false;
    }
    recipe.apply_gain_table_map &= gain_map;
    let options = recipe.options(limits, ctx)?;
    if file.estimated_memory(&options) > budget as u64 {
        return Err(BUDGET.into());
    }
    ctx.checkpoint()?;
    let f = file.decode(options).map_err(|e| reason(e, ctx))?;
    if !matches!(f.source, FrameSource::Sensor)
        || !matches!(f.output, OutputFormat::LinearRgbF32)
        || f.cpp != 3
    {
        return Err("相机没有输出全精度线性 RGB 数据，已停止导入".into());
    }
    let orientation = f.orientation.exif() as u8;
    let size = if f.orientation.swaps_dimensions() {
        [f.height, f.width]
    } else {
        [f.width, f.height]
    };
    let camera = safe_label(if meta.model.is_empty() {
        meta.unique_camera_model.as_deref().unwrap_or("")
    } else {
        &meta.model
    });
    let info = Report {
        size,
        orientation,
        camera,
        recipe,
        bayer,
        mosaic: cfa.is_some(),
        gain_map,
        format: meta.format.map_or("RAW", |fmt| fmt.name()).to_string(),
        exposure: exposure(&meta.exposure),
        bits: meta.bits_per_sample,
        black: f.black_level.mean(),
        white: f.white_level.at(0),
        multipliers: f
            .white_balance
            .as_ref()
            .map(|w| [w.coeffs[0], w.coeffs[1], w.coeffs[2]]),
        warnings: f.warnings.len(),
        digest: String::new(),
        embedded: false,
    };
    drop(file);
    let rgb = f.as_f32().ok_or(BAD)?;
    let pixels = convert(
        rgb,
        [f.width, f.height],
        orientation,
        recipe.compensation,
        budget,
        ctx,
    )?;
    Ok(Frame { pixels, info })
}

pub(super) fn open(
    input: &mut (impl Read + Seek),
    budget: usize,
    ctx: &Context,
) -> Result<Imported> {
    ctx.checkpoint()?;
    let size = input.seek(SeekFrom::End(0)).map_err(super::err)?;
    if size < 8 {
        return Err(BAD.into());
    }
    if size > MAX_FILE || size > budget as u64 / 2 {
        return Err(BUDGET.into());
    }
    input.rewind().map_err(super::err)?;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size as usize).map_err(|_| BUDGET)?;
    let mut scratch = [0u8; 16384];
    while bytes.len() < size as usize {
        ctx.checkpoint()?;
        let n = (size as usize - bytes.len()).min(scratch.len());
        input.read_exact(&mut scratch[..n]).map_err(super::err)?;
        bytes.extend_from_slice(&scratch[..n]);
    }
    let free = budget.checked_sub(bytes.capacity()).ok_or(BUDGET)?;
    let Frame { pixels, mut info } = develop(&bytes, Recipe::default(), free, ctx)?;
    let [w, h] = info.size;
    let mut doc = Document::new(w, h, Depth::Sixteen)?;
    doc.dpi = 300.;
    doc.paper = None;
    let mut warnings = Vec::new();
    if info.warnings > 0 {
        warnings.push(format!(
            "相机解码器报告了 {} 项提示，请对照原稿检查颜色。",
            info.warnings
        ));
    }
    info.digest = digest(&bytes, ctx)?;
    if size <= EMBED
        && free.saturating_sub(pixels.len().saturating_mul(tiles::BYTES + 512)) >= bytes.len()
    {
        doc.assets.insert(ORIGINAL_KEY.into(), bytes.into());
        info.embedded = true;
        warnings.push("已内嵌相机原稿，分享工程前请留意原片中的位置等信息。".into());
    } else {
        warnings.push("相机原稿超过内嵌额度，已保存 16 位图层，请另外保留原始文件。".into());
    }
    let layer = doc.active_mut();
    layer.name = "相机原稿".into();
    layer.pixels = pixels;
    attach(layer, &info)?;
    doc.validate()?;
    Ok(Imported { doc, warnings })
}

pub(super) fn sniff(input: &mut (impl Read + Seek), tag: [u8; 8]) -> Result<bool> {
    probe::has_sensor(input, tag)
}

/// Counts of black/white-normalized sensor sites, before demosaicing,
/// white balance, gamut conversion, exposure and the display transfer curve.
pub struct Histogram {
    pub counts: [[u32; 256]; 4],
    pub total: u64,
    pub clipped: [u64; 2],
    pub channels: bool,
}
impl Source {
    pub fn histogram(&self, budget: usize, ctx: &Context) -> Result<Histogram> {
        ctx.checkpoint()?;
        if digest(&self.bytes, ctx)? != self.info.digest {
            return Err(SOURCE.into());
        }
        let limits = limits(budget)?;
        let file = FlashRaw::open_with(self.bytes.as_ref(), limits).map_err(|e| reason(e, ctx))?;
        let mut opts = DecodeOptions::new(OutputFormat::NormalizedF32);
        opts.backend = Backend::Cpu;
        opts.limits = limits;
        opts.preview_fallback = false;
        opts.corruption_policy = CorruptionPolicy::Strict;
        opts.cancel = Some(CancelToken::from_flag(ctx.cancel_signal()));
        opts.crop = true;
        let f = file.decode(opts).map_err(|e| reason(e, ctx))?;
        let n = dimensions([f.width, f.height])?;
        let data = f.as_f32().ok_or(BAD)?;
        if !matches!(f.source, FrameSource::Sensor)
            || !matches!(f.output, OutputFormat::NormalizedF32)
            || !matches!(f.cpp, 1 | 3)
            || n * u64::from(f.cpp) != data.len() as u64
        {
            return Err("此原稿不能单独读取传感器直方图".into());
        }
        let mut hist = Histogram {
            counts: [[0; 256]; 4],
            total: 0,
            clipped: [0, 0],
            channels: false,
        };
        let cpp = f.cpp as usize;
        for (y, row) in data.chunks_exact(f.width as usize * cpp).enumerate() {
            if y % 32 == 0 {
                ctx.checkpoint()?;
            }
            for (i, v) in row.iter().copied().enumerate() {
                if !v.is_finite() {
                    return Err(BAD.into());
                }
                let bin = ((v * 256.) as usize).min(255);
                hist.counts[3][bin] += 1;
                hist.clipped[0] += u64::from(v <= 0.);
                hist.clipped[1] += u64::from(v >= 1.);
                hist.total += 1;
                let channel = if cpp == 3 {
                    i % 3
                } else {
                    match f.cfa.as_ref().map(|c| c.color_at(i, y)) {
                        Some(flashraw::CfaColor::Red) => 0,
                        Some(flashraw::CfaColor::Green) => 1,
                        Some(flashraw::CfaColor::Blue) => 2,
                        _ => continue,
                    }
                };
                hist.channels = true;
                hist.counts[channel][bin] += 1;
            }
        }
        ctx.checkpoint()?;
        Ok(hist)
    }
}
