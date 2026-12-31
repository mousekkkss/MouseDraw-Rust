//! Immutable hidden pages often contain long stretches of empty paper,
//! masks or flat colour. Share identical complete rows, including RGB under
//! zero alpha. A span stays directly addressable without a decoder, file
//! access or lock. Contiguous callers can borrow a temporary expansion.
use super::*;
use std::{borrow::Cow, collections::HashMap, sync::OnceLock};

pub(super) enum Storage {
    Raw(Box<[Color]>),
    Rows(Box<Rows>),
}

pub(super) struct Rows {
    index: [u8; SIDE],
    data: Box<[Color]>,
    full: OnceLock<Box<[Color]>>,
    // Only set by a pixel-preserving background conversion. A weak
    // identity keeps no source buffer alive. writable() discards it.
    source: Option<std::sync::Weak<Tile>>,
}

impl Rows {
    // At pen-up compare only the preceding row and the first row (often
    // blank). Stop at 50% occupancy. No hashing or temporary pixel buffer
    // on a photographic page. The full idle scan can find other repeats.
    fn pack_runs(source: &[Color]) -> Option<Box<Self>> {
        let mut index = [0; SIDE];
        let mut offsets = [0_u8; SIDE / 2];
        let mut count = 1;
        let first = &source[..SIDE];
        let mut previous = first;
        for (y, row) in source.chunks_exact(SIDE).enumerate().skip(1) {
            index[y] = if row == previous {
                index[y - 1]
            } else if index[y - 1] != 0 && row == first {
                0
            } else {
                if count == offsets.len() {
                    return None;
                }
                offsets[count] = y as u8;
                count += 1;
                (count - 1) as u8
            };
            previous = row;
        }
        let mut data = Vec::with_capacity(count * SIDE);
        for &y in &offsets[..count] {
            let start = y as usize * SIDE;
            data.extend_from_slice(&source[start..start + SIDE]);
        }
        Some(Box::new(Self {
            index,
            data: data.into_boxed_slice(),
            full: OnceLock::new(),
            source: None,
        }))
    }

    fn pack(source: &[Color]) -> Option<Box<Self>> {
        // The table and a possible source copy must pay for themselves.
        // Keep ordinary photos on the existing fast path.
        const LIMIT: usize = SIDE / 2;
        let mut index = [0; SIDE];
        let mut unique = Vec::with_capacity(LIMIT);
        let mut seen = HashMap::with_capacity(LIMIT);
        let mut last = None;
        for (y, row) in source.chunks_exact(SIDE).enumerate() {
            let id = if last == Some(row) {
                index[y-1]
            } else if let Some(&found) = seen.get(row) {
                found
            } else {
                if unique.len() == LIMIT {
                    return None;
                }
                let id = unique.len() as u8;
                unique.push(row);
                seen.insert(row, id);
                id
            };
            last = Some(row);
            index[y] = id;
        }
        let mut data = Vec::with_capacity(unique.len() * SIDE);
        for row in unique { data.extend_from_slice(row); }
        Some(Box::new(Self { index, data: data.into_boxed_slice(), full: OnceLock::new(), source: Default::default() }))
    }

    #[inline]
    fn row(&self, y: usize) -> &[Color] {
        let lo = self.index[y] as usize * SIDE;
        &self.data[lo..lo + SIDE]
    }

    fn expand(&self) -> Box<[Color]> {
        let mut data = Vec::with_capacity(PIXELS);
        for y in 0..SIDE { data.extend_from_slice(self.row(y)); }
        data.into_boxed_slice()
    }
}

impl Clone for Tile {
    fn clone(&self) -> Self {
        // Arc::make_mut always needs a writable page. Do not first inflate
        // the original, which may still be held by a parked history value.
        Self::new(Storage::Raw(self.read_pixels().into_owned().into_boxed_slice()))
    }
}

impl Tile {
    /// Compare a committed page to the pre-stroke snapshot without
    /// expanding either page or pinning a full-size allocation on undo.
    pub fn same_pixels(&self, other: &Self) -> bool {
        match (&self.storage, &other.storage) {
            (Storage::Raw(a), Storage::Raw(b)) => a == b,
            _ => (0..SIDE).all(|y| self.row(y) == other.row(y)),
        }
    }

    /// Compare to a flat raster without converting this tile in place.
    pub fn matches_pixels(&self, pixels: &[Color]) -> bool {
        if let Some(raw) = self.contiguous_pixels() {
            return raw == pixels;
        }
        pixels.len() == PIXELS && self.rows().eq(pixels.chunks_exact(SIDE))
    }

    /// The logical rows always include repetitions, in drawing order.
    #[inline]
    pub fn rows(&self) -> impl ExactSizeIterator<Item = &[Color]> {
        (0..SIDE).map(|y| self.row(y))
    }

    /// One tile-local pixel by linear offset, with slice bounds semantics.
    #[inline]
    pub fn pixel(&self, index: usize) -> Color {
        match &self.storage {
            Storage::Raw(pixels) => pixels[index],
            Storage::Rows(rows) => rows.row(index / SIDE)[index % SIDE],
        }
    }

    pub fn compact_rows(&self) -> Option<Self> {
        let Storage::Raw(source) = &self.storage else { return None; };
        Rows::pack(source).map(|packed| Self::new(Storage::Rows(packed)))
    }

    /// The caller can reuse a durable block for the very same page, or
    /// for its lossless row representation until the first writable view.
    pub fn matches_storage(self: &Arc<Self>, prior: &std::sync::Weak<Self>) -> bool {
        prior.as_ptr() == Arc::as_ptr(self)
            || matches!(&self.storage, Storage::Rows(r) if r.source.as_ref().is_some_and(|origin| origin.ptr_eq(prior)))
    }

    /// Pixel buffers only, excluding the Arc and the containing sparse map.
    pub fn buffer_bytes(&self) -> usize {
        match &self.storage {
            Storage::Raw(_) => BYTES,
            Storage::Rows(rows) => size_of::<Rows>() + std::mem::size_of_val(&*rows.data)
                + if rows.full.get().is_some() { BYTES } else { 0 },
        }
    }

    /// Borrow an existing contiguous buffer if available, without allocating
    /// one. Encoders can stream rows directly into their output otherwise.
    #[inline]
    pub fn contiguous_pixels(&self) -> Option<&[Color]> {
        match &self.storage {
            Storage::Raw(raw) => Some(raw),
            Storage::Rows(rows) => rows.full.get().map(AsRef::as_ref),
        }
    }

    /// A transient view for upload, saving or compression. This call does
    /// not pin a 128 KiB expansion on a previously cold tile.
    #[inline]
    pub fn read_pixels(&self) -> Cow<'_, [Color]> {
        match &self.storage {
            Storage::Raw(raw) => Cow::Borrowed(raw),
            Storage::Rows(rows) => match rows.full.get() {
                Some(pixels) => Cow::Borrowed(pixels),
                None => Cow::Owned(rows.expand().into_vec()),
            },
        }
    }

    /// Contiguous upload data for complete rows. Only gather the changed
    /// interval on a packed tile, borrowing runs already laid out in order.
    pub fn read_rows(&self, range: std::ops::Range<usize>) -> Cow<'_, [Color]> {
        assert!(range.start <= range.end && range.end <= SIDE);
        if range.is_empty() { return Cow::Borrowed(&[]); }
        let pixels = range.start * SIDE..range.end * SIDE;
        match &self.storage {
            Storage::Raw(raw) => Cow::Borrowed(&raw[pixels]),
            Storage::Rows(rows) => {
                if let Some(full) = rows.full.get() {
                    return Cow::Borrowed(&full[pixels]);
                }
                let indexes = &rows.index[range.clone()];
                let first = indexes[0] as usize;
                if indexes.iter().enumerate().all(|(i, &id)| id as usize == first + i) {
                    let start = first * SIDE;
                    return Cow::Borrowed(&rows.data[start..start + pixels.len()]);
                }
                let mut out = Vec::with_capacity(pixels.len());
                for y in range { out.extend_from_slice(rows.row(y)); }
                Cow::Owned(out)
            }
        }
    }

    /// One complete tile-local row, without allocating a full page.
    #[inline]
    pub fn row(&self, y: usize) -> &[Color] {
        assert!(y < SIDE);
        self.span(y * SIDE, SIDE)
    }

    /// Row-local spans stay cold. A multi-row contiguous view expands once.
    /// As with slice indexing, the range must fit inside one tile.
    #[inline]
    pub fn span(&self, start: usize, len: usize) -> &[Color] {
        match &self.storage {
            Storage::Raw(data) => &data[start..start+len],
            Storage::Rows(rows) if start < PIXELS && len <= SIDE - start % SIDE => {
                let x = start % SIDE;
                &rows.row(start / SIDE)[x..x+len]
            }
            Storage::Rows(_) => &self.pixels()[start..start+len],
        }
    }

    /// A persistent flat view. This pins a full expansion for the rest
    /// of the tile's lifetime. Prefer row(), pixel() or read_pixels().
    #[inline]
    pub fn pixels(&self) -> &[Color] {
        match &self.storage {
            Storage::Raw(raw) => raw,
            Storage::Rows(rows) => rows.full.get_or_init(|| rows.expand()),
        }
    }

    #[inline]
    pub(super) fn writable(&mut self) -> &mut [Color] {
        self.opaque = OnceLock::new();
        if let Storage::Rows(rows) = &mut self.storage {
            let data = rows.full.take().unwrap_or_else(|| rows.expand());
            self.storage = Storage::Raw(data);
        }
        let Storage::Raw(raw) = &mut self.storage else { unreachable!() };
        raw
    }

    fn stored_pixels(&self) -> &[Color] {
        match &self.storage {
            Storage::Raw(data) => data,
            Storage::Rows(rows) => &rows.data,
        }
    }

    /// Full coverage is a property of the immutable tile, not of its layer.
    /// Packed tiles only need to inspect their distinct rows. All mutable
    /// access, including quantization and copy-on-write, invalidates the proof.
    pub fn is_opaque(&self) -> bool {
        *self.opaque.get_or_init(|| self.stored_pixels().iter().all(|p| p[3] == u16::MAX))
    }

    pub fn is_empty(&self) -> bool {
        self.stored_pixels().iter().all(|c| *c == CLEAR)
    }
}

#[cfg(test)]
mod tests;

impl Tiles {
    /// Only call on the worker's final confirmed changes. Limit each
    /// worker to 4 MiB of candidate pages, including on very wide strokes.
    pub(crate) fn pack_stroke(&mut self, changed: &BTreeSet<Coord>) {
        for &key in changed.iter().take(4 * 1024 * 1024 / BYTES) {
            let Some(tile) = self.tile(key) else { continue };
            let Storage::Raw(raw) = &tile.storage else { continue };
            if let Some(rows) = Rows::pack_runs(raw) {
                self.set(key, Some(Arc::new(Tile::new(Storage::Rows(rows)))));
            }
        }
    }

    pub(crate) fn owners(&self) -> usize {
        Arc::strong_count(&self.0)
    }

    /// Worker-only. Keep the source tree intact while scanning so that
    /// COW of a band cannot change the ownership test for later columns.
    pub(crate) fn compact_portion(
        &self,
        start: Coord,
        mut checkpoint: impl FnMut() -> Result<(), String>,
    ) -> Result<(Option<Coord>, Option<Self>, usize), String> {
        let mut savings = 0;
        let mut replace = Vec::new();
        let mut scanned = 0;
        let mut resume = None;
        'rows: for (&y, band) in self.0.range(start[1]..) {
            let x0 = if y == start[1] { start[0] } else { 0 };
            for (&x, tile) in band.range(x0..) {
                if scanned == 48 {
                    resume = Some([x, y]);
                    break 'rows;
                }
                if scanned % 4 == 0 {
                    checkpoint()?;
                }
                scanned += 1;
                // Previous distinct tree versions and duplicated coordinates
                // may still own the old buffer. Do not make a second copy.
                if Arc::strong_count(band) != 1 || Arc::strong_count(tile) != 1 {
                    continue;
                }
                let Storage::Raw(data) = &tile.storage else { continue; };
                if let Some(mut rows) = Rows::pack(data) {
                    rows.source = Some(Arc::downgrade(tile));
                    let packed = Arc::new(Tile::new(Storage::Rows(rows)));
                    savings += BYTES - packed.buffer_bytes();
                    replace.push(([x, y], packed));
                }
            }
        }
        if replace.is_empty() {
            return Ok((resume, None, 0));
        }
        let mut next = self.clone();
        for (xy, page) in replace {
            next.set(xy, Some(page));
        }
        Ok((resume, Some(next), savings))
    }
}
