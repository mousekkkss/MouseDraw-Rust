//! Independent trial only. Generate all input bytes from the ordinal.
//! The layered mode does not open the numbered inbox or an external path.
use mousedraw_canvas::{Depth, Document, Layer, Tiles, EDGE};
use mousedraw_workset::Context;
use std::io::{Cursor, Write};
use zip::{ZipWriter, write::SimpleFileOptions};

pub(super) fn spec(depth: Depth) -> ([u32; 2], usize) {
    match depth {
        Depth::Eight => ([4096; 2], 48),
        Depth::Sixteen => ([8192; 2], 128),
    }
}

pub(super) fn underlay(doc: &mut Document) -> Option<()> {
    let (size, count) = spec(doc.depth);
    let mut layers = Vec::with_capacity(count);
    let cols = size[0] / EDGE;
    for k in 2..count as u32 {
        let mut layer = Layer::empty(u64::from(k + 1), "Generated");
        if k % 7 == 1 { layer.blend = mousedraw_ink::blend::Blend::Multiply; }
        layer.opacity = 49722;
        layer.clip = k % 8 == 6;
        if k % 5 == 2 {
            layer.mask = Some(Tiles::default());
            layer.mask_enabled = true;
            layer.mask_default = u16::MAX;
        }
        for i in 0..2 {
            // Include an overlapping centre cluster and distributed detail.
            let x = if i == 0 { cols / 2 + k % 5 - 2 } else { (k * 31 + 17) % cols };
            let y = if i == 0 { cols / 2 + (k / 5) % 5 - 2 } else { (k * 7 + 11) % cols };
            let origin = [x * EDGE, y * EDGE];
            for row in 0..EDGE {
                let out = layer.pixels.row_mut(origin[0], origin[1] + row, size[0]);
                for (x, p) in out.iter_mut().enumerate() {
                    let v = (x as u32 * 37 + row * 83 + k * 193) % 113;
                    *p = [71 + v, 210 - v, 44 + v, 47 + v].map(|w| (w * 257) as u16);
                }
                if let Some(mask) = &mut layer.mask {
                    let out = mask.row_mut(origin[0], origin[1] + row, size[0]);
                    for (x, p) in out.iter_mut().enumerate() {
                        *p = [0, 0, 0, (((x as u32 + 3 * row + k) % 256) * 257) as u16];
                    }
                }
            }
        }
        layers.push(layer);
    }
    // The two live targets stay at the top of the real layer strip.
    layers.append(&mut doc.layers);
    doc.layers = layers;
    doc.validate().ok()
}

fn bitmap(seed: usize) -> Option<Vec<u8>> {
    let mut image = Document::new(37, 41, Depth::Sixteen).ok()?;
    for y in 0..41 {
        let row = image.active_mut().pixels.row_mut(0, y, 37);
        for (x, p) in row.iter_mut().enumerate() {
            let alpha = ((x * 1349 + y as usize * 4237 + seed * 1379) % 54000 + 1024) as u16;
            *p = [65535, 65535, 65535, alpha];
        }
    }
    let mut data = Vec::new();
    mousedraw_output::png(&mut data, &image, true, 16 << 20, &Context::standalone()).ok()?;
    Some(data)
}

pub(super) fn preset(index: usize) -> Option<Vec<u8>> {
    let size = [28, 96, 48, 128, 256, 512, 256, 1024][index % 8];
    let mut props = serde_json::json!({
        "display-name": "Synthetic replay",
        "head-properties":{"spacing":0.11,"softness":0.32 * (index % 3) as f32,"flow":0.77},
        "stroke-properties":{"paint-size":size,"size-maximum":1},
        "source-properties":{}, "dynamics-properties":{}
    });
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    for (bit, key, name) in [(2, "custom-head", "tip.png"), (4, "custom-stroke texture", "texture.png")] {
        if index & bit != 0 {
            props["source-properties"][key] = name.into();
            zip.start_file(name, SimpleFileOptions::default()).ok()?;
            zip.write_all(&bitmap(index + bit)?).ok()?;
        }
    }
    if index & 1 != 0 {
        props["jitter-properties"] = serde_json::json!({"angle":0.2,"scatter":0.17,"size":0.18});
    }
    if index & 4 != 0 {
        props["texture-properties"] = serde_json::json!({"pressure":0.55,"stretch":1.7});
    }
    zip.start_file("properties.json", SimpleFileOptions::default()).ok()?;
    zip.write_all(props.to_string().as_bytes()).ok()?;
    Some(zip.finish().ok()?.into_inner())
}
