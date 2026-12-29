//! Procedural examples only. A catalogue entry is a recipe, never a bundled photograph or brush file.
use super::{Book, Card, Kind, Material, Meta, Origin, Result, tags};
use image::{DynamicImage, Rgba, RgbaImage};

const RECIPES: &[(Kind, &str, &str, u32, u32)] = &[
    (Kind::Paper, "雪白棉纸", "白色 细纹 水彩", 384, 384),
    (Kind::Pattern, "小圆点", "网点 圆点 漫画", 96, 96),
    (Kind::Tip, "六瓣花", "花卉 印章 植物", 256, 256),
    (Kind::Texture, "交织亚麻", "布纹 纺织 颗粒", 256, 256),
    (Kind::Image, "暮色远山", "风景 山川 夜色", 640, 384),
    (Kind::Frame, "四格练习", "漫画 分格 横排", 384, 512),
    (Kind::Tip, "干刷短线", "排线 素描 笔触", 256, 144),
    (Kind::Paper, "暖黄素描纸", "米色 纤维 纸张", 384, 384),
    (Kind::Texture, "炭粉颗粒", "素描 黑白 颗粒", 256, 256),
    (Kind::Pattern, "蓝色方格", "蓝色 笔记 网格", 160, 160),
    (Kind::Tip, "十字星芒", "星光 高光 印章", 256, 256),
    (Kind::Image, "晨光海面", "日出 海洋 橙色", 640, 384),
    (Kind::Pattern, "菱形斜纹", "斜线 编织 装饰", 96, 96),
    (Kind::Frame, "双栏分镜", "漫画 分格 竖排", 480, 320),
    (Kind::Paper, "蓝灰画纸", "纸张 暗色 蓝色", 384, 384),
    (Kind::Tip, "银杏叶", "植物 叶子 秋天", 224, 256),
];
fn recipe(i: usize) -> Meta {
    let (kind, name, words, width, height) = RECIPES[i];
    Meta {
        id: format!("recipe-v1-{i:03}"),
        name: name.into(),
        original: name.into(),
        kind,
        category: kind.name().into(),
        set: "基础素材".into(),
        ordinal: i as u32 + 1,
        width,
        height,
        format: "rgba".into(),
        tags: tags(words),
        ..Meta::default()
    }
}
pub(super) fn cards(book: &Book) -> Vec<Card> {
    (0..RECIPES.len())
        .map(|i| Card::new(recipe(i), Origin::Stock, 0, book))
        .collect()
}
fn noise(x: u32, y: u32) -> f32 {
    let a =
        (x.wrapping_mul(747_796_405) ^ y.wrapping_mul(2_891_336_453)).wrapping_add(1_442_695_041);
    let a = (a ^ (a >> 16)).wrapping_mul(277_803_737);
    ((a ^ (a >> 22)) & 255) as f32 / 255.
}
fn pixel(i: usize, x: u32, y: u32, w: u32, h: u32) -> [u8; 4] {
    let u = (x as f32 + 0.5) / w as f32;
    let v = (y as f32 + 0.5) / h as f32;
    let dx = u - 0.5;
    let dy = v - 0.5;
    let radius = dx.hypot(dy);
    let n = noise(x, y);
    let ink = |a: f32| [44, 42, 47, (a.clamp(0., 1.) * 255.) as u8];
    let gray = |s: f32| [s as u8, s as u8, s as u8, 255];
    match i {
        0 | 7 | 14 => {
            let paper = match i {
                0 => [244., 243., 238.],
                7 => [227., 206., 172.],
                _ => [72., 90., 109.],
            };
            let fiber = (n - 0.5) * 18. + (noise(x / 6, y) - 0.5) * 8.;
            let [r, g, b] = paper.map(|k| (k + fiber) as u8);
            [r, g, b, 255]
        }
        1 => ink((0.145 - radius) * 100.),
        2 => ink((0.305 + 0.14 * (dy.atan2(dx) * 6.).cos() - radius) * 160.),
        3 => gray(
            132. + (u * std::f32::consts::TAU * 32.).sin() * 38.
                + (v * std::f32::consts::TAU * 42.).sin() * 50.
                + n * 28.,
        ),
        4 | 11 => {
            let dawn = i == 11;
            let sky = if dawn {
                [232., 149., 107.]
            } else {
                [93., 88., 141.]
            };
            let mut color = sky.map(|c| (c + v * 60.) as u8);
            if ((u - 0.66) * 1.67).hypot(v - 0.35) < 0.107 {
                color = [255, 234, 179];
            }
            if dawn && v > 0.58 {
                let gloss = ((1. - (u - 0.66).abs() * 7.).max(0.) * noise(x / 42, y) * 110.) as u8;
                color = [80 + gloss, 128 + gloss, 160 + (gloss >> 1)];
            } else if !dawn {
                for j in 0..3 {
                    let shift = j as f32;
                    if v > 0.55
                        + shift * 0.13
                        + 0.11 * (u * 10. + shift * 2.).cos()
                        + 0.04 * (u * 25. + shift).sin()
                    {
                        color = [85 - j * 22, 71 - j * 13, 132 - j * 24];
                    }
                }
            }
            [color[0], color[1], color[2], 255]
        }
        5 | 13 => {
            let margin = x.min(w - 1 - x).min(y.min(h - 1 - y));
            let line = (12..16).contains(&margin)
                || (margin >= 16
                    && ((4..8).contains(&x.abs_diff(w / 2))
                        || i == 5 && (4..8).contains(&y.abs_diff(h / 2))));
            ink(if line { 1. } else { 0. })
        }
        6 => ink((0.5 - radius) * 9. * (noise(x / 27, y) - 0.33).max(0.) * (0.5 + n)),
        8 => gray(24. + 210. * n.powf(1.7)),
        9 => [
            73,
            126,
            169,
            if x % 40 == 0 || y % 40 == 0 {
                176
            } else if x % 8 == 0 || y % 8 == 0 {
                76
            } else {
                0
            },
        ],
        10 => ink((0.465 - (dx.abs().sqrt() + dy.abs().sqrt()).powi(2)) * 130.),
        12 => ink(if (x + y) % 24 < 2 || (x + w - y) % 24 < 2 {
            0.72
        } else {
            0.
        }),
        _ => {
            let leaf = (dx * 0.76).hypot((v - 0.72) * 0.65);
            let edge = 0.409 + 0.023 * (dx * 38.).cos() - 0.09 * (-dx.abs() * 30.).exp();
            ink(((edge - leaf).min(0.72 - v - dx.abs() * 0.63) * 220.).max(
                (0.01 - (dx + 0.24 * (v - 0.72)).abs())
                    .min(v - 0.66)
                    .min(0.96 - v)
                    * 190.,
            ))
        }
    }
}
pub(super) fn load(id: &str) -> Result<Material> {
    let index = (0..RECIPES.len())
        .find(|i| format!("recipe-v1-{i:03}") == id)
        .ok_or("找不到基础素材")?;
    let meta = recipe(index);
    let (w, h) = (meta.width, meta.height);
    let image = RgbaImage::from_fn(w, h, |x, y| Rgba(pixel(index, x, y, w, h)));
    let mut result = Material::from_image(&meta.name, meta.kind, DynamicImage::ImageRgba8(image))?;
    result.meta.id = meta.id;
    result.meta.set = meta.set;
    result.meta.ordinal = meta.ordinal;
    result.meta.tags = meta.tags;
    Ok(result)
}
