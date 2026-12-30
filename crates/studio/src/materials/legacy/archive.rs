//! The picker supplies a regular file. Never unpack an archive path to disk.
use super::{Context, MIB, Pack};
use mousedraw_brushio::MAX_FILE_BYTES;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};
use zip::{CompressionMethod, ZipArchive};

const INVALID: &str = "素材 ZIP 目录或压缩数据损坏，请选择完整的独立 ZIP 文件";
const LIMIT: &str = "素材 ZIP 超出安全上限，请将素材分成多个独立 ZIP 文件";
const MAX_TOTAL: u64 = 1024 * MIB as u64;
const MAX_FILES: usize = 8192;

// Bound the reader's central directory allocation before constructing ZipArchive.
// These packs are independent single-disk archives, never spanned volumes.
fn directory(file: &mut File) -> Result<(usize, usize), String> {
    let size = file.metadata().map_err(|_| INVALID)?.len();
    if !(22..=MAX_TOTAL).contains(&size) {
        return Err(LIMIT.into());
    }
    let tail = size.min(65557);
    file.seek(SeekFrom::End(-(tail as i64))).map_err(|_| INVALID)?;
    let mut bytes = vec![0; tail as usize];
    file.read_exact(&mut bytes).map_err(|_| INVALID)?;
    let short = |s: &[u8]| usize::from(u16::from_le_bytes([s[0], s[1]]));
    let pos = (0..=bytes.len() - 22)
        .rev()
        .find(|&i| bytes[i..].starts_with(b"PK\x05\x06")
            && short(&bytes[i + 20..]) == bytes.len() - 22 - i)
        .ok_or(INVALID)?;
    let end = &bytes[pos..];
    let count = short(&end[10..]);
    let length = u32::from_le_bytes(end[12..16].try_into().unwrap()) as usize;
    let offset = u32::from_le_bytes(end[16..20].try_into().unwrap());
    if !(1..=MAX_FILES).contains(&count) || length > 4 * MIB {
        return Err(LIMIT.into());
    }
    if end[4..8] != [0; 4] || short(&end[8..]) != count || length < 46 * count
        || u64::from(offset) + length as u64 != size - tail + pos as u64
        || (pos >= 20 && bytes[pos - 20..].starts_with(b"PK\x06\x07"))
    {
        return Err(INVALID.into());
    }
    file.rewind().map_err(|_| INVALID)?;
    Ok((count, length))
}

fn canonical(name: &str) -> Result<Option<(String, String)>, String> {
    let path = name.replace('\\', "/").to_ascii_lowercase();
    let path = path.strip_prefix("./").unwrap_or(&path).trim_end_matches('/');
    if path.len() > 1024 || path.contains(':') || path.chars().any(char::is_control)
        || path.split('/').any(|part| matches!(part, "" | ".." | "."))
    {
        return Err("素材 ZIP 包含无效路径".into());
    }
    // An Assets/ folder and a longer release prefix work identically. A
    // catalogue cannot cross-reference a different tree with matching names.
    let mut parts = path.rsplitn(4, '/');
    let leaf = parts.next().ok_or(INVALID)?;
    let parent = parts.next().unwrap_or_default();
    let grandparent = parts.next().unwrap_or_default();
    let n = match (grandparent, parent, leaf) {
        (_, _, "preview-map.json") => 1,
        (_, "prbr", _) => 2,
        (_, "packs", file) if file.ends_with(".przp") || file.ends_with(".json") => 2,
        (_, "downloads" | "decals" | "materials", "catalog.json") => 2,
        (_, "downloads", "brushes.json") => 2,
        ("materials" | "decals", "image" | "preview", _) => 3,
        ("downloads", "brush" | "preview", _) => 3,
        _ => return Ok(None),
    };
    let key = path.rsplit('/').take(n).map(str::len).sum::<usize>() + n - 1;
    let (base, key) = path.split_at(path.len() - key);
    Ok(Some((base.into(), key.into())))
}

#[derive(Clone, Copy)]
struct Entry {
    index: usize,
    bytes: usize,
}

pub(super) struct Package {
    archive: ZipArchive<File>,
    index: BTreeMap<String, Entry>,
    pub(super) cost: usize,
}

impl Package {
    pub(super) fn open(path: &Path, budget: usize, ctx: &Context) -> Result<Self, String> {
        if !path.symlink_metadata().map_err(|_| INVALID)?.is_file() {
            return Err("请选择普通素材 ZIP 文件".into());
        }
        let mut file = File::open(path).map_err(|_| "无法读取素材 ZIP 文件")?;
        let (count, length) = directory(&mut file)?;
        let cost = 2 * MIB + count * 1536 + length * 3;
        if cost > budget / 2 {
            return Err(LIMIT.into());
        }
        let mut archive = ZipArchive::new(file).map_err(|_| INVALID)?;
        if archive.len() != count {
            return Err(INVALID.into());
        }
        let mut index = BTreeMap::new();
        let mut roots = BTreeMap::<String, String>::new();
        let mut total = 0u64;
        let mut spans = Vec::new();
        for i in 0..count {
            if i % 64 == 0 {
                ctx.checkpoint()?;
            }
            let file = archive.by_index(i).map_err(|_| INVALID)?;
            if file.is_symlink() || !matches!(file.compression(),
                CompressionMethod::Stored | CompressionMethod::Deflated) {
                return Err(INVALID.into());
            }
            let name = file.name();
            if name == "./" || name == ".\\" {
                continue;
            }
            let Some((base, key)) = canonical(name)? else {
                continue;
            };
            if file.is_dir() || name.ends_with('\\') {
                continue;
            }
            let family = key.split('/').next().ok_or(INVALID)?.to_owned();
            if roots.get(&family).is_some_and(|old| old != &base) {
                return Err("同一分类的素材和索引分属多个路径，请分别打包".into());
            }
            roots.insert(family, base);
            let bytes = usize::try_from(file.size()).map_err(|_| LIMIT)?;
            total = total.checked_add(file.size()).ok_or(LIMIT)?;
            let max = if key.starts_with("packs/") { MAX_FILE_BYTES } else { 64 * MIB };
            if bytes > max || total > MAX_TOTAL || file.compressed_size() > MAX_TOTAL {
                return Err(LIMIT.into());
            }
            if index.insert(key, Entry { index: i, bytes }).is_some() {
                return Err("素材 ZIP 中存在重名文件".into());
            }
            spans.push((file.header_start(),
                file.data_start().checked_add(file.compressed_size()).ok_or(INVALID)?));
        }
        spans.sort_unstable();
        if spans.windows(2).any(|w| w[0].1 > w[1].0) {
            return Err(INVALID.into());
        }
        Ok(Self { archive, index, cost })
    }

    pub(super) fn has(&self, key: &str) -> bool {
        self.index.contains_key(key)
    }

    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        self.index.keys().map(String::as_str)
    }

    fn entry(&self, key: &str, max: usize) -> Result<Entry, String> {
        let entry = *self.index.get(key).ok_or(INVALID)?;
        if entry.bytes == 0 || entry.bytes > max {
            return Err(LIMIT.into());
        }
        Ok(entry)
    }

    fn chunks(
        &mut self, entry: Entry, ctx: &Context, mut visit: impl FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut file = self.archive.by_index(entry.index).map_err(|_| INVALID)?;
        let mut buf = [0u8; 32 * 1024];
        let mut remaining = entry.bytes;
        let mut next = 0;
        loop {
            if next == 0 {
                ctx.checkpoint()?;
                next = MIB;
            }
            let n = file.read(&mut buf).map_err(|_| INVALID)?;
            if n == 0 {
                return if remaining == 0 { Ok(()) } else { Err(INVALID.into()) };
            }
            remaining = remaining.checked_sub(n).ok_or(INVALID)?;
            next = next.saturating_sub(n);
            visit(&buf[..n])?;
        }
    }

    pub(super) fn read(
        &mut self, key: &str, max: usize, ctx: &Context,
    ) -> Result<Vec<u8>, String> {
        let entry = self.entry(key, max)?;
        let mut bytes = Vec::with_capacity(entry.bytes);
        self.chunks(entry, ctx, |part| {
            bytes.extend_from_slice(part);
            Ok(())
        })?;
        Ok(bytes)
    }

    /// Brush payloads are only streamed through SHA-256, never opened by a
    /// preset parser, recorded as a new brush or published as image data.
    pub(super) fn fingerprint(
        &mut self, key: &str, ctx: &Context,
    ) -> Result<(String, usize), String> {
        let entry = self.entry(key, 64 * MIB)?;
        let mut hash = Sha256::new();
        self.chunks(entry, ctx, |part| {
            hash.update(part);
            Ok(())
        })?;
        Ok((format!("{:x}", hash.finalize()), entry.bytes))
    }

    pub(super) fn bundle(
        &mut self, key: &str, data: &Path, ctx: &Context,
    ) -> Result<Pack, String> {
        const DISK: &str = "无法暂存笔刷包，请检查本机可用空间";
        let suffix = match key.rsplit_once('.') {
            Some((_, "przp")) => ".przp",
            Some((_, "json")) => ".json",
            _ => return Err(INVALID.into()),
        };
        let entry = self.entry(key, MAX_FILE_BYTES)?;
        let mut file = tempfile::Builder::new().suffix(suffix)
            .tempfile_in(data).map_err(|_| DISK)?;
        let mut hash = Sha256::new();
        self.chunks(entry, ctx, |part| {
            hash.update(part);
            file.write_all(part).map_err(|_| DISK.into())
        })?;
        file.flush().map_err(|_| DISK)?;
        Ok(Pack {
            hash: format!("{:x}", hash.finalize()),
            path: file.into_temp_path(),
        })
    }
}
