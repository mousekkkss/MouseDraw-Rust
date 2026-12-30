//! Stream validation for the large, static PNG planes in v1 catalogues.
//! The original is never resized or re-encoded when a thumbnail is provided.
use super::{Context, Kind, LIMIT, MIB, Material, Meta, Result, dimensions, guard};
use sha2::{Digest, Sha256};
use std::io::Cursor;

const BAD: &str = "素材原图不是有效的静态 PNG，或尺寸与目录不一致";

/// The caller already holds the compressed bytes and charges them separately.
/// Decode every row and consume the trailing chunks without allocating a
/// width * height output plane. For Adam7, the pass widths sum to one image.
pub(crate) fn verify_png(
    bytes: &[u8],
    size: [u32; 2],
    budget: usize,
    ctx: &Context,
) -> Result<()> {
    ctx.checkpoint()?;
    let pixels = dimensions(size[0], size[1])?;
    guard(2 * MIB, budget)?;
    if bytes.len() > LIMIT {
        return Err(BAD.into());
    }
    let mut limits = png::Limits::default();
    limits.bytes = (budget - MIB).min(8 * MIB);
    let mut decoder = png::Decoder::new_with_limits(Cursor::new(bytes), limits);
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.set_transformations(png::Transformations::EXPAND);
    let header = decoder.read_header_info().map_err(|_| BAD)?;
    if [header.width, header.height] != size {
        return Err(BAD.into());
    }
    let mut reader = decoder.read_info().map_err(|_| BAD)?;
    if reader.info().animation_control.is_some() {
        return Err(BAD.into());
    }
    let (color, depth) = reader.output_color_type();
    let sample = match depth {
        png::BitDepth::Eight => 1,
        png::BitDepth::Sixteen => 2,
        _ => return Err(BAD.into()),
    };
    let mut remaining = pixels * color.samples() * sample;
    let mut rows = 0usize;
    while let Some(row) = reader.next_row().map_err(|_| BAD)? {
        remaining = remaining.checked_sub(row.data().len()).ok_or(BAD)?;
        rows += 1;
        if rows.is_multiple_of(64) {
            ctx.checkpoint()?;
        }
    }
    if remaining != 0 {
        return Err(BAD.into());
    }
    reader.finish().map_err(|_| BAD)?;
    ctx.checkpoint()
}

impl Material {
    /// The budget includes both inputs. Catalogue imports use their embedded
    /// display image even for planes too large for a full mobile decode.
    pub fn from_legacy(
        meta: Meta,
        original: Vec<u8>,
        preview: &[u8],
        budget: usize,
        ctx: &Context,
    ) -> Result<Self> {
        ctx.checkpoint()?;
        let free = budget.checked_sub(original.len()).ok_or(BAD)?;
        let working = free.checked_sub(preview.len()).ok_or(BAD)?;
        if !super::catalog::valid(&meta.id)
            || meta.kind == Kind::Brush
            || meta.bytes != original.len()
            || meta.sha256 != format!("{:x}", Sha256::digest(&original))
        {
            return Err("素材原图与索引校验不符".into());
        }
        verify_png(&original, [meta.width, meta.height], working, ctx)?;
        let dark = meta.preview_dark;
        let mut item = Self { meta, original, thumb: Vec::new() };
        item.set_legacy_preview(preview, Some(dark), free, ctx)?;
        Ok(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, ImageBuffer, Rgba};

    #[test]
    fn supplied_preview_imports_under_a_budget_smaller_than_the_original_pixel_plane() {
        let original = DynamicImage::ImageRgba16(ImageBuffer::from_pixel(
            2048, 1024, Rgba([111, 32769, 65534, 38911]),
        ));
        let source = Material::from_image("合成纸纹", Kind::Texture, original).unwrap();
        let thumb = Material::from_image("预览", Kind::Tip, DynamicImage::new_rgba8(3, 2)).unwrap();
        let raw = source.original().to_vec();
        let ctx = Context::standalone();
        let budget = 8 * MIB;
        assert!(source.image(budget).is_err());
        let packed = Material::from_legacy(
            source.meta.clone(), raw.clone(), thumb.original(), budget, &ctx,
        ).unwrap();
        assert_eq!(packed.original(), raw.as_slice());
        assert_eq!((packed.meta.preview_width, packed.meta.preview_height), (3, 2));
        let restored = Material::decode(packed.encode().unwrap()).unwrap();
        assert_eq!(restored.original(), raw.as_slice());
        assert!(verify_png(&raw[..raw.len() / 2], [2048, 1024], budget, &ctx).is_err());
        assert!(verify_png(&raw, [1024, 2048], budget, &ctx).is_err());
        assert!(verify_png(&raw, [2048, 1024], MIB, &ctx).is_err());
    }
}
