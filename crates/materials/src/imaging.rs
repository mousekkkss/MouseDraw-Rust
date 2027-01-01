use super::{Context, Kind, Material, Result, dimensions, guard};
use image::{DynamicImage, ImageBuffer, Pixel, Rgba, RgbaImage};
use mousedraw_canvas::{
    Brush, Depth, Document, EDGE, Editor, InkPoint, SIDE, StrokeSpec, Tool, flatten_tile, mul,
    rgba8,
};
use mousedraw_ink::Texture;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Capture {
    Layer,
    Visible,
    Selection,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Auto,
    Alpha,
    Dark,
    Light,
    Color,
}

pub struct Preview {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub palette: Vec<[u8; 3]>,
}
impl Preview {
    pub fn render(source: DynamicImage, max: u32) -> Self {
        let limit = max.clamp(1, 4096);
        let side = source.width().max(source.height());
        let preview = if side > limit && side <= 2048 && limit <= 300 && source.color().has_alpha() {
            // Imported thumbnail PNGs and brush samples can carry arbitrary
            // RGB behind zero alpha. Keep that colour out of low-memory cards.
            DynamicImage::ImageRgba8(super::source_preview::scale(source.into_rgba8(), limit))
        } else if side > limit {
            source.thumbnail(limit, limit)
        } else {
            source
        };
        let image = preview.into_rgba8();
        let (width, height) = image.dimensions();
        let palette = palette(&image);
        Self {
            width,
            height,
            pixels: image.into_raw(),
            palette,
        }
    }
    pub fn sample(&self, u: f32, v: f32) -> Option<[u8; 4]> {
        if !(0.0..1.).contains(&u) || !(0.0..1.).contains(&v) {
            return None;
        }
        let x = (u * self.width as f32) as usize;
        let y = (v * self.height as f32) as usize;
        let offset = 4 * (y * self.width as usize + x);
        self.pixels.get(offset..offset + 4)?.try_into().ok()
    }
}

fn palette(image: &RgbaImage) -> Vec<[u8; 3]> {
    let mut histogram = vec![[0u64; 4]; 4096];
    for pixel in image
        .pixels()
        .step_by((image.as_raw().len() / 262_144).max(1))
    {
        let [r, g, b, a] = pixel.0;
        if a < 12 {
            continue;
        }
        let slot = ((r as usize >> 4) << 8) | ((g as usize >> 4) << 4) | (b as usize >> 4);
        let cell = &mut histogram[slot];
        for (value, sample) in cell.iter_mut().zip([r, g, b, 1]) {
            *value += u64::from(sample) * u64::from(a);
        }
    }
    histogram.retain(|q| q[3] > 0);
    histogram.sort_unstable_by_key(|q| std::cmp::Reverse(q[3]));
    let mut colors: Vec<[u8; 3]> = Vec::new();
    for bin in histogram {
        let rgb = std::array::from_fn(|i| ((bin[i] + bin[3] / 2) / bin[3]) as u8);
        if colors.iter().all(|v| {
            v.iter()
                .zip(rgb)
                .map(|(a, b)| i32::from(a.abs_diff(b)).pow(2))
                .sum::<i32>()
                >= 24 * 24
        }) {
            colors.push(rgb);
            if colors.len() == 12 {
                break;
            }
        }
    }
    colors
}

pub fn brush_preview(mut brush: Brush, ctx: &Context) -> Result<Preview> {
    ctx.checkpoint()?;
    brush.size = brush.size.clamp(12., 64.);
    brush.spacing = brush.spacing.max(0.045);
    brush.airbrush_hz = 0.;
    brush.stabilization = 0.;
    let mut editor = Editor::new(Document::new(300, 108, Depth::Sixteen)?);
    let mut last = InkPoint::default();
    if !editor.begin(StrokeSpec {
        brush,
        tool: Tool::Brush,
        color: [7710, 8481, 10537, 65535],
        seed: 317,
    }) {
        return Err("无法创建笔刷预览".into());
    }
    for step in 0..=72 {
        if step % 12 == 0 {
            ctx.checkpoint()?;
        }
        let u = step as f32 / 72.;
        let pressure = (u * std::f32::consts::PI).sin().max(0.).sqrt() * 0.93 + 0.06;
        last = InkPoint::new(
            24. + 252. * u,
            54. - 19. * (u * 6.2).sin(),
            pressure,
            step * 5600,
        );
        editor.push(last);
    }
    editor.end_at(last);
    let image = RgbaImage::from_fn(300, 108, |x, y| {
        Rgba(rgba8(editor.doc().active_layer().pixels.pixel(x, y)))
    });
    Ok(Preview::render(DynamicImage::ImageRgba8(image), 300))
}

pub fn texture_image(texture: &Texture) -> DynamicImage {
    let image = ImageBuffer::from_fn(texture.width(), texture.height(), |x, y| {
        let i = (y * texture.width() + x) as usize;
        let [r, g, b] = texture.rgb().map_or([0; 3], |p| p[i]);
        Rgba([r, g, b, texture.coverage()[i]])
    });
    DynamicImage::ImageRgba16(image)
}

pub fn capture(
    doc: &Document,
    source: Capture,
    trim: bool,
    budget: usize,
    ctx: &Context,
) -> Result<DynamicImage> {
    let active = doc.active_layer();
    if source == Capture::Layer && active.group {
        return Err("请先选择像素图层".into());
    }
    let mask = if source == Capture::Selection {
        Some(doc.selection.as_ref().ok_or("请先建立选区")?)
    } else {
        None
    };
    let [left, top, right, bottom] = if let Some(mask) = mask {
        mask.bounds().ok_or("当前选区为空")?
    } else {
        [0, 0, doc.width, doc.height]
    };
    let area = dimensions(right - left, bottom - top)?;
    guard(area * 20, budget)?;
    let mut out = ImageBuffer::from_pixel(right - left, bottom - top, Rgba([0; 4]));
    let mut visible = [right, bottom, left, top];
    for cy in top / EDGE..bottom.div_ceil(EDGE) {
        ctx.checkpoint()?;
        for cx in left / EDGE..right.div_ceil(EDGE) {
            let key = [cx, cy];
            let pixels = if source == Capture::Layer {
                let Some(tile) = active.pixels.tile(key) else {
                    continue;
                };
                tile.read_pixels()
            } else {
                std::borrow::Cow::Owned(flatten_tile(doc, key, false))
            };
            for y in (cy * EDGE).max(top)..((cy + 1) * EDGE).min(bottom) {
                for x in (cx * EDGE).max(left)..((cx + 1) * EDGE).min(right) {
                    let mut c = pixels[(y % EDGE) as usize * SIDE + (x % EDGE) as usize];
                    if let Some(mask) = mask {
                        c[3] = mul(c[3], mask.value(x, y));
                    }
                    if c[3] == 0 {
                        continue;
                    }
                    visible[0] = visible[0].min(x);
                    visible[1] = visible[1].min(y);
                    visible[2] = visible[2].max(x + 1);
                    visible[3] = visible[3].max(y + 1);
                    out.put_pixel(x - left, y - top, Rgba(c));
                }
            }
        }
    }
    if visible[2] <= visible[0] {
        return Err("范围内没有可见像素".into());
    }
    let mut image = DynamicImage::ImageRgba16(out);
    if trim && mask.is_none() && visible != [left, top, right, bottom] {
        let [x, y, r, b] = visible;
        image = image.crop_imm(x - left, y - top, r - x, b - y);
    }
    if doc.depth == Depth::Eight {
        image = DynamicImage::ImageRgba8(image.into_rgba8());
    }
    Ok(image)
}

fn brightness([r, g, b, _]: [u16; 4]) -> u16 {
    ((u32::from(r) * 2126 + u32::from(g) * 7152 + u32::from(b) * 722 + 5000) / 10_000) as u16
}
fn automatic(
    (w, h): (u32, u32), pixels: impl Iterator<Item = (u32, u32, [u16; 4])>, paper: bool,
) -> Tone {
    let mut sum = [0f64; 5];
    let mut edge_weight = 0.;
    for (x, y, c) in pixels {
        let alpha = f64::from(c[3]) / 65535.;
        let l = f64::from(brightness(c)) / 65535.;
        sum[0] += alpha;
        sum[1] += alpha * l;
        sum[2] += alpha * l * l;
        if x < w.div_ceil(16)
            || y < h.div_ceil(16)
            || x + w.div_ceil(16) >= w
            || y + h.div_ceil(16) >= h
        {
            edge_weight += 1.;
            sum[3] += alpha;
            sum[4] += alpha * l;
        }
    }
    let avg = sum[1] / sum[0].max(1.);
    if sum[2] / sum[0].max(1.) - avg * avg < 0.0001 {
        Tone::Alpha
    } else if paper || (sum[3] > 0.8 * edge_weight && sum[4] / sum[3] < (avg - 0.025).min(0.57)) {
        Tone::Light
    } else {
        Tone::Dark
    }
}

fn texture_pixels<P: Pixel>(
    pixels: &ImageBuffer<P, Vec<P::Subpixel>>,
    scale: u16,
    tone: Tone,
    invert: bool,
    paper: bool,
) -> Result<Texture>
where P::Subpixel: Into<u16> {
    let (w, h) = pixels.dimensions();
    let rgba = |p: &P| p.to_rgba().0.map(|v| {
        let word: u16 = v.into();
        word * scale
    });
    let tone = if tone == Tone::Auto {
        automatic((w, h), pixels.enumerate_pixels().map(|(x, y, p)| (x, y, rgba(p))), paper)
    } else {
        tone
    };
    let alpha = |v: u16| if invert { !v } else { v };
    let input = pixels.pixels().map(rgba);
    const MEMORY: &str = "没有足够内存创建笔尖或纹理";
    let texture = if tone == Tone::Color {
        Texture::colored_from_iter(w, h, input.map(|[r, g, b, a]| [r, g, b, alpha(a)]))
    } else {
        let mut mask = Vec::new();
        mask.try_reserve_exact(dimensions(w, h)?).map_err(|_| MEMORY)?;
        mask.extend(input.map(|c| match tone {
            Tone::Light => mul(alpha(brightness(c)), c[3]),
            Tone::Dark => mul(alpha(!brightness(c)), c[3]),
            _ => alpha(c[3]),
        }));
        Texture::new(w, h, mask)
    }.ok_or(MEMORY)?;
    if !texture.coverage().iter().any(|&a| a != 0) {
        return Err("取样结果完全透明，请换用其他通道".into());
    }
    Ok(texture)
}

fn sample_image(image: DynamicImage, tone: Tone, invert: bool, paper: bool) -> Result<Texture> {
    // Only expand the current pixel. Release the decoded image before mip preparation.
    match image {
        DynamicImage::ImageLuma8(v) => texture_pixels(&v, 257, tone, invert, paper),
        DynamicImage::ImageLumaA8(v) => texture_pixels(&v, 257, tone, invert, paper),
        DynamicImage::ImageRgb8(v) => texture_pixels(&v, 257, tone, invert, paper),
        DynamicImage::ImageRgba8(v) => texture_pixels(&v, 257, tone, invert, paper),
        DynamicImage::ImageLuma16(v) => texture_pixels(&v, 1, tone, invert, paper),
        DynamicImage::ImageLumaA16(v) => texture_pixels(&v, 1, tone, invert, paper),
        DynamicImage::ImageRgb16(v) => texture_pixels(&v, 1, tone, invert, paper),
        DynamicImage::ImageRgba16(v) => texture_pixels(&v, 1, tone, invert, paper),
        other => texture_pixels(&other.into_rgba16(), 1, tone, invert, paper),
    }
}

impl Material {
    pub fn texture(&self, tone: Tone, invert: bool, paper: bool, budget: usize) -> Result<Texture> {
        let mut image = self.image(budget)?;
        let limit = if paper { 1024 } else { 2048 };
        if image.width().max(image.height()) > limit {
            image = image.thumbnail(limit, limit);
        }
        let result = sample_image(image, tone, invert, paper)?;
        result.prepare();
        Ok(result)
    }

    pub fn from_texture(name: &str, texture: &Texture, paper: bool) -> Result<Self> {
        Self::from_image(
            name,
            if paper { Kind::Texture } else { Kind::Tip },
            texture_image(texture),
        )
    }
}

#[test]
fn native_material_sampling_matches_full_rgba16_tones_and_inversion() {
    let source = DynamicImage::ImageRgba16(ImageBuffer::from_fn(5, 3, |x, y| {
        let c = ((5 * y + x) as u16).wrapping_mul(7919);
        Rgba([c, !c, c.rotate_left(7), if x == 0 { 0 } else { !c }])
    }));
    for image in [
        DynamicImage::ImageLuma8(source.to_luma8()),
        DynamicImage::ImageLumaA8(source.to_luma_alpha8()),
        DynamicImage::ImageRgb8(source.to_rgb8()),
        DynamicImage::ImageRgba8(source.to_rgba8()),
        DynamicImage::ImageLuma16(source.to_luma16()),
        DynamicImage::ImageLumaA16(source.to_luma_alpha16()),
        DynamicImage::ImageRgb16(source.to_rgb16()),
        source,
    ] {
        let base = image.to_rgba16();
        for (paper, invert) in [(false, false), (false, true), (true, false), (true, true)] {
            for mode in [Tone::Color, Tone::Alpha, Tone::Light, Tone::Dark, Tone::Auto] {
                let actual = sample_image(image.clone(), mode, invert, paper);
                let tone = if mode == Tone::Auto {
                    automatic(base.dimensions(), base.enumerate_pixels().map(|(x, y, p)| (x, y, p.0)), paper)
                } else { mode };
                let expected: Vec<_> = base.pixels().map(|p| {
                    let [r, g, b, a] = p.0;
                    let mut value = match tone {
                        Tone::Light => brightness(p.0),
                        Tone::Dark => u16::MAX - brightness(p.0),
                        _ => a,
                    };
                    if invert { value = u16::MAX - value; }
                    if matches!(tone, Tone::Light | Tone::Dark) { value = mul(value, a); }
                    [r, g, b, value]
                }).collect();
                if expected.iter().all(|p| p[3] == 0) {
                    assert!(actual.is_err());
                    continue;
                }
                let tex = actual.unwrap();
                assert_eq!(tex.rgb().is_some(), mode == Tone::Color);
                for (i, [r, g, b, a]) in expected.into_iter().enumerate() {
                    assert_eq!(tex.coverage()[i], a);
                    if let Some(rgb) = tex.rgb() { assert_eq!(rgb[i], [r, g, b]); }
                }
            }
        }
    }
}
