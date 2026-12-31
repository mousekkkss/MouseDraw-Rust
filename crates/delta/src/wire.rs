use crate::{
    Digest, INVALID, LARGE, Result,
    cells::{self, Key},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::borrow::Cow;
use postcard::{Error, ser_flavors::Flavor};

// Check canonical postcard output directly against the borrowed message.
// A mismatch or an unconsumed byte is still a hard failure.
struct Expected<'a>(&'a [u8]);

impl Flavor for Expected<'_> {
    type Output = ();

    #[inline]
    fn try_push(&mut self, byte: u8) -> postcard::Result<()> {
        self.try_extend(std::slice::from_ref(&byte))
    }
    #[inline]
    fn try_extend(&mut self, bytes: &[u8]) -> postcard::Result<()> {
        self.0 = self.0.strip_prefix(bytes).ok_or(Error::SerializeBufferFull)?;
        Ok(())
    }
    fn finalize(self) -> postcard::Result<()> {
        if self.0.is_empty() { Ok(()) } else { Err(Error::SerializeBufferFull) }
    }
}

pub(super) fn pack<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    postcard::to_allocvec(value).map_err(|_| INVALID.into())
}

pub(super) fn unpack<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    let (value, rest) = postcard::take_from_bytes(bytes).map_err(|_| INVALID)?;
    if !rest.is_empty() {
        return Err(INVALID.into());
    }
    Ok(value)
}

pub(super) fn encode<T: Serialize>(value: &T, budget: usize) -> Result<Vec<u8>> {
    let bytes = pack(value)?;
    if bytes.len() > budget {
        return Err(LARGE.into());
    }
    Ok(bytes)
}

pub(super) fn decode<T: DeserializeOwned + Serialize>(bytes: &[u8], budget: usize) -> Result<T> {
    if bytes.len() > budget || bytes.len() > MAX_WIRE {
        return Err(LARGE.into());
    }
    let value: T = unpack(bytes)?;
    postcard::serialize_with_flavor(&value, Expected(bytes)).map_err(|_| INVALID)?;
    Ok(value)
}

const MAX_WIRE: usize = 256 << 20;

pub(super) struct Limit {
    left: usize,
}

impl Limit {
    pub fn new(bytes: usize) -> Result<Self> {
        if bytes == 0 {
            return Err(LARGE.into());
        }
        Ok(Self {
            left: bytes.min(MAX_WIRE),
        })
    }
    pub fn charge(&mut self, n: usize) -> Result<()> {
        self.left = self.left.checked_sub(n).ok_or(LARGE)?;
        Ok(())
    }
    pub fn key(&mut self, key: &Key, overhead: usize) -> Result<()> {
        key.check()?;
        self.charge(overhead + key.size())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub(super) struct Block {
    pub hash: Digest,
    raw: u32,
    codec: u8,
    crc: u32,
    #[serde(with = "serde_bytes")]
    bytes: Vec<u8>,
}

/// One scratch area per patch. Keeping compress_vec's worst-case allocation
/// on every small edit can pin more memory than all transmitted pages.
pub(super) struct Packer {
    encoder: snap::raw::Encoder,
    packed: Vec<u8>,
}

impl Packer {
    pub fn new() -> Self {
        Self { encoder: snap::raw::Encoder::new(), packed: Vec::new() }
    }

    pub fn make(&mut self, key: &Key, hash: Digest, raw: Cow<'_, [u8]>, limit: &mut Limit) -> Result<Block> {
        key.check_len(raw.len())?;
        limit.charge(raw.len())?;
        let unit = match key {
            Key::Pixels(..) | Key::Mask(..) | Key::Channel(..) => 8,
            Key::Coverage(_) => 2,
            _ => 0,
        };
        let n = raw.len() as u32;
        let (codec, bytes) = if unit != 0 && raw.chunks_exact(unit).all(|s| s == &raw[..unit]) {
            (2, raw[..unit].to_vec())
        } else if raw.len() > 32 {
            let size = snap::raw::max_compress_len(raw.len());
            if self.packed.len() < size {
                self.packed.try_reserve_exact(size - self.packed.len()).map_err(|_| LARGE)?;
                self.packed.resize(size, 0);
            }
            let used = self.encoder.compress(&raw, &mut self.packed).map_err(|_| INVALID)?;
            let packed = &self.packed[..used];
            if key.is_page()
                && let Some(runs) = sparse(&raw, packed.len().min(raw.len()))
            {
                (3, runs)
            } else if packed.len() < raw.len() {
                (1, packed.to_vec())
            } else {
                (0, raw.into_owned())
            }
        } else {
            (0, raw.into_owned())
        };
        Ok(Block {
            hash,
            raw: n,
            codec,
            crc: crc32fast::hash(&bytes),
            bytes,
        })
    }
}

impl Block {
    pub fn checked_raw<'a>(&'a self, key: &Key, limit: &mut Limit) -> Result<Cow<'a, [u8]>> {
        let n = self.raw as usize;
        key.check_len(n)?;
        limit.charge(n)?;
        if self.bytes.len() > n || crc32fast::hash(&self.bytes) != self.crc {
            return Err(INVALID.into());
        }
        let raw = match self.codec {
            0 if self.bytes.len() == n => Cow::Borrowed(self.bytes.as_slice()),
            1 if self.bytes.len() < n => {
                if snap::raw::decompress_len(&self.bytes).map_err(|_| INVALID)? != n {
                    return Err(INVALID.into());
                }
                let mut data = vec![0; n];
                let written = snap::raw::Decoder::new()
                    .decompress(&self.bytes, &mut data)
                    .map_err(|_| INVALID)?;
                if written != n {
                    return Err(INVALID.into());
                }
                Cow::Owned(data)
            }
            2 if key.is_page() => {
                let unit = if matches!(key, Key::Coverage(_)) {
                    2
                } else {
                    8
                };
                if self.bytes.len() != unit {
                    return Err(INVALID.into());
                }
                Cow::Owned(self.bytes.repeat(n / unit))
            }
            3 if key.is_page() && !self.bytes.is_empty() && self.bytes.len() < n => {
                let mut out = vec![0; n];
                let mut input = self.bytes.as_slice();
                let mut previous = 0;
                while !input.is_empty() {
                    let header = input.get(..8).ok_or(INVALID)?;
                    let offset = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
                    let count = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
                    let end = offset.checked_add(count).ok_or(INVALID)?;
                    if offset < previous || count == 0 || end > n || count > input.len() - 8 {
                        return Err(INVALID.into());
                    }
                    input = &input[8..];
                    if input[..count].contains(&0) {
                        return Err(INVALID.into());
                    }
                    out[offset..end].copy_from_slice(&input[..count]);
                    input = &input[count..];
                    previous = end;
                }
                Cow::Owned(out)
            }
            _ => return Err(INVALID.into()),
        };
        if cells::hash(&raw) != self.hash {
            return Err(INVALID.into());
        }
        Ok(raw)
    }
}

// Tiny isolated edits leave a mostly-zero page or XOR witness. A short
// list of literal runs avoids thousands of repeated Snappy copy commands.
fn sparse(raw: &[u8], max: usize) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut at = 0;
    while at < raw.len() {
        if raw[at] == 0 {
            at += 1;
            continue;
        }
        if bytes.len() + 9 >= max {
            return None;
        }
        let start = at;
        while at < raw.len() && raw[at] != 0 {
            at += 1;
        }
        if bytes.len() + 8 + at - start >= max {
            return None;
        }
        bytes.extend_from_slice(&(start as u32).to_le_bytes());
        bytes.extend_from_slice(&((at - start) as u32).to_le_bytes());
        bytes.extend_from_slice(&raw[start..at]);
    }
    (!bytes.is_empty()).then_some(bytes)
}
