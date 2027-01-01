use super::{Budget, MIB, Parse, Problem, debit};
use base64::{Engine, engine::general_purpose::STANDARD};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use mousedraw_ink::Texture;
use std::io::Cursor;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Use {
    Head,
    Paper,
    /// MouseDraw samples already store their coverage in the alpha channel.
    Alpha,
    Color,
}

pub(crate) fn inline(data: &str, invert: bool, budget: &mut Budget) -> Parse<Texture> {
    embedded(data, Use::Alpha, invert, budget)
}

pub(crate) fn tip(data: &str, color: bool, budget: &mut Budget) -> Parse<Texture> {
    embedded(
        data,
        if color { Use::Color } else { Use::Alpha },
        false,
        budget,
    )
}

fn embedded(data: &str, mode: Use, invert: bool, budget: &mut Budget) -> Parse<Texture> {
    let (header, payload) = data.split_once(',').ok_or("取样笔尖缺少图像数据")?;
    if !matches!(
        header,
        "data:image/png;base64" | "data:image/jpeg;base64" | "data:image/webp;base64"
    ) || payload.len() > 22 * MIB
    {
        return Err("笔刷仅可使用内嵌的 PNG、JPEG 或 WebP 图像".into());
    }
    let bytes = STANDARD
        .decode(payload.as_bytes())
        .map_err(|_| "取样图像编码损坏")?;
    decode(&bytes, mode, invert, budget)
}

pub(crate) fn decode(bytes: &[u8], mode: Use, invert: bool, budget: &mut Budget) -> Parse<Texture> {
    if bytes.len() > 16 * MIB {
        return Err("单幅取样素材不能超过 16 MiB".into());
    }
    let format = image::guess_format(bytes).map_err(|_| "无法识别内嵌图像")?;
    if !matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP
    ) {
        return Err("仅支持 PNG、JPEG 和 WebP 笔刷图像".into());
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some((144 * MIB) as u64);
    reader.limits(limits);
    let decoder = reader.into_decoder().map_err(|_| "图像头损坏或尺寸超限")?;
    let (w, h) = decoder.dimensions();
    let area = budget.pixels(w, h)?;
    if mode == Use::Color {
        debit(
            &mut budget.pixels,
            area * 3,
            "彩色笔尖通道总量过大，请分批导入",
        )?;
    }
    if decoder.total_bytes() > (area * 8) as u64 {
        return Err("取样图像位深过高".into());
    }
    let image = DynamicImage::from_decoder(decoder).map_err(|_| "无法解码内嵌笔刷图像")?;
    // Read the native PNG/JPEG/WebP samples, without a full RGBA16 conversion.
    match image {
        DynamicImage::ImageLuma8(v) => samples(v.as_raw(), 1, 257, w, h, mode, invert),
        DynamicImage::ImageLumaA8(v) => samples(v.as_raw(), 2, 257, w, h, mode, invert),
        DynamicImage::ImageRgb8(v) => samples(v.as_raw(), 3, 257, w, h, mode, invert),
        DynamicImage::ImageRgba8(v) => samples(v.as_raw(), 4, 257, w, h, mode, invert),
        DynamicImage::ImageLuma16(v) if !invert && matches!(mode, Use::Alpha | Use::Paper) => {
            texture(w, h, v.into_raw())
        }
        DynamicImage::ImageLuma16(v) => samples(v.as_raw(), 1, 1, w, h, mode, invert),
        DynamicImage::ImageLumaA16(v) => samples(v.as_raw(), 2, 1, w, h, mode, invert),
        DynamicImage::ImageRgb16(v) => samples(v.as_raw(), 3, 1, w, h, mode, invert),
        DynamicImage::ImageRgba16(v) => samples(v.as_raw(), 4, 1, w, h, mode, invert),
        _ => Err("无法映射此取样色彩类型".into()),
    }
}

const NO_MEMORY: Problem = Problem::Limit("没有足够内存导入笔尖或纹理，请分批导入");

pub(crate) fn colored(
    width: u32, height: u32, pixels: impl IntoIterator<Item = [u16; 4]>,
) -> Parse<Texture> {
    // Dimensions and channel costs have already been checked by the decoder.
    let result = Texture::colored_from_iter(width, height, pixels).ok_or(NO_MEMORY)?;
    if !result.coverage().iter().any(|&a| a != 0) {
        return Err("彩色笔尖没有可见内容".into());
    }
    Ok(result)
}

pub(crate) fn texture(width: u32, height: u32, values: Vec<u16>) -> Parse<Texture> {
    if !values.iter().any(|&v| v != 0) {
        return Err("笔尖或纹理没有可见内容".into());
    }
    if !(1..=4096).contains(&width) || !(1..=4096).contains(&height)
        || values.len() != (width * height) as usize
    {
        return Err("笔尖或纹理尺寸无效".into());
    }
    Texture::new(width, height, values).ok_or(NO_MEMORY)
}

fn samples<T: Copy + Into<u16>>(
    raw: &[T],
    channels: usize,
    multiplier: u16,
    width: u32,
    height: u32,
    mode: Use,
    invert: bool,
) -> Parse<Texture> {
    let sample = |n: T| n.into() * multiplier;
    let alpha = |px: &[T]| sample(px[channels - 1]);
    if mode == Use::Color {
        return colored(width, height, raw.chunks_exact(channels).map(|px| {
            let r = sample(px[0]);
            let (g, b) = if channels < 3 { (r, r) } else { (sample(px[1]), sample(px[2])) };
            let a = if channels.is_multiple_of(2) { alpha(px) } else { u16::MAX };
            [r, g, b, a]
        }));
    }
    let alpha_mask = channels.is_multiple_of(2)
        && (mode == Use::Alpha || raw.chunks_exact(channels).any(|p| alpha(p) < 248 * 257));
    let luminance = |px: &[T]| {
        if channels < 3 {
            return sample(px[0]);
        }
        let r = u32::from(sample(px[0]));
        let g = u32::from(sample(px[1]));
        let b = u32::from(sample(px[2]));
        ((r * 299 + g * 587 + b * 114 + 500) / 1000) as u16
    };
    let mut dark_on_light = false;
    if !alpha_mask && mode == Use::Head {
        let border = width.min(height).div_ceil(14);
        let mut score = 0_i32;
        for (i, px) in raw.chunks_exact(channels).enumerate() {
            let x = i as u32 % width;
            let y = i as u32 / width;
            if x < border || y < border || x + border >= width || y + border >= height {
                score += if luminance(px) >= 32768 { 1 } else { -1 };
            }
        }
        dark_on_light = score >= 0;
    }
    let mut values = Vec::new();
    values.try_reserve_exact(raw.len() / channels).map_err(|_| NO_MEMORY)?;
    values.extend(raw.chunks_exact(channels).map(|p| {
        let value = if alpha_mask { alpha(p) } else { luminance(p) };
        if invert ^ dark_on_light { !value } else { value }
    }));
    texture(width, height, values)
}

pub(crate) fn flip(tip: &Texture, x: bool, y: bool, budget: &mut Budget) -> Parse<Texture> {
    if !x && !y {
        return Ok(tip.clone());
    }
    let (w, h) = (tip.width(), tip.height());
    let area = budget.pixels(w, h)?;
    if let Some(rgb) = tip.rgb() {
        debit(&mut budget.pixels, area * 3, "翻转彩色笔尖超出像素预算")?;
        let pixels = (0..h).flat_map(|row| {
            let y = if y { h - 1 - row } else { row };
            (0..w).map(move |column| {
                let x = if x { w - 1 - column } else { column };
                let i = (y * w + x) as usize;
                let [r, g, b] = rgb[i];
                [r, g, b, tip.coverage()[i]]
            })
        });
        return colored(w, h, pixels);
    }
    let mut values = Vec::new();
    values.try_reserve_exact(area).map_err(|_| NO_MEMORY)?;
    for row in 0..h {
        let source_row = if y { h - 1 - row } else { row };
        let offset = (source_row * w) as usize;
        let input = &tip.coverage()[offset..offset + w as usize];
        if x {
            values.extend(input.iter().rev().copied());
        } else {
            values.extend_from_slice(input);
        }
    }
    texture(w, h, values)
}

#[test]
fn native_color_planes_match_rgba16_for_all_png_channels_and_flips() {
    use image::{ImageBuffer, Rgba};
    let source = DynamicImage::ImageRgba16(ImageBuffer::from_fn(7, 3, |x, y| {
        let c = ((7 * y + x) as u16).wrapping_mul(5271);
        Rgba([!c, c.rotate_left(5), c, if x == 0 { 0 } else { !c }])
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
        let mut data = Cursor::new(Vec::new());
        image.write_to(&mut data, ImageFormat::Png).unwrap();
        let expected = image.into_rgba16();
        let mut budget = Budget::default();
        let before = budget.pixels;
        let tex = decode(data.get_ref(), Use::Color, false, &mut budget).unwrap();
        assert_eq!(budget.pixels, before - 4 * 21);
        for (x, y) in [(false, false), (true, false), (false, true), (true, true)] {
            let tip = flip(&tex, x, y, &mut budget).unwrap();
            for (i, &a) in tip.coverage().iter().enumerate() {
                let (u, v) = (i as u32 % 7, i as u32 / 7);
                let [r, g, b] = tip.rgb().unwrap()[i];
                let pixel = expected.get_pixel(if x { 6 - u } else { u }, if y { 2 - v } else { v });
                assert_eq!([r, g, b, a], pixel.0);
            }
        }
        budget.pixels = 4 * 21 - 1;
        assert!(matches!(flip(&tex, true, false, &mut budget), Err(Problem::Limit(_))));
        budget.pixels = 4 * 21 - 1;
        assert!(matches!(decode(data.get_ref(), Use::Color, false, &mut budget), Err(Problem::Limit(_))));
    }
    assert!(colored(1, 1, [[1, 2, 3, 0]]).is_err());
}
