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
}

impl Rows {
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
        Some(Box::new(Self { index, data: data.into_boxed_slice(), full: OnceLock::new() }))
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
        Self { storage: Storage::Raw(self.read_pixels().into_owned().into_boxed_slice()) }
    }
}

impl Tile {
    pub fn compact_rows(&self) -> Option<Self> {
        let Storage::Raw(source) = &self.storage else { return None; };
        Rows::pack(source).map(|packed| Self { storage: Storage::Rows(packed) })
    }

    /// Pixel buffers only, excluding the Arc and the containing sparse map.
    pub fn buffer_bytes(&self) -> usize {
        match &self.storage {
            Storage::Raw(_) => BYTES,
            Storage::Rows(rows) => size_of::<Rows>() + std::mem::size_of_val(&*rows.data)
                + if rows.full.get().is_some() { BYTES } else { 0 },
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

    #[inline]
    pub fn pixels(&self) -> &[Color] {
        match &self.storage {
            Storage::Raw(raw) => raw,
            Storage::Rows(rows) => rows.full.get_or_init(|| rows.expand()),
        }
    }

    #[inline]
    pub(super) fn writable(&mut self) -> &mut [Color] {
        if let Storage::Rows(rows) = &mut self.storage {
            let data = rows.full.take().unwrap_or_else(|| rows.expand());
            self.storage = Storage::Raw(data);
        }
        let Storage::Raw(raw) = &mut self.storage else { unreachable!() };
        raw
    }

    pub fn is_empty(&self) -> bool {
        let samples = match &self.storage {
            Storage::Raw(data) => data,
            Storage::Rows(rows) => &rows.data,
        };
        samples.iter().all(|c| *c == CLEAR)
    }
}

#[cfg(test)]
mod tests;
