use serde::{Deserialize, Serialize, de};
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, Weak};

mod profiles;
mod repeat;
pub(crate) mod cells;
pub(crate) use repeat::Repeat;
#[cfg(test)]
mod row_projection;
#[cfg(test)]
mod plane_bench;
#[cfg(test)]
mod plane_tests;
mod reduction;
mod owned;

const EDGE_LIMIT: u32 = 4096;
const TEXEL_LIMIT: usize = EDGE_LIMIT as usize * EDGE_LIMIT as usize;
const PROFILE_CACHE_LIMIT: usize = 512 * 512;

/// A single immutable 16-bit coverage plane. Clones share both the source and
/// the lazily prepared reduction levels. Caches never enter serialized data.
#[derive(Clone, Deserialize)]
#[serde(try_from = "WireTexture")]
pub struct Texture {
    width: u32,
    height: u32,
    // Share the Vec header so an exact-sized input transfers its allocation
    // intact. Converting a Vec to an Arc slice copies every sample.
    coverage: Arc<Vec<u16>>,
    // In a recycled owned source the RGB triples are the prefix of
    // coverage, with A16 in the suffix. All readers use source().
    rgb: Option<Arc<Vec<[u16; 3]>>>,
    #[serde(skip)]
    prepared: Arc<Prepared>,
    // Only a temporary brush selects this response. Serialization and
    // source editing always see the unchanged coverage and RGB planes.
    #[serde(skip)]
    response: Option<Arc<Response>>,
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

fn reserve<T>(data: &mut Vec<T>, extra: usize) -> Option<()> {
    #[cfg(test)]
    let extra = plane_tests::reservation::<T>(extra);
    data.try_reserve_exact(extra).ok()
}

fn shared_plane<T: Copy>(data: Vec<T>) -> Option<Arc<Vec<T>>> {
    if data.len() == data.capacity() { return Some(Arc::new(data)); }
    // A wire sequence with an unknown length, or an oversized caller buffer,
    // must not pin unused capacity for the lifetime of the brush. A fallible
    // copy also avoids a potentially infallible realloc on shrink.
    let mut exact = Vec::new();
    reserve(&mut exact, data.len())?;
    exact.extend_from_slice(&data);
    Some(Arc::new(exact))
}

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
            let mut data = Vec::new();
            if hint != 0 {
                reserve(&mut data, hint.min(65536))
                    .ok_or_else(|| <S::Error as de::Error>::custom("insufficient texture memory"))?;
            }
            while let Some(v) = seq.next_element::<T>()? {
                if data.len() == TEXEL_LIMIT {
                    return Err(de::Error::custom("oversized texture"));
                }
                if data.len() == data.capacity() {
                    let extra = data.len().max(8).min(TEXEL_LIMIT - data.len());
                    reserve(&mut data, extra)
                        .ok_or_else(|| <S::Error as de::Error>::custom("insufficient texture memory"))?;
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
        if Texture::count(value.width, value.height) != Some(value.coverage.len()) {
            return Err("invalid brush texture dimensions");
        }
        let mut texture = Self::new(value.width, value.height, value.coverage)
            .ok_or("insufficient texture memory")?;
        if let Some(WireRgb(rgb)) = value.rgb {
            if rgb.len() != texture.coverage().len() {
                return Err("invalid brush RGB length");
            }
            texture.rgb = Some(shared_plane(rgb).ok_or("insufficient texture memory")?);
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
            && (Arc::ptr_eq(&self.coverage, &other.coverage) || self.coverage() == other.coverage())
            && match (self.rgb(), other.rgb()) {
                (Some(a), Some(b)) => std::ptr::eq(a, b) || a == b,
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

struct Pyramid {
    // Normally all reduced levels are contiguous, starting at half size.
    // For a large, minified RGB source, level 1 can instead be added later
    // without invalidating smaller levels held by a renderer or another pen.
    half: Option<Box<OnceLock<Level>>>,
    layers: Vec<Level>,
}

impl Pyramid {
    fn len(&self) -> usize {
        self.layers.len() + usize::from(self.half.is_some())
    }

    fn get(&self, index: usize) -> Option<&Level> {
        match &self.half {
            None => self.layers.get(index),
            Some(slot) if index == 0 => slot.get(),
            Some(_) => self.layers.get(index - 1),
        }
    }

    #[cfg(test)]
    fn iter(&self) -> impl Iterator<Item = &Level> {
        self.half.as_deref().and_then(OnceLock::get).into_iter().chain(&self.layers)
    }
}

#[derive(Default)]
struct Prepared {
    levels: OnceLock<Pyramid>,
    action_id: OnceLock<[u8; 32]>,
    // At most one response per source. Larger profiles are only installed
    // when actually sampled and space is reserved in the shared budget.
    last: Mutex<Option<Arc<Response>>>,
}

struct Response {
    curve: crate::Curve,
    data: OnceLock<Box<[u16]>>,
    levels: OnceLock<Pyramid>,
}

impl Response {
    fn new(curve: &crate::Curve) -> Arc<Self> {
        Arc::new(Self { curve: curve.clone(), data: OnceLock::new(), levels: OnceLock::new() })
    }

    #[inline]
    fn convert(&self, word: u16) -> u16 {
        if word == 0 { return 0; }
        (65535. * self.curve.sample(f32::from(word) / 65535.)).round_ties_even() as u16
    }

    fn bytes(&self) -> impl Fn(u16) -> u16 {
        let table = crate::program::byte_response(&self.curve).map(|v| u16::from(v) * 257);
        // Only selected if every word is an exact byte expansion.
        move |v: u16| table[usize::from(v as u8)]
    }

    fn native(&self) -> impl FnMut(u16) -> u16 {
        // Evaluate only occupied ordinates and distinguish a zero result
        // from an absent entry. Never retain the table on the texture.
        let mut table = Vec::new();
        if reserve(&mut table, 65536).is_some() { table.resize(65536, 0_u32); }
        move |word: u16| {
            let Some(cell) = table.get_mut(usize::from(word)) else { return self.convert(word); };
            if *cell == 0 { *cell = u32::from(self.convert(word)) + 1; }
            (*cell - 1) as u16
        }
    }

    fn map(&self, source: &[u16]) -> Box<[u16]> {
        if source.iter().all(|v| v % 257 == 0) {
            return source.iter().copied().map(self.bytes()).collect();
        }
        if source.len() <= 4096 {
            return source.iter().map(|&v| self.convert(v)).collect();
        }
        source.iter().copied().map(self.native()).collect()
    }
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

/// Monomorphized for the ordinary identity path and the two source
/// transfers. Both color and coverage use the same rounded A16 sample.
fn reduce(
    width: u32, height: u32, data: &[u16], rgb: Option<&[[u16; 3]]>,
    mut map: impl FnMut(u16) -> u16,
) -> Level {
    let (w, h) = (width.div_ceil(2), height.div_ceil(2));
    if let Some(rgb) = rgb && width == 2 * w && height == 2 * h {
        #[cfg(test)]
        let specialized = !reduction::reference();
        #[cfg(not(test))]
        let specialized = true;
        if specialized {
            return reduction::color(width, height, data, rgb, map);
        }
    }
    let mut reduced = Vec::with_capacity((w * h) as usize);
    let mut colors = rgb.map(|_| Vec::with_capacity((w * h) as usize));
    if width == 2 * w && height == 2 * h && rgb.is_none() {
        for y in 0..h {
            let offset = (2 * y * width) as usize;
            for x in 0..w {
                let i = offset + (2 * x) as usize;
                let j = i + width as usize;
                let sum = u32::from(map(data[i]))
                    + u32::from(map(data[i + 1]))
                    + u32::from(map(data[j]))
                    + u32::from(map(data[j + 1]));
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
                        let weight = (dx * dy) as u64 * u64::from(map(data[index]));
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
    Level {
        width: w,
        height: h,
        data: reduced.into_boxed_slice(),
        rgb: colors.map(Vec::into_boxed_slice),
    }
}

impl Texture {
    fn count(width: u32, height: u32) -> Option<usize> {
        if !(1..=EDGE_LIMIT).contains(&width) || !(1..=EDGE_LIMIT).contains(&height) {
            return None;
        }
        Some((width * height) as usize)
    }

    pub fn new(width: u32, height: u32, coverage: Vec<u16>) -> Option<Self> {
        if coverage.len() != Self::count(width, height)? { return None; }
        Some(Self {
            width,
            height,
            coverage: shared_plane(coverage)?,
            rgb: None,
            prepared: Arc::default(),
            response: None,
            generated: false,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    fn source(&self) -> View<'_> {
        owned::planes(self.width, self.height, &self.coverage, self.rgb.as_ref().map(|v| v.as_slice()))
    }

    pub fn coverage(&self) -> &[u16] {
        self.source().data
    }

    pub fn is_generated(&self) -> bool {
        self.generated
    }

    /// Process-local identity of the selected immutable plane. A cache
    /// keeping this key must hold the matching preview_owner until eviction.
    /// Unlike source_id this is constant time, including on first use.
    pub fn preview_key(&self) -> usize {
        match &self.response {
            Some(r) => Arc::as_ptr(r) as usize,
            None => Arc::as_ptr(&self.prepared) as usize,
        }
    }

    /// Pin only the small owner allocation, never the pixel planes.
    /// Its address cannot be recycled while a stale GPU key still exists.
    /// Dropping the last texture frees the owner contents and their mips.
    pub fn preview_owner(&self) -> Weak<dyn Send + Sync> {
        let owner: Arc<dyn Send + Sync> = match &self.response {
            Some(r) => r.clone(),
            None => self.prepared.clone(),
        };
        Arc::downgrade(&owner)
    }

    /// Immutable local action reference. Call on a worker: the first read
    /// visits the original planes, never a transfer, mip or serialized path.
    pub fn source_id(&self) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        *self.prepared.action_id.get_or_init(|| {
            let mut hash = Sha256::new();
            hash.update(b"MD-texture-v1");
            hash.update(self.width.to_le_bytes());
            hash.update(self.height.to_le_bytes());
            hash.update([u8::from(self.rgb().is_some())]);
            let mut bytes = [0_u8; 4096];
            let mut append = |words: &[u16]| {
                for block in words.chunks(bytes.len() / 2) {
                    for (out, word) in bytes.chunks_exact_mut(2).zip(block) {
                        out.copy_from_slice(&word.to_le_bytes());
                    }
                    hash.update(&bytes[..block.len() * 2]);
                }
            };
            append(self.coverage());
            if let Some(rgb) = self.rgb() { append(rgb.as_flattened()); }
            hash.finalize().into()
        })
    }

    pub(super) fn clear_profile(&mut self) {
        self.response = None;
    }

    /// Select a temporary transfer on a shared source. A foreground lookup
    /// neither waits for the worker nor creates a table or a reduction level.
    pub(super) fn with_profile(&self, curve: &crate::Curve, lookup: bool) -> Option<Self> {
        let mut next = self.clone();
        if curve.0.is_empty() {
            next.response = None;
            return Some(next);
        }
        let mut cache = self.prepared.last.try_lock().ok();
        let candidate = self.response.as_ref().filter(|r| r.curve == *curve)
            .or_else(|| cache.as_deref()?.as_ref().filter(|r| r.curve == *curve));
        if let Some(hit) = candidate {
            if lookup && (hit.data.get().is_none() || hit.levels.get().is_none()) {
                return None;
            }
            next.response = Some(hit.clone());
        } else {
            if lookup { return None; }
            let response = Response::new(curve);
            if self.coverage().len() <= PROFILE_CACHE_LIMIT && let Some(slot) = cache.as_deref_mut() {
                *slot = Some(response.clone());
            }
            next.response = Some(response);
        }
        Some(next)
    }

    /// Warm only an existing small-source slot. Build privately so a pen
    /// racing this job can never wait behind its partially filled OnceLock.
    pub(super) fn warm_profile(&self, curve: &crate::Curve, proceed: &impl Fn() -> bool) {
        if curve.0.is_empty() || self.coverage().len() > PROFILE_CACHE_LIMIT { return; }
        let previous = {
            let Ok(slot) = self.prepared.last.try_lock() else { return; };
            if slot.as_ref().is_some_and(|r| r.curve == *curve && (Arc::strong_count(r) > 1
                || (r.data.get().is_some() && r.levels.get().is_some()))) { return; }
            slot.as_ref().map(Arc::downgrade)
        };
        let mut copy = self.clone();
        copy.response = Some(Response::new(curve));
        copy.active();
        if !proceed() { return; }
        copy.levels();
        if !proceed() { return; }
        let Ok(mut slot) = self.prepared.last.try_lock() else { return; };
        // Never evict a newer curve installed by a foreground stroke.
        if previous.as_ref().map(Weak::as_ptr) == slot.as_ref().map(Arc::as_ptr) {
            let retired = std::mem::replace(&mut *slot, copy.response);
            drop(slot);
            drop(retired);
        }
    }

    fn active(&self) -> &[u16] {
        match &self.response {
            Some(r) => r.data.get_or_init(|| {
                let data = r.map(self.coverage());
                if self.coverage().len() > PROFILE_CACHE_LIMIT && r.levels.get().is_none() {
                    profiles::retain(self, r);
                }
                data
            }),
            None => self.coverage(),
        }
    }

    fn pyramid(&self) -> &OnceLock<Pyramid> {
        self.response.as_ref().map_or(&self.prepared.levels, |r| &r.levels)
    }

    /// Original, unassociated RGBA. Zero-alpha texels carry no visible color.
    pub fn colored(width: u32, height: u32, pixels: Vec<crate::Color>) -> Option<Self> {
        let count = Self::count(width, height)?;
        if pixels.len() != count { return None; }
        let mut coverage = Vec::new();
        let mut rgb = Vec::new();
        // Exact owned inputs can reuse the source even when the smaller
        // allocation fails. Never retain a caller's excess capacity.
        if reserve(&mut coverage, count).is_none()
            || count >= 512 * 512 && pixels.capacity() == count
            || reserve(&mut rgb, count).is_none()
        {
            return Self::packed_input(width, height, pixels, coverage);
        }
        // The caller already owns a contiguous source. Project each plane
        // with an exact-length iterator while this 8 KiB block is hot.
        for block in pixels.chunks(1024) {
            coverage.extend(block.iter().map(|p| p[3]));
            rgb.extend(block.iter().map(|&[r, g, b, _]| [r, g, b]));
        }
        drop(pixels);
        Self::from_color_planes(width, height, coverage, rgb)
    }

    /// Split decoded RGBA directly into the two immutable source planes.
    /// Preserve RGB even at zero alpha. Reserve both before consuming pixels.
    pub fn colored_from_iter(
        width: u32, height: u32, pixels: impl IntoIterator<Item = crate::Color>,
    ) -> Option<Self> {
        let count = Self::count(width, height)?;
        let mut pixels = pixels.into_iter();
        let (min, max) = pixels.size_hint();
        if min > count || max.is_some_and(|n| n < count) { return None; }
        let mut coverage = Vec::new();
        let mut rgb = Vec::new();
        reserve(&mut coverage, count)?;
        reserve(&mut rgb, count)?;
        for _ in 0..count {
            let [r, g, b, a] = pixels.next()?;
            coverage.push(a);
            rgb.push([r, g, b]);
        }
        if pixels.next().is_some() { return None; }
        drop(pixels);
        Self::from_color_planes(width, height, coverage, rgb)
    }

    fn from_color_planes(
        width: u32, height: u32, coverage: Vec<u16>, rgb: Vec<[u16; 3]>,
    ) -> Option<Self> {
        if rgb.len() != coverage.len() { return None; }
        let mut texture = Self::new(width, height, coverage)?;
        texture.rgb = Some(shared_plane(rgb)?);
        Some(texture)
    }

    pub fn rgb(&self) -> Option<&[[u16; 3]]> {
        self.source().rgb
    }

    /// Nonblocking preview lookup. Unprepared and out-of-range requests use
    /// the original pixels while an import worker builds reduction levels.
    pub fn mip(&self, level: u32) -> (u32, u32, &[u16], Option<&[[u16; 3]]>) {
        if level > 0
            && let Some(v) = self
                .pyramid()
                .get()
                .and_then(|all| all.get(level as usize - 1))
        {
            (v.width, v.height, &v.data, v.rgb.as_deref())
        } else {
            let ready = self.response.as_ref().and_then(|r| r.data.get());
            let data = ready.map_or_else(|| self.coverage(), |v| &v[..]);
            (self.width, self.height, data, self.rgb())
        }
    }

    /// Can be called on the import or prefetch worker before the first dab.
    pub fn prepare(&self) {
        // Explicit prefetch also makes the full-resolution plane readable.
        // A reduced view used by a stroke does not require this allocation.
        self.active();
        self.levels();
    }

    fn first_level(&self, quarter: bool) -> Level {
        fn build(source: &Texture, quarter: bool, data: &[u16], map: impl FnMut(u16) -> u16) -> Level {
            if quarter && let Some(rgb) = source.rgb() {
                return reduction::quarter(source.width, source.height, data, rgb, map);
            }
            reduce(source.width, source.height, data, source.rgb(), map)
        }
        if self.coverage().len() > PROFILE_CACHE_LIMIT
            && let Some(profile) = &self.response
            && profile.data.get().is_none()
        {
            // Map individual source samples, not their averaged alpha.
            // A 4096² source need not allocate a 32 MiB mapped A16 plane.
            let data = self.coverage();
            return if data.iter().all(|v| v % 257 == 0) {
                build(self, quarter, data, profile.bytes())
            } else {
                build(self, quarter, data, profile.native())
            };
        }
        build(self, quarter, self.active(), std::convert::identity)
    }

    fn levels(&self) -> &Pyramid {
        self.chain(false)
    }

    fn chain(&self, minified: bool) -> &Pyramid {
        let chain = self.pyramid().get_or_init(|| {
            // RGB preview planes are bounded to 1024 per axis. The first
            // level of a source over 2048 is never requested by that upload.
            let quarter = minified && self.rgb().is_some() && self.width.max(self.height) > 2048
                && self.width % 4 == 0 && self.height % 4 == 0;
            let mut levels: Vec<Level> = Vec::new();
            if self.width > 1 || self.height > 1 {
                levels.push(self.first_level(quarter));
            } else {
                self.active();
            }
            while let Some(last) = levels.last() {
                if last.width == 1 && last.height == 1 {
                    break;
                }
                let next = reduce(last.width, last.height, &last.data, last.rgb.as_deref(),
                    std::convert::identity);
                levels.push(next);
            }
            if self.coverage().len() > PROFILE_CACHE_LIMIT
                && let Some(r) = &self.response
                && r.data.get().is_none()
            {
                profiles::retain(self, r);
            }
            Pyramid { half: quarter.then(Box::default), layers: levels }
        });
        if !minified && let Some(half) = &chain.half {
            half.get_or_init(|| self.first_level(false));
        }
        chain
    }

    /// Use the least minified axis so thin brushes retain elongated detail.
    pub(crate) fn view(&self, scale: f32) -> View<'_> {
        if self.response.is_some() && self.coverage().len() <= PROFILE_CACHE_LIMIT && scale > 0.5 {
            // Prepare preview levels once, only for a head actually used
            // by a worker, never an entire sequence at pen down.
            self.levels();
        }
        if scale <= 0.5 {
            let requested = (-scale.log2()) as usize;
            let levels = self.chain(requested >= 2);
            let index = requested.min(levels.len());
            if index > 0 {
                let level = levels.get(index - 1).expect("requested mip must be prepared");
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
            data: self.active(),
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

// A delayed display can keep a small native image, but never the
// brush's reduction pyramid, response tables or generated resources.
#[derive(Clone)]
pub(crate) struct NativePlane {
    w: u32,
    h: u32,
    data: Arc<Vec<u16>>,
    rgb: Option<Arc<Vec<[u16; 3]>>>,
}

impl NativePlane {
    pub(crate) fn capture(texture: &Texture, sampled: View<'_>) -> Option<Self> {
        if texture.generated || texture.response.is_some()
            || (sampled.w, sampled.h) != (texture.width, texture.height)
            || !std::ptr::eq(sampled.data, texture.coverage())
        {
            return None;
        }
        match (sampled.rgb, texture.rgb()) {
            (None, None) => {}
            (Some(a), Some(b)) if std::ptr::eq(a, b) => {}
            _ => return None,
        }
        Some(Self {
            w: sampled.w, h: sampled.h, data: texture.coverage.clone(), rgb: texture.rgb.clone(),
        })
    }

    pub(crate) fn bytes(&self) -> usize {
        let header = 2 * size_of::<usize>() + size_of::<Vec<u16>>();
        header + self.data.capacity() * size_of::<u16>()
            + self.rgb.as_ref().map_or(0, |v| header + v.capacity() * size_of::<[u16; 3]>())
    }

    // A native coverage sheet may be reused only when its sampling
    // dimensions and exact source slice still match. The Arc pins the
    // allocation throughout this comparison.
    #[inline]
    pub(crate) fn same_coverage(&self, sampled: View<'_>) -> bool {
        (self.w, self.h) == (sampled.w, sampled.h)
            && self.rgb.is_none() && sampled.rgb.is_none()
            && std::ptr::eq(self.data.as_slice(), sampled.data)
    }

    #[inline]
    pub(crate) fn view(&self) -> View<'_> {
        owned::planes(self.w, self.h, &self.data, self.rgb.as_ref().map(|v| v.as_slice()))
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Address {
    Clamp,
    Repeat,
    RepeatPowerOfTwo,
    #[cfg(test)]
    RepeatBy([u32; 2]),
}

/// A clamped image stamp reads the same four source words for the
/// f32 coverage interpolation and the f64 associated-color interpolation.
/// Keep those two calculations separate without repeating the projection.
pub(crate) struct Stamp<'a> {
    rgb: Option<&'a [[u16; 3]]>,
    indices: [usize; 4],
    words: [u16; 4],
    tx: f32,
    ty: f32,
}

// The quotient of positive premultiplied contributions is in [0,65535].
// Below 0.5 the predecessor of 0.5 would otherwise round up to 1 on
// addition. At each larger half-word, both adjacent doubles stay on
// the correct side of the destination integer after adding 0.5.
#[inline]
pub(crate) fn pigment_word(v: f64) -> u16 {
    if v < 0.5 { 0 } else { (v + 0.5) as u16 }
}

#[test]
fn premultiplied_pigment_matches_round_at_every_word_transition() {
    for word in 0..=65535u16 {
        let mid = f64::from(word) + 0.5;
        for v in [mid.next_down(), mid, mid.next_up(), f64::from(word)] {
            assert_eq!(pigment_word(v), v.round() as u16, "{v:?}");
        }
    }
}

impl Stamp<'_> {
    #[inline]
    pub fn coverage(&self) -> f32 {
        let [a, b, c, d] = self.words.map(|word| f32::from(word) * (1. / 65535.));
        let top = a + (b - a) * self.tx;
        let bottom = c + (d - c) * self.tx;
        top + (bottom - top) * self.ty
    }

    #[inline]
    pub fn ink(&self, foreground: crate::Color) -> crate::Color {
        let Some(rgb) = self.rgb else { return foreground; };
        let tx = f64::from(self.tx);
        let ty = f64::from(self.ty);
        let factors = [(1. - tx) * (1. - ty), tx * (1. - ty), (1. - tx) * ty, tx * ty];
        let mut total = 0.;
        let mut channels = [0.; 3];
        for (i, factor) in factors.into_iter().enumerate() {
            let weight = factor * f64::from(self.words[i]);
            total += weight;
            for (sum, channel) in channels.iter_mut().zip(rgb[self.indices[i]]) {
                *sum += f64::from(channel) * weight;
            }
        }
        if total == 0. { return foreground; }
        let [r, g, b] = channels.map(|v| pigment_word(v / total));
        [r, g, b, foreground[3]]
    }
}

/// Rounded 31-bit reciprocal of the positive axis length. The quotient
/// error is at most 1/2 for the full signed 32-bit input domain.
#[cfg(test)]
#[inline]
fn reciprocal(len: u32) -> u32 {
    ((1_u32 << 31) + len / 2) / len
}

/// Bias down by 1/2 before taking the floor. The quotient is then exact
/// or one low, so at most one subtraction gives the Euclidean remainder.
/// Keep the calculation signed and wide for i32::MIN and one-texel axes.
#[cfg(test)]
#[inline]
fn wrap(index: i32, len: u32, multiplier: u32) -> u32 {
    let x = i64::from(index);
    let lower = (x * i64::from(multiplier) - (1_i64 << 30)) >> 31;
    let r = (x - lower * i64::from(len)) as u32;
    if r >= len { r - len } else { r }
}

impl View<'_> {
    #[inline]
    pub(crate) fn stamp(&self, u: f32, v: f32) -> Stamp<'_> {
        // Outside an edge both coverage taps clamp to its endpoint.
        // Clamping the coordinate first gives the same endpoint, and the
        // original color sampler already uses precisely this convention.
        let axis = |p: f32, len: u32| {
            let coord = (p * len as f32 - 0.5).clamp(0., (len - 1) as f32);
            let first = coord as u32;
            (first, (first + 1).min(len - 1), coord - first as f32)
        };
        let (x0, x1, tx) = axis(u, self.w);
        let (y0, y1, ty) = axis(v, self.h);
        let (r0, r1) = (y0 * self.w, y1 * self.w);
        let indices = [r0 + x0, r0 + x1, r1 + x0, r1 + x1].map(|i| i as usize);
        let words = indices.map(|i| self.data[i]);
        Stamp { rgb: self.rgb, indices, words, tx, ty }
    }

    #[inline]
    pub(crate) fn interior(&self, u: f32, v: f32) -> bool {
        let axis = |coord: f32, n: u32| {
            let p = coord * n as f32 - 0.5;
            p >= 0. && p < (n - 1) as f32
        };
        axis(u, self.w) && axis(v, self.h)
    }

    /// Both bilinear neighbours exist on each axis. Called only inside
    /// a span whose endpoints were projected using the exact same f32 ops.
    #[inline(always)]
    pub(crate) fn interior_stamp(&self, u: f32, v: f32) -> Stamp<'_> {
        debug_assert!(self.interior(u, v));
        let x = u * self.w as f32 - 0.5;
        let y = v * self.h as f32 - 0.5;
        let (col, row) = (x as u32, y as u32);
        let a = (row * self.w + col) as usize;
        let c = a + self.w as usize;
        let indices = [a, a + 1, c, c + 1];
        let words = indices.map(|i| self.data[i]);
        Stamp { rgb: self.rgb, indices, words, tx: x - col as f32, ty: y - row as f32 }
    }

    /// Only the *source words* may be shared. Keep every sample's own
    /// f32 phase, including a rotation that crosses a row mid-group.
    #[inline(always)]
    pub(crate) fn mask_group(self, uv: [[f32; 2]; 4]) -> [f32; 4] {
        debug_assert!(self.rgb.is_none());
        let points = uv.map(|[u, v]| {
            debug_assert!(self.interior(u, v));
            [u * self.w as f32 - 0.5, v * self.h as f32 - 0.5]
        });
        let origin = points.map(|[x, y]| [x as u32, y as u32]);
        if origin[0] != origin[3] || origin[0] != origin[1] || origin[0] != origin[2] {
            return uv.map(|[u, v]| self.interior_stamp(u, v).coverage());
        }
        let [col, row] = origin[0];
        let at = (row * self.w + col) as usize;
        let next = at + self.w as usize;
        let [a, b, c, d] = [at, at + 1, next, next + 1]
            .map(|i| f32::from(self.data[i]) * (1. / 65535.));
        points.map(|[x, y]| {
            let tx = x - col as f32;
            let ty = y - row as f32;
            let top = a + (b - a) * tx;
            let bottom = c + (d - c) * tx;
            top + (bottom - top) * ty
        })
    }

    pub(crate) fn repeat_mode(&self, reference: bool) -> Address {
        if reference { return Address::Repeat; }
        if self.w.is_power_of_two() && self.h.is_power_of_two() {
            return Address::RepeatPowerOfTwo;
        }
        // The reciprocal variant was inconsistent in paired timings. It
        // stays available only in the unit test with an explicit opt-in.
        #[cfg(test)]
        if crate::tests::measurement::trial_repeat() {
            return Address::RepeatBy([reciprocal(self.w), reciprocal(self.h)]);
        }
        Address::Repeat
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
        let axis = |p: f32, len: u32, _which: usize| {
            let coord = p * len as f32 - 0.5;
            let low = coord.floor();
            let a = low as i32;
            if matches!(address, Address::RepeatPowerOfTwo) {
                // Two's-complement masking equals Euclidean remainder
                // for every signed coordinate, including a negative seam.
                let mask = len - 1;
                let first = (a as u32) & mask;
                (first, (first + 1) & mask, coord - low)
            } else if !matches!(address, Address::Clamp) {
                let first = match address {
                    #[cfg(test)]
                    Address::RepeatBy(m) => wrap(a, len, m[_which]),
                    _ => a.rem_euclid(len as i32) as u32,
                };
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
        let (x0, x1, tx) = axis(u, self.w, 0);
        let (y0, y1, ty) = axis(v, self.h, 1);
        let a = self.texel(x0, y0);
        let b = self.texel(x0, y1);
        let top = a + (self.texel(x1, y0) - a) * tx;
        let bottom = b + (self.texel(x1, y1) - b) * tx;
        top + (bottom - top) * ty
    }
}

#[test]
fn reciprocal_handles_every_supported_axis_at_signed_extrema_and_seams() {
    for len in 1..=EDGE_LIMIT {
        let multiplier = reciprocal(len);
        let n = len as i32;
        let compare = |x: i32| {
            assert_eq!(wrap(x, len, multiplier), x.rem_euclid(n) as u32,
                "index={x} len={len}");
        };
        for x in [i32::MIN, i32::MIN+1, -65537, 65537, i32::MAX-1, i32::MAX] {
            compare(x);
        }
        for k in [i32::MIN/n, -3796, -2, -1, 0, 1, 2, 3796, i32::MAX/n] {
            let center = i64::from(k) * i64::from(n);
            for delta in -2..=2 {
                if let Ok(x) = i32::try_from(center + delta) { compare(x); }
            }
        }
    }
}

#[test]
fn first_reduction_maps_each_ordinate_before_odd_edge_and_rgb_weighting() {
    // Width 3 -> 2 uses 2:1 and 1:2 fractions. Hidden red must never
    // contribute even when the curve has a positive intercept.
    let curve = crate::Curve(vec![[0., 0.25], [1., 0.75]]);
    let response = Response { curve, data: OnceLock::new(), levels: OnceLock::new() };
    let raw = [0, 1, 65535];
    let rgb = [[65535, 0, 0], [0, 65535, 0], [0, 0, 65535]];
    for (w, h) in [(3, 1), (1, 3)] {
        let small = reduce(w, h, &raw, Some(&rgb), response.native());
        assert_eq!(&small.data[..], [5461, 38229]);
        let weight = 16384_u64 + 2 * 49151;
        let green = ((65535 * 16384 + weight / 2) / weight) as u16;
        assert_eq!(&small.rgb.unwrap()[..], [[0, 65535, 0], [0, green, 65535 - green]]);
    }
    let invisible = reduce(3, 1, &raw, Some(&rgb), |_| 0);
    assert_eq!(&invisible.data[..], [0; 2]);
    assert_eq!(&invisible.rgb.unwrap()[..], [[0; 3]; 2]);
}

#[test]
fn large_reduced_profiles_match_eager_planes_without_allocating_full_resolution() {
    let curve = crate::Curve(vec![[0., 0.25], [1., 0.75]]);
    for (w, h) in [(514_u32, 512_u32), (513, 513)] {
        for byte in [false, true] {
            for color in [false, true] {
                let count = (w * h) as usize;
                assert!(count > PROFILE_CACHE_LIMIT);
                let source: Vec<u16> = (0..count).map(|i| {
                    let code = (i as u16).wrapping_mul(4999);
                    if i < 3 * w as usize || i == count - 1 { 0 }
                    else if byte { (code & 255) * 257 } else { code }
                }).collect();
                // y=1/4+x/2 expressed only with integer arithmetic.
                let mapped = source.iter().map(|&v| {
                    if v == 0 { return 0; }
                    let step = if byte { 257 } else { 1 };
                    let q = (65535 / step + 2 * (u32::from(v) / step) + 2) / 4;
                    (q * step) as u16
                }).collect();
                let mut raw = Texture::new(w, h, source).unwrap();
                let mut eager = Texture::new(w, h, mapped).unwrap();
                if color {
                    raw.rgb = Some((0..count).map(|i| {
                        let x = i as u16;
                        [x, x.rotate_left(7), !x]
                    }).collect::<Vec<_>>().into());
                    eager.rgb = raw.rgb.clone();
                }
                let deferred = raw.with_profile(&curve, false).unwrap();
                let view = deferred.view(0.25);
                let full = &deferred.response.as_ref().unwrap().data;
                assert!(full.get().is_none());
                assert!(view.data == eager.view(0.25).data);
                let actual = deferred.levels();
                let expected = eager.levels();
                assert_eq!(actual.len(), expected.len());
                for (i, (a, b)) in actual.iter().zip(expected.iter()).enumerate() {
                    assert_eq!((a.width, a.height), (b.width, b.height));
                    assert!(a.data == b.data, "alpha level {i}, {w}x{h}, byte {byte}, color {color}");
                    assert!(a.rgb == b.rgb, "RGB level {i}, {w}x{h}, byte {byte}, color {color}");
                }
                assert!(full.get().is_none());
                let first = actual.get(0).unwrap().data.as_ptr();
                // Zooming in materializes the source once. Cached reduction
                // levels must remain alive for the texture upload already queued.
                assert!(deferred.view(1.).data == eager.coverage());
                assert!(full.get().is_some());
                assert_eq!(first, deferred.mip(1).2.as_ptr());
            }
        }
    }
}

#[test]
fn preview_witness_does_not_retain_source_or_mapped_pixel_allocations() {
    let tex = Texture::colored(7, 5, vec![[2222, 3333, 4444, 5555]; 35]).unwrap();
    tex.prepare();
    let token = tex.preview_owner();
    assert_eq!(token.as_ptr() as *const () as usize, tex.preview_key());
    assert_eq!(Arc::weak_count(&tex.prepared), 1);
    assert_eq!(Arc::strong_count(&tex.coverage), 1);
    assert_eq!(Arc::weak_count(&tex.coverage), 0);
    assert_eq!(Arc::strong_count(tex.rgb.as_ref().unwrap()), 1);
    assert_eq!(Arc::weak_count(tex.rgb.as_ref().unwrap()), 0);

    let curve = |v| crate::Curve(vec![[0., 0.], [1., v]]);
    let first = tex.with_profile(&curve(0.5), false).unwrap();
    first.prepare();
    let old = first.preview_owner();
    assert_eq!(old.as_ptr() as *const () as usize, first.preview_key());
    assert_ne!(tex.preview_key(), first.preview_key());
    assert_eq!(first.preview_key(), first.clone().preview_key());
    assert_eq!(Arc::weak_count(&tex.coverage), 0);
    let next = tex.with_profile(&curve(0.75), false).unwrap();
    next.prepare();
    let mapped = next.preview_owner();
    assert_ne!(next.preview_key(), first.preview_key());
    drop(first);
    assert_eq!(old.strong_count(), 0);
    drop(tex);
    assert!(token.strong_count() > 0 && mapped.strong_count() > 0);
    drop(next);
    assert_eq!(token.strong_count(), 0);
    assert_eq!(mapped.strong_count(), 0);
}

#[test]
fn inner_bilinear_coordinates_include_exact_boundary_neighbours() {
    for (w,h) in [(1,1), (1,9), (2,2), (3,31), (19,13), (97,89), (512,7)] {
        let data: Vec<_> = (0..w*h).map(|i:u32| i.wrapping_mul(5171) as u16).collect();
        let colors: Vec<_> = data.iter().map(|&c| [c, !c, c.rotate_left(3)]).collect();
        let view = View { w, h, data: &data, rgb: Some(&colors) };
        let mut count = 0;
        for i in 0..w.max(h) * 3 {
            let k = i as f32 / (w.max(h) * 3) as f32;
            let a = (0.5 + (i % w) as f32) / w as f32;
            let b = (0.5 + (i % h) as f32) / h as f32;
            for u in [0., k, a.next_down(), a, a.next_up(), 1.] {
                for v in [0., 1. - k, b.next_down(), b, b.next_up(), 1.] {
                    if !view.interior(u,v) { continue; }
                    count += 1;
                    let fast = view.interior_stamp(u,v);
                    let base = view.stamp(u,v);
                    assert_eq!(fast.indices, base.indices);
                    assert_eq!(fast.coverage().to_bits(), base.coverage().to_bits());
                    assert_eq!(fast.ink([5291;4]), base.ink([5291;4]));
                }
            }
        }
        assert_eq!(count > 0, w > 1 && h > 1);
    }
}
