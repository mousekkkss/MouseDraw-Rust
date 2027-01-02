//! All numbers are little endian. No platform-sized value crosses the wire.
//! Slots are sector-separated, independently hashed commit pointers. They
//! are the only bytes ever overwritten by an incremental save.
use crate::{Context, DAMAGED, INVALID, Result, Version, io, tick};
use mousedraw_canvas::{PIXELS, tiles};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::{Read, Seek, SeekFrom, Write};

#[cfg(test)]
mod solid;

pub const MAGIC: &[u8; 8] = b"MDS\x1a0002";
pub(crate) const STRIDE: u64 = 4096;
pub(crate) const START: u64 = 2 * STRIDE;
pub(crate) const SLOT: usize = 256;
pub(crate) const BLOCK: usize = 52;
pub(crate) const ENTRY: usize = 4 + BLOCK;
pub(crate) const MAX_ROOT: usize = 16 << 20;
pub(crate) const PART: usize = 1 << 20;
pub(crate) const RAW_WINDOW: usize = 16 << 10;
pub(crate) const THUMB_LIMIT: usize = 2 << 20;
pub(crate) const RGBA: u8 = 1;
pub(crate) const ALPHA: u8 = 2;
pub(crate) const INDEX: u8 = 3;
pub(crate) const BLOB: u8 = 4;
pub(crate) const THUMB: u8 = 5;
pub(crate) const ROOT: u8 = 6;
pub(crate) type Hash = [u8; 32];

pub(crate) fn digest(kind: u8, raw: &[u8]) -> Hash {
    Sha256::new()
        .chain_update([kind])
        .chain_update(raw)
        .finalize()
        .into()
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(deny_unknown_fields)]
pub(crate) struct Block {
    pub at: u64,
    pub stored: u32,
    pub raw: u32,
    pub codec: u8,
    pub kind: u8,
    pub digest: Hash,
}

fn u32_at(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn u64_at(b: &[u8]) -> u64 {
    u64::from_le_bytes(b[..8].try_into().unwrap())
}

// Fixed-width byte arrays preserve the wire order and need no alignment.
// Expand straight into the checked page, including RGB under zero alpha.
fn repeat_pixel<const N: usize>(tail: &mut [u8], value: &[u8]) -> Result<()> {
    let pixel: [u8; N] = value.try_into().map_err(|_| INVALID)?;
    let (pixels, remainder) = tail.as_chunks_mut::<N>();
    if !remainder.is_empty() { return Err(INVALID.into()); }
    pixels.fill(pixel);
    Ok(())
}

impl Block {
    pub fn wire(self) -> [u8; BLOCK] {
        let mut out = [0; BLOCK];
        out[..8].copy_from_slice(&self.at.to_le_bytes());
        out[8..12].copy_from_slice(&self.stored.to_le_bytes());
        out[12..16].copy_from_slice(&self.raw.to_le_bytes());
        out[16] = self.codec;
        out[17] = self.kind;
        out[20..].copy_from_slice(&self.digest);
        out
    }
    pub fn parse(b: &[u8]) -> Result<Self> {
        if b.len() != BLOCK || b[18..20] != [0; 2] {
            return Err(INVALID.into());
        }
        Ok(Self {
            at: u64_at(b),
            stored: u32_at(&b[8..]),
            raw: u32_at(&b[12..]),
            codec: b[16],
            kind: b[17],
            digest: b[20..].try_into().unwrap(),
        })
    }
    pub fn end(self) -> Result<u64> {
        self.at
            .checked_add(u64::from(self.stored))
            .ok_or_else(|| INVALID.into())
    }
    /// A descendant must lie strictly before the index that names it.
    /// This prevents cycles and references into an uncommitted append.
    pub fn check(self, expected: u8, upper: u64) -> Result<()> {
        let n = self.raw as usize;
        let length = match expected {
            RGBA => n == tiles::BYTES,
            ALPHA => n == PIXELS * 2,
            INDEX => n <= 512 * 512 * ENTRY && n.is_multiple_of(ENTRY),
            BLOB => n <= PART,
            THUMB => n <= THUMB_LIMIT,
            ROOT => n <= MAX_ROOT,
            _ => false,
        };
        let codec = match self.codec {
            0 => self.stored == self.raw,
            1 => self.stored < self.raw,
            2 => matches!((self.kind, self.stored), (RGBA, 8) | (ALPHA, 2)),
            _ => false,
        };
        if !length
            || !codec
            || self.kind != expected
            || n == 0
            || self.stored == 0
            || self.at < START
            || self.end()? > upper
        {
            return Err(INVALID.into());
        }
        Ok(())
    }

    pub fn read(self, input: &mut (impl Read + Seek)) -> Result<Vec<u8>> {
        self.read_with_refusal(input, crate::BUDGET)
    }

    // The same decoder serves loads and pre-publication checks. Only a
    // failed reservation can take the caller's special error path. Keep
    // format, stream and integrity errors independent of that policy.
    fn workspace(self, dst: &mut Vec<u8>, size: u32, refusal: &'static str) -> Result<()> {
        let len = size as usize;
        if len > dst.len() {
            let additional = len - dst.len();
            #[cfg(test)]
            let additional = if len > dst.capacity() {
                crate::tests::save_buffers::verification::request(self.kind, size != self.raw, additional)
            } else { additional };
            dst.try_reserve_exact(additional).map_err(|_| refusal)?;
            dst.resize(len, 0);
        }
        Ok(())
    }

    pub fn read_with_refusal(
        self, input: &mut (impl Read + Seek), refusal: &'static str,
    ) -> Result<Vec<u8>> {
        self.check(self.kind, u64::MAX)?;
        let mut raw = Vec::new();
        self.workspace(&mut raw, self.raw, refusal)?;
        self.read_into_with_refusal(input, 0, &mut raw, &mut Vec::new(), refusal)?;
        Ok(raw)
    }

    /// Verify the actual bytes of an uncompressed staging block. The digest
    /// includes the type byte once, just as in digest(), across all reads.
    pub fn verify_raw(
        self, input: &mut (impl Read + Seek), origin: u64, upper: u64,
        window: &mut [u8; RAW_WINDOW], ctx: &Context,
    ) -> Result<()> {
        self.check(self.kind, upper)?;
        if self.codec != 0 { return Err(INVALID.into()); }
        let position = self.at.checked_sub(origin).ok_or(INVALID)?;
        if ctx.cancelled() { ctx.checkpoint()?; }
        if input.seek(SeekFrom::Start(position)).map_err(io)? != position {
            return Err(INVALID.into());
        }
        let mut hash = Sha256::new().chain_update([self.kind]);
        let mut left = self.raw as usize;
        let mut chunks = 0;
        while left != 0 {
            let n = left.min(window.len());
            input.read_exact(&mut window[..n]).map_err(|_| DAMAGED)?;
            hash.update(&window[..n]);
            left -= n;
            chunks += 1;
            tick(ctx, chunks)?;
        }
        let actual: Hash = hash.finalize().into();
        if actual != self.digest { return Err(DAMAGED.into()); }
        Ok(())
    }

    /// Decode directly into the caller's final words or bounded validation
    /// buffer. Never expose an unchecked payload, even for raw pages.
    pub fn read_into(
        self, input: &mut (impl Read + Seek), origin: u64, raw: &mut [u8],
        packed: &mut Vec<u8>,
    ) -> Result<()> {
        self.read_into_with_refusal(input, origin, raw, packed, crate::BUDGET)
    }

    pub fn read_into_with_refusal(
        self, input: &mut (impl Read + Seek), origin: u64, raw: &mut [u8],
        packed: &mut Vec<u8>, refusal: &'static str,
    ) -> Result<()> {
        #[cfg(test)]
        let mut timing = crate::tests::load_profile::Clock::start();
        self.check(self.kind, u64::MAX)?;
        if raw.len() != self.raw as usize { return Err(INVALID.into()); }
        let position = self.at.checked_sub(origin).ok_or(INVALID)?;
        input.seek(SeekFrom::Start(position)).map_err(io)?;
        #[cfg(test)]
        let seek = timing.lap();
        #[cfg(test)]
        let mut read_ns = 0;
        let mut read = |dst: &mut [u8]| input.read_exact(dst).map_err(|_| DAMAGED.to_string());
        match self.codec {
            0 => read(raw)?,
            1 => {
                let stored = self.stored as usize;
                self.workspace(packed, self.stored, refusal)?;
                let encoded = &mut packed[..stored];
                read(encoded)?;
                #[cfg(test)]
                { read_ns = timing.lap(); }
                if snap::raw::decompress_len(encoded).map_err(|_| DAMAGED)? != raw.len() {
                    return Err(DAMAGED.into());
                }
                let actual = snap::raw::Decoder::new()
                    .decompress(encoded, raw)
                    .map_err(|_| DAMAGED)?;
                if actual != raw.len() { return Err(DAMAGED.into()); }
            }
            2 => {
                let unit = self.stored as usize;
                let (value, tail) = raw.split_at_mut(unit);
                read(value)?;
                #[cfg(test)]
                { read_ns = timing.lap(); }
                match self.kind {
                    RGBA => repeat_pixel::<8>(tail, value)?,
                    ALPHA => repeat_pixel::<2>(tail, value)?,
                    _ => return Err(INVALID.into()),
                }
            }
            _ => return Err(INVALID.into()),
        }
        #[cfg(test)]
        let body = timing.lap();
        if digest(self.kind, raw) != self.digest {
            return Err(DAMAGED.into());
        }
        #[cfg(test)]
        timing.verified(self, seek, read_ns, body);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Head {
    pub version: Version,
    pub root: Block,
    pub preview: Option<Block>,
    pub slot: u8,
}

impl Head {
    pub(crate) fn valid_backup(prefix:&[u8])->bool{
        prefix.get(STRIDE as usize..STRIDE as usize+SLOT)
            .and_then(|raw|raw.try_into().ok())
            .is_some_and(|slot|Self::parse(slot,1,u64::MAX).is_ok())
    }
    pub fn wire(self) -> [u8; SLOT] {
        let mut bytes = [0; SLOT];
        bytes[..8].copy_from_slice(MAGIC);
        bytes[8..16].copy_from_slice(&self.version.generation.to_le_bytes());
        bytes[16..24].copy_from_slice(&self.version.revision.to_le_bytes());
        bytes[24..32].copy_from_slice(&self.version.unix_ms.to_le_bytes());
        bytes[32..84].copy_from_slice(&self.root.wire());
        if let Some(cover) = self.preview {
            bytes[84..136].copy_from_slice(&cover.wire());
        }
        let checksum = Sha256::digest(&bytes[..224]);
        bytes[224..].copy_from_slice(&checksum);
        bytes
    }
    pub fn write(self, output: &mut (impl Write + Seek)) -> Result<()> {
        output
            .seek(SeekFrom::Start(u64::from(self.slot) * STRIDE))
            .map_err(io)?;
        output.write_all(&self.wire()).map_err(io)
    }
    fn parse(bytes: &[u8; SLOT], slot: u8, len: u64) -> Result<Self> {
        if &bytes[..8] != MAGIC
            || bytes[136..224].iter().any(|&b| b != 0)
            || Sha256::digest(&bytes[..224])[..] != bytes[224..]
        {
            return Err(DAMAGED.into());
        }
        let version = Version {
            generation: u64_at(&bytes[8..]),
            revision: u64_at(&bytes[16..]),
            unix_ms: u64_at(&bytes[24..]),
        };
        if version.generation == 0 {
            return Err(INVALID.into());
        }
        let root = Block::parse(&bytes[32..84])?;
        root.check(ROOT, len)?;
        let preview = if bytes[84..136].iter().all(|b| *b == 0) {
            None
        } else {
            let cover = Block::parse(&bytes[84..136])?;
            cover.check(THUMB, root.at)?;
            Some(cover)
        };
        Ok(Self {
            slot,
            version,
            root,
            preview,
        })
    }

    /// A valid pointer whose tail was lost can become superficially valid
    /// when a later save appends bytes. Clear it before extending the file.
    pub fn truncated(bytes: &[u8; SLOT], slot: u8, len: u64) -> bool {
        Self::parse(bytes, slot, u64::MAX).is_ok_and(|h| h.root.end().is_ok_and(|end| end > len))
    }

    /// Keep a checksummed, structurally valid but unreachable successor
    /// separate from the readable heads. Its bytes cannot be dereferenced.
    /// A torn header, a failed checksum, or an uncommitted append cannot
    /// establish that a more recent generation ever existed.
    pub fn inspect(input: &mut (impl Read + Seek)) -> Result<(Vec<Self>,Option<Self>)> {
        let len = input.seek(SeekFrom::End(0)).map_err(io)?;
        if len < START {
            return Err(DAMAGED.into());
        }
        let mut heads = Vec::with_capacity(2);
        let mut incomplete=None;
        for slot in 0..2 {
            input
                .seek(SeekFrom::Start(u64::from(slot) * STRIDE))
                .map_err(io)?;
            let mut bytes = [0; SLOT];
            input.read_exact(&mut bytes).map_err(io)?;
            if let Ok(head) = Self::parse(&bytes, slot, u64::MAX) {
                if head.root.end()?<=len{
                    heads.push(head);
                }else{
                    incomplete=Some(head);
                }
            }
        }
        heads.sort_by_key(|h| std::cmp::Reverse(h.version.generation));
        if heads.len() == 2
            && heads[0].version.generation == heads[1].version.generation
            && heads[0].root != heads[1].root
        {
            return Err(INVALID.into());
        }
        if heads.is_empty() {
            return Err("没有可验证的 MDS 2 提交记录".into());
        }
        let newer=incomplete.filter(|h|h.version.generation>heads[0].version.generation);
        Ok((heads,newer))
    }
    pub fn current(input:&mut (impl Read+Seek))->Result<(Self,Option<Self>)>{
        let (heads,tail)=Self::inspect(input)?;
        Ok((heads[0],tail))
    }
    pub fn candidates(input: &mut (impl Read + Seek)) -> Result<Vec<Self>> {
        Ok(Self::inspect(input)?.0)
    }
    pub fn read(input: &mut (impl Read + Seek)) -> Result<Self> {
        Ok(Self::candidates(input)?[0])
    }
}
