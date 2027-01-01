//! Composite the cover at the exact source positions used by the point sampler.
//! Each source tile contributes to just one rectangle of the small output.
use super::{coverage, source};
use crate::Result;
use mousedraw_canvas::{
    Blend, CLEAR, Document, EDGE, blend, blend_at, effect, mul, rgba8, vector_mask,
};
use mousedraw_workset::Context;

// The caller already handles styles, missing vector coverage and mask
// feathering. Nested and pass-through groups keep the full compositor.
pub(super) fn supports(doc: &Document) -> bool {
    doc.layers.iter().all(|l| !l.group && l.parent.is_none())
}

pub(super) fn render(doc: &Document, size: [u32; 2], ctx: &Context) -> Result<Vec<u8>> {
    let mut pixels = super::stored::pixels(size[0], size[1])?;
    visit(doc, size, ctx, |color| pixels.extend(rgba8(color)))?;
    Ok(pixels)
}

pub(super) fn visit(
    doc: &Document, size: [u32; 2], ctx: &Context, emit: impl FnMut(mousedraw_canvas::Color),
) -> Result<()> {
    if doc.layers.iter().any(|l| l.clip || effect::compiled(l).is_some()
        || vector_mask::for_layer(doc, l).is_some()) {
        bands::<true>(doc, size, ctx, emit)
    } else {
        bands::<false>(doc, size, ctx, emit)
    }
}

#[cfg(test)]
thread_local! {
    static REFUSE_BAND: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn bands<const STACK: bool>(
    doc: &Document, [w, h]: [u32; 2], ctx: &Context, mut emit: impl FnMut(mousedraw_canvas::Color),
) -> Result<()> {
    let columns = coverage(doc.width, w)?;
    let rows = coverage(doc.height, h)?;
    let mut sx = [0; 384];
    let mut local_x = [0; 384];
    for i in 0..w as usize {
        sx[i] = source(i as u32, w, doc.width);
        local_x[i] = (sx[i] % EDGE) as u8;
    }
    // Downsampling never visits a source pixel twice. Working storage is
    // at most 384 x EDGE colours, including on very large canvases.
    let lines = rows.iter().map(|r| r.len()).max().unwrap_or(0);
    let mut band = Vec::new();
    let slots = w as usize * lines;
    #[cfg(test)]
    let slots = if REFUSE_BAND.replace(false) { usize::MAX } else { slots };
    band.try_reserve_exact(slots).map_err(|_|crate::write::LOW_MEMORY)?;
    let mut base = Vec::new();
    if STACK {
        crate::prepare_buffer(&mut base, w as usize*lines, 0u16).map_err(|_|crate::write::LOW_MEMORY)?;
    }
    let mut src_line = [CLEAR; EDGE as usize];
    let mut mask_line = [CLEAR; EDGE as usize];
    let mut vector_line = [CLEAR; EDGE as usize];
    let mut slice = super::CoverSlice::new(ctx);
    for (cy, yr) in rows.into_iter().enumerate() {
        if yr.is_empty() {
            continue;
        }
        let cy = cy as u32;
        band.clear();
        band.resize(w as usize * yr.len(), CLEAR);
        if STACK && doc.layers.first().is_some_and(|l| l.clip) { base.fill(0); }
        for (layer_index, layer) in doc.layers.iter().enumerate() {
            slice.poll()?;
            // Every non-clipped sibling starts a new base even when
            // hidden, completely masked, or missing a sparse page.
            let track_base = STACK && !layer.clip
                && doc.layers.get(layer_index + 1).is_some_and(|l| l.clip);
            if track_base { base[..w as usize * yr.len()].fill(0); }
            let opacity = mul(layer.opacity, layer.fill_opacity);
            if !layer.visible || opacity == 0 {
                continue;
            }
            let mask = layer
                .mask
                .as_ref()
                .filter(|_| layer.mask_enabled && layer.mask_density > 0);
            let program = if STACK { effect::compiled(layer) } else { None };
            let vector = if STACK { vector_mask::for_layer(doc, layer) } else { None };
            let mut visit = |key: [u32; 2], tile: Option<&mousedraw_canvas::Tile>| {
                let xr = &columns[key[0] as usize];
                if xr.is_empty() { return; }
                let matte = mask.and_then(|m| m.tile(key));
                let vector_tile = vector.and_then(|(p, _)| p.tile(key));
                let constant = if mask.is_some() && matte.is_none() {
                    mul(opacity, layer.mask_strength(layer.mask_default))
                } else {
                    opacity
                };
                if constant == 0 { return; }
                let xs = &local_x[xr.start as usize..xr.end as usize];
                for (row, y) in yr.clone().enumerate() {
                    let sy = source(y, h, doc.height);
                    let local_y = (sy % EDGE) as usize;
                    let src = tile.map(|t| t.sample_row(local_y, xs, &mut src_line));
                    let weights = matte.map(|m| m.sample_row(local_y, xs, &mut mask_line));
                    let coverage = vector_tile.map(|m| m.sample_row(local_y, xs, &mut vector_line));
                    let line = row * w as usize;
                    for (i, at) in (xr.start as usize..xr.end as usize).enumerate() {
                        let x = sx[at];
                        let mut factor = weights.as_ref()
                            .map_or(constant, |row| mul(opacity, layer.mask_strength(row(i)[3])));
                        if STACK && let Some((_, default)) = vector {
                            factor = mul(factor, coverage.as_ref().map_or(default, |p| p(i)[3]));
                        }
                        let dst = &mut band[line + at];
                        // Adjustments take their input and their base alpha
                        // from the current backdrop. Raster siblings use
                        // the original unassociated source, even over paper.
                        let color = src.as_ref().map_or(*dst, |page| page(i));
                        if STACK && (layer.clip || track_base) {
                            let alpha = &mut base[line + at];
                            if layer.clip { factor = mul(factor, *alpha); }
                            else { *alpha = mul(color[3], factor); }
                        }
                        if factor == 0 || color[3] == 0 { continue; }
                        *dst = if STACK && let Some(p) = &program {
                            effect::adjust_pixel(p, *dst, factor, layer.blend, x, sy)
                        } else {
                            blend_at(*dst, color, factor, layer.blend, x, sy)
                        };
                    }
                }
            };
            if STACK && program.is_some() {
                // Adjustment layers may have no pixel tiles of their own.
                for x in 0..columns.len() { visit([x as u32, cy], None); }
            } else {
                for (key, tile) in layer.pixels.window([0, cy], [(doc.width - 1) / EDGE, cy]) {
                    visit(key, Some(tile));
                }
            }
        }
        for &pixel in &band {
            let color = doc
                .paper
                .map_or(pixel, |paper| blend(paper, pixel, u16::MAX, Blend::Normal));
            emit(color);
        }
    }
    Ok(())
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
        let mut raw = Vec::new();
        assert!(crate::sample_flat_preview(doc, size, &Context::standalone(), |c| raw.push(c)).unwrap());
        assert_eq!(raw.len(), (w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let i = 4 * (w * y + x) as usize;
                let pixel = sample(doc, source(x, w, doc.width), source(y, h, doc.height), true);
                assert_eq!(raw[i / 4], pixel, "before colour proof at {x}, {y}");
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
    fn sparse_clips_vector_masks_and_adjustments_use_the_exact_backdrop() {
        let mut d = Document::new(393, 275, Depth::Sixteen).unwrap();
        let mut seed = 783_u32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) as u16
        };
        let mut vector = Selection::new(d.dimensions(), 47129);
        for y in 0..275 {
            vector.row_mut(127, y)[0] = 13;
            vector.row_mut(133, y).fill(next());
        }
        for id in 1..=8 {
            if id != 1 { d.layers.push(Layer::empty(id, "layer")); }
            let row = d.layers.last_mut().unwrap();
            row.clip = id % 3 != 1;
            row.opacity = 49853;
            row.fill_opacity = 57831;
            row.mask = Some(Tiles::default());
            row.mask_enabled = true;
            row.mask_default = 42761;
            row.mask_density = 55471;
            for xy in [[0, 0], [1, 0], [1, 1], [2, 1]] {
                if (xy[0] + id as u32) % 4 == 1 { continue; }
                let src = (0..PIXELS).map(|_| {
                    let mut c = || (next() >> 8) * 257;
                    [c(), c(), c(), c()]
                }).collect();
                row.pixels.set(xy, Some(Arc::new(Tile::from_pixels(src).unwrap().compact_for_memory().unwrap())));
                if xy[0] == 1 {
                    let mask = (0..PIXELS).map(|_| [0, 0, 0, next()]).collect();
                    row.mask.as_mut().unwrap().set(xy, Some(Arc::new(
                        Tile::from_pixels(mask).unwrap().compact_for_memory().unwrap()
                    )));
                }
            }
            if id == 4 || id == 6 {
                row.metadata.insert(effect::OLD_ROW.into(), r#"{"adjustment":{"id":"invert","values":[]}}"#.into());
                assert!(effect::compiled(row).is_some());
            }
            if id % 2 == 0 { vector_mask::set(&mut d, id, Some(&vector)).unwrap(); }
        }
        d.paper = Some([1352, 5097, 49001, 35587]);
        assert!(supports(&d));
        for (index, &mode) in Blend::ALL.iter().enumerate() {
            d.layers[0].visible = index % 3 != 0;
            d.layers[1].mask_enabled = index % 4 != 0;
            d.layers[2].blend = mode;
            d.layers[3].blend = mode;
            d.layers[6].opacity = if index % 2 == 1 { 0 } else { 25371 };
            compare(&d, [43, 25]);
        }
        compare(&d, [1, 1]);
        compare(&d, [384, 268]);
    }

    #[test]
    fn memory_refusal_or_unsupported_preview_never_emits_a_partial_band() {
        use std::sync::atomic::AtomicBool;
        let mut d = Document::new(8192, 256, Depth::Sixteen).unwrap();
        let ctx = Context::standalone();
        let no_output = |_| panic!("preview should have declined before its first pixel");
        for invalid in [[0, 1], [1, 0], [385, 1], [192, 257]] {
            assert!(!crate::sample_flat_preview(&d, invalid, &ctx, no_output).unwrap());
        }
        let stopped = Context::from_stop(Arc::new(AtomicBool::new(true)));
        assert!(crate::sample_flat_preview(&d, [288,9], &stopped, no_output).is_err());
        REFUSE_BAND.set(true);
        assert!(!crate::sample_flat_preview(&d, [288,9], &ctx, no_output).unwrap());
        assert!(!REFUSE_BAND.get());
        let mut count = 0;
        assert!(crate::sample_flat_preview(&d, [288,9], &ctx, |_| count += 1).unwrap());
        assert_eq!(count, 288 * 9);
        d.active_mut().group = true;
        assert!(!crate::sample_flat_preview(&d, [288,9], &ctx, no_output).unwrap());
    }

    #[test]
    fn groups_keep_the_general_compositor_and_flat_masks_are_sampled() {
        let mut d = Document::new(567, 218, Depth::Eight).unwrap();
        assert!(supports(&d));
        d.active_mut().group = true;
        assert!(!supports(&d));
        d.active_mut().group = false;
        d.active_mut().clip = true;
        assert!(supports(&d));
        compare(&d, [53, 17]);
        d.active_mut().clip = false;
        let mask = Selection::new(d.dimensions(), 0);
        vector_mask::set(&mut d, 1, Some(&mask)).unwrap();
        assert!(supports(&d));
        compare(&d, [129, 61]);
    }
}
