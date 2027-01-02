//! Exact cold storage for tiles with too many distinct rows. Every channel,
//! including RGB under zero alpha, must round-trip. No depth flag is trusted.
//! Only a legacy borrow of &[Color] promotes a page. The first borrower
//! releases the packed allocation and publishes a single immutable expansion.
use super::*;
use std::sync::RwLock;

impl Tiles {
    /// Stream one scanline across sparse pages. No persistent page view or
    /// intermediate allocation, including on partially covered edge tiles.
    pub fn copy_row_into(&self, mut x: u32, y: u32, mut out: &mut [Color]) {
        while !out.is_empty() {
            let n = (SIDE - (x % EDGE) as usize).min(out.len());
            let (dst, tail) = out.split_at_mut(n);
            let i = offset(x, y);
            Tile::copy_region_or_clear(self.tile(coord(x, y)).map(AsRef::as_ref), i, dst);
            if tail.is_empty() { break; }
            x = x.checked_add(n as u32).expect("scanline address overflow");
            out = tail;
        }
    }
}

#[test]
fn cold_scanline_spans_do_not_promote_or_lose_hidden_channels() {
    let mut p = Tiles::default();
    for x in 0..5 {
        if x == 2 { continue; }
        let words: Vec<_> = (0..PIXELS as u16).map(|i| match x {
            0 => [728, 0, 31, i],
            1 => [i.wrapping_mul(3799), i, 7861, 65535],
            3 => [i % 53 * 257, (i >> 7) * 257, 257, (i % 133) * 257],
            _ => [i % SIDE as u16, 32768, 1, 4],
        }).collect();
        p.set([x, 1], Some(Arc::new(Tile::compact_samples(&words, true).unwrap())));
    }
    let before = p.iter().map(|(_, t)| t.buffer_bytes()).sum::<usize>();
    for y in [128, 166, 255] {
        let mut out = [[57; 4]; SIDE * 5 - 29];
        p.copy_row_into(15, y, &mut out);
        for (i, &v) in out.iter().enumerate() {
            assert_eq!(v, p.pixel(i as u32 + 15, y));
        }
        for ([x,_], page) in p.iter() {
            let mut alpha = [0; SIDE - 37];
            page.copy_alpha_span(offset(18, y), &mut alpha);
            for (i, &a) in alpha.iter().enumerate() {
                assert_eq!(a, out[x as usize * SIDE + i + 3][3]);
            }
        }
    }
    assert_eq!(before, p.iter().map(|(_, t)| t.buffer_bytes()).sum::<usize>());
}

#[derive(Clone, Copy)]
struct Tint {
    rgb: [u16; 3],
    // A clean paper edge can mix transparent black and one visible
    // pigment. Do not infer the RGB at zero alpha from a format flag.
    clear_zero: bool,
}

impl Tint {
    fn detect(src: &[Color]) -> Option<Self> {
        let [r, g, b, _] = src[0];
        let rgb = [r, g, b];
        if src.iter().all(|p| p[..3] == rgb) {
            return Some(Self { rgb, clear_zero: false });
        }
        let &[r, g, b, _] = src.iter().find(|p| p[3] != 0)?;
        let rgb = [r, g, b];
        src.iter().all(|p| if p[3] == 0 { *p == CLEAR } else { p[..3] == rgb })
            .then_some(Self { rgb, clear_zero: true })
    }

    #[inline]
    fn pixel(self, alpha: u16) -> Color {
        if self.clear_zero && alpha == 0 { return CLEAR; }
        let [r, g, b] = self.rgb;
        [r, g, b, alpha]
    }
}

mod sparse;
mod channels;
mod multiply;
mod runs;
mod ramp;
pub(super) use ramp::Ramp;
mod batch;
pub(in crate::tiles) use batch::Body;
pub use batch::ColdBatch;
mod palette;
mod duo;
mod grid;
mod live;
use sparse::Sparse;
use palette::Palette;

mod ranges;
mod handle;
pub(in crate::tiles) use handle::Handle;
mod strips;
mod coat;
enum Samples {
    Coat(coat::Coat),
    Strips(strips::Strips),
    // Fits alongside the other sample formats. Never allocate a second
    // descriptor after the last available range payload was reserved.
    Ranges(ranges::Ranges),
    Multiply(multiply::WeightTable),
    // Two pointers and a four-byte origin. Keep the origin separate so
    // the enum tag fits beside it, as for the Pair representation.
    First(multiply::First, [u16; 2]),
    Ramps(Box<runs::Ramps>),
    Sparse(sparse::Record),
    Palette(Box<Palette>),
    Pair(duo::Order, [u16; 2], RawPage<[u16; 2]>),
    Rgba8(RawPage<[u8; 4]>),
    Alpha(Tint, RawPage<u16>),
    Alpha8(Tint, RawPage<u8>),
    // Never infer alpha from depth or opacity metadata. Even a transparent
    // hidden channel and a non-8-bit fixed alpha must round-trip exactly.
    Rgb8(u16, Box<[[u8; 3]]>),
    Rgb16(u16, Box<[[u16; 3]]>),
    SharedBytes(u16, Box<channels::Channels>),
}

// Compression is optional. If an allocation cannot be reserved the
// caller keeps the original page, or transfers its checked decode buffer.
fn packed_words<S, T>(src: &[S], map: impl FnMut(&S) -> T) -> Option<Box<[T]>> {
    let mut words = Vec::new();
    words.try_reserve_exact(src.len()).ok()?;
    words.extend(src.iter().map(map));
    Some(words.into_boxed_slice())
}

// A large cold read can hand these planes to another thread for release.
// Fill the anonymous allocation directly. Ordinary packing keeps its
// single pass into an uninitialized Vec, including for small histories.
fn packed_plane<S, T: bytemuck::Pod>(
    src: &[S], transient: bool, mut map: impl FnMut(&S) -> T,
) -> Option<RawPage<T>> {
    if !transient { return packed_words(src, map).map(Into::into); }
    let mut words = RawPage::<T>::zeroed(true)?;
    for (dst, pixel) in words.iter_mut().zip(src) { *dst = map(pixel); }
    Some(words)
}

impl Samples {
    fn encode(src: &[Color], transient: bool) -> Option<Self> {
        if let Some(tint) = Tint::detect(src) {
            if src.iter().all(|p| p[3] as u8 == (p[3] >> 8) as u8) {
                return Some(Self::Alpha8(tint, packed_plane(src, transient, |p| p[3] as u8)?));
            }
            if let Some(page) = Sparse::pack(src, PIXELS*2, false) { return Some(Self::Sparse(page)); }
            return Some(Self::Alpha(tint, packed_plane(src, transient, |p| p[3])?));
        }
        let alpha = src[0][3];
        if src.iter().all(|p| p[3] == alpha) {
            if src.iter().all(|p| p[..3].iter().all(|&v| v as u8 == (v >> 8) as u8)) {
                if alpha == 0 && let Some(page) = Sparse::pack(src, PIXELS*3, true) { return Some(Self::Sparse(page)); }
                if let Some(page) = Palette::pack::<true>(src) { return Some(Self::Palette(page)); }
                return Some(Self::Rgb8(alpha, packed_words(src, |p| [p[0] as u8, p[1] as u8, p[2] as u8])?));
            }
            if alpha == 0 && let Some(page) = Sparse::pack(src, PIXELS*6, false) { return Some(Self::Sparse(page)); }
            if let Some(page) = Palette::pack::<true>(src) { return Some(Self::Palette(page)); }
            if let Some(pair) = duo::Order::pack(src, transient) { return Some(pair); }
            if let Some(shared) = channels::Channels::pack(src) {
                return Some(Self::SharedBytes(alpha, shared));
            }
            return Some(Self::Rgb16(alpha, packed_words(src, |p| [p[0], p[1], p[2]])?));
        }
        if src.iter().all(|&p| p.into_iter().all(|v| v as u8 == (v >> 8) as u8)) {
            if let Some(page) = Sparse::pack(src, PIXELS*4, true) { return Some(Self::Sparse(page)); }
            if let Some(page) = Palette::pack::<false>(src) { return Some(Self::Palette(page)); }
            return Some(Self::Rgba8(packed_plane(src, transient, |p| p.map(|v| v as u8))?));
        }
        let glaze = duo::Order::identify(src);
        let bound = if glaze.is_some() { PIXELS * 4 } else { BYTES };
        Sparse::pack(src, bound, false).map(Self::Sparse)
            .or_else(|| Palette::pack::<false>(src).map(Self::Palette))
            .or_else(|| {
                if let Some((order, fixed)) = glaze {
                    let lane = order.channel()?;
                    let pairs = packed_plane(src, transient, |p| [p[lane], p[3]])?;
                    return Some(Self::Pair(order, fixed, pairs));
                }
                duo::Order::pack(src, transient)
            })
    }

    fn bytes(&self) -> usize {
        match self {
            Self::Coat(v) => v.bytes(),
            Self::Strips(v) => v.bytes(),
            Self::Ranges(v) => v.payload(),
            Self::Multiply(v) => v.bytes(),
            Self::First(v, _) => v.bytes(),
            Self::Ramps(v) => v.bytes(),
            Self::Sparse(v) => v.bytes(),
            Self::Palette(v) => v.bytes(),
            Self::Rgba8(v) => std::mem::size_of_val(&**v) + v.metadata_bytes(),
            Self::Alpha(_, v) => std::mem::size_of_val(&**v) + v.metadata_bytes(),
            Self::Alpha8(_, v) => v.len() + v.metadata_bytes(),
            Self::Rgb8(_, v) => std::mem::size_of_val(&**v),
            Self::Pair(_, _, v) => std::mem::size_of_val(&**v) + v.metadata_bytes(),
            Self::SharedBytes(_, v) => v.bytes(),
            Self::Rgb16(_, v) => std::mem::size_of_val(&**v),
        }
    }

    #[inline]
    fn fill(&self, at: usize, out: &mut [Color]) {
        let range = at..at + out.len();
        match self {
            Self::Coat(v) => v.fill(at, out),
            Self::Strips(v) => v.fill(at, out),
            Self::Ranges(v) => v.fill(at, out),
            Self::Multiply(v) => v.fill(at, out),
            Self::First(v, origin) => v.fill(*origin, at, out),
            Self::Ramps(v) => v.fill(at, out),
            Self::Sparse(v) => v.fill(at, out),
            Self::Palette(v) => v.fill(at, out),
            Self::Pair(order, fixed, src) => order.fill(*fixed, &src[range], out),
            Self::Rgba8(src) => {
                for (p, q) in out.iter_mut().zip(&src[range]) {
                    *p = q.map(|v| u16::from(v) * 257);
                }
            }
            Self::Alpha(tint, src) => {
                for (p, &a) in out.iter_mut().zip(&src[range]) {
                    *p = tint.pixel(a);
                }
            }
            Self::Alpha8(tint, src) => {
                for (p, &a) in out.iter_mut().zip(&src[range]) {
                    *p = tint.pixel(u16::from(a) * 257);
                }
            }
            Self::Rgb8(a, src) => {
                for (p, &[r,g,b]) in out.iter_mut().zip(&src[range]) {
                    *p = [u16::from(r)*257, u16::from(g)*257, u16::from(b)*257, *a];
                }
            }
            Self::SharedBytes(_, v) => v.fill(at, out),
            Self::Rgb16(a, src) => {
                for (p, &[r, g, b]) in out.iter_mut().zip(&src[range]) {
                    *p = [r, g, b, *a];
                }
            }
        }
    }

    fn expand(&self, range: std::ops::Range<usize>) -> Vec<Color> {
        let mut pixels = vec![CLEAR; range.len()];
        self.fill(range.start, &mut pixels);
        pixels
    }
}

pub(in crate::tiles) struct Dense {
    // Never take a read lock for a hot page. On promotion the full view is
    // visible before the write lock drops the encoded buffer.
    encoded: RwLock<Option<Samples>>,
    pub(super) full: OnceLock<RawPage>,
    pub(super) source: Option<std::sync::Weak<Tile>>,
    // Writable A16 pages recompute this value on demand after each edit.
    pub(super) opaque: Option<bool>,
}

impl Dense {
    fn encoded_page(src: &[Color], samples: Samples) -> Option<Handle> {
        Handle::new(Self {
            encoded: RwLock::new(Some(samples)),
            full: OnceLock::new(),
            source: None,
            opaque: Some(src.iter().all(|p| p[3] == u16::MAX)),
        })
    }

    pub(super) fn bytes(&self) -> usize { self.allocation(true) }

    fn allocation(&self, include_mapping: bool) -> usize {
        let guard = self.encoded.read().unwrap_or_else(|e| e.into_inner());
        size_of::<Self>() + match &*guard {
            Some(Samples::Rgba8(v)) if !include_mapping => std::mem::size_of_val(&**v),
            Some(Samples::Alpha8(_, v)) if !include_mapping => v.len(),
            Some(Samples::Alpha(_, v)) if !include_mapping => std::mem::size_of_val(&**v),
            Some(Samples::Pair(_, _, v)) if !include_mapping => std::mem::size_of_val(&**v),
            // This representation is optional even when a matching
            // archive is opened. Reserve a full page for a later read.
            Some(Samples::Coat(v)) if !include_mapping => BYTES.max(v.bytes()),
            Some(Samples::Ranges(_) | Samples::Strips(_)) if !include_mapping => BYTES,
            Some(samples) => samples.bytes(),
            None if !include_mapping => BYTES,
            None => BYTES + self.full.get().map_or(0, RawPage::metadata_bytes),
        }
    }

    pub(super) fn read(&self, range: std::ops::Range<usize>) -> Cow<'_, [Color]> {
        if let Some(buf) = self.full.get() {
            return Cow::Borrowed(&buf[range]);
        }
        let guard = self.encoded.read().unwrap_or_else(|e| e.into_inner());
        match &*guard {
            Some(samples) => Cow::Owned(samples.expand(range)),
            None => Cow::Borrowed(&self.full.get().unwrap()[range]),
        }
    }

    #[inline]
    pub(super) fn copy(&self, start: usize, dst: &mut [Color]) {
        if let Some(buf) = self.full.get() {
            dst.copy_from_slice(&buf[start..start + dst.len()]);
            return;
        }
        let guard = self.encoded.read().unwrap_or_else(|e| e.into_inner());
        match &*guard {
            Some(samples) => samples.fill(start, dst),
            None => dst.copy_from_slice(&self.full.get().unwrap()[start..start + dst.len()]),
        }
    }

    // One shared read per region. Never keep this guard while resolving
    // another page: a second mask may alias this one during promotion.
    fn copy_alpha(&self, start: usize, dst: &mut [u16]) {
        let guard = self.encoded.read().unwrap_or_else(|e| e.into_inner());
        let range = start..start + dst.len();
        match &*guard {
            Some(Samples::Coat(v)) => v.alpha(start, dst),
            Some(Samples::Strips(v)) => {
                for (i, a) in dst.iter_mut().enumerate() { *a = v.pixel(start + i)[3]; }
            }
            Some(Samples::Ranges(v)) => v.alpha(start, dst),
            Some(Samples::Multiply(v)) => v.alpha(start, dst),
            Some(Samples::First(v, origin)) => v.alpha(*origin, start, dst),
            Some(Samples::Ramps(v)) => v.alpha(start,dst),
            Some(Samples::Sparse(v)) => v.alpha(start,dst),
            Some(Samples::Palette(v)) => v.alpha(start,dst),
            Some(Samples::Pair(order, fixed, src)) => order.alpha(*fixed, &src[range], dst),
            Some(Samples::Alpha(_, src)) => dst.copy_from_slice(&src[range]),
            Some(Samples::Alpha8(_, src)) => {
                for (v, &a) in dst.iter_mut().zip(&src[range]) {
                    *v = u16::from(a) * 257;
                }
            }
            Some(Samples::Rgb8(a, _) | Samples::Rgb16(a, _) | Samples::SharedBytes(a, _)) => dst.fill(*a),
            Some(Samples::Rgba8(src)) => {
                for (a, p) in dst.iter_mut().zip(&src[range]) {
                    *a = u16::from(p[3]) * 257;
                }
            }
            None => {
                for (a, p) in dst.iter_mut().zip(&self.full.get().unwrap()[range]) {
                    *a = p[3];
                }
            }
        }
    }

    pub(super) fn promote(&self) -> &[Color] {
        if let Some(pixels) = self.full.get() {
            return pixels;
        }
        if self.absorb_multiply() { return self.full.get().unwrap(); }
        let mut guard = self.encoded.write().unwrap_or_else(|e| e.into_inner());
        let out = self.full.get_or_init(|| {
            guard.as_ref().unwrap().expand(0..PIXELS).into_boxed_slice().into()
        });
        *guard = None;
        out
    }
}

impl Tile {
    /// Pack only when the complete channel values prove an exact encoding.
    /// Prefer addressable repeated rows for flat areas, use sample packing
    /// for dense photos and masks. This never changes the on-disk format.
    pub fn compact_for_memory(&self) -> Option<Self> {
        // A read-only contiguous legacy view can have promoted an exact
        // cold page. It can be packed again when no other owner remains.
        Self::compact_samples(self.contiguous_pixels()?, true)
    }

    /// Try to store a verified, decoded tile without taking ownership of
    /// its reusable input buffer. A raw tile can instead take that buffer.
    pub fn compact_samples(src: &[Color], dense: bool) -> Option<Self> {
        Self::pack_samples(src, dense, false, None)
    }

    /// Charge one mapping handle to the existing per-page descriptor
    /// allowance, independently of the heap used by the last reader.
    /// A subsequent freeze must fit the same limit after a mapped thaw.
    /// Actual live memory estimates still include the mapping handle.
    pub fn restore_payload_bytes(&self) -> usize {
        match self.storage() {
            None => self.loaded().unwrap().restore_bytes(),
            Some(Storage::Dense(page)) => page.allocation(false),
            _ => self.buffer_bytes(),
        }
    }

    /// Use the usual lossless encodings, but let large history reads
    /// release byte, A16 and two-channel planes independently of the worker heap.
    pub fn compact_mapped_samples(src: &[Color]) -> Option<Self> {
        Self::pack_samples(src, true, true, None)
    }

    /// Exhaust the cheaper formats first. Range encoding reduces the
    /// resident footprint at a measurable cost on later point reads.
    /// The caller opts into this last step only under memory pressure.
    pub fn compact_transient_samples(src: &[Color]) -> Option<Self> {
        if let Some(page) = Self::compact_mapped_samples(src) { return Some(page); }
        let encoded = Samples::Ranges(ranges::Ranges::pack(src)?);
        Some(Self::new(Storage::Dense(Dense::encoded_page(src, encoded)?)))
    }

    fn pack_samples(src: &[Color], dense: bool, transient: bool, batch: Option<&mut ColdBatch>) -> Option<Self> {
        if src.len() != PIXELS { return None; }
        if let Some(plan) = plan::Plan::inspect(src) {
            if dense && plan.unique().len() == 1 && Rows::constant(&src[..SIDE]) {
                if let Some(batch) = batch { return Some(batch.solid(src[0])); }
                return Some(Self::new(Storage::Solid(Box::new(Solid::new(src[0])))));
            }
            if dense && let Some(lines) = runs::Ramps::encode(plan.index, plan.unique()) {
                let opaque = plan.unique().all(|row| row.iter().all(|p| p[3] == u16::MAX));
                if lines.is_inline() {
                    if let Some(batch) = batch { return Some(batch.ramp(lines, opaque)); }
                    return Some(Self::new(Storage::Ramp(Box::new(Ramp::new(lines, opaque)))));
                }
                let page = Dense {
                    encoded: RwLock::new(Some(Samples::Ramps(Box::new(lines)))),
                    full: OnceLock::new(),
                    source: None,
                    opaque: Some(opaque),
                };
                return Some(Self::new(Storage::Dense(Handle::new(page)?)));
            }
            if let Some(rows) = plan.materialize() {
                return Some(Self::new(Storage::Rows(rows)));
            }
        }
        if !dense { return None; }
        let samples = Samples::encode(src, transient)?;
        Some(Self::new(Storage::Dense(Dense::encoded_page(src, samples)?)))
    }

    /// Borrow an addressable strip or unpack just this strip into caller
    /// memory. Reuses a single row buffer for thumbnail and spool passes.
    #[inline]
    pub fn scan<'a>(&'a self, start: usize, scratch: &'a mut [Color]) -> &'a [Color] {
        if let Some(p) = self.loaded() {
            if let Some(full) = p.full() { return &full[start..start + scratch.len()]; }
            p.copy(start, scratch);
            scratch
        } else if let Some(Storage::Solid(p)) = self.storage() {
            assert!(start <= PIXELS && scratch.len() <= PIXELS - start);
            scratch.fill(p.value);
            scratch
        } else if let Some(Storage::Ramp(p)) = self.storage() {
            assert!(start <= PIXELS && scratch.len() <= PIXELS - start);
            if let Some(full) = p.full.get() { return &full[start..start + scratch.len()]; }
            p.lines.fill(start, scratch);
            scratch
        } else if let Some(Storage::Dense(page)) = self.storage() {
            if let Some(pixels) = page.full.get() {
                return &pixels[start..start + scratch.len()];
            }
            page.copy(start, scratch);
            scratch
        } else {
            self.span(start, scratch.len())
        }
    }

    /// Read the selected local columns of a single row. The returned
    /// accessor is indexed by position in `columns`, including repeated
    /// and out-of-order samples. No lock is held across another tile.
    #[inline]
    pub fn sample_row<'a>(
        &'a self, y: usize, mut columns: &'a [u8], scratch: &'a mut [Color; SIDE],
    ) -> impl Fn(usize) -> Color + 'a {
        assert!(y < SIDE);
        let at = y * SIDE;
        let values = if columns.len() <= SIDE / 4 && let Some(p) = self.loaded() {
            p.sample_row(y, columns, scratch);
            &scratch[..]
        } else if let Some(Storage::Solid(p)) = self.storage() {
            p.samples(&mut columns, scratch)
        } else if columns.len() <= SIDE / 4
            && let Some(Storage::Ramp(p)) = self.storage() && p.full.get().is_none()
        {
            p.lines.sample_row(y, columns, scratch);
            &scratch[..]
        } else if columns.len() <= SIDE / 4
            && let Some(Storage::Dense(page)) = self.storage()
            && page.full.get().is_none()
        {
            let guard = page.encoded.read().unwrap_or_else(|e| e.into_inner());
            match &*guard {
                Some(Samples::Pair(order, fixed, src)) => {
                    for &col in columns {
                        let x = usize::from(col);
                        scratch[x] = order.pixel(*fixed, src[at + x]);
                    }
                    &scratch[..]
                }
                Some(Samples::Palette(v)) => {
                    for &col in columns {
                        let x = usize::from(col);
                        scratch[x] = v.pixel(at + x);
                    }
                    &scratch[..]
                }
                Some(Samples::Coat(v)) => {
                    for &col in columns {
                        let x = usize::from(col);
                        scratch[x] = v.pixel(at + x);
                    }
                    &scratch[..]
                }
                Some(Samples::Strips(v)) => {
                    for &col in columns {
                        let x = usize::from(col);
                        scratch[x] = v.pixel(at + x);
                    }
                    &scratch[..]
                }
                Some(Samples::Ranges(v)) => {
                    for &col in columns {
                        let x = usize::from(col);
                        scratch[x] = v.pixel(at + x);
                    }
                    &scratch[..]
                }
                Some(Samples::Multiply(v)) => {
                    for &col in columns {
                        let x = usize::from(col);
                        scratch[x] = v.pixel(at + x);
                    }
                    &scratch[..]
                }
                Some(Samples::First(v, origin)) => {
                    for &col in columns {
                        let x = usize::from(col);
                        scratch[x] = v.pixel(*origin, at + x);
                    }
                    &scratch[..]
                }
                Some(Samples::Ramps(v)) => {
                    v.sample_row(y, columns, scratch);
                    &scratch[..]
                }
                Some(Samples::Sparse(v)) => {
                    for &col in columns {
                        let x = usize::from(col);
                        scratch[x] = v.pixel(y,x);
                    }
                    &scratch[..]
                }
                Some(Samples::Alpha(tint, src)) => {
                    for &col in columns {
                        let i = usize::from(col);
                        scratch[i] = tint.pixel(src[at + i]);
                    }
                    &scratch[..]
                }
                Some(Samples::Alpha8(tint, src)) => {
                    for &col in columns {
                        let i = usize::from(col);
                        scratch[i] = tint.pixel(u16::from(src[at + i]) * 257);
                    }
                    &scratch[..]
                }
                Some(Samples::Rgb8(a, src)) => {
                    for &col in columns {
                        let i = usize::from(col);
                        let [r, g, b] = src[at + i];
                        scratch[i] = [u16::from(r)*257, u16::from(g)*257, u16::from(b)*257, *a];
                    }
                    &scratch[..]
                }
                Some(Samples::SharedBytes(_, data)) => {
                    for &col in columns {
                        let i = usize::from(col);
                        scratch[i] = data.pixel(at + i);
                    }
                    &scratch[..]
                }
                Some(Samples::Rgb16(a, src)) => {
                    for &col in columns {
                        let i = usize::from(col);
                        let [r, g, b] = src[at + i];
                        scratch[i] = [r, g, b, *a];
                    }
                    &scratch[..]
                }
                Some(Samples::Rgba8(src)) => {
                    for &col in columns {
                        let i = usize::from(col);
                        scratch[i] = src[at + i].map(|v| u16::from(v) * 257);
                    }
                    &scratch[..]
                }
                None => &page.full.get().unwrap()[at..at + SIDE],
            }
        } else {
            self.scan(at, scratch)
        };
        move |k| values[usize::from(columns[k])]
    }

    /// Read a single row of alpha without materializing the RGB channels
    /// of a cold mask. The requested span must stay within one row.
    #[inline]
    pub fn copy_alpha_span(&self, start: usize, dst: &mut [u16]) {
        assert!(start < PIXELS && dst.len() <= SIDE - start % SIDE);
        if let Some(p) = self.loaded() {
            p.alpha(start, dst);
        } else if let Some(Storage::Solid(p)) = self.storage() {
            dst.fill(p.value[3]);
        } else if let Some(Storage::Ramp(p)) = self.storage() && p.full.get().is_none() {
            p.lines.alpha(start, dst);
        } else if let Some(Storage::Dense(page)) = self.storage() && page.full.get().is_none() {
            page.copy_alpha(start, dst);
        } else {
            let src = self.span(start, dst.len());
            for (v, p) in dst.iter_mut().zip(src) { *v = p[3]; }
        }
    }

    /// Mask consumers can reuse the same alpha plane across all siblings.
    /// Point samples and addressable pages never need a scratch allocation.
    #[inline]
    pub(crate) fn alpha_reader<'a>(
        &'a self, start: usize, count: usize, scratch: &'a mut Vec<u16>,
    ) -> impl Fn(usize) -> u16 + 'a {
        let values = if count > 1 && let Some(p) = self.loaded() {
            scratch.resize(count, 0);
            p.alpha(start, scratch);
            Some(&scratch[..])
        } else if count > 1 && let Some(Storage::Ramp(p)) = self.storage()
            && p.full.get().is_none()
        {
            scratch.resize(count, 0);
            p.lines.alpha(start, scratch);
            Some(&scratch[..])
        } else if count > 1 && let Some(Storage::Dense(page)) = self.storage()
            && page.full.get().is_none()
        {
            scratch.resize(count, 0);
            page.copy_alpha(start, scratch);
            Some(&scratch[..])
        } else {
            None
        };
        move |i| match values {
            Some(row) => row[i],
            None => self.pixel(start + i)[3],
        }
    }

    /// A tight rectangular upload. Borrow a contiguous region when
    /// possible. Otherwise reuse a single buffer across the entire batch.
    pub fn rectangle<'a>(&'a self, columns: std::ops::Range<u32>, rows: std::ops::Range<u32>,
                         scratch: &'a mut Vec<Color>) -> &'a [Color] {
        assert!(columns.end <= EDGE && rows.end <= EDGE);
        if columns.is_empty() || rows.is_empty() { return &[]; }
        let first = (rows.start * EDGE + columns.start) as usize;
        let width = columns.len();
        let n = width * rows.len();
        if let Some(p) = self.loaded() {
            if (width == SIDE || rows.len() == 1) && let Some(full) = p.full() {
                return &full[first..first + n];
            }
            scratch.resize(n, CLEAR);
            for (i, line) in scratch.chunks_exact_mut(width).enumerate() {
                p.copy(first + i * SIDE, line);
            }
            return scratch;
        }
        if let Some(Storage::Solid(p)) = self.storage() {
            scratch.clear();
            scratch.resize(n, p.value);
            return scratch;
        }
        if width == SIDE || rows.len() == 1 {
            if let Some(buf) = self.contiguous_pixels() { return &buf[first..first + n]; }
            if let Some(Storage::Ramp(p)) = self.storage() {
                scratch.resize(n, CLEAR);
                p.lines.fill(first, scratch);
                return scratch;
            }
            if let Some(Storage::Dense(page)) = self.storage() {
                scratch.resize(n, CLEAR);
                page.copy(first, scratch);
                return scratch;
            }
            if rows.len() == 1 { return self.span(first, n); }
        }
        scratch.resize(n, CLEAR);
        for (line, y) in scratch.chunks_exact_mut(width).zip(rows) {
            let at = (y * EDGE + columns.start) as usize;
            if let Some(Storage::Dense(page)) = self.storage() { page.copy(at, line); }
            else if let Some(Storage::Ramp(p)) = self.storage() { p.copy(at, line); }
            else { line.copy_from_slice(self.span(at, width)); }
        }
        scratch
    }

    pub fn copy_pixels(&self, target: &mut [Color]) {
        assert_eq!(target.len(), PIXELS);
        let Some(storage) = self.storage() else { return self.loaded().unwrap().copy(0, target); };
        match storage {
            Storage::Raw(pixels) => target.copy_from_slice(pixels),
            Storage::Solid(p) => target.fill(p.value),
            Storage::Ramp(p) => p.copy(0, target),
            Storage::Rows(rows) => {
                for (y, line) in target.chunks_exact_mut(SIDE).enumerate() {
                    line.copy_from_slice(rows.row(y));
                }
            }
            Storage::Dense(page) => page.copy(0, target),
        }
    }

    pub fn same_row(&self, other: &Self, y: usize) -> bool {
        if matches!(self.storage(), Some(Storage::Raw(_) | Storage::Rows(_)))
            && matches!(other.storage(), Some(Storage::Raw(_) | Storage::Rows(_)))
        {
            return self.row(y) == other.row(y);
        }
        let (mut a, mut b) = ([CLEAR; SIDE], [CLEAR; SIDE]);
        let at = y * SIDE;
        self.scan(at, &mut a) == other.scan(at, &mut b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(i: usize, kind: u8) -> Color {
        let v = i as u16;
        let x = v.wrapping_mul(2717);
        match kind {
            0 => [v, x, v >> 6, x >> 8].map(|c| (c as u8 as u16) * 257),
            1 => [5413, 111, 21025, x],
            2 => [v, x, x.rotate_left(4), 65535],
            3 => [v, x, x.rotate_left(4), 61337],
            5 | 6 | 7 => {
                // Vary all 128 rows. A four-bit shift repeats after 32
                // rows and legitimately chooses the shorter row directory.
                let [r,g,b] = [v,x,x>>8].map(|c| (c as u8 as u16)*257);
                [r,g,b,match kind {5=>65535,6=>3987,_=>0}]
            }
            _ => [v, x, x.rotate_left(4), x.wrapping_add(19)],
        }
    }

    #[test]
    fn cold_decoding_is_exact_and_never_promotes_during_bulk_reads() {
        for (kind, bytes) in [(0, 4), (1, 2), (2, 6), (3, 6), (4, 8), (5, 3), (6, 3), (7, 3)] {
            let values: Vec<_> = (0..PIXELS).map(|i| fixture(i, kind)).collect();
            let original = Tile::from_pixels(values.clone()).unwrap();
            let candidate = original.compact_for_memory();
            if kind == 4 {
                assert!(candidate.is_none());
                continue;
            }
            let mut page = candidate.unwrap();
            let stored = page.buffer_bytes();
            assert!(stored >= bytes * PIXELS && stored <= bytes * PIXELS + 256, "kind {kind}, stored {stored}");
            assert_eq!(page.is_opaque(), matches!(kind, 2 | 5));
            let mut alpha = [0; SIDE];
            page.copy_alpha_span(11 * SIDE, &mut alpha);
            assert!(alpha.iter().zip(&values[11 * SIDE..]).all(|(&a,p)|a == p[3]));
            assert!(!page.is_empty() && page.same_pixels(&original));
            assert!(page.matches_pixels(&values));
            assert_eq!(&*page.read_pixels(), &values);
            assert_eq!(&*page.read_rows(70..73), &values[70 * SIDE..73 * SIDE]);
            let mut buf = vec![CLEAR; PIXELS];
            page.copy_pixels(&mut buf);
            assert_eq!(buf, values);
            for (i, &expected) in values.iter().enumerate() {
                assert_eq!(page.pixel(i), expected);
            }
            assert_eq!(page.buffer_bytes(), stored);
            assert!(page.contiguous_pixels().is_none());
            let mut cloned = page.clone();
            cloned.writable()[75] = CLEAR;
            assert!(!cloned.same_pixels(&page));
            assert_eq!(page.buffer_bytes(), stored);
            page.writable()[44] = CLEAR;
            assert_eq!(page.buffer_bytes(), BYTES);
            assert!(!page.is_opaque());
            assert_eq!(page.pixel(75), values[75]);
        }
    }

    #[test]
    fn sampled_rows_match_promoted_pixels_without_pin_or_alias() {
        let mut scratch = [CLEAR; SIDE];
        for kind in 0..=7 {
            let values: Vec<_> = (0..PIXELS).map(|i| fixture(i, kind)).collect();
            let original = Tile::from_pixels(values.clone()).unwrap();
            let tile = original.compact_for_memory().unwrap_or(original);
            for y in [0, 17, SIDE - 1] {
                let bytes = tile.buffer_bytes();
                for n in [0, 1, 7, 32, 33, SIDE] {
                    let xs: Vec<_> = (0..n).map(|i| (127 - i * 22 % SIDE) as u8).collect();
                    let sampled = tile.sample_row(y, &xs, &mut scratch);
                    for (index, &col) in xs.iter().enumerate() {
                        assert_eq!(sampled(index), values[y * SIDE + usize::from(col)]);
                    }
                }
                assert_eq!(tile.buffer_bytes(), bytes);
            }
            let _ = tile.pixels();
            let sampled = tile.sample_row(70, &[7, 0, 7], &mut scratch);
            assert_eq!(sampled(0), values[70 * SIDE + 7]);
            assert_eq!(sampled(0), sampled(2));
        }
    }

    #[test]
    fn rectangular_uploads_use_tight_rows_and_do_not_promote_any_encoding() {
        let mut staging = Vec::new();
        for kind in 0..8 {
            let src: Vec<_> = (0..PIXELS).map(|i| fixture(if kind == 4 { i % (3 * SIDE) } else { i }, kind)).collect();
            let raw = Tile::from_pixels(src.clone()).unwrap();
            let tile = raw.compact_for_memory().unwrap_or(raw);
            let before = tile.buffer_bytes();
            for (x, y) in [(0..128u32, 0..128u32), (5..123, 6..12), (0..128, 19..28),
                           (127..128, 127..128), (1..2, 0..128), (2..2, 2..3)] {
                let expected: Vec<_> = y.clone().flat_map(|row| x.clone().map(move |col|
                    (row * EDGE + col) as usize)).map(|i| src[i]).collect();
                assert_eq!(tile.rectangle(x, y, &mut staging), expected);
                assert_eq!(tile.buffer_bytes(), before);
            }
        }
    }

    #[test]
    fn sparse_row_probes_only_reject_provably_incompressible_pages() {
        let mut samples = vec![CLEAR; PIXELS];
        assert!(Tile::compact_samples(&samples[1..], true).is_none());
        // All probe positions collide, with 64 genuinely different rows.
        for y in 0..SIDE {
            samples[y * SIDE + 37] = [(y % (SIDE / 2)) as u16, 513, 813, 0];
        }
        let page = Tile::compact_samples(&samples, false).unwrap();
        assert_eq!(page.read_pixels().as_ref(), samples);
        samples[37] = [91, 513, 813, 0];
        assert!(Tile::compact_samples(&samples, false).is_none());
        // A large number of distinct probe values cannot hide a duplicate.
        for y in 0..SIDE {
            samples[y * SIDE] = [y as u16, 401, 173, 0];
        }
        assert!(Tile::compact_samples(&samples, false).is_none());
    }

    #[test]
    fn concurrent_legacy_borrow_releases_the_old_buffer_only_once() {
        let values: Vec<_> = (0..PIXELS).map(|i| fixture(i, 0)).collect();
        let mut tile = Tile::from_pixels(values.clone()).unwrap().compact_for_memory().unwrap();
        std::thread::scope(|scope| {
            for k in 0..6 {
                let view = &tile;
                let raw = &values;
                scope.spawn(move || {
                    for i in 0..SIDE {
                        let y = (i + 73 * k) % SIDE;
                        let line = &raw[y * SIDE..(y + 1) * SIDE];
                        if k == 0 || k == 2 {
                            assert_eq!(view.row(y), line);
                        } else {
                            let mut scratch = [CLEAR; SIDE];
                            assert_eq!(view.scan(y * SIDE, &mut scratch), line);
                            assert_eq!(view.pixel(y * SIDE), line[0]);
                            assert_eq!(&*view.read_rows(y..y + 1), line);
                        }
                    }
                });
            }
        });
        assert_eq!(tile.pixels(), values);
        assert!(tile.buffer_bytes() < BYTES + 256);
        tile.writable()[7] = CLEAR;
        assert_eq!(tile.buffer_bytes(), BYTES);
        assert_eq!(tile.pixel(7), CLEAR);
    }
}

#[cfg(test)]
#[test]
fn tint_edges_keep_hidden_words_and_admit_only_exact_alpha_bytes() {
    for byte_alpha in [true, false] {
        for hidden in [true, false] {
            let mut data = Vec::with_capacity(PIXELS);
            for i in 0..PIXELS {
                let a = if i % 15 == 0 { 0 } else if byte_alpha {
                    ((i.wrapping_mul(313) >> 6) as u8 as u16) * 257
                } else {
                    (i * 73) as u16
                };
                data.push(if !hidden && a == 0 { CLEAR } else { [711, 14, 29911, a] });
            }
            let tile = Tile::compact_samples(&data, true).unwrap();
            let unit = if byte_alpha { 1 } else { 2 };
            assert!(tile.buffer_bytes() <= unit * PIXELS + 256);
            let mut alpha = Vec::new();
            let read = tile.alpha_reader(13, 468, &mut alpha);
            for i in 0..468 {
                assert_eq!(data[13 + i][3], read(i));
            }
            for row in [0, 17, SIDE - 1] {
                let mut scratch = [CLEAR; SIDE];
                let cols = [0, 60, 100, 127, 0];
                let sample = tile.sample_row(row, &cols, &mut scratch);
                for (j, col) in cols.iter().enumerate() {
                    assert_eq!(sample(j), data[row * SIDE + *col as usize]);
                }
            }
            assert!(tile.matches_pixels(&data));
            assert!(tile.contiguous_pixels().is_none());
            data[0] = [7, 0, 997, 0];
            // A different hidden colour still rules out single-pigment
            // storage. The multi-colour encoding must preserve the RGB.
            assert!(Tint::detect(&data).is_none());
            let mixed = Tile::compact_samples(&data, true).unwrap();
            assert!(mixed.matches_pixels(&data));
            assert_eq!(mixed.pixel(0), [7, 0, 997, 0]);
            assert!(mixed.buffer_bytes() <= (unit * PIXELS + PIXELS / 2) + 512);
            for (i, p) in data.iter_mut().take(17).enumerate() {
                *p = [i as u16 + 1, 0, 997, 0];
            }
            assert!(Tile::compact_samples(&data, true).is_none());
        }
    }
}

#[cfg(test)]
mod footprint;
