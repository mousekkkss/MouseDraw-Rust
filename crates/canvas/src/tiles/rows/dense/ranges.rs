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

pub(super) struct Ranges {
    map: MmapMut,
}

#[inline]
fn width(k: usize) -> usize {
    if k == 4 { N } else { 1 + k * (N / 4) }
}

#[inline]
fn span(s: &[Color]) -> (Color, u16, usize) {
    let mut lo = s[0];
    let mut hi = lo;
    for px in &s[1..] {
        for k in 0..4 {
            lo[k] = lo[k].min(px[k]);
            hi[k] = hi[k].max(px[k]);
        }
    }
    let mut codes = 0;
    let mut words = 0;
    for i in 0..4 {
        let spread = hi[i] - lo[i];
        let k = (16 - spread.leading_zeros()).div_ceil(4) as usize;
        codes |= (k as u16) << (4*i);
        words += width(k);
    }
    (lo, codes, words)
}

#[inline]
fn store(dst: &mut [u16], src: &[Color], channel: usize, base: u16, k: usize) {
    if k == 4 {
        for i in 0..N { dst[i] = src[i][channel]; }
        return;
    }
    dst[0] = base;
    if k == 0 { return; }
    let rest = &mut dst[1..];
    if k >= 2 {
        // Two low bytes per word. No alignment or endian assumptions.
        for i in 0..8 {
            let a = src[i][channel] - base;
            let b = src[i+8][channel] - base;
            rest[i] = (a & 255) | (b << 8);
        }
    }
    if k & 1 != 0 {
        let top = if k == 3 { &mut rest[8..] } else { rest };
        let shift = if k == 3 { 8 } else { 0 };
        for i in 0..4 {
            let v = |j: usize| (src[i+j][channel] - base) >> shift;
            top[i] = v(0) | (v(4) << 4) | (v(8) << 8) | (v(12) << 12);
        }
    }
}

#[inline]
fn read(src: &[u16], k: usize, i: usize) -> u16 {
    if k == 4 { return src[i]; }
    let base = src[0];
    if k == 0 { return base; }
    let nibble = |at: usize| (src[at + (i & 3)] >> (4*(i/4))) & 15u16;
    if k == 1 { return base + nibble(1usize); }
    let byte = (src[1 + (i & 7)] >> (8*(i/8))) & 255;
    if k == 2 { base + byte } else { base + byte + (nibble(9usize) << 8) }
}

#[inline]
fn lane(src: &[u16], k: usize, dst: &mut [u16; N]) {
    if k == 4 {
        dst.copy_from_slice(&src[..N]);
    } else {
        let b = src[0];
        if k == 0 { dst.fill(b); return; }
        if k == 1 {
            for i in 0..4 {
                let v = src[i+1];
                dst[i] = b + (v & 15);
                dst[i+4] = b + ((v >> 4) & 15);
                dst[i+8] = b + ((v >> 8) & 15);
                dst[i+12] = b + (v >> 12);
            }
        } else {
            for i in 0..8 {
                let v = src[i+1];
                dst[i] = b + (v & 255);
                dst[i+8] = b + (v >> 8);
            }
            if k == 3 {
                for i in 0..4 {
                    let v = src[i+9];
                    dst[i] += (v & 15) << 8;
                    dst[i+4] += (v & 240) << 4;
                    dst[i+8] += v & 3840;
                    dst[i+12] += (v >> 12) << 8;
                }
            }
        }
    }
}

impl Ranges {
    pub(super) fn pack(src: &[Color]) -> Option<Box<Self>> {
        if src.len() != PIXELS { return None; }
        // Sampling only rules an attempt out. The second pass counts
        // every word of every group, including invisible RGB.
        let mut guess = 0;
        for i in 0..32 {
            let at = (i*173 % GROUPS)*N;
            guess += span(&src[at..at+N]).2;
        }
        if guess * (GROUPS / 32) + INDEX > BYTES / 2 * 15 / 16 { return None; }
        let mut bases = [CLEAR; GROUPS];
        let mut headers = [0u16; INDEX];
        let mut total = INDEX;
        for (i, part) in src.chunks_exact(N).enumerate() {
            let (base, tags, n) = span(part);
            bases[i] = base;
            headers[2*i] = total as u16;
            headers[2*i+1] = tags;
            total += n;
            if total > MAX_WORDS { return None; }
        }
        // The writable anonymous mapping is private to this constructor.
        // It is released with the last reader, even across worker heaps.
        let mut map = MmapMut::map_anon(total * 2).ok()?;
        let words: &mut [u16] = bytemuck::try_cast_slice_mut(&mut map).ok()?;
        words[..INDEX].copy_from_slice(&headers);
        let mut at = INDEX;
        for (i, part) in src.chunks_exact(N).enumerate() {
            let mut tags = headers[2*i+1];
            for c in 0..4 {
                let k = usize::from(tags & 15);
                let n = width(k);
                store(&mut words[at..at+n], part, c, bases[i][c], k);
                at += n;
                tags >>= 4;
            }
        }
        debug_assert_eq!(at, total);
        Some(Box::new(Self { map }))
    }

    pub(super) fn bytes(&self) -> usize { self.map.len() + size_of::<Self>() }

    #[inline]
    fn group(&self, at: usize) -> (usize, &[u16]) {
        let words: &[u16] = bytemuck::cast_slice(&self.map);
        let i = (at / N)*2;
        (usize::from(words[i+1]), &words[usize::from(words[i])..])
    }

    #[inline]
    pub(super) fn pixel(&self, i: usize) -> Color {
        let (mut tags, mut src) = self.group(i);
        std::array::from_fn(|_| {
            let k = tags & 15;
            let v = read(src, k, i % N);
            src = &src[width(k)..];
            tags >>= 4;
            v
        })
    }

    pub(super) fn fill(&self, mut at: usize, mut out: &mut [Color]) {
        while !out.is_empty() {
            let n = (N - at%N).min(out.len());
            let (mut tags, mut src) = self.group(at);
            let (part, rest) = out.split_at_mut(n);
            if n == N {
                let mut columns = [[0u16; N]; 4];
                for values in &mut columns {
                    let k = tags & 15;
                    lane(src, k, values);
                    src = &src[width(k)..];
                    tags >>= 4;
                }
                for i in 0..N {
                    part[i] = [columns[0][i], columns[1][i], columns[2][i], columns[3][i]];
                }
            } else {
                for c in 0..4 {
                    let k = tags & 15;
                    for (j, v) in part.iter_mut().enumerate() {
                        v[c] = read(src, k, at%N + j);
                    }
                    src = &src[width(k)..];
                    tags >>= 4;
                }
            }
            at += n;
            out = rest;
        }
    }

    pub(super) fn alpha(&self, mut at: usize, mut out: &mut [u16]) {
        while !out.is_empty() {
            let n = (N - at%N).min(out.len());
            let (tags, src) = self.group(at);
            let offset = width(tags & 15) + width((tags>>4) & 15) + width((tags>>8) & 15);
            let k = tags >> 12;
            let src = &src[offset..];
            let (part, rest) = out.split_at_mut(n);
            if let Ok(full) = <&mut [u16; N]>::try_from(&mut *part) {
                lane(src, k, full);
            } else {
                for (j, a) in part.iter_mut().enumerate() {
                    *a = read(src, k, at%N + j);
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
                let code = usize::from(tags & 15);
                let mut words = [0u16; N];
                store(&mut words[..width(code)], &values, 2, lo[2], code);
                let mut all = [0; N];
                lane(&words, code, &mut all);
                for i in 0..N {
                    assert_eq!(all[i], values[i][0]);
                    assert_eq!(read(&words, code, i), values[i][0]);
                }
            }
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
        let p = Tile::compact_transient_samples(&source).unwrap();
        let Storage::Dense(page) = &p.storage else { panic!(); };
        assert!(matches!(*page.encoded.read().unwrap(), Some(Samples::Ranges(_))));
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
