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
    #[serde(skip)]
    levels: Arc<OnceLock<Vec<Level>>>,
}

#[derive(Deserialize)]
struct WireTexture {
    width: u32,
    height: u32,
    #[serde(deserialize_with = "read_texels")]
    coverage: Vec<u16>,
}

fn read_texels<'de, D: de::Deserializer<'de>>(decoder: D) -> Result<Vec<u16>, D::Error> {
    struct Plane;
    impl<'de> de::Visitor<'de> for Plane {
        type Value = Vec<u16>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a bounded sequence of unsigned 16-bit coverage values")
        }

        fn visit_seq<S: de::SeqAccess<'de>>(self, mut seq: S) -> Result<Self::Value, S::Error> {
            let hint = seq.size_hint().unwrap_or(0);
            if hint > TEXEL_LIMIT {
                return Err(de::Error::custom("oversized texture"));
            }
            let mut data = Vec::with_capacity(hint.min(65536));
            while let Some(v) = seq.next_element::<u16>()? {
                if data.len() == TEXEL_LIMIT {
                    return Err(de::Error::custom("oversized texture"));
                }
                data.push(v);
            }
            Ok(data)
        }
    }
    decoder.deserialize_seq(Plane)
}

impl TryFrom<WireTexture> for Texture {
    type Error = &'static str;

    fn try_from(value: WireTexture) -> Result<Self, Self::Error> {
        Self::new(value.width, value.height, value.coverage).ok_or("invalid brush texture dimensions")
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
    }
}

struct Level {
    width: u32,
    height: u32,
    data: Box<[u16]>,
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
            levels: Arc::default(),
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

    /// Can be called on the import or prefetch worker before the first dab.
    pub fn prepare(&self) {
        self.levels();
    }

    fn levels(&self) -> &[Level] {
        self.levels.get_or_init(|| {
            let mut levels: Vec<Level> = Vec::new();
            loop {
                let (width, height, data) = match levels.last() {
                    None => (self.width, self.height, self.coverage()),
                    Some(level) => (level.width, level.height, &level.data[..]),
                };
                if width == 1 && height == 1 {
                    break;
                }
                let (w, h) = (width.div_ceil(2), height.div_ceil(2));
                let mut reduced = Vec::with_capacity((w * h) as usize);
                if width == 2*w && height == 2*h {
                    for y in 0..h {
                        let offset = (2 * y * width) as usize;
                        for x in 0..w {
                            let i = offset + (2 * x) as usize;
                            let j = i + width as usize;
                            let sum = data[i] as u32 + data[i+1] as u32
                                + data[j] as u32 + data[j+1] as u32;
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
                            for (row, dy) in rows {
                                if dy == 0 { break; }
                                for &(x, dx) in col {
                                    if dx == 0 { break; }
                                    sum += (dx * dy) as u64 * data[(row * width + x) as usize] as u64;
                                }
                            }
                            reduced.push(((sum + denominator / 2) / denominator) as u16);
                        }
                    }
                }
                levels.push(Level {
                    width: w,
                    height: h,
                    data: reduced.into_boxed_slice(),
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
                return View { w: level.width, h: level.height, data: &level.data };
            }
        }
        View { w: self.width, h: self.height, data: self.coverage() }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    w: u32,
    h: u32,
    data: &'a [u16],
}

impl View<'_> {
    #[inline]
    fn texel(&self, x: u32, y: u32) -> f32 {
        self.data[(y * self.w + x) as usize] as f32 * (1.0 / 65535.0)
    }

    #[inline]
    pub(crate) fn sample(&self, u: f32, v: f32, repeat: bool) -> f32 {
        let axis = |p: f32, len: u32| {
            let coord = p * len as f32 - 0.5;
            let low = coord.floor();
            let a = low as i32;
            if repeat {
                let first = a.rem_euclid(len as i32) as u32;
                (first, if first + 1 == len { 0 } else { first + 1 }, coord - low)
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
