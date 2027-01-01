//! Exact RGBA16 for large history reads. Each group of 16 neighbours
//! stores four independent ranges. Uniform lanes store one word, noisy
//! lanes keep their literal values. A point read never depends on a
//! previous row, another document, or an on-disk scratch file.
use super::*;
use memmap2::MmapMut;

const N: usize = 16;
const GROUPS: usize = PIXELS / N;
const INDEX: usize = GROUPS * 2;
// Include the offset table. Reject marginal savings before reserving a
// destination. This threshold only selects a representation.
const MAX_WORDS: usize = BYTES / 2 * 7 / 8;

pub(super) struct Ranges(Backing);

enum Backing {
    Mapped(MmapMut),
    Heap(Box<[u16]>),
}

// Each nibble is the number of words after the first: 0, 4, 8, 12
// or 15 (sixteen literal values). A random read can find all four
// starting positions without walking three variable-length slices.
#[inline]
fn layout(tags: u16) -> [(usize, usize); 4] {
    let t = usize::from(tags);
    let (r, g, b) = (t & 15, (t >> 4) & 15, (t >> 8) & 15);
    [(0, r), (1 + r, g), (2 + r + g, b), (3 + r + g + b, t >> 12)]
}

#[inline]
fn span(s: &[Color; N]) -> (Color, u16, usize) {
    // Two pixels per reduction chain. Both sides of the cast are u16
    // arrays with identical alignment; the compiler can use 128-bit lanes.
    let pairs: &[[u16; 8]; 8] = bytemuck::cast_ref(s);
    let mut lo = pairs[0];
    let mut hi = lo;
    for px in &pairs[1..] {
        for k in 0..8 {
            lo[k] = lo[k].min(px[k]);
            hi[k] = hi[k].max(px[k]);
        }
    }
    let mut base = CLEAR;
    let mut tags = 0;
    let mut words = 4;
    for i in 0..4 {
        base[i] = lo[i].min(lo[i+4]);
        let spread = hi[i].max(hi[i+4]) - base[i];
        let bits = 16 - (spread.leading_zeros() & !3);
        let extra = bits.min(15) as u16;
        tags |= extra << (4*i);
        words += usize::from(extra);
    }
    (base, tags, words)
}

// Combine four independent u16 values in each word. Subtracting the
// lane minimum never borrows from a neighbour, and adding it back never
// carries. By-value casts preserve lane order on either endian.
const ONES: u64 = 0x0001_0001_0001_0001;
const LOW: u64 = 255 * ONES;
const HIGH: u64 = 0x0f00 * ONES;

#[inline]
fn store(dst: &mut [u16], src: [u16; N], base: u16, extra: usize) {
    if extra == 15 { dst.copy_from_slice(&src); return; }
    dst[0] = base;
    if extra == 0 { return; }
    let bias = u64::from(base) * ONES;
    let words: [u64; 4] = bytemuck::cast(src);
    let [a, b, c, d] = words.map(|v| v - bias);
    let dst = dst[1..].as_chunks_mut::<4>().0;
    if extra == 4 {
        dst[0] = bytemuck::cast(a | (b << 4) | (c << 8) | (d << 12));
    } else {
        dst[0] = bytemuck::cast((a & LOW) | ((c & LOW) << 8));
        dst[1] = bytemuck::cast((b & LOW) | ((d & LOW) << 8));
        if extra == 12 {
            let top = ((a & HIGH) >> 8) | ((b & HIGH) >> 4) | (c & HIGH) | ((d & HIGH) << 4);
            dst[2] = bytemuck::cast(top);
        }
    }
}

#[inline]
fn read(src: &[u16], at: usize, extra: usize, i: usize) -> u16 {
    if extra == 15 { return src[at + i]; }
    let base = src[at];
    if extra == 0 { return base; }
    let nibble = |off: usize| (src[at + off + (i & 3)] >> (4*(i/4))) & 15;
    if extra == 4 { return base + nibble(1); }
    let byte = (src[at + 1 + (i & 7)] >> (8*(i/8))) & 255;
    if extra == 8 { base + byte } else { base + byte + (nibble(9) << 8) }
}

#[inline]
fn lane(src: &[u16], extra: usize) -> [u16; N] {
    if extra == 15 { return *src.first_chunk::<N>().unwrap(); }
    let bias = u64::from(src[0]) * ONES;
    if extra == 0 { return [src[0]; N]; }
    let chunks = src[1..].as_chunks::<4>().0;
    let a: u64 = bytemuck::cast(chunks[0]);
    let delta = if extra == 4 {
        [a, a >> 4, a >> 8, a >> 12].map(|v| v & (15 * ONES))
    } else {
        let b: u64 = bytemuck::cast(chunks[1]);
        let mut low = [a, b, a >> 8, b >> 8].map(|v| v & LOW);
        if extra == 12 {
            let top: u64 = bytemuck::cast(chunks[2]);
            let high = [top << 8, top << 4, top, top >> 4];
            for i in 0..4 { low[i] |= high[i] & HIGH; }
        }
        low
    };
    bytemuck::cast(delta.map(|v| v + bias))
}

impl Ranges {
    pub(super) fn pack(src: &[Color]) -> Option<Self> {
        Self::pack_with(src, |n| {
            if !crate::tiles::raw::mapping_space(n) {
                return Err(std::io::ErrorKind::OutOfMemory.into());
            }
            MmapMut::map_anon(n)
        })
    }

    fn pack_with(src: &[Color], map: impl FnOnce(usize) -> std::io::Result<MmapMut>) -> Option<Self> {
        if src.len() != PIXELS { return None; }
        let groups = src.as_chunks::<N>().0;
        // Reject noisy pages before initializing the full working tables.
        // Probe positions and the cutoff are independent of the full scan.
        let mut probes = [(CLEAR, 0u16, 0u16); 32];
        let mut guess = 0;
        let position = |i: usize| i * 173 % GROUPS;
        for (i, probe) in probes.iter_mut().enumerate() {
            let (base, tags, n) = span(&groups[position(i)]);
            *probe = (base, tags, n as u16);
            guess += n;
        }
        if guess * (GROUPS / 32) + INDEX > BYTES / 2 * 15 / 16 { return None; }
        // A nonzero first word is the probe's length until the size
        // pass replaces it with the final offset.
        let mut headers = [[0u16; 2]; GROUPS];
        let mut bases = [CLEAR; GROUPS];
        for (i, &(base, tags, n)) in probes.iter().enumerate() {
            bases[position(i)] = base;
            headers[position(i)] = [n, tags];
        }
        let mut total = INDEX;
        for (i, part) in groups.iter().enumerate() {
            let probe = headers[i][0];
            let n = if probe == 0 {
                let (base, code, n) = span(part);
                bases[i] = base;
                headers[i][1] = code;
                n
            } else {
                usize::from(probe)
            };
            headers[i][0] = total as u16;
            total += n;
            // The rest must contain at least one word per channel.
            if total + (GROUPS - 1 - i) * 4 > MAX_WORDS { return None; }
        }
        // A new mapping can fail at the address-space limit even when
        // an existing heap arena still has room for this precise payload.
        let mut backing = match map(total.checked_mul(size_of::<u16>())?) {
            Ok(map) => Backing::Mapped(map),
            Err(_) => {
                let mut data = Vec::new();
                if data.try_reserve_exact(total).is_err() {
                    Backing::Mapped(crate::tiles::raw::last_mapping(total * size_of::<u16>())?)
                } else {
                    data.resize(total, 0);
                    Backing::Heap(data.into_boxed_slice())
                }
            }
        };
        let words: &mut [u16] = match &mut backing {
            Backing::Mapped(map) => bytemuck::try_cast_slice_mut(&mut map[..]).ok()?,
            Backing::Heap(data) => data,
        };
        if words.len() != total { return None; }
        words[..INDEX].copy_from_slice(headers.as_flattened());
        for ((part, base), &[offset, tags]) in groups.iter().zip(&bases).zip(&headers) {
            let dst = &mut words[usize::from(offset)..];
            if tags == 0 {
                dst[..4].copy_from_slice(base);
                continue;
            }
            // Transpose once. Each packed lane now has fixed contiguous
            // input instead of 16 strided reads per variable channel.
            let mut columns = [[0; N]; 4];
            for i in 0..N {
                for c in 0..4 { columns[c][i] = part[i][c]; }
            }
            for (c, (at, extra)) in layout(tags).into_iter().enumerate() {
                store(&mut dst[at..at+extra+1], columns[c], base[c], extra);
            }
        }
        Some(Self(backing))
    }

    #[inline]
    fn words(&self) -> &[u16] {
        match &self.0 {
            Backing::Mapped(map) => bytemuck::cast_slice(&map[..]),
            Backing::Heap(data) => data,
        }
    }

    // The backing handle is already inside Samples. Only its pixels are
    // charged separately from the Dense record.
    pub(super) fn payload(&self) -> usize { std::mem::size_of_val(self.words()) }

    #[inline]
    fn group(words: &[u16], at: usize) -> (u16, &[u16]) {
        let [offset, tags] = words.as_chunks::<2>().0[at / N];
        (tags, &words[usize::from(offset)..])
    }

    #[inline]
    pub(super) fn pixel(&self, i: usize) -> Color {
        let (tags, src) = Self::group(self.words(), i);
        if tags == 0 { return *src.first_chunk::<4>().unwrap(); }
        layout(tags).map(|(at, extra)| read(src, at, extra, i % N))
    }

    pub(super) fn fill(&self, mut at: usize, mut out: &mut [Color]) {
        let words = self.words();
        while !out.is_empty() {
            let n = (N - at%N).min(out.len());
            let (tags, src) = Self::group(words, at);
            let (part, rest) = out.split_at_mut(n);
            if let Ok(full) = <&mut [Color; N]>::try_from(&mut *part) {
                let [r, g, b, a] = layout(tags).map(|(p, extra)| lane(&src[p..], extra));
                for i in 0..N { full[i] = [r[i], g[i], b[i], a[i]]; }
            } else {
                for (c, (p, extra)) in layout(tags).into_iter().enumerate() {
                    for (j, v) in part.iter_mut().enumerate() {
                        v[c] = read(src, p, extra, at%N + j);
                    }
                }
            }
            at += n;
            out = rest;
        }
    }

    pub(super) fn alpha(&self, mut at: usize, mut out: &mut [u16]) {
        let words = self.words();
        while !out.is_empty() {
            let n = (N - at%N).min(out.len());
            let (tags, src) = Self::group(words, at);
            let (p, extra) = layout(tags)[3];
            let (part, rest) = out.split_at_mut(n);
            if let Ok(full) = <&mut [u16; N]>::try_from(&mut *part) {
                *full = lane(&src[p..], extra);
            } else {
                for (j, a) in part.iter_mut().enumerate() {
                    *a = read(src, p, extra, at%N + j);
                }
            }
            at += n;
            out = rest;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_bound_and_high_bit_round_trips() {
        for span_max in [0u16,1,15,16,255,256,4095,4096,65535] {
            for start in [0, 65535 - span_max] {
                let values: [Color; N] = std::array::from_fn(|i| {
                    let v = (u32::from(span_max) * (i as u32) / 15) as u16;
                    [start + v; 4]
                });
                let (lo, tags, _) = span(&values);
                let extra = usize::from(tags & 15);
                let code = (16 - span_max.leading_zeros()).div_ceil(4) as usize;
                assert_eq!(extra + 1, if code == 4 { N } else { 1 + code * 4 });
                let mut words = [0u16; N];
                let encoded = &mut words[..extra+1];
                store(encoded, values.map(|p| p[2]), lo[2], extra);
                let all = lane(encoded, extra);
                for i in 0..N {
                    assert_eq!(all[i], values[i][0]);
                    assert_eq!(read(encoded, 0, extra, i), values[i][0]);
                }
            }
        }
    }

    #[test]
    fn every_mixed_layout_keeps_the_original_word_count_and_exact_lanes() {
        let mut src = Vec::with_capacity(PIXELS);
        let mut words = INDEX;
        for g in 0..GROUPS {
            // Enumerate all 5^4 combinations, including literal and flat groups.
            let codes = [g, g/5, g/25, g/125].map(|v| v % 5);
            let max = codes.map(|k| [0u16, 15, 255, 4095, 65535][k]);
            for code in codes { words += if code == 4 { N } else { 1 + code * 4 }; }
            for i in 0..N {
                src.push(std::array::from_fn(|c| {
                    let base = if (g+c) % 2 == 0 { 0 } else { u16::MAX - max[c] };
                    let phase = (i + g + 3*c) % N;
                    base + (u32::from(max[c]) * phase as u32 / (N-1) as u32) as u16
                }));
            }
        }
        let page = Ranges::pack(&src).unwrap();
        assert_eq!(page.payload(), words*2);
        let mut full = vec![CLEAR; PIXELS];
        page.fill(0, &mut full);
        assert_eq!(full, src);
        let mut alpha = vec![0; PIXELS];
        page.alpha(0, &mut alpha);
        for (i, &value) in src.iter().enumerate() {
            assert_eq!(page.pixel(i), value);
            assert_eq!(alpha[i], value[3]);
        }
    }

    #[test]
    fn exact_capacity_and_probe_cutoffs_are_inclusive() {
        let mut src = vec![CLEAR; PIXELS];
        for part in src.chunks_exact_mut(N) { part[0] = [65535, 65535, 4095, 255]; }
        // 16 + 16 + 13 + 9 words per group, plus the index.
        assert_eq!(Ranges::pack(&src).unwrap().words().len(), MAX_WORDS);
        src[0] = [65535, 4095, 4095, 4095];
        assert!(Ranges::pack(&src).is_none());
        src.fill(CLEAR);
        for i in 0..32 { src[(i*173 % GROUPS)*N] = [65535, 65535, 4095, 4095]; }
        assert!(Ranges::pack(&src).is_some());
        src[0][2] = 4096;
        assert!(Ranges::pack(&src).is_none());
    }

    #[test]
    fn refused_mapping_uses_the_same_compact_words_and_checks_the_exact_length() {
        let mut src = vec![CLEAR; PIXELS];
        for part in src.chunks_exact_mut(N) {
            part[0] = [65535, 65535, 4095, 255];
            part[3] = [11, 111, 1111, 0]; // Hidden RGB still participates.
        }
        let bytes = MAX_WORDS * size_of::<u16>();
        let mapped = Ranges::pack(&src).unwrap();
        assert!(matches!(&mapped.0, Backing::Mapped(_)));
        let heap = Ranges::pack_with(&src, |n| {
            assert_eq!(n, bytes);
            Err(std::io::ErrorKind::OutOfMemory.into())
        }).unwrap();
        assert!(matches!(&heap.0, Backing::Heap(_)));
        assert_eq!(heap.words(), mapped.words());
        assert_eq!(heap.payload(), bytes);
        assert_eq!(mapped.payload(), heap.payload());
        assert!(size_of::<Ranges>() <= size_of::<Samples>());
        let mut pixels = vec![CLEAR; PIXELS];
        let mut alpha = vec![0u16; PIXELS];
        heap.fill(0, &mut pixels);
        heap.alpha(0, &mut alpha);
        assert_eq!(pixels, src);
        for (i, &p) in src.iter().enumerate() {
            assert_eq!(heap.pixel(i), p);
            assert_eq!(alpha[i], p[3]);
        }
        // A malformed successful mapping must be rejected, not replaced.
        for bad in [bytes - 2, bytes - 1, bytes + 2] {
            assert!(Ranges::pack_with(&src, |_| MmapMut::map_anon(bad)).is_none());
        }
    }

    #[test]
    fn random_spans_alpha_gather_and_detach_keep_every_hidden_word() {
        let source: Vec<Color> = (0..PIXELS).map(|i| {
            let x = (i as u16).wrapping_mul(19493);
            let mut p = [x & 15, 37001 + (x & 255), 61440 + (x & 4095), x.rotate_left(3)];
            p.rotate_left(i / N % 4);
            if i % 71 == 0 { p[3] = 0; }
            p
        }).collect();
        assert!(Ranges::pack(&source[..PIXELS-1]).is_none());
        let raw = (0..PIXELS).map(|i| [if i%2 == 0 {65535} else {0};4]).collect::<Vec<_>>();
        assert!(Ranges::pack(&raw).is_none());
        assert!(Tile::compact_mapped_samples(&source).is_none());
        let p = Tile::compact_transient_samples(&source).unwrap();
        let Some(Storage::Dense(page)) = p.storage() else { panic!(); };
        let payload = {
            let lock = page.encoded.read().unwrap();
            let Some(Samples::Ranges(packed)) = &*lock else { panic!("expected range coding") };
            packed.payload()
        };
        assert_eq!(p.buffer_bytes(), size_of::<Dense>() + payload);
        assert!(p.buffer_bytes() < BYTES && p.restore_payload_bytes() >= BYTES);
        let mut pixels = vec![CLEAR; PIXELS];
        p.copy_pixels(&mut pixels);
        assert_eq!(pixels, source);
        for i in (0..PIXELS).step_by(7) {
            let mut row = [CLEAR; 61];
            let n = (PIXELS-i).min(row.len());
            page.copy(i, &mut row[..n]);
            assert_eq!(&row[..n], &source[i..i+n]);
            assert_eq!(p.pixel(i), source[i]);
            let mut alpha = [0; SIDE];
            let len = SIDE - i%SIDE;
            p.copy_alpha_span(i, &mut alpha[..len]);
            for j in 0..len { assert_eq!(alpha[j], source[i+j][3]); }
        }
        let mut scratch = [CLEAR; SIDE];
        for y in 0..SIDE {
            let cols = [127,9,66,3,97,42,0,67,9];
            let row = p.sample_row(y, &cols, &mut scratch);
            for (i, &x) in cols.iter().enumerate() { assert_eq!(row(i), source[y*SIDE+usize::from(x)]); }
        }
        assert!(p.contiguous_pixels().is_none());
        let mut plane = Tiles::default();
        plane.set([0,0], Some(std::sync::Arc::new(p)));
        let original = plane.clone();
        plane.row_mut(99, 101, EDGE)[0] = [17; 4];
        assert_eq!(plane.pixel(99,101), [17;4]);
        assert!(original.tile([0,0]).unwrap().matches_pixels(&source));
        assert_eq!(original.tile([0,0]).unwrap().pixels(), &source[..]);
    }
}
