use crate::*;
use lz4_flex::block::{compress, decompress_into};
use mousedraw_canvas::{CLEAR, Color, PIXELS, SIDE as PAGE, Tile, Tiles, tiles};
use std::sync::Arc;

const _: () = assert!(PAGE * 2 == SIDE);

pub enum Bytes {
    Solid([u8; 4]),
    Pixels(Vec<u8>),
}

impl Bytes {
    pub(crate) fn at(&self, index: usize) -> [u8; 4] {
        match self {
            Self::Solid(c) => *c,
            Self::Pixels(data) => data[4 * index..4 * index + 4].try_into().unwrap(),
        }
    }
}

/// A block is always straight RGBA. In particular, alpha zero does not
/// authorize discarding RGB. The dimensions are the actual edge dimensions.
pub fn decode(input: &[u8], width: usize, height: usize) -> Result<Bytes> {
    if !(1..=SIDE).contains(&width) || !(1..=SIDE).contains(&height) {
        return Err(PAYLOAD.into());
    }
    let n = width * height;
    let (&mode, body) = input.split_first().ok_or(PAYLOAD)?;
    if body.len() > n * 4 {
        return Err(PAYLOAD.into());
    }
    match mode {
        0 if body.len() == 4 => Ok(Bytes::Solid(body.try_into().unwrap())),
        1 if body.len() == 4 * n => Ok(Bytes::Pixels(body.to_vec())),
        2..=4 => {
            let mut data = vec![0; n * if mode == 2 { 3 } else { 4 }];
            if decompress_into(body, &mut data).map_err(|_| PAYLOAD)? != data.len() {
                return Err(PAYLOAD.into());
            }
            if mode == 4 {
                return Ok(Bytes::Pixels(data));
            }
            let mut pixels = vec![255; 4 * n];
            for y in 0..height {
                let mut sum = [0u8; 4];
                for x in 0..width {
                    let i = y * width + x;
                    for (component, value) in sum.iter_mut().enumerate().take(mode as usize + 1) {
                        *value = value.wrapping_add(data[component * n + i]);
                    }
                    let [g, r, b, a] = sum;
                    pixels[i * 4..i * 4 + 4].copy_from_slice(&[
                        r.wrapping_add(g),
                        g,
                        b.wrapping_add(g),
                        if mode == 3 { a } else { 255 },
                    ]);
                }
            }
            Ok(Bytes::Pixels(pixels))
        }
        _ => Err(PAYLOAD.into()),
    }
}

pub fn encode(data: &[u8], width: usize) -> Vec<u8> {
    let n = data.len() / 4;
    if data.chunks_exact(4).all(|p| p == &data[..4]) {
        let mut result = vec![0];
        result.extend_from_slice(&data[..4]);
        return result;
    }
    let mut direct = compress(data);
    let mut mode = 4;
    // Differential planes are especially effective for opaque gradients.
    // Avoid a second pass for very small or already tiny blocks.
    if n >= 32 && direct.len() > 32 {
        let channels = if data.chunks_exact(4).all(|p| p[3] == 255) {
            3
        } else {
            4
        };
        let mut delta = vec![0u8; n * channels];
        for (y, row) in data.chunks_exact(width * 4).enumerate() {
            let mut last = [0u8; 4];
            for (x, p) in row.chunks_exact(4).enumerate() {
                let [r, g, b, a] = <[u8; 4]>::try_from(p).unwrap();
                let values = [g, r.wrapping_sub(g), b.wrapping_sub(g), a];
                for c in 0..channels {
                    delta[c * n + y * width + x] = values[c].wrapping_sub(last[c]);
                }
                last = values;
            }
        }
        let packed = compress(&delta);
        if packed.len() < direct.len() {
            mode = channels as u8 - 1;
            direct = packed;
        }
    }
    let (mode, body) = if direct.len() < data.len() {
        (mode, direct.as_slice())
    } else {
        (1, data)
    };
    let mut result = Vec::with_capacity(body.len() + 1);
    result.push(mode);
    result.extend_from_slice(body);
    result
}

#[derive(Clone, Default)]
pub struct Pages([Option<Arc<Tile>>; 4]);

impl Pages {
    pub fn make(
        high: &Bytes,
        low: Option<&Bytes>,
        w: usize,
        h: usize,
        budget: &mut Budget,
    ) -> Result<Self> {
        let low = low.unwrap_or(high);
        if matches!(high, Bytes::Solid([0, 0, 0, 0])) && matches!(low, Bytes::Solid([0, 0, 0, 0])) {
            return Ok(Self::default());
        }
        Self::pixels(w, h, budget, |x, y| {
            let i = y * w + x;
            let a = high.at(i);
            let b = low.at(i);
            std::array::from_fn(|c| u16::from_be_bytes([a[c], b[c]]))
        })
    }

    pub fn pixels(
        w: usize,
        h: usize,
        budget: &mut Budget,
        pixel: impl Fn(usize, usize) -> Color,
    ) -> Result<Self> {
        let mut pages = Self::default();
        for j in 0..h.div_ceil(PAGE) {
            for i in 0..w.div_ceil(PAGE) {
                let mut data = Vec::new();
                for y in 0..(h - j * PAGE).min(PAGE) {
                    for x in 0..(w - i * PAGE).min(PAGE) {
                        let c = pixel(i * PAGE + x, j * PAGE + y);
                        if c == CLEAR {
                            continue;
                        }
                        if data.is_empty() {
                            budget.spend(tiles::BYTES + 64)?;
                            data.resize(PIXELS, CLEAR);
                        }
                        data[y * PAGE + x] = c;
                    }
                }
                if !data.is_empty() {
                    pages.0[j * 2 + i] = Tile::from_pixels(data).map(Arc::new);
                }
            }
        }
        Ok(pages)
    }

    pub fn put(
        &self,
        tiles: &mut Tiles,
        col: usize,
        row: usize,
        budget: &mut Budget,
    ) -> Result<()> {
        for (i, page) in self.0.iter().enumerate() {
            if let Some(page) = page {
                budget.spend(128)?;
                let coord = [(col * 2 + i % 2) as u32, (row * 2 + i / 2) as u32];
                tiles.set(coord, Some(page.clone()));
            }
        }
        Ok(())
    }
}
