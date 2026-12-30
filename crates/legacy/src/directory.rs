//! The binary header is validated before any offset is used. No blob
//! contents or linked resources are needed to inspect the directory.

use crate::*;
use mousedraw_canvas::{Depth, MAX_LAYERS};
use std::{collections::HashSet, io::Read};

pub struct Block {
    pub offset: u64,
    pub size: usize,
    pub digest: Hash,
}

pub struct Asset {
    pub size: usize,
    pub parts: Vec<usize>,
}

pub struct Directory {
    pub root: Value,
    pub width: usize,
    pub height: usize,
    pub depth: Depth,
    pub dpi: f32,
    pub blocks: Vec<Block>,
    /// One list per physical plane. A legacy PNG plane names a single block.
    pub streams: Vec<Vec<usize>>,
    pub assets: Vec<Asset>,
    pub cover: Vec<u8>,
    pub mdraw: bool,
}

impl Directory {
    pub fn logical(&self) -> usize {
        self.streams.len() / if self.depth == Depth::Sixteen { 2 } else { 1 }
    }
}

fn word(bytes: &[u8], pos: usize) -> usize {
    u16::from_le_bytes(bytes[pos..pos + 2].try_into().unwrap()) as usize
}
fn dword(bytes: &[u8], pos: usize) -> usize {
    u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize
}

/// Account for JSON node allocations before deserializing. A long string
/// is inexpensive, a similarly sized array of tiny objects is not.
pub(crate) fn reserve_json(bytes: &[u8], budget: &mut Budget) -> Result<()> {
    let mut string = false;
    let mut escaped = false;
    let mut nodes = 1usize;
    let mut depth = 0usize;
    for &b in bytes {
        if escaped {
            escaped = false;
        } else if string && b == b'\\' {
            escaped = true;
        } else if b == b'"' {
            string = !string;
        } else if !string {
            match b {
                b'[' | b'{' => {
                    depth += 1;
                    nodes += 1;
                    if depth > 80 {
                        return Err(INVALID.into());
                    }
                }
                b']' | b'}' => depth = depth.checked_sub(1).ok_or(INVALID)?,
                b',' | b':' => nodes += 1,
                _ => {}
            }
        }
    }
    if nodes > 2_000_000 || bytes.len() > HEAD_LIMIT {
        return Err(RANGE.into());
    }
    budget.spend(bytes.len() * 3 + nodes * 96)
}

pub fn parse_json(bytes: &[u8], budget: &mut Budget) -> Result<Value> {
    reserve_json(bytes,budget)?;
    serde_json::from_slice(bytes).map_err(|_| "工程 JSON 格式无效".into())
}

pub fn open(
    source: &mut impl Read,
    total: u64,
    repair: bool,
    budget: &mut Budget,
) -> Result<Directory> {
    checked(source,total,repair,budget,None)
}

pub(crate) fn checked(
    source:&mut impl Read,total:u64,repair:bool,budget:&mut Budget,
    transfer:Option<&mousedraw_workset::Context>,
)->Result<Directory>{
    let mut prefix = [0; 12];
    source.read_exact(&mut prefix).map_err(io)?;
    let length = dword(&prefix, 8);
    let mdraw = &prefix[..8] == MDRAW;
    let size = if mdraw && (2..=(4 << 20)).contains(&length) {
        12 + length
    } else if &prefix[..8] == MAGIC && (HEADER + 2..=HEAD_LIMIT).contains(&length) {
        length
    } else {
        return Err("不是有效的 MDS 1 或 MDRAW 工程".into());
    };
    if size as u64 > total {
        return Err("工程目录被截断".into());
    }
    budget.spend(size)?;
    let mut bytes = vec![0; size];
    bytes[..12].copy_from_slice(&prefix);
    source.read_exact(&mut bytes[12..]).map_err(io)?;
    if let Some(ctx)=transfer{
        let raw=json_slice(&bytes,mdraw)?;
        crate::transfer::serialized(raw,budget.0,ctx)?;
    }
    if mdraw {
        png_directory(&bytes, total, repair, budget)
    } else {
        tile_directory(&bytes, total, repair, budget)
    }
}

/// The caller has already checked the 12-byte prefix and loaded the
/// complete directory. Compute the byte range before parsing into maps.
pub(crate) fn json_slice(bytes:&[u8],mdraw:bool)->Result<&str>{
    if bytes.len()<(if mdraw{12}else{HEADER}){return Err(INVALID.into());}
    let (at,n)=if mdraw{(12,dword(bytes,8))}else{
        (HEADER.checked_add(dword(bytes,20)).ok_or(INVALID)?,dword(bytes,16))
    };
    let raw=bytes.get(at..at.checked_add(n).ok_or(INVALID)?).ok_or(INVALID)?;
    std::str::from_utf8(raw).map_err(|_|INVALID.into())
}

fn geometry(root: &Value) -> Result<(usize, usize, usize)> {
    let width = count(&root["width"])?;
    let height = count(&root["height"])?;
    dims(width, height)?;
    let layers = root["layers"].as_array().ok_or(INVALID)?.len();
    let groups = match nonnull(root, "groups") {
        None => 0,
        Some(v) => v.as_array().ok_or(INVALID)?.len(),
    };
    if layers == 0 || layers + groups > MAX_LAYERS {
        return Err(RANGE.into());
    }
    Ok((width, height, layers))
}

fn exact_end(expected: u64, actual: u64, repair: bool) -> Result<()> {
    if expected != actual && !(repair && actual < expected) {
        return Err("工程长度与目录不一致".into());
    }
    Ok(())
}

fn png_directory(bytes: &[u8], total: u64, repair: bool, budget: &mut Budget) -> Result<Directory> {
    let mut root = parse_json(&bytes[12..], budget)?;
    let (width, height, layers) = geometry(&root)?;
    if root.get("depth").is_some_and(|v| v.as_u64() != Some(8))
        || nonnull(&root, "assets").is_some()
    {
        return Err("MDRAW 只支持 8 位 PNG 图层".into());
    }
    let dpi = root["dpi"].as_f64().map_or(72.0, |d| d as f32);
    if !(dpi.is_finite() && dpi > 0.0) {
        return Err(INVALID.into());
    }
    let raw = root["planes"].as_array().ok_or(INVALID)?;
    if !(layers..=1024).contains(&raw.len()) {
        return Err(INVALID.into());
    }
    budget.spend(raw.len() * 160)?;
    let mut offset = bytes.len() as u64;
    let mut blocks = Vec::with_capacity(raw.len());
    for plane in raw {
        let size = count(&plane["size"])?;
        let hex = plane["hash"].as_str().ok_or(INVALID)?;
        if !(33..=(320 << 20)).contains(&size)
            || hex.len() != 64
            || !hex
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        {
            return Err(INVALID.into());
        }
        let mut digest = [0; 32];
        for (i, out) in digest.iter_mut().enumerate() {
            *out = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map_err(|_| INVALID)?;
        }
        blocks.push(Block {
            offset,
            size,
            digest,
        });
        offset += size as u64;
    }
    exact_end(offset, total, repair)?;
    let streams = (0..blocks.len()).map(|i| vec![i]).collect();
    let cover = cover::data_url(&root["preview"]);
    let map = root.as_object_mut().ok_or(INVALID)?;
    map.remove("planes");
    map.remove("preview");
    Ok(Directory {
        root,
        width,
        height,
        depth: Depth::Eight,
        dpi,
        blocks,
        streams,
        assets: vec![],
        cover,
        mdraw: true,
    })
}

fn tile_directory(
    bytes: &[u8],
    total: u64,
    repair: bool,
    budget: &mut Budget,
) -> Result<Directory> {
    if crc32fast::hash(&bytes[16..]) != dword(bytes, 12) as u32 {
        return Err("MDS 目录 CRC 校验失败，不能安全定位损坏区域".into());
    }
    let json_len = dword(bytes, 16);
    let cover_len = dword(bytes, 20);
    let n = dword(bytes, 24);
    let physical = dword(bytes, 28);
    let flags = word(bytes, 34);
    if !(2..=HEAD_LIMIT).contains(&json_len)
        || cover_len > COVER_LIMIT
        || n == 0
        || n > MAX_REFS
        || !(1..=2048).contains(&physical)
        || word(bytes, 32) != SIDE
        || flags > 3
        || word(bytes, 46) != 0
    {
        return Err(INVALID.into());
    }
    let start = HEADER + cover_len;
    let mut pos = start + json_len;
    let mut root = parse_json(bytes.get(start..pos).ok_or(INVALID)?, budget)?;
    let (width, height, layers) = geometry(&root)?;
    let dpi = root["dpi"].as_f64().ok_or(INVALID)? as f32;
    if width != word(bytes, 36)
        || height != word(bytes, 38)
        || layers != word(bytes, 44)
        || !dpi.is_finite()
        || dpi <= 0.0
        || dpi.to_bits() != dword(bytes, 40) as u32
    {
        return Err(INVALID.into());
    }
    let (depth, factor) = match root.get("depth") {
        None => (Depth::Eight, 1),
        Some(v) if v.as_u64() == Some(8) => (Depth::Eight, 1),
        Some(v) if v.as_u64() == Some(16) => (Depth::Sixteen, 2),
        _ => return Err(INVALID.into()),
    };
    let assets_json = nonnull(&root, "assets");
    if flags != (factor - 1) * 2 + usize::from(assets_json.is_some())
        || !physical.is_multiple_of(factor)
        || !(layers..=1024).contains(&(physical / factor))
    {
        return Err(INVALID.into());
    }
    let count = grid(width, height);
    let mut refs = count * physical;
    if refs > MAX_REFS || bytes.len() != pos + refs * 4 + n * 36 {
        return Err(INVALID.into());
    }
    budget.spend(n * 160 + refs * 24 + cover_len + physical * 48)?;
    let mut seen = vec![false; n];
    let mut reference = |id: usize| -> Result<usize> {
        *seen.get_mut(id).ok_or(INVALID)? = true;
        Ok(id)
    };
    let mut streams = Vec::with_capacity(physical);
    for _ in 0..physical {
        let mut stream = Vec::with_capacity(count);
        for _ in 0..count {
            stream.push(reference(dword(bytes, pos))?);
            pos += 4;
        }
        streams.push(stream);
    }
    let mut assets = Vec::new();
    if let Some(items) = assets_json {
        let items = items.as_array().ok_or(INVALID)?;
        let max = if root.pointer("/extra/nai").is_some_and(|v| v.is_object()) {
            2048
        } else {
            512
        };
        if items.is_empty() || items.len() > max {
            return Err(INVALID.into());
        }
        let mut size_sum = 0usize;
        for item in items {
            let size = crate::count(&item["size"])?;
            let parts = item["parts"].as_array().ok_or(INVALID)?;
            refs += parts.len();
            size_sum = size_sum.checked_add(size).ok_or(RANGE)?;
            if size < 2 || size_sum > ASSET_LIMIT || parts.is_empty() || refs > MAX_REFS {
                return Err(INVALID.into());
            }
            let parts = parts
                .iter()
                .map(|v| reference(crate::count(v)?))
                .collect::<Result<_>>()?;
            assets.push(Asset { size, parts });
        }
    }
    if n > refs || seen.contains(&false) {
        return Err("MDS 目录含未引用的数据块".into());
    }
    let mut blocks = Vec::with_capacity(n);
    let mut hashes = HashSet::with_capacity(n);
    let mut offset = bytes.len() as u64;
    for _ in 0..n {
        let size = dword(bytes, pos);
        let digest: Hash = bytes[pos + 4..pos + 36].try_into().unwrap();
        if !(2..=MAX_BLOCK).contains(&size) || !hashes.insert(digest) {
            return Err("MDS 块长无效或摘要重复".into());
        }
        blocks.push(Block {
            offset,
            size,
            digest,
        });
        offset += size as u64;
        pos += 36;
    }
    exact_end(offset, total, repair)?;
    for entry in &assets {
        if entry
            .parts
            .iter()
            .map(|&i| blocks[i].size as u64)
            .sum::<u64>()
            != entry.size as u64
        {
            return Err("附件长度与分块不一致".into());
        }
    }
    root.as_object_mut().ok_or(INVALID)?.remove("assets");
    Ok(Directory {
        root,
        width,
        height,
        depth,
        dpi,
        blocks,
        streams,
        assets,
        cover: bytes[HEADER..start].to_vec(),
        mdraw: false,
    })
}
