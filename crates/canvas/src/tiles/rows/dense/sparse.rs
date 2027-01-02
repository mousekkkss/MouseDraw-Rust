//! One bit per eight adjacent words. Only a group of eight exact RGBA
//! zeros may be omitted. Hidden RGB and all intermediate alpha values are
//! materialized. Each row is independently addressable from the directory.
use super::*;
use std::mem::size_of_val;

const WIDTH: usize = 8;
const PROBES: usize = SIDE / 8;
pub(super) const MIN_DIRTY: usize = 48;
const _: () = assert!(SIDE == 16*WIDTH && PIXELS <= u16::MAX as usize);

// Sampling can only reject an optional encoding. The encoder verifies
// all eight bytes of every pixel, including RGB below zero alpha.
fn clear_probes(src: &[Color]) -> impl Iterator<Item = usize> + '_ {
    (0..PROBES).filter(move |&i| src[(i*8+3)*SIDE + (i*43+9)%SIDE] == CLEAR)
}

/// Return true if we spent a full-page inspection, even if packing
/// failed. A published page or a dense interior costs no such attempt.
pub(super) fn seal_private_edge(page: &mut Arc<Tile>) -> bool {
    let Some(tile) = Arc::get_mut(page) else { return false; };
    let Some(Storage::Raw(raw)) = tile.storage() else { return false; };
    if clear_probes(raw).nth(PROBES / 2 - 1).is_none() { return false; }
    // Use the restore encoder, including its repeated-row priority.
    // A self-contained Multiply base can share the next 32 KiB weight
    // plane with a payload of up to 96 KiB. Keep the smaller limit for
    // encodings that may require a full RGBA destination instead.
    if !tile.is_empty() && let Some(packed) = Tile::compact_samples(raw, true) {
        let bytes = packed.buffer_bytes();
        if bytes <= BYTES / 4 || bytes <= 3 * BYTES / 4 && multiply::Multiply::accepts(&packed) {
            *tile = packed;
        }
    }
    true
}

impl Tiles {
    /// `end` counts only completed bands. Remember the first one until
    /// the stroke reaches the threshold, then catch up exactly once,
    /// even if the current scanline is still inside the next band.
    #[cfg(test)]
    pub(crate) fn seal_sparse_bands(
        &mut self, deferred: &mut Option<u32>, end: u32, size: Coord, dirty: &BTreeSet<Coord>,
    ) {
        self.seal_finished_bands(deferred, end, size, dirty, None);
    }

    pub(crate) fn seal_finished_bands(
        &mut self, deferred: &mut Option<u32>, end: u32, size: Coord, dirty: &BTreeSet<Coord>,
        tint: Option<(&Tiles, [u16; 3])>,
    ) {
        let Some(last) = end.checked_sub(1) else { return; };
        if dirty.len() < MIN_DIRTY {
            deferred.get_or_insert(last);
            return;
        }
        for cy in deferred.take().unwrap_or(last)..end {
            self.seal_sparse_band(cy, size, dirty, tint);
        }
    }

    /// A wide terminal packet will not revisit this band. Reclaim private
    /// edge tiles one at a time without detaching a published prefix.
    fn seal_sparse_band(
        &mut self, cy: u32, [width, height]: Coord, dirty: &BTreeSet<Coord>,
        tint: Option<(&Tiles, [u16; 3])>,
    ) {
        if cy >= height / EDGE { return; }
        let Some(band) = Arc::get_mut(&mut self.0)
            .and_then(|rows| rows.get_mut(&cy))
            .and_then(|band| band.unique_before(width / EDGE))
        else { return; };
        for (&cx, page) in band {
            if !dirty.contains(&[cx, cy]) { continue; }
            seal_private_edge(page);
            if let Some((base, rgb)) = tint && let Some(tile) = Arc::get_mut(page) {
                tile.pack_finished_ink(base.tile([cx, cy]).map(AsRef::as_ref), rgb);
            }
        }
    }
}

#[derive(Default,Clone,Copy)]
struct Line {
    mask: u16,
    start: u16,
}

impl Line {
    #[inline]
    fn offset(self, x: usize) -> Option<usize> {
        let bit = 1u16 << (x/WIDTH);
        if self.mask & bit == 0 { return None; }
        let groups = (self.mask & (bit-1)).count_ones() as usize;
        Some(usize::from(self.start) + WIDTH*groups + x%WIDTH)
    }

    #[inline]
    fn spans(self, mut emit: impl FnMut(usize, usize, usize)) {
        let mut bits = u32::from(self.mask);
        let mut off = usize::from(self.start);
        while bits != 0 {
            let first = bits.trailing_zeros();
            let len = (bits>>first).trailing_ones();
            bits &= u32::MAX << (first+len);
            let n = len as usize*WIDTH;
            emit(first as usize*WIDTH, off, n);
            off += n;
        }
    }
}

enum Words {
    Full(Box<[Color]>),
    Eight(Box<[[u8;4]]>),
}

pub(super) struct Sparse {
    rows: [Line; SIDE],
    pixels: Words,
}

// Keep a single pointer in Samples. Even after the payload fits, the
// 128-row directory can still be refused at the end of a stroke.
pub(super) struct Record(Box<[Sparse; 1]>);

impl std::ops::Deref for Record {
    type Target = Sparse;
    fn deref(&self) -> &Sparse { &self.0[0] }
}

#[cfg(test)]
thread_local! {
    static DENY_AFTER: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

fn reserved<T>(count: usize) -> Option<Vec<T>> {
    #[cfg(test)]
    let count = DENY_AFTER.with(|slot| {
        let Some(left) = slot.get() else { return count; };
        slot.set(left.checked_sub(1));
        if left == 0 { usize::MAX } else { count }
    });
    let mut data = Vec::new();
    data.try_reserve_exact(count).ok()?;
    Some(data)
}

impl Sparse {
    // One cheap rejection sample per region. A negative can only skip
    // optional compression. The full pass below proves every omitted word.
    pub(super) fn pack(src: &[Color], limit: usize, bytes: bool) -> Option<Record> {
        if clear_probes(src).next().is_none() { return None; }
        let stride = if bytes {4} else {8};
        let max = (limit*3/4 - size_of::<Self>()) / stride;
        let mut rows = [Line::default(); SIDE];
        let mut count = 0;
        for (row, line) in src.chunks_exact(SIDE).zip(&mut rows) {
            line.start = count as u16;
            for (i, block) in row.chunks_exact(WIDTH).enumerate() {
                line.mask |= u16::from(block != [CLEAR; WIDTH]) << i;
            }
            count += line.mask.count_ones() as usize * WIDTH;
            if count > max { return None; }
        }
        let pixels = if bytes {
            let mut data = reserved(count)?;
            for (row, line) in src.chunks_exact(SIDE).zip(&rows) {
                line.spans(|x,_,n| data.extend(row[x..x+n].iter().map(|p| p.map(|v| v as u8))));
            }
            Words::Eight(data.into_boxed_slice())
        } else {
            let mut data = reserved(count)?;
            for (row, line) in src.chunks_exact(SIDE).zip(&rows) {
                line.spans(|x,_,n| data.extend_from_slice(&row[x..x+n]));
            }
            Words::Full(data.into_boxed_slice())
        };
        let mut slot = reserved(1)?;
        slot.push(Self { rows, pixels });
        Some(Record(slot.into_boxed_slice().try_into().ok()?))
    }

    pub(super) fn bytes(&self) -> usize {
        size_of::<Self>() + match &self.pixels {
            Words::Full(v) => size_of_val(&**v),
            Words::Eight(v) => size_of_val(&**v),
        }
    }

    #[inline]
    pub(super) fn pixel(&self, y: usize, x: usize) -> Color {
        let Some(i) = self.rows[y].offset(x) else { return CLEAR; };
        match &self.pixels {
            Words::Full(v) => v[i],
            Words::Eight(v) => v[i].map(|n| u16::from(n)*257),
        }
    }

    #[inline]
    fn copy<T: Copy + Default>(&self, mut at: usize, mut dst: &mut [T],
        mut visit: impl FnMut(usize, &mut [T])) {
        dst.fill(T::default());
        while !dst.is_empty() {
            let start = at%SIDE;
            let n = dst.len().min(SIDE-start);
            let (out, next) = dst.split_at_mut(n);
            self.rows[at/SIDE].spans(|x, off, len| {
                let left = x.max(start);
                let right = (x+len).min(start+n);
                if left < right { visit(off+left-x, &mut out[left-start..right-start]); }
            });
            dst = next;
            at += n;
        }
    }

    pub(super) fn fill(&self, at: usize, out: &mut [Color]) {
        match &self.pixels {
            Words::Full(v) => self.copy(at,out,|i,d| d.copy_from_slice(&v[i..i+d.len()])),
            Words::Eight(v) => self.copy(at,out,|i,d| {
                for (p,q) in d.iter_mut().zip(&v[i..]) { *p = q.map(|n| u16::from(n)*257); }
            }),
        }
    }

    pub(super) fn alpha(&self, at: usize, out: &mut [u16]) {
        match &self.pixels {
            Words::Full(v) => self.copy(at,out,|i,d| {
                for (a,p) in d.iter_mut().zip(&v[i..]) { *a = p[3]; }
            }),
            Words::Eight(v) => self.copy(at,out,|i,d| {
                for (a,p) in d.iter_mut().zip(&v[i..]) { *a = u16::from(p[3])*257; }
            }),
        }
    }
}

#[test]
fn sparse_reservation_failures_keep_the_original_edge_and_allow_a_retry() {
    assert_eq!(size_of::<Record>(), size_of::<Box<Sparse>>());
    for eight in [false, true] {
        // One occupied group per distinct row. Preserve hidden RGB as
        // well as the other pixels in the same eight-word group.
        let mut data = vec![CLEAR; PIXELS];
        for (y, row) in data.chunks_exact_mut(SIDE).enumerate() {
            for (x, pixel) in row[..WIDTH].iter_mut().enumerate() {
                let p = [y as u16 + 1, x as u16 + 9, (x ^ y) as u16, if x == 0 { 0 } else { 173 }];
                *pixel = if eight { p.map(|v| v * 257) } else { p };
            }
        }
        let mut page = Arc::new(Tile::from_pixels(data.clone()).unwrap());
        let raw = page.contiguous_pixels().unwrap().as_ptr();
        for after in [0, 1] {
            // Refuse the payload, then the descriptor after the entire
            // payload has already been gathered.
            DENY_AFTER.set(Some(after));
            assert!(seal_private_edge(&mut page));
            assert_eq!(DENY_AFTER.replace(None), None, "missed reservation {after}");
            assert_eq!(page.contiguous_pixels().unwrap().as_ptr(), raw);
            assert_eq!(page.buffer_bytes(), BYTES);
            assert!(page.matches_pixels(&data));
        }
        assert!(seal_private_edge(&mut page));
        let stride = if eight { 4 } else { 8 };
        let bytes = size_of::<Dense>() + size_of::<Sparse>() + SIDE * WIDTH * stride;
        let cold = Tile::compact_mapped_samples(&data).unwrap();
        for tile in [page.as_ref(), &cold] {
            assert_eq!(tile.buffer_bytes(), bytes);
            assert_eq!(tile.restore_payload_bytes(), bytes);
            assert!(tile.matches_pixels(&data));
            assert_eq!(tile.pixel(0), data[0]);
            assert!(tile.contiguous_pixels().is_none());
        }
    }
}

#[test]
fn medium_edges_reuse_the_restore_encoding_only_with_a_safe_multiply_base() {
    use mousedraw_ink::blend::{Blend, blend};
    let mut base = Tiles::default();
    let mut data = vec![CLEAR; PIXELS];
    let mut pair = data.clone();
    for i in 0..PIXELS {
        if i % SIDE >= 48 { continue; }
        let v = i as u16;
        data[i] = [v + 1, !v, v.rotate_left(5), if v % 7 == 0 { 0 } else { v }];
        pair[i] = [v + 1, 1007, 8003, v + 1];
    }
    let dirty = (0..48).map(|x| [x, 0]).collect::<BTreeSet<_>>();
    for (x, src) in [(0, &data), (1, &pair)] {
        base.set([x, 0], Some(Arc::new(Tile::from_pixels(src.clone()).unwrap())));
    }
    base.seal_sparse_bands(&mut None, 1, [48 * EDGE, EDGE], &dirty);
    for (x, src) in [(0, &data), (1, &pair)] {
        let restored = Tile::compact_samples(src, true).unwrap();
        let bytes = restored.buffer_bytes();
        assert!(bytes > BYTES / 4 && bytes <= 3 * BYTES / 4);
        let page = base.tile([x, 0]).unwrap();
        assert!(page.matches_pixels(src));
        assert_eq!(multiply::Multiply::accepts(&restored), x == 0);
        assert_eq!(page.buffer_bytes(), if x == 0 { bytes } else { BYTES });
        if x == 0 { assert_eq!(page.restore_payload_bytes(), restored.restore_payload_bytes()); }
    }
    let mut painted = base.clone();
    let ink = [97, 14011, 34323];
    let weights = [123, 65001, 65535];
    assert!(painted.write_multiply(&base, 0, 0, ink, &weights));
    let mut expected = data.clone();
    for (p, w) in expected.iter_mut().zip(weights) {
        *p = blend(*p, [ink[0], ink[1], ink[2], w], u16::MAX, Blend::Multiply);
    }
    assert!(painted.tile([0, 0]).unwrap().matches_pixels(&expected));
    assert!(base.tile([0, 0]).unwrap().matches_pixels(&data));
    let mut nested = painted.clone();
    assert!(!nested.write_multiply(&painted, 0, 0, ink, &weights));
    assert!(nested.same(&painted));
}

#[test]
fn sealed_edges_keep_hidden_words_and_the_cold_restore_footprint() {
    let mut edge = vec![CLEAR; PIXELS];
    for (y, row) in edge.chunks_exact_mut(SIDE).enumerate() {
        row[3] = [y as u16 + 1, 1873, 65431, if y % 5 == 0 { 0 } else { 221 }];
    }
    let mut repeated = edge.clone();
    for (y, row) in repeated.chunks_exact_mut(SIDE).enumerate() {
        row[3] = edge[(y / 8) * SIDE + 3];
    }
    let old = Rows::pack_runs(&repeated).unwrap();
    let old_bytes = size_of::<Rows>() + size_of_val(&*old.data);
    let mut tiles = Tiles::default();
    for (x, data) in [(0, edge.clone()), (1, repeated.clone())] {
        tiles.set([x, 0], Some(Arc::new(Tile::from_pixels(data).unwrap())));
    }
    let dirty = (0..48).map(|x| [x, 0]).collect::<BTreeSet<_>>();
    tiles.seal_sparse_band(0, [48*EDGE, EDGE], &dirty, None);
    tiles.pack_stroke(&dirty);
    for (x, data) in [(0, &edge), (1, &repeated)] {
        let page = tiles.tile([x, 0]).unwrap();
        let restored = Tile::compact_samples(data, true).unwrap();
        assert!(page.matches_pixels(data) && page.same_pixels(&restored));
        assert_eq!(page.buffer_bytes(), restored.buffer_bytes());
        assert!(page.buffer_bytes() <= BYTES / 4);
    }
    assert!(tiles.tile([1, 0]).unwrap().buffer_bytes() <= old_bytes);
    let saved = tiles.clone();
    tiles.row_mut(3, 0, 48*EDGE)[0] = CLEAR;
    assert_eq!(saved.pixel(3, 0), [1, 1873, 65431, 0]);
    assert_eq!(tiles.pixel(3, 0), CLEAR);
}

#[test]
fn deferred_edges_catch_up_once_and_leave_the_open_band_writable() {
    let size = [16 * EDGE, 5 * EDGE];
    let mut dirty = (0..47).map(|i| [i % 16, 1 + i / 16]).collect::<BTreeSet<_>>();
    let mut tiles = Tiles::default();
    let hidden = [5, 0, 997, 0];
    for y in 1..=3 {
        tiles.row_mut(0, y * EDGE, size[0])[0] = hidden;
    }
    tiles.row_mut(EDGE, EDGE, size[0])[0] = hidden;
    let held = tiles.tile([1, 1]).unwrap().clone();
    let raw = |t: &Tiles, key| matches!(t.tile(key).unwrap().storage().unwrap(), Storage::Raw(_));
    let mut deferred = None;
    tiles.seal_sparse_bands(&mut deferred, 2, size, &dirty);
    tiles.seal_sparse_bands(&mut deferred, 3, size, &dirty);
    assert_eq!(deferred, Some(1));
    assert!(raw(&tiles, [0, 1]) && raw(&tiles, [0, 2]));

    // The 48th dirty page arrives while band 3 is still being painted.
    dirty.insert([15, 3]);
    tiles.seal_sparse_bands(&mut deferred, 3, size, &dirty);
    assert_eq!(deferred, None);
    assert!(!raw(&tiles, [0, 1]) && !raw(&tiles, [0, 2]));
    assert!(raw(&tiles, [0, 3]));
    assert!(Arc::ptr_eq(&held, tiles.tile([1, 1]).unwrap()));
    drop(held);

    // A partial last band is now final. Do not revisit the shared prefix.
    let bottom = 3 * EDGE + 11;
    let last = [1025, 32766, 8129, 65534];
    tiles.row_mut(0, bottom - 1, size[0])[0] = last;
    tiles.seal_sparse_bands(&mut deferred, bottom.div_ceil(EDGE), size, &dirty);
    assert!(!raw(&tiles, [0, 3]) && raw(&tiles, [1, 1]));
    for y in 1..=3 { assert_eq!(tiles.pixel(0, y * EDGE), hidden); }
    assert_eq!(tiles.pixel(0, bottom - 1), last);
    assert_eq!(tiles.pixel(0, bottom), CLEAR);
}

#[test]
fn sparse_band_leaves_shared_incomplete_empty_and_unmarked_pages_alone() {
    let size = [8 * EDGE - 1, 7 * EDGE - 1];
    let mut dirty = (0..48).map(|i| [i % 8, i / 8]).collect::<BTreeSet<_>>();
    dirty.remove(&[4, 0]);
    let mut tiles = Tiles::default();
    for [x, y] in [[0, 0], [1, 0], [4, 0], [7, 0], [0, 1], [0, 6]] {
        tiles.row_mut(x * EDGE, y * EDGE, size[0])[0] = [5, 0, 997, 0];
    }
    tiles.set([2, 0], Some(Arc::new(Tile::default())));
    tiles.set([3, 0], Some(Arc::new(Tile::from_pixels(vec![[17; 4]; PIXELS]).unwrap())));
    let raw = |t: &Tiles, key| matches!(t.tile(key).unwrap().storage().unwrap(), Storage::Raw(_));
    tiles.seal_sparse_bands(&mut None, 1, size, &dirty);
    assert!(raw(&tiles, [0, 0]));
    dirty.insert([0, 6]);
    let snapshot = tiles.clone();
    tiles.seal_sparse_band(0, size, &dirty, None);
    assert!(tiles.same(&snapshot));
    tiles.row_mut(0, EDGE, size[0])[0] = [7; 4];
    tiles.seal_sparse_band(0, size, &dirty, None);
    assert!(raw(&tiles, [0, 0]) && raw(&snapshot, [0, 0]));
    drop(snapshot);
    let held = tiles.tile([1, 0]).unwrap().clone();
    tiles.seal_sparse_band(0, size, &dirty, None);
    tiles.seal_sparse_band(6, size, &dirty, None);
    assert!(!raw(&tiles, [0, 0]));
    assert!(Arc::ptr_eq(&held, tiles.tile([1, 0]).unwrap()));
    for key in [[1, 0], [2, 0], [3, 0], [4, 0], [7, 0], [0, 1], [0, 6]] {
        assert!(raw(&tiles, key), "{key:?}");
    }
    tiles.prune(&dirty);
    assert!(tiles.tile([2, 0]).is_none());
    assert_eq!(tiles.pixel(0, 0), [5, 0, 997, 0]);
}

#[test]
fn every_mask_and_mixed_depth_cross_row_layout_keeps_all_words() {
    for mask in 0..=u16::MAX {
        let row = Line { mask, start: 12 };
        let mut count = 0;
        row.spans(|x,i,n| {
            assert_eq!(i,12+count);
            assert!(x+n<=SIDE);
            for j in (0..n).step_by(WIDTH) {
                assert_ne!(mask & (1 << ((x+j)/WIDTH)), 0);
                assert_eq!(row.offset(x+j+7), Some(i+j+7));
            }
            count += n;
        });
        assert_eq!(count,mask.count_ones() as usize*WIDTH);
    }
    for eight in [false,true] {
        let mut data = vec![CLEAR;PIXELS];
        for (y,row) in data.chunks_exact_mut(SIDE).enumerate() {
            for x in [0, (y*41)%SIDE, 127] {
                let p = [y as u16+1, 2917, x as u16, if y%5==0 {0} else {111}];
                row[x] = if eight { p.map(|v| (v&255)*257) } else { p };
            }
        }
        let page = Tile::compact_samples(&data, true).unwrap();
        let footprint = page.buffer_bytes();
        assert!(footprint < BYTES/4);
        for i in (0..PIXELS).step_by(11) {
            let n = 73.min(PIXELS-i);
            let mut out = vec![[5;4];n];
            let Some(Storage::Dense(p)) = page.storage() else {panic!()};
            p.copy(i,&mut out);
            assert_eq!(&out[..],&data[i..i+n]);
            let mut a = vec![3;n];
            p.copy_alpha(i,&mut a);
            for j in 0..n { assert_eq!(a[j],data[i+j][3]); }
        }
        assert!(page.matches_pixels(&data));
        assert_eq!(page.buffer_bytes(),footprint);
        assert_eq!(page.pixels(), &data);
    }
}
