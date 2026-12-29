//! A small, independent PNG. Its bytes are never imported as document pixels.
use crate::{DAMAGED, Result, block::THUMB_LIMIT, tick};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use mousedraw_canvas::{Blend, Document, sample};
use mousedraw_workset::Context;

fn work(doc: &Document, parent: Option<u64>) -> u64 {
    let clips = doc.layers.iter().any(|l| l.parent == parent && l.clip);
    let mut cost = doc.layers.len() as u64;
    for layer in doc
        .layers
        .iter()
        .filter(|l| l.parent == parent && l.group && l.visible)
    {
        let twice = layer.passthrough && layer.blend == Blend::Normal && !layer.clip && clips;
        let children = work(doc, Some(layer.id));
        cost = cost.saturating_add(children.saturating_mul(if twice { 2 } else { 1 }));
    }
    cost
}

pub(crate) fn render(doc: &Document, ctx: &Context) -> Result<Option<Vec<u8>>> {
    // Keep work bounded for deep clipped hierarchies. No cover is safer
    // than a misleading flat preview of an unrendered subtree.
    let samples = 32_000_000 / work(doc, None).max(1);
    if samples < 1024 {
        return Ok(None);
    }
    let limit = (samples as f64).sqrt().min(384.) as u32;
    let span = doc.width.max(doc.height);
    let size = doc
        .dimensions()
        .map(|d| ((d * limit.min(span) + span / 2) / span).max(1));
    let [w, h] = size;
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    let source = |p: u32, n: u32, d: u32| (2 * p + 1) * d / (2 * n);
    for y in 0..h {
        tick(ctx, y as usize)?;
        let sy = source(y, h, doc.height);
        for x in 0..w {
            let c = sample(doc, source(x, w, doc.width), sy, true);
            pixels.extend(c.map(|v| ((u32::from(v) + 128) / 257) as u8));
        }
    }
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, w, h, ExtendedColorType::Rgba8)
        .map_err(|_| "工程封面编码失败")?;
    validate(&bytes)?;
    Ok(Some(bytes))
}

pub(crate) fn validate(bytes: &[u8]) -> Result<()> {
    if bytes.len() < 33
        || bytes.len() > THUMB_LIMIT
        || !bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || &bytes[12..16] != b"IHDR"
        || bytes[24..29] != [8, 6, 0, 0, 0]
    {
        return Err(DAMAGED.into());
    }
    for field in [&bytes[16..20], &bytes[20..24]] {
        if !(1..=384).contains(&u32::from_be_bytes(field.try_into().unwrap())) {
            return Err(DAMAGED.into());
        }
    }
    Ok(())
}
