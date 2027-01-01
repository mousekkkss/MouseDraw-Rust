//! Fully constant cold pages need neither a row index nor 128 copies
//! of a color until an API asks for a persistent borrowed span. The
//! full and row views are immutable. Hot scan, copy and mask readers
//! never populate them.
use super::*;

pub(in crate::tiles) struct Solid {
    pub(super) value: Color,
    pub(super) source: Option<std::sync::Weak<Tile>>,
    row: OnceLock<Box<[Color; SIDE]>>,
    pub(super) full: OnceLock<Box<[Color]>>,
}

impl Solid {
    pub(super) fn new(value: Color) -> Self {
        Self { value, source: None, row: OnceLock::new(), full: OnceLock::new() }
    }

    pub(super) fn bytes(&self) -> usize {
        size_of::<Self>() + usize::from(self.row.get().is_some()) * size_of::<[Color; SIDE]>()
            + usize::from(self.full.get().is_some()) * BYTES
    }

    pub(super) fn span(&self, start: usize, n: usize) -> &[Color] {
        assert!(start <= PIXELS && n <= PIXELS - start);
        if n == 0 { return &[]; }
        if let Some(all) = self.full.get() { return &all[start..start + n]; }
        if n <= SIDE {
            return &self.row.get_or_init(|| Box::new([self.value; SIDE]))[..n];
        }
        &self.full.get_or_init(|| self.expand())[start..start + n]
    }

    pub(super) fn read(&self, pixels: std::ops::Range<usize>) -> Cow<'_, [Color]> {
        if let Some(all) = self.full.get() {
            Cow::Borrowed(&all[pixels])
        } else if pixels.len() <= SIDE && let Some(row) = self.row.get() {
            Cow::Borrowed(&row[..pixels.len()])
        } else {
            Cow::Owned(vec![self.value; pixels.len()])
        }
    }

    pub(super) fn expand(&self) -> Box<[Color]> {
        vec![self.value; PIXELS].into_boxed_slice()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solid_pages_keep_hidden_words_and_do_not_pin_transient_views() {
        for color in [CLEAR, [65299, 137, 9, 0], [9, 57, 29, 0x0701], [3, 31, 973, 65535]] {
            let mut raw = vec![color; PIXELS];
            let mut p = Tile::compact_samples(&raw, true).unwrap();
            assert!(matches!(p.storage, Storage::Solid(_)));
            let bytes = p.buffer_bytes();
            assert!(bytes <= 96);
            assert_eq!(p.packed_solid(), Some(color));
            assert_eq!(p.is_empty(), color == CLEAR);
            assert_eq!(p.is_opaque(), color[3] == u16::MAX);
            assert!(p.matches_pixels(&raw));
            assert_eq!(p.pixel(PIXELS - 1), color);
            assert_eq!(&*p.read_pixels(), &raw[..]);
            assert_eq!(&*p.read_rows(113..127), &raw[..14 * SIDE]);
            let mut block = Vec::new();
            assert_eq!(p.rectangle(2..11, 7..81, &mut block), &raw[..9 * 74]);
            let mut alpha = [19; SIDE];
            p.copy_alpha_span(PIXELS - SIDE, &mut alpha);
            assert_eq!(alpha, [color[3]; SIDE]);
            let mut scratch = [[23; 4]; SIDE];
            assert_eq!(p.scan(SIDE - 1, &mut scratch), &[color; SIDE]);
            assert!(p.scan(PIXELS, &mut []).is_empty());
            assert!(p.contiguous_pixels().is_none());
            assert_eq!(p.buffer_bytes(), bytes);
            assert_eq!(p.row(SIDE - 1), &[color; SIDE]);
            assert_eq!(p.buffer_bytes(), bytes + SIDE * size_of::<Color>());
            assert_eq!(p.span(2, SIDE * 2), &raw[..2 * SIDE]);
            assert_eq!(p.pixels(), &raw);
            assert_eq!(p.buffer_bytes(), bytes + SIDE * size_of::<Color>() + BYTES);
            raw[PIXELS - 1][0] ^= 1;
            p.writable()[PIXELS - 1][0] ^= 1;
            assert!(p.matches_pixels(&raw) && p.packed_solid().is_none());
            assert_eq!(p.buffer_bytes(), BYTES);
            let q = Tile::compact_samples(&raw, true).unwrap();
            assert!(q.packed_solid().is_none() && q.same_pixels(&p));
        }
    }

    #[test]
    fn compact_solid_copy_detaches_from_its_witness_and_both_cached_views() {
        let c = [1, 234, 56, 0];
        let base = Arc::new(Tile::from_pixels(vec![c; PIXELS]).unwrap());
        let weak = Arc::downgrade(&base);
        let mut t = Tiles::default();
        t.set([0, 0], Some(base));
        let mut cold = t.compact_portion([0, 0], || Ok(())).unwrap().1.unwrap();
        let tile = cold.tile([0,0]).unwrap();
        assert!(tile.matches_storage(&weak));
        assert_eq!(tile.row(127)[127], c);
        assert_eq!(tile.pixels()[0], c);
        let retained = cold.clone();
        cold.row_mut(2, 1, EDGE)[0] = [9; 4];
        assert!(!cold.tile([0,0]).unwrap().matches_storage(&weak));
        assert_eq!(cold.pixel(2,1), [9; 4]);
        assert_eq!(retained.pixel(2,1), c);
        assert_eq!(t.pixel(2,1), c);
    }
}
