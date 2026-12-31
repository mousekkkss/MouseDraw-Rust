//! Cold flat-colour art with independent opacity. A new colour, even at
//! zero alpha, gets an exact entry. Never map a seventeenth colour to a
//! neighbour. A declined encoding simply leaves the previous choice intact.
use super::{CLEAR, Color, PIXELS, packed_words};

enum Alpha {
    InTable,
    Fixed(u16),
    Bytes(Box<[u8]>),
    Words(Box<[u16]>),
}

pub(super) struct Palette {
    table: [Color; 16],
    index: Box<[u8]>,
    alpha: Alpha,
}

#[inline]
fn rgb(p: Color) -> u64 {
    u64::from(p[0]) | (u64::from(p[1]) << 16) | (u64::from(p[2]) << 32)
}

impl Palette {
    pub(super) fn pack<const FIXED: bool>(src: &[Color]) -> Option<Box<Self>> {
        debug_assert_eq!(src.len(), PIXELS);
        // Reject ordinary photos without allocating. Include the trailing
        // strip to catch a predominantly flat tile with one changed corner.
        let mut keys = [u64::MAX; 16];
        let mut table = [CLEAR; 16];
        let mut filled = 0;
        for &p in src[..17].iter().chain(&src[PIXELS-17..]) {
            let key = rgb(p);
            if !keys[..filled].contains(&key) {
                if filled == keys.len() { return None; }
                keys[filled] = key;
                table[filled] = p;
                filled += 1;
            }
        }
        let mut index = Vec::new();
        index.try_reserve_exact(PIXELS / 2).ok()?;
        // Keep this very small to avoid an extra per-page allocation.
        // Mix two groups of bits so evenly spaced colour ramps also
        // distribute across the lookup. Every hit compares all 48 bits.
        let bucket = |key: u64| {
            let product = key.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            usize::from(((product >> 56) ^ (product >> 19)) as u8)
        };
        let mut cache = [0u8; 256];
        for (i, &k) in keys[..filled].iter().enumerate() { cache[bucket(k)] = i as u8; }
        let mut explicit_alpha = false;
        let mut byte_alpha = true;
        let mut find = |p: Color| -> Option<u8> {
            let key = rgb(p);
            let bucket = bucket(key);
            let mut i = usize::from(cache[bucket]);
            if keys[i] != key {
                if let Some(pos) = keys[..filled].iter().position(|v| *v == key) {
                    i = pos;
                } else {
                    if filled == keys.len() { return None; }
                    i = filled;
                    keys[i] = key;
                    table[i] = p;
                    filled += 1;
                }
                cache[bucket] = i as u8;
            }
            if !FIXED {
                explicit_alpha |= table[i][3] != p[3];
                byte_alpha &= p[3] as u8 == (p[3] >> 8) as u8;
            }
            Some(i as u8)
        };
        for pair in src.chunks_exact(2) {
            index.push(find(pair[0])? | (find(pair[1])? << 4));
        }
        let alpha = if FIXED {
            debug_assert!(src.iter().all(|p| p[3] == src[0][3]));
            Alpha::Fixed(src[0][3])
        } else if !explicit_alpha {
            Alpha::InTable
        } else if byte_alpha {
            Alpha::Bytes(packed_words(src, |p| p[3] as u8)?)
        } else {
            Alpha::Words(packed_words(src, |p| p[3])?)
        };
        Some(Box::new(Self { table, index: index.into_boxed_slice(), alpha }))
    }

    pub(super) fn bytes(&self) -> usize {
        size_of::<Self>() + self.index.len() + match &self.alpha {
            Alpha::InTable | Alpha::Fixed(_) => 0,
            Alpha::Bytes(v) => v.len(),
            Alpha::Words(v) => v.len() * 2,
        }
    }

    #[inline]
    fn base(&self, i: usize) -> Color {
        let pair = self.index[i >> 1];
        self.table[usize::from((pair >> ((i & 1) * 4)) & 15)]
    }

    #[inline]
    pub(super) fn pixel(&self, i: usize) -> Color {
        let mut p = self.base(i);
        p[3] = match &self.alpha {
            Alpha::InTable | Alpha::Fixed(_) => p[3],
            Alpha::Bytes(v) => u16::from(v[i]) * 257,
            Alpha::Words(v) => v[i],
        };
        p
    }

    #[inline]
    pub(super) fn fill(&self, at: usize, out: &mut [Color]) {
        let range = at..at + out.len();
        match &self.alpha {
            Alpha::InTable | Alpha::Fixed(_) => {
                for (p, i) in out.iter_mut().zip(range) { *p = self.base(i); }
            }
            Alpha::Bytes(src) => {
                for (i, (p, &a)) in out.iter_mut().zip(&src[range]).enumerate() {
                    *p = self.base(at + i);
                    p[3] = u16::from(a) * 257;
                }
            }
            Alpha::Words(src) => {
                for (i, (p, &a)) in out.iter_mut().zip(&src[range]).enumerate() {
                    *p = self.base(at + i);
                    p[3] = a;
                }
            }
        }
    }

    pub(super) fn alpha(&self, at: usize, out: &mut [u16]) {
        let range = at..at + out.len();
        match &self.alpha {
            Alpha::Fixed(a) => out.fill(*a),
            Alpha::InTable => {
                for (a, i) in out.iter_mut().zip(range) { *a = self.base(i)[3]; }
            }
            Alpha::Bytes(v) => {
                for (a, &b) in out.iter_mut().zip(&v[range]) { *a = u16::from(b) * 257; }
            }
            Alpha::Words(v) => out.copy_from_slice(&v[range]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Tile;

    #[test]
    fn exact_odd_slices_for_all_opacity_modes_including_hidden_and_overflow() {
        for mode in 0..3 {
            let mut pixels: Vec<_> = (0..PIXELS).map(|i| {
                let id = ((i * 13 + i / 1321) % 16) as u16;
                let alpha = match mode {
                    0 => id * 1009,
                    1 => i as u8 as u16 * 257,
                    _ => (i as u16).wrapping_mul(2309),
                };
                [id * 13 + 1, 11, id, alpha]
            }).collect();
            let encoded = Palette::pack::<false>(&pixels).unwrap();
            for i in 0..PIXELS { assert_eq!(encoded.pixel(i), pixels[i]); }
            for (i, n) in [(0, 128), (1, 1), (3, 129), (127, 383), (PIXELS-1, 1)] {
                let mut buf = vec![CLEAR; n];
                let mut alpha = vec![0; n];
                encoded.fill(i, &mut buf);
                encoded.alpha(i, &mut alpha);
                assert_eq!(&pixels[i..i+n], buf);
                assert!(alpha.iter().zip(&buf).all(|(&a, c)| a == c[3]));
            }
            pixels[PIXELS / 2] = [1001, 1234, 65535, 0];
            assert!(Palette::pack::<false>(&pixels).is_none());
            pixels[PIXELS - 1] = [3011, 3012, 3013, 0];
            assert!(Palette::pack::<false>(&pixels).is_none());
        }
    }

    #[test]
    fn new_hidden_color_keeps_full_pressure_without_a_second_full_page() {
        let mut src: Vec<_> = (0..PIXELS).map(|i| [0,0,0,i as u16]).collect();
        src[37] = [1729,53,418,0];
        let page = Tile::compact_samples(&src, true).unwrap();
        let before = page.buffer_bytes();
        assert!(before < 42 * 1024);
        let mut area = vec![CLEAR; PIXELS];
        page.copy_pixels(&mut area);
        assert_eq!(area, src);
        assert_eq!(page.buffer_bytes(), before);
        assert_eq!(page.row(0)[37], src[37]);
        assert_eq!(page.pixels(), src);
    }
}
