use crate::{CLEAR, Color, Coord, Document, PIXELS};
use serde::{Deserialize, Serialize};
const M: u64 = 65535;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Blend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Darken,
    Lighten,
    Overlay,
    Difference,
    Add,
}
impl Blend {
    pub const ALL: &'static [Blend] = &[
        Self::Normal,
        Self::Multiply,
        Self::Screen,
        Self::Darken,
        Self::Lighten,
        Self::Overlay,
        Self::Difference,
        Self::Add,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Normal => "正常",
            Self::Multiply => "正片叠底",
            Self::Screen => "滤色",
            Self::Darken => "变暗",
            Self::Lighten => "变亮",
            Self::Overlay => "叠加",
            Self::Difference => "差值",
            Self::Add => "线性减淡",
        }
    }
}
#[inline]
pub fn mul(a: u16, b: u16) -> u16 {
    ((u32::from(a) * u32::from(b) + 32767) / 65535) as u16
}
#[inline]
fn channel(b: u64, s: u64, mode: Blend) -> u64 {
    match mode {
        Blend::Normal => s,
        Blend::Multiply => (b * s + M / 2) / M,
        Blend::Screen => M - ((M - b) * (M - s) + M / 2) / M,
        Blend::Darken => b.min(s),
        Blend::Lighten => b.max(s),
        Blend::Difference => b.abs_diff(s),
        Blend::Overlay => {
            if b * 2 <= M {
                (2 * b * s + M / 2) / M
            } else {
                M - (2 * (M - b) * (M - s) + M / 2) / M
            }
        }
        Blend::Add => (b + s).min(M),
    }
}
/// Source over backdrop with a separable blend in the intersection only.
#[inline]
pub fn blend(back: Color, src: Color, opacity: u16, mode: Blend) -> Color {
    let a = mul(src[3], opacity) as u64;
    if a == 0 {
        return back;
    }
    let b = back[3] as u64;
    if b == 0 || (mode == Blend::Normal && a == M) {
        return [src[0], src[1], src[2], a as u16];
    }
    let coverage = a * M + b * (M - a);
    let mut out = [0, 0, 0, ((coverage + M / 2) / M) as u16];
    for i in 0..3 {
        let (d, s) = (back[i] as u64, src[i] as u64);
        let c = channel(d, s, mode);
        out[i] = ((d * b * (M - a) + s * a * (M - b) + c * a * b + coverage / 2) / coverage) as u16;
    }
    out
}
pub fn sample(doc: &Document, x: u32, y: u32, with_paper: bool) -> Color {
    if x >= doc.width || y >= doc.height {
        return CLEAR;
    }
    let mut out = CLEAR;
    let mut base_alpha = 0;
    for layer in &doc.layers {
        if !layer.visible {
            if !layer.clip {
                base_alpha = 0;
            }
            continue;
        }
        let p = layer.pixels.pixel(x, y);
        let mut alpha = mul(layer.opacity, layer.fill_opacity);
        if layer.mask_enabled
            && let Some(mask) = &layer.mask
        {
            alpha = mul(alpha, mask.pixel(x, y)[3]);
        }
        if layer.clip {
            alpha = mul(alpha, base_alpha);
        } else {
            base_alpha = mul(p[3], alpha);
        }
        out = blend(out, p, alpha, layer.blend);
    }
    if with_paper && let Some(paper) = doc.paper {
        blend(paper, out, 65535, Blend::Normal)
    } else {
        out
    }
}
pub fn flatten_tile(doc: &Document, key: Coord, with_paper: bool) -> Vec<Color> {
    let mut out = vec![CLEAR; PIXELS];
    let mut base = vec![0u16; PIXELS];
    for layer in &doc.layers {
        let tile = layer.pixels.tile(key);
        if !layer.visible || tile.is_none() {
            if !layer.clip {
                base.fill(0);
            }
            continue;
        }
        let mask = if layer.mask_enabled {
            layer.mask.as_ref()
        } else {
            None
        };
        let alpha = mask.and_then(|m| m.tile(key));
        if mask.is_some() && alpha.is_none() {
            if !layer.clip {
                base.fill(0);
            }
            continue;
        }
        for (i, &p) in tile.unwrap().pixels().iter().enumerate() {
            let mut factor = mul(layer.opacity, layer.fill_opacity);
            if let Some(a) = alpha {
                factor = mul(factor, a.pixels()[i][3]);
            }
            if layer.clip {
                factor = mul(factor, base[i]);
            } else {
                base[i] = mul(p[3], factor);
            }
            if p[3] != 0 && factor != 0 {
                out[i] = blend(out[i], p, factor, layer.blend);
            }
        }
    }
    if with_paper && let Some(paper) = doc.paper {
        for p in &mut out {
            *p = blend(paper, *p, 65535, Blend::Normal);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Depth, Layer, Tiles};
    #[test]
    fn blend_endpoints_and_precision() {
        assert_eq!(
            blend(CLEAR, [12345, 222, 1, 654], 65535, Blend::Screen),
            [12345, 222, 1, 654]
        );
        assert_eq!(
            blend(
                [10, 20, 30, 65535],
                [30, 40, 50, 32768],
                65535,
                Blend::Normal
            ),
            [20, 30, 40, 65535]
        );
        assert_eq!(
            blend([65535; 4], [1234, 55000, 23, 65535], 65535, Blend::Multiply),
            [1234, 55000, 23, 65535]
        );
    }
    #[test]
    fn masked_composite_matches_sample() {
        let mut d = Document::new(300, 130, Depth::Sixteen).unwrap();
        d.active_mut().pixels.row_mut(128, 128, 300)[0] = [1, 26000, 1567, 34000];
        let mut top = Layer::empty(2, "top");
        top.clip = true;
        top.pixels.row_mut(128, 128, 300)[0] = [30000, 45000, 300, 60000];
        let mut mask = Tiles::default();
        mask.row_mut(128, 128, 300)[0] = [0, 0, 0, 22222];
        top.mask = Some(mask);
        d.layers.push(top);
        for mode in Blend::ALL {
            d.layers[1].blend = *mode;
            for paper in [false, true] {
                let pixels = flatten_tile(&d, [1, 1], paper);
                assert_eq!(pixels[0], sample(&d, 128, 128, paper));
                assert_eq!(pixels[1], sample(&d, 129, 128, paper));
            }
        }
    }
}
