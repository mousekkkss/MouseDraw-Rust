//! Private scratch format. Every block has fixed decoded dimensions and type.
//! The trusted header is retained separately in the in-memory page directory.
mod channels;
mod pair;
mod predict;
#[cfg(test)]
mod capture;
#[cfg(test)]
mod reuse;
use crate::scheduler::ColdRead;
use mousedraw_canvas::{PIXELS, SIDE, Tile, tiles::BYTES};
use snap::raw::{Decoder, Encoder, decompress_len, max_compress_len};
use std::io::Read;

pub(super) const HEADER: usize = 24;
pub(super) const SCRATCH_MEMORY: &str = "工作内存不足，无法暂存或恢复图块";
const BAD: &str = "暂存图块损坏，无法完整恢复";
const TRUNCATED: &str = "暂存文件读取失败或已截断";

#[derive(Debug, Copy, Clone, Hash, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Kind {
    Rgba,
    Selection,
}

impl Kind {
    pub(super) fn length(self) -> usize {
        match self {
            Self::Rgba => BYTES,
            Self::Selection => PIXELS * 2,
        }
    }

    fn pixel(self) -> usize {
        self.length() / PIXELS
    }
}

#[derive(Debug, Copy, Clone, Hash, PartialEq, Eq)]
pub(super) struct Key {
    pub(super) kind: Kind,
    checksum: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Encoding {
    Raw,
    Snappy,
    Solid,
    Rgb8,
    Rgb16,
    Rgba8,
    Tint8,
    Tint16,
    Predict,
    Pair16,
}

#[derive(Clone, Copy)]
pub(super) struct Header {
    pub(super) key: Key,
    encoding: Encoding,
    encoded: u32,
    length: usize,
}

impl Header {
    #[cfg(test)]
    pub(super) fn predictive(self) -> bool {
        self.encoding == Encoding::Predict
    }

    pub(super) fn bytes(self) -> u64 {
        (self.length + HEADER) as u64
    }

    pub(super) fn wire(self) -> [u8; HEADER] {
        let mut data = [0; HEADER];
        data[..4].copy_from_slice(b"MDW1");
        data[4] = self.key.kind as u8;
        data[5] = self.encoding as u8;
        data[6..8].copy_from_slice(&(SIDE as u16).to_le_bytes());
        data[8..12].copy_from_slice(&(self.key.kind.length() as u32).to_le_bytes());
        data[12..16].copy_from_slice(&(self.length as u32).to_le_bytes());
        data[16..20].copy_from_slice(&self.key.checksum.to_le_bytes());
        data[20..24].copy_from_slice(&self.encoded.to_le_bytes());
        data
    }
}

/// One bounded set of scratch buffers per job, reused for every page.
pub(super) struct Codec {
    encoder: Encoder,
    decoder: Decoder,
    source: Vec<u8>,
    packed: Vec<u8>,
    restored: Vec<u8>,
}

#[inline]
fn reserve_to(buffer: &mut Vec<u8>, n: usize) -> bool {
    if n <= buffer.capacity() { return true; }
    #[cfg(test)]
    let n = capture::request(n);
    buffer.try_reserve_exact(n - buffer.len()).is_ok()
}

/// An optional encoding may decline without losing a complete candidate.
/// Mandatory reads and source captures still propagate allocation failure.
fn try_resize(buffer: &mut Vec<u8>, n: usize) -> bool {
    if !reserve_to(buffer, n) { return false; }
    buffer.resize(n, 0);
    true
}

// Alternatives only replace a prefix. Keep the rest initialized so the
// next page can reuse the compressor's workspace without clearing it.
fn workspace(buffer: &mut Vec<u8>, n: usize) -> bool {
    buffer.len() >= n || try_resize(buffer, n)
}

fn resize(buffer: &mut Vec<u8>, n: usize) -> Result<(), String> {
    try_resize(buffer, n).then_some(()).ok_or_else(|| SCRATCH_MEMORY.into())
}

impl Codec {
    pub(super) fn reserved(&self) -> usize {
        self.source.capacity() + self.packed.capacity() + self.restored.capacity()
    }

    // Both old outputs must be disposable. Keep source separate until
    // a collision comparison or a fresh encoding is complete.
    fn prefer_larger_output(&mut self) {
        if self.packed.capacity() < self.restored.capacity() {
            std::mem::swap(&mut self.packed, &mut self.restored);
        }
    }

    /// No logical payload or validity marker survives a checkout. The
    /// output side may need Snappy's slightly larger worst-case buffer.
    pub(super) fn reset_buffers(&mut self) -> usize {
        self.source.clear();
        self.packed.clear();
        self.restored.clear();
        self.prefer_larger_output();
        if self.packed.capacity() < self.source.capacity() {
            std::mem::swap(&mut self.packed, &mut self.source);
        }
        // A cold read cannot borrow source: a collision comparison may
        // still need it. Leave the two largest allocations on the read side.
        if self.restored.capacity() < self.source.capacity() {
            std::mem::swap(&mut self.restored, &mut self.source);
        }
        self.reserved()
    }

    /// Validation only reads the files just synced. Reuse the source
    /// buffer for the decoded comparison instead of retaining three.
    pub(super) fn begin_validation(&mut self) {
        if self.source.capacity() > self.restored.capacity() {
            std::mem::swap(&mut self.source, &mut self.restored);
        }
        // A predictive block may have been produced without a Snappy
        // allocation. Keep its existing workspace for the encoded read.
        if self.source.capacity() > self.packed.capacity() {
            std::mem::swap(&mut self.source, &mut self.packed);
        }
        self.source = Vec::new();
    }

    pub(super) fn new() -> Self {
        Self {
            encoder: Encoder::new(),
            decoder: Decoder::new(),
            source: Vec::new(),
            packed: Vec::new(),
            restored: Vec::new(),
        }
    }

    pub(super) fn reserve_initial() -> Option<Vec<u8>> {
        let mut page = Vec::new();
        reserve_to(&mut page, BYTES).then_some(page)
    }

    pub(super) fn use_initial(&mut self, page: Vec<u8>) {
        debug_assert_eq!(self.reserved(), 0);
        debug_assert!(page.is_empty() && page.capacity() >= BYTES);
        self.source = page;
    }

    /// The next large mutable plane needs a real capture page. Claim an
    /// empty slot before verifying thousands of smaller unchanged blocks
    /// can fragment the last contiguous space. Never touch the bytes here.
    /// Existing full-size readback or output slots suffice, and refusal
    /// leaves all ordinary allocation and collision paths available.
    pub(super) fn anticipate_plane(&mut self) -> bool {
        // An earlier reservation may already occupy any one of the slots.
        self.restored.capacity() >= BYTES || self.packed.capacity() >= BYTES
            || reserve_to(&mut self.source, BYTES)
    }

    // After checking unchanged compressed pages the only allocation can
    // be a partially filled encoded buffer. If a separate RGBA page was
    // refused, keep an equally large replacement for compression and
    // read-back before asking the allocator to grow the old one in place.
    // Neither refusal changes a buffer or retires the writer's index.
    #[cold]
    fn reuse_after_refusal(&mut self, n: usize) -> bool {
        let m = self.packed.capacity();
        if n != BYTES || self.source.capacity() != 0 || self.restored.capacity() != 0
            || !(8..BYTES).contains(&m)
        {
            return false;
        }
        let report = |success: bool, _result: &'static str| {
            #[cfg(feature = "diagnostics")]
            if crate::spool::TRACE_WRITER.load(std::sync::atomic::Ordering::Relaxed) {
                use std::io::Write;
                use std::sync::atomic::{AtomicUsize, Ordering};
                static ATTEMPTS: AtomicUsize = AtomicUsize::new(0);
                let count = ATTEMPTS.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
                let _ = writeln!(std::io::stderr().lock(),
                    "lean_step writer stage=capture_reuse result={_result} count={count} packed={m}");
            }
            success
        };
        let mut spare = Vec::new();
        if !reserve_to(&mut spare, m) { return report(false, "spare_denied"); }
        let len = self.packed.len();
        if !try_resize(&mut self.packed, n) {
            return report(false, "growth_denied");
        }
        spare.extend_from_slice(&self.packed[..len]);
        self.source = std::mem::replace(&mut self.packed, spare);
        report(true, "ok")
    }

    /// Only a new capture retires the previous input. A raw or solid
    /// checkout can have its only full-sized allocation in the packed slot.
    fn capture_space(&mut self, n: usize) -> Result<(), String> {
        if self.source.capacity() < n {
            if self.restored.capacity() >= n {
                if self.packed.capacity() >= n { self.prefer_larger_output(); }
                std::mem::swap(&mut self.source, &mut self.restored);
            } else if self.packed.capacity() >= n {
                // Avoid replacing a larger compressor workspace with a
                // second allocation of the same size if a plain page fits.
                if self.packed.capacity() > n && try_resize(&mut self.source, n) {
                    return Ok(());
                }
                std::mem::swap(&mut self.source, &mut self.packed);
            }
        }
        (try_resize(&mut self.source, n) || self.reuse_after_refusal(n))
            .then_some(()).ok_or_else(|| SCRATCH_MEMORY.into())
    }

    pub(super) fn pixels(&mut self, tile: &Tile) -> Result<Key, String> {
        self.capture_space(BYTES)?;
        // On little-endian targets the scratch layout is RGBA16 native.
        // Refuse unaligned casts and retain the portable fallback.
        #[cfg(target_endian = "little")]
        if let Ok(pixels) = bytemuck::try_cast_slice_mut(&mut self.source) {
            tile.copy_pixels(pixels);
            return Ok(Key { kind: Kind::Rgba, checksum: crc32fast::hash(&self.source) });
        }
        let mut scratch = [[0; 4]; SIDE];
        for (y, row) in self.source.chunks_exact_mut(8 * SIDE).enumerate() {
            for (bytes, pixel) in row.chunks_exact_mut(8).zip(tile.scan(y * SIDE, &mut scratch)) {
                for (channel, value) in bytes.chunks_exact_mut(2).zip(pixel) {
                    channel.copy_from_slice(&value.to_le_bytes());
                }
            }
        }
        Ok(Key {
            kind: Kind::Rgba,
            checksum: crc32fast::hash(&self.source),
        })
    }

    pub(super) fn mask(&mut self, values: &[u16]) -> Result<Key, String> {
        if values.len() != PIXELS {
            return Err("选区暂存页尺寸错误".into());
        }
        self.capture_space(PIXELS * 2)?;
        for (bytes, value) in self.source.chunks_exact_mut(2).zip(values) {
            bytes.copy_from_slice(&value.to_le_bytes());
        }
        Ok(Key {
            kind: Kind::Selection,
            checksum: crc32fast::hash(&self.source),
        })
    }

    pub(super) fn compress(&mut self, key: Key, compact: bool) -> Result<Header, String> {
        self.compress_with(key, compact, max_compress_len(self.source.len()))
    }

    fn compress_with(&mut self, key: Key, compact: bool, snappy_space: usize) -> Result<Header, String> {
        let unit = key.kind.pixel();
        let first = &self.source[..unit];
        let (encoding, length) = if self.source.chunks_exact(unit).all(|b| b == first) {
            (Encoding::Solid, unit)
        } else {
            // A prior raw decode may have exchanged the Snappy workspace.
            if self.packed.capacity() < snappy_space { self.prefer_larger_output(); }
            // Only the worst-case destination is optional. A codec error
            // still aborts, and the raw source survives all smaller trials.
            let n = if workspace(&mut self.packed, snappy_space) {
                self.encoder.compress(&self.source, &mut self.packed)
                    .map_err(|_| "暂存图块压缩失败")?
            } else { self.source.len() };
            if key.kind == Kind::Rgba
                && let Some(layout) = channels::pack(&self.source, &mut self.packed, n.min(BYTES))
            {
                layout
            } else if n < self.source.len() {
                (Encoding::Snappy, n)
            } else {
                (Encoding::Raw, self.source.len())
            }
        };
        // Every other layout is already smaller than a pair and retains
        // its original priority. Only compact writes try the predictor.
        let (encoding, length) = if key.kind == Kind::Rgba
            && matches!(encoding, Encoding::Raw | Encoding::Snappy | Encoding::Rgb16)
        {
            predict::choose(&self.source, &mut self.packed, &mut self.restored, length, compact)
                .unwrap_or((encoding, length))
        } else { (encoding, length) };
        let mut header = Header {
            key,
            encoding,
            length,
            encoded: 0,
        };
        header.encoded = if encoding == Encoding::Raw {
            key.checksum
        } else {
            crc32fast::hash(self.payload(header))
        };
        Ok(header)
    }

    pub(super) fn payload(&self, header: Header) -> &[u8] {
        match header.encoding {
            Encoding::Raw | Encoding::Solid => &self.source[..header.length],
            Encoding::Predict => &self.restored[..header.length],
            _ => &self.packed[..header.length],
        }
    }

    // A proof covers the original encoded payload, retained only in memory.
    // The initial durable write always goes through full decoding and both
    // CRCs before publication. On a live COW hit the exact same header plus
    // a matching payload can be verified without expanding a 128 KiB page.
    // Store small uniform payloads literally. Large or raw blocks are faster
    // to check with the normal decoder and get no extra hashing work.
    pub(super) fn proof(&self, header: Header) -> Option<[u8; 32]> {
        (header.length < header.key.kind.length() / 3
            || matches!(header.encoding, Encoding::Rgb8 | Encoding::Predict | Encoding::Pair16))
            .then(|| Self::identity(self.payload(header)))
    }

    fn identity(encoded: &[u8]) -> [u8; 32] {
        if encoded.len() <= 32 {
            let mut bytes = [0; 32];
            bytes[..encoded.len()].copy_from_slice(encoded);
            bytes
        } else {
            *blake3::hash(encoded).as_bytes()
        }
    }

    pub(super) fn verify_identity(&self, expected: Header, proof: &[u8; 32]) -> Result<(), String> {
        if self.packed.len() != expected.length || &Self::identity(&self.packed) != proof {
            return Err(BAD.into());
        }
        Ok(())
    }

    pub(super) fn verify_live(&self, expected: Header, proof: &[u8; 32]) -> Result<(), String> {
        if crc32fast::hash(&self.packed) != expected.encoded { return Err(BAD.into()); }
        self.verify_identity(expected, proof)
    }

    /// All lengths come from the retained directory, never the scratch file.
    pub(super) fn read(&mut self, file: &mut impl Read, expected: Header) -> Result<(), String> {
        let mut bytes = [0; HEADER];
        file.read_exact(&mut bytes).map_err(|_| TRUNCATED)?;
        if bytes != expected.wire() {
            return Err(BAD.into());
        }
        // Use the smaller adequate slot when the other is the only one
        // large enough for decoding. A proof-only hit needs no decode.
        let decoded = expected.key.kind.length();
        if self.restored.capacity() >= expected.length
            && (self.packed.capacity() < expected.length
                || self.packed.capacity() >= decoded && self.restored.capacity() < decoded)
        {
            std::mem::swap(&mut self.packed, &mut self.restored);
        }
        resize(&mut self.packed, expected.length)?;
        file.read_exact(&mut self.packed)
            .map_err(|_| TRUNCATED.to_owned())
    }

    pub(super) fn decode(&mut self, expected: Header) -> Result<(), String> {
        if self.packed.len() != expected.length { return Err(BAD.into()); }
        let sum = crc32fast::hash(&self.packed);
        if sum != expected.encoded {
            return Err(BAD.into());
        }
        let n = expected.key.kind.length();
        if expected.encoding == Encoding::Raw {
            // There is only one representation. Validate its length and
            // both expected checksums, then exchange the reusable buffers.
            if self.packed.len() != n || sum != expected.key.checksum {
                return Err(BAD.into());
            }
            std::mem::swap(&mut self.packed, &mut self.restored);
            return Ok(());
        }
        // Before the first capture, an anticipated page can also decode
        // an unproven neighbour. capture_space takes the slot back later.
        // Even a short nonempty source is live for collision comparisons.
        if self.restored.capacity() < n && self.source.is_empty() && self.source.capacity() >= n {
            std::mem::swap(&mut self.source, &mut self.restored);
            self.source.clear();
        }
        // If only one full page was available at read time, move the
        // checked payload into a smaller slot before decoding. Keep packed
        // exact for proof checks and any captured source for byte equality.
        if self.restored.capacity() < n && self.packed.capacity() >= n && self.packed.len() < n
            && try_resize(&mut self.restored, self.packed.len())
        {
            self.restored.copy_from_slice(&self.packed);
            std::mem::swap(&mut self.packed, &mut self.restored);
        }
        resize(&mut self.restored, n)?;
        match expected.encoding {
            Encoding::Raw => unreachable!(),
            Encoding::Predict => predict::expand(&self.packed, &mut self.restored)?,
            Encoding::Pair16 => pair::expand(&self.packed, &mut self.restored)?,
            Encoding::Rgb8 | Encoding::Rgb16 | Encoding::Rgba8 | Encoding::Tint8 | Encoding::Tint16 => {
                channels::expand(expected.encoding, &self.packed, &mut self.restored)?;
            }
            Encoding::Solid => {
                for unit in self.restored.chunks_exact_mut(expected.key.kind.pixel()) {
                    unit.copy_from_slice(&self.packed);
                }
            }
            Encoding::Snappy => {
                if decompress_len(&self.packed).map_err(|_| BAD)? != n
                    || self
                        .decoder
                        .decompress(&self.packed, &mut self.restored)
                        .map_err(|_| BAD)?
                        != n
                {
                    return Err(BAD.into());
                }
            }
        }
        if crc32fast::hash(&self.restored) != expected.key.checksum {
            return Err(BAD.into());
        }
        Ok(())
    }

    /// A checksum is only a candidate index. Comparing the complete decoded
    /// bytes prevents an accidental collision from substituting another tile.
    pub(super) fn same(&self) -> bool {
        self.restored == self.source
    }

    #[cfg(test)]
    fn tile(&self, compact: bool, transient: bool) -> Result<Tile, String> {
        self.restore_tile(compact, if transient { ColdRead::Tight } else { ColdRead::Heap })
    }

    /// Only called after the complete header, stream and decoded bytes
    /// have been verified. The hint does not replace a checksum.
    pub(super) fn restore_multiply(&self, base: &std::sync::Arc<Tile>, rgb: [u16; 3]) -> Option<Tile> {
        #[cfg(target_endian = "big")]
        { let _ = (base, rgb); None }
        #[cfg(target_endian = "little")]
        Tile::from_multiply_against(base, rgb, bytemuck::try_cast_slice(&self.restored).ok()?)
    }

    pub(super) fn restore_tile(&self, compact: bool, mode: ColdRead) -> Result<Tile, String> {
        #[cfg(target_endian = "big")]
        let _ = mode;
        // Try the verified bytes before allocating a full intermediate
        // tile. Compact pages must not keep a reference to this codec.
        #[cfg(target_endian = "little")]
        if let Ok(source) = bytemuck::try_cast_slice(&self.restored) {
            if compact {
                let page = match mode {
                    ColdRead::Tight => Tile::compact_transient_samples(source),
                    ColdRead::Mapped => Tile::compact_mapped_samples(source),
                    ColdRead::Heap => Tile::compact_samples(source, true),
                };
                if let Some(page) = page { return Ok(page); }
            }
            if mode != ColdRead::Heap && let Some(page) = Tile::transient_copy(source) {
                return Ok(page);
            }
            let mut pixels = Vec::new();
            if pixels.try_reserve_exact(PIXELS).is_err() {
                return Tile::fragmented_samples(source)
                    .ok_or_else(|| "没有足够内存恢复图块".to_owned());
            }
            pixels.extend_from_slice(source);
            return Tile::from_pixels(pixels).ok_or_else(|| BAD.into());
        }
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(PIXELS)
            .map_err(|_| "没有足够内存恢复图块")?;
        for bytes in self.restored.chunks_exact(8) {
            pixels.push(std::array::from_fn(|i| {
                u16::from_le_bytes([bytes[i * 2], bytes[i * 2 + 1]])
            }));
        }
        let page = Tile::from_pixels(pixels).ok_or_else(|| BAD.to_owned())?;
        Ok(if compact { page.compact_for_memory().unwrap_or(page) } else { page })
    }

    pub(super) fn selection(&self) -> Result<Vec<u16>, String> {
        let mut values = Vec::new();
        values
            .try_reserve_exact(PIXELS)
            .map_err(|_| "没有足够内存恢复选区")?;
        values.extend(
            self.restored
                .chunks_exact(2)
                .map(|p| u16::from_le_bytes([p[0], p[1]])),
        );
        Ok(values)
    }
}

#[cfg(test)]
#[test]
fn transient_cold_tiles_remain_exact_after_the_codec_reuses_its_buffers() {
    let mut codec = Codec::new();
    for pair in [false, true] {
        let words: Vec<_> = (0..PIXELS).map(|i| {
            let a = (i as u16).wrapping_mul(3191);
            [53, 871, if pair { a.rotate_left(5) } else { 927 }, a]
        }).collect();
        let src = Tile::from_pixels(words.clone()).unwrap();
        let key = codec.pixels(&src).unwrap();
        let header = codec.compress(key, true).unwrap();
        let payload = codec.payload(header).to_vec();
        codec.packed = payload;
        codec.decode(header).unwrap();
        let ordinary = codec.tile(true, false).unwrap();
        let restored = codec.tile(true, true).unwrap();
        codec.restored.fill(0);
        codec.reset_buffers();
        assert!(ordinary.matches_pixels(&words));
        assert!(restored.matches_pixels(&words));
        assert!(restored.contiguous_pixels().is_none());
        assert!(restored.buffer_bytes() <= ordinary.buffer_bytes() + 512);
    }
}

#[cfg(test)]
#[test]
fn alternating_raw_bytes_validate_both_checksums_and_the_expected_length() {
    let mut c = Codec::new();
    for (i, kind) in [Kind::Rgba, Kind::Selection, Kind::Rgba].into_iter().enumerate() {
        let data: Vec<u8> = (0..kind.length()).map(|k| (k + i) as u8).collect();
        let crc = crc32fast::hash(&data);
        let mut h = Header {
            key: Key { kind, checksum: crc },
            encoding: Encoding::Raw,
            length: data.len(),
            encoded: crc,
        };
        c.packed.clone_from(&data);
        h.key.checksum ^= 1;
        assert!(c.decode(h).is_err());
        h.key.checksum ^= 1;
        h.encoded ^= 1;
        assert!(c.decode(h).is_err());
        h.encoded ^= 1;
        c.decode(h).unwrap();
        assert_eq!(c.restored, data);
        c.packed.clear();
        h.encoded = crc32fast::hash(&c.packed);
        h.key.checksum = h.encoded;
        assert!(c.decode(h).is_err());
        assert_eq!(c.restored, data);
    }
}
