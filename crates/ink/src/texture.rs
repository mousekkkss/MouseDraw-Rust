use serde::{Deserialize, Serialize, de};
use std::fmt;
use std::sync::{Arc, OnceLock};

const EDGE_LIMIT: u32 = 4096;
const TEXEL_LIMIT: usize = EDGE_LIMIT as usize * EDGE_LIMIT as usize;

/// A single immutable 16-bit coverage plane. Clones share both the source and
/// the lazily prepared reduction levels. Caches never enter serialized data.
#[derive(Clone, Serialize, Deserialize)]
#[serde(try_from = "WireTexture")]
pub struct Texture {
    width: u32,
    height: u32,
    coverage: Arc<[u16]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rgb: Option<Arc<[[u16; 3]]>>,
    #[serde(skip)]
    levels: Arc<OnceLock<Vec<Level>>>,
    /// Generated heads are temporary raster resources. Their descriptor,
    /// including flips, is stored in the brush shape instead of its pixels.
    #[serde(skip)]
    pub(crate) generated: bool,
}

#[derive(Deserialize)]
struct WireTexture {
    width: u32,
    height: u32,
    #[serde(deserialize_with = "read_texels")]
    coverage: Vec<u16>,
    #[serde(default)]
    rgb: Option<WireRgb>,
}

#[derive(Deserialize)]
#[serde(transparent)]
struct WireRgb(#[serde(deserialize_with = "read_texels")] Vec<[u16; 3]>);

fn read_texels<'de, D: de::Deserializer<'de>, T: Deserialize<'de>>(
    decoder: D,
) -> Result<Vec<T>, D::Error> {
    struct Plane<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> de::Visitor<'de> for Plane<T> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a bounded sequence of unsigned 16-bit coverage values")
        }

        fn visit_seq<S: de::SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
            let hint = seq.size_hint().unwrap_or(0);
            if hint > TEXEL_LIMIT {
                return Err(de::Error::custom("oversized texture"));
            }
            let mut data = Vec::with_capacity(hint.min(65536));
            while let Some(v) = seq.next_element::<T>()? {
                if data.len() == TEXEL_LIMIT {
                    return Err(de::Error::custom("oversized texture"));
                }
                data.push(v);
            }
            Ok(data)
        }
    }
    decoder.deserialize_seq(Plane::<T>(std::marker::PhantomData))
}

impl TryFrom<WireTexture> for Texture {
    type Error = &'static str;

    fn try_from(value: WireTexture) -> Result<Self, Self::Error> {
        let mut texture = Self::new(value.width, value.height, value.coverage)
            .ok_or("invalid brush texture dimensions")?;
        if let Some(WireRgb(rgb)) = value.rgb {
            if rgb.len() != texture.coverage.len() {
                return Err("invalid brush RGB length");
            }
            texture.rgb = Some(rgb.into());
        }
        Ok(texture)
    }
}

impl fmt::Debug for Texture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Texture")
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl PartialEq for Texture {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && (Arc::ptr_eq(&self.coverage, &other.coverage) || self.coverage == other.coverage)
            && match (&self.rgb, &other.rgb) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
                (None, None) => true,
                _ => false,
            }
    }
}

struct Level {
    width: u32,
    height: u32,
    data: Box<[u16]>,
    rgb: Option<Box<[[u16; 3]]>>,
}

/// A twofold reduction of an odd-sized axis straddles at most three texels.
/// Weights are exact integer intersections in a common denominator. An odd
/// right or bottom texel must not receive the weight of a full pair.
fn footprint(i: u32, source: u32, target: u32) -> [(u32, u32); 3] {
    let start = i * source;
    let end = start + source;
    let first = start / target;
    std::array::from_fn(|offset| {
        let index = first + offset as u32;
        let low = index * target;
        let high = low + target;
        (index, end.min(high).saturating_sub(start.max(low)))
    })
}

impl Texture {
    pub fn new(width: u32, height: u32, coverage: Vec<u16>) -> Option<Self> {
        if !(1..=EDGE_LIMIT).contains(&width)
            || !(1..=EDGE_LIMIT).contains(&height)
            || coverage.len() != (width * height) as usize
        {
            return None;
        }
        Some(Self {
            width,
            height,
            coverage: coverage.into(),
            rgb: None,
            levels: Arc::default(),
            generated: false,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn coverage(&self) -> &[u16] {
        &self.coverage
    }

    /// Original, unassociated RGBA. Zero-alpha texels carry no visible color.
    pub fn colored(width: u32, height: u32, pixels: Vec<crate::Color>) -> Option<Self> {
        if !(1..=EDGE_LIMIT).contains(&width)
            || !(1..=EDGE_LIMIT).contains(&height)
            || pixels.len() != (width * height) as usize
        {
            return None;
        }
        let coverage = pixels.iter().map(|v| v[3]).collect();
        let mut texture = Self::new(width, height, coverage)?;
        texture.rgb = Some(pixels.into_iter().map(|[r, g, b, _]| [r, g, b]).collect());
        Some(texture)
    }

    pub fn rgb(&self) -> Option<&[[u16; 3]]> {
        self.rgb.as_deref()
    }

    /// Nonblocking preview lookup. Unprepared and out-of-range requests use
    /// the original pixels while an import worker builds reduction levels.
    pub fn mip(&self, level: u32) -> (u32, u32, &[u16], Option<&[[u16; 3]]>) {
        if level > 0
            && let Some(v) = self
                .levels
                .get()
                .and_then(|all| all.get(level as usize - 1))
        {
            (v.width, v.height, &v.data, v.rgb.as_deref())
        } else {
            (self.width, self.height, self.coverage(), self.rgb())
        }
    }

    /// Can be called on the import or prefetch worker before the first dab.
    pub fn prepare(&self) {
        self.levels();
    }

    fn levels(&self) -> &[Level] {
        self.levels.get_or_init(|| {
            let mut levels: Vec<Level> = Vec::new();
            loop {
                let (width, height, data, rgb) = match levels.last() {
                    None => (self.width, self.height, self.coverage(), self.rgb()),
                    Some(level) => (
                        level.width,
                        level.height,
                        &level.data[..],
                        level.rgb.as_deref(),
                    ),
                };
                if width == 1 && height == 1 {
                    break;
                }
                let (w, h) = (width.div_ceil(2), height.div_ceil(2));
                let mut reduced = Vec::with_capacity((w * h) as usize);
                let mut colors = rgb.map(|_| Vec::with_capacity((w * h) as usize));
                if width == 2 * w && height == 2 * h && rgb.is_none() {
                    for y in 0..h {
                        let offset = (2 * y * width) as usize;
                        for x in 0..w {
                            let i = offset + (2 * x) as usize;
                            let j = i + width as usize;
                            let sum = data[i] as u32
                                + data[i + 1] as u32
                                + data[j] as u32
                                + data[j + 1] as u32;
                            reduced.push(((sum + 2) / 4) as u16);
                        }
                    }
                } else {
                    let cols: Vec<_> = (0..w).map(|x| footprint(x, width, w)).collect();
                    let denominator = (width * height) as u64;
                    for y in 0..h {
                        let rows = footprint(y, height, h);
                        for col in &cols {
                            let mut sum = 0_u64;
                            let mut channels = [0_u64; 3];
                            for (row, dy) in rows {
                                if dy == 0 {
                                    break;
                                }
                                for &(x, dx) in col {
                                    if dx == 0 {
                                        break;
                                    }
                                    let index = (row * width + x) as usize;
                                    let weight = (dx * dy) as u64 * data[index] as u64;
                                    sum += weight;
                                    if let Some(rgb) = rgb {
                                        for (total, channel) in channels.iter_mut().zip(rgb[index])
                                        {
                                            *total += weight * channel as u64;
                                        }
                                    }
                                }
                            }
                            reduced.push(((sum + denominator / 2) / denominator) as u16);
                            if let Some(colors) = colors.as_mut() {
                                colors.push(channels.map(|v| ((v + sum / 2) / sum.max(1)) as u16));
                            }
                        }
                    }
                }
                levels.push(Level {
                    width: w,
                    height: h,
                    data: reduced.into_boxed_slice(),
                    rgb: colors.map(Vec::into_boxed_slice),
                });
            }
            levels
        })
    }

    /// Use the least minified axis so thin brushes retain elongated detail.
    pub(crate) fn view(&self, scale: f32) -> View<'_> {
        if scale <= 0.5 {
            let levels = self.levels();
            let index = ((-scale.log2()) as usize).min(levels.len());
            if index > 0 {
                let level = &levels[index - 1];
                return View {
                    w: level.width,
                    h: level.height,
                    data: &level.data,
                    rgb: level.rgb.as_deref(),
                };
            }
        }
        View {
            w: self.width,
            h: self.height,
            data: self.coverage(),
            rgb: self.rgb(),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    w: u32,
    h: u32,
    data: &'a [u16],
    rgb: Option<&'a [[u16; 3]]>,
}

#[derive(Clone, Copy)]
pub(crate) enum Address {
    Clamp,
    Repeat,
    RepeatPowerOfTwo,
}

impl View<'_> {
    pub(crate) fn repeat_mode(&self, reference: bool) -> Address {
        if !reference && self.w.is_power_of_two() && self.h.is_power_of_two() {
            Address::RepeatPowerOfTwo
        } else {
            Address::Repeat
        }
    }
    pub(crate) fn colored(self) -> bool {
        self.rgb.is_some()
    }

    #[inline]
    pub(crate) fn color(&self, u: f32, v: f32) -> Option<[u16; 3]> {
        let rgb = self.rgb?;
        let x = (u * self.w as f32 - 0.5).clamp(0.0, (self.w - 1) as f32);
        let y = (v * self.h as f32 - 0.5).clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (x as u32, y as u32);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (tx, ty) = (x.fract() as f64, y.fract() as f64);
        let mut channels = [0.0; 3];
        let mut sum = 0.0;
        for (px, py, factor) in [
            (x0, y0, (1. - tx) * (1. - ty)),
            (x1, y0, tx * (1. - ty)),
            (x0, y1, (1. - tx) * ty),
            (x1, y1, tx * ty),
        ] {
            let index = (py * self.w + px) as usize;
            let weight = factor * self.data[index] as f64;
            sum += weight;
            for (value, channel) in channels.iter_mut().zip(rgb[index]) {
                *value += channel as f64 * weight;
            }
        }
        (sum > 0.0).then(|| channels.map(|c| (c / sum).round() as u16))
    }
    #[inline]
    fn texel(&self, x: u32, y: u32) -> f32 {
        self.data[(y * self.w + x) as usize] as f32 * (1.0 / 65535.0)
    }

    #[inline]
    pub(crate) fn sample(&self, u: f32, v: f32, address: Address) -> f32 {
        let axis = |p: f32, len: u32| {
            let coord = p * len as f32 - 0.5;
            let low = coord.floor();
            let a = low as i32;
            if matches!(address, Address::RepeatPowerOfTwo) {
                // Two's-complement masking equals Euclidean remainder
                // for every signed coordinate, including a negative seam.
                let mask = len - 1;
                let first = (a as u32) & mask;
                (first, (first + 1) & mask, coord - low)
            } else if matches!(address, Address::Repeat) {
                let first = a.rem_euclid(len as i32) as u32;
                (
                    first,
                    if first + 1 == len { 0 } else { first + 1 },
                    coord - low,
                )
            } else {
                let i = a.clamp(0, len as i32 - 1) as u32;
                let j = a.saturating_add(1).clamp(0, len as i32 - 1) as u32;
                (i, j, coord - low)
            }
        };
        let (x0, x1, tx) = axis(u, self.w);
        let (y0, y1, ty) = axis(v, self.h);
        let a = self.texel(x0, y0);
        let b = self.texel(x0, y1);
        let top = a + (self.texel(x1, y0) - a) * tx;
        let bottom = b + (self.texel(x1, y1) - b) * tx;
        top + (bottom - top) * ty
    }
}
