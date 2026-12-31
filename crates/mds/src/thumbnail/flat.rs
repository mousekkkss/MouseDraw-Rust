//! Composite the cover at the exact source positions used by the point sampler.
//! Each source tile contributes to just one rectangle of the small output.
use super::{coverage, source};
use crate::Result;
use mousedraw_canvas::{
    Blend, CLEAR, Document, EDGE, blend, blend_at, effect, mul, rgba8, vector_mask,
};
use mousedraw_workset::Context;

// The caller already checked for styles and feathering. Other operations
// needing a stack, extra planes or a backdrop stay with the full compositor.
pub(super) fn supports(doc: &Document) -> bool {
    doc.layers.iter().all(|l| {
        !l.group
            && l.parent.is_none()
            && !l.clip
            && effect::compiled(l).is_none()
            && vector_mask::for_layer(doc, l).is_none()
    })
}

pub(super) fn render(doc: &Document, [w, h]: [u32; 2], ctx: &Context) -> Result<Vec<u8>> {
    let columns = coverage(doc.width, w);
    let rows = coverage(doc.height, h);
    let sx: Vec<_> = (0..w).map(|x| source(x, w, doc.width)).collect();
    let mut pixels = Vec::with_capacity((4 * w * h) as usize);
    // Downsampling never visits a source pixel twice. Working storage is
    // at most 384 x EDGE colours, including on very large canvases.
    let lines = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let mut band = Vec::with_capacity(w as usize * lines);
    for (cy, yr) in rows.into_iter().enumerate() {
        if yr.is_empty() {
            continue;
        }
        let cy = cy as u32;
        band.clear();
        band.resize(w as usize * yr.len(), CLEAR);
        for layer in &doc.layers {
            ctx.checkpoint()?;
            let opacity = mul(layer.opacity, layer.fill_opacity);
            if !layer.visible || opacity == 0 {
                continue;
            }
            let mask = layer
                .mask
                .as_ref()
                .filter(|_| layer.mask_enabled && layer.mask_density > 0);
            for (key, tile) in layer.pixels.window([0, cy], [(doc.width - 1) / EDGE, cy]) {
                let xr = &columns[key[0] as usize];
                if xr.is_empty() {
                    continue;
                }
                let matte = mask.and_then(|m| m.tile(key));
                let constant = if mask.is_some() && matte.is_none() {
                    mul(opacity, layer.mask_strength(layer.mask_default))
                } else {
                    opacity
                };
                if constant == 0 {
                    continue;
                }
                let x_range = xr.start as usize..xr.end as usize;
                for (line, y) in band.chunks_exact_mut(w as usize).zip(yr.clone()) {
                    let sy = source(y, h, doc.height);
                    let offset = (sy % EDGE) as usize;
                    let mut src_line = [CLEAR; EDGE as usize];
                    let mut mask_line = [CLEAR; EDGE as usize];
                    let start = offset * EDGE as usize;
                    let src = tile.scan(start, &mut src_line);
                    let weights = matte.map(|m| m.scan(start, &mut mask_line));
                    for (dst, &x) in line[x_range.clone()].iter_mut().zip(&sx[x_range.clone()]) {
                        let i = (x % EDGE) as usize;
                        let factor = weights
                            .map_or(constant, |row| mul(opacity, layer.mask_strength(row[i][3])));
                        *dst = blend_at(*dst, src[i], factor, layer.blend, x, sy);
                    }
                }
            }
        }
        for &pixel in &band {
            let color = doc
                .paper
                .map_or(pixel, |paper| blend(paper, pixel, u16::MAX, Blend::Normal));
            pixels.extend(rgba8(color));
        }
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mousedraw_canvas::{Depth, Layer, PIXELS, SIDE, Selection, Tile, Tiles, sample};
    use std::sync::Arc;

    fn compare(doc: &Document, size: [u32; 2]) {
        let [w, h] = size;
        let pixels = render(doc, size, &Context::standalone()).unwrap();
        assert_eq!(pixels.len(), (w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let i = 4 * (w * y + x) as usize;
                let pixel = sample(doc, source(x, w, doc.width), source(y, h, doc.height), true);
                assert_eq!(&pixels[i..i + 4], &rgba8(pixel), "at {x}, {y}");
            }
        }
    }

    #[test]
    fn sparse_cover_uses_original_coordinates_and_preserves_partial_masks() {
        let mut d = Document::new(391, 273, Depth::Sixteen).unwrap();
        let tile = |bias: u16| {
            let pixels = (0..PIXELS)
                .map(|p| {
                    let v = ((p % SIDE) as u16 * 313).wrapping_add(bias);
                    [
                        v,
                        v.rotate_left(7),
                        v.rotate_left(11),
                        if v.is_multiple_of(4) {
                            0
                        } else {
                            v.rotate_left(13)
                        },
                    ]
                })
                .collect();
            Arc::new(Tile::from_pixels(pixels).unwrap().compact_rows().unwrap())
        };
        let a = tile(27133);
        let b = tile(34252);
        let mask = tile(53307);
        let mut top = Layer::empty(2, "上层");
        top.opacity = 57561;
        top.fill_opacity = 33337;
        top.mask_density = 52094;
        top.mask_default = 12773;
        top.mask = Some(Tiles::default());
        top.mask.as_mut().unwrap().set([1, 0], Some(mask.clone()));
        for xy in [[0, 0], [1, 0], [2, 1]] {
            d.active_mut().pixels.set(xy, Some(a.clone()));
        }
        for xy in [[1, 0], [2, 1], [0, 1]] {
            top.pixels.set(xy, Some(b.clone()));
        }
        top.pixels.row_mut(390, 272, 391)[0] = [503, 457, 209, 65535];
        d.layers.push(top);
        assert!(supports(&d));
        for (i, &mode) in Blend::ALL.iter().enumerate() {
            d.layers[1].blend = mode;
            d.layers[1].mask_enabled = i % 3 != 2;
            d.paper = match i % 3 {
                0 => Some([17, 34129, 65535, 32767]),
                1 => None,
                _ => Some([64037, 22067, 1112, 0]),
            };
            compare(&d, [47, 33]);
        }
        d.layers[1].mask_density = 0;
        d.layers[1].mask_enabled = true;
        compare(&d, [384, 268]);
        d.layers[1].visible = false;
        compare(&d, [1, 1]);
        for page in [a, b, mask] {
            assert!(page.contiguous_pixels().is_none());
        }
    }

    #[test]
    fn very_wide_cover_skips_tiles_with_no_output_samples() {
        let mut doc = Document::new(65536, 1, Depth::Eight).unwrap();
        let x = source(23, 384, 65536);
        doc.active_mut().pixels.row_mut(x, 0, 65536)[0] = [65535, 0, 0, 65535];
        doc.active_mut().pixels.row_mut(0, 0, 65536)[0] = [0, 65535, 0, 65535];
        compare(&doc, [384, 1]);
        let png = super::super::render(&doc, &Context::standalone())
            .unwrap()
            .unwrap();
        let image = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(image.dimensions(), (384, 1));
        assert_eq!(image.get_pixel(23, 0).0, [255, 0, 0, 255]);
    }

    #[test]
    fn other_stacks_keep_the_general_compositor() {
        let mut d = Document::new(567, 218, Depth::Eight).unwrap();
        assert!(supports(&d));
        d.active_mut().group = true;
        assert!(!supports(&d));
        d.active_mut().group = false;
        d.active_mut().clip = true;
        assert!(!supports(&d));
        d.active_mut().clip = false;
        let mask = Selection::new(d.dimensions(), 0);
        vector_mask::set(&mut d, 1, Some(&mask)).unwrap();
        assert!(!supports(&d));
    }
}
