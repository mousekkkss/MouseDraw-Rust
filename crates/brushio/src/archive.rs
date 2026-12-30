use super::{Batch, Budget, MIB, Parse, Problem, debit, mask, settings, title};
use mask::Use;
use mousedraw_ink::Texture;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};
use zip::ZipArchive;

const BAD: &str = "笔刷包目录损坏或使用不支持的 ZIP 结构";

pub(crate) fn safe(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 640
        && !path
            .chars()
            .any(|c| c.is_control() || matches!(c, ':' | '\\'))
        && path
            .strip_suffix('/')
            .unwrap_or(path)
            .split('/')
            .all(|part| {
                !matches!(
                    part,
                    "" | "." | ".." | "__proto__" | "prototype" | "constructor"
                )
            })
}

fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

fn is_preview(path: &str) -> bool {
    let base = leaf(path).split('.').next().unwrap_or_default();
    path.starts_with("__MACOSX/")
        || leaf(path) == ".DS_Store"
        || base.eq_ignore_ascii_case("preview")
        || base.eq_ignore_ascii_case("thumbnail")
}

/// Validate a selected resource before asking any resolver, including the
/// empty resolver used by a standalone JSON record or desktop backup.
/// A pack and its parent must look up exactly the same normalized name.
pub(crate) struct AssetRef<'a>(Cow<'a, str>);

impl<'a> AssetRef<'a> {
    pub(crate) fn parse(reference: &'a str) -> Parse<Self> {
        const INVALID: &str = "笔刷素材引用路径无效";
        let path = reference.strip_prefix("./")
            .or_else(|| reference.strip_prefix(".\\"))
            .unwrap_or(reference);
        if path.len() > 640 {
            return Err(INVALID.into());
        }
        let name = if path.contains('\\') {
            Cow::Owned(path.replace('\\', "/"))
        } else {
            Cow::Borrowed(path)
        };
        if !safe(&name) || is_preview(&name) || name.ends_with('/') {
            return Err(INVALID.into());
        }
        Ok(Self(name))
    }
}

fn u16_at(bytes: &[u8], pos: usize) -> Parse<usize> {
    let pair = bytes.get(pos..pos + 2).ok_or(BAD)?;
    Ok(u16::from_le_bytes([pair[0], pair[1]]) as usize)
}

fn u32_at(bytes: &[u8], pos: usize) -> Parse<usize> {
    let v = bytes.get(pos..pos + 4).ok_or(BAD)?;
    Ok(u32::from_le_bytes([v[0], v[1], v[2], v[3]]) as usize)
}

fn u64_at(bytes: &[u8], pos: usize) -> Parse<usize> {
    let v = bytes.get(pos..pos + 8).ok_or(BAD)?;
    usize::try_from(u64::from_le_bytes(v.try_into().map_err(|_| BAD)?)).map_err(|_| BAD.into())
}

/// Some small PRBR files carry a ZIP64 end record despite having only small
/// entries. Support that trailer without admitting split or giant archives.
fn central(bytes: &[u8], end: usize) -> Parse<(usize, usize, usize)> {
    if u32_at(bytes, end + 4)? != 0 {
        return Err(BAD.into());
    }
    let disk_count = u16_at(bytes, end + 8)?;
    let count = u16_at(bytes, end + 10)?;
    let len = u32_at(bytes, end + 12)?;
    let base = u32_at(bytes, end + 16)?;
    if base.checked_add(len) == Some(end) && disk_count == count {
        return Ok((count, base, end));
    }
    let start = end.checked_sub(76).ok_or(BAD)?;
    let tail = &bytes[start..end];
    if !tail.starts_with(b"PK\x06\x06")
        || u64_at(tail, 4)? != 44
        || u64_at(tail, 16)? != 0
        || !tail[56..].starts_with(b"PK\x06\x07")
        || u32_at(tail, 60)? != 0
        || u64_at(tail, 64)? != start
        || u32_at(tail, 72)? != 1
    {
        return Err(BAD.into());
    }
    let total = u64_at(tail, 32)?;
    let size = u64_at(tail, 40)?;
    let pos = u64_at(tail, 48)?;
    if total != u64_at(tail, 24)?
        || pos.checked_add(size) != Some(start)
        || [disk_count, count]
            .into_iter()
            .any(|v| v != total && v != u16::MAX as usize)
        || (len != size && len != u32::MAX as usize)
        || (base != pos && base != u32::MAX as usize)
    {
        return Err(BAD.into());
    }
    Ok((total, pos, start))
}

/// Bound the complete central directory before constructing the ZIP reader.
/// Restrict this interchange format to one disk, 32-bit entry lengths, distinct
/// canonical paths and disjoint payloads. No entries are extracted to disk.
fn directory(bytes: &[u8], budget: &mut Budget) -> Parse<Vec<String>> {
    if !bytes.starts_with(b"PK\x03\x04") || bytes.len() < 22 {
        return Err("未找到笔刷 ZIP 文件头".into());
    }
    let end = (bytes.len().saturating_sub(65557)..=bytes.len() - 22)
        .rev()
        .find(|&pos| {
            bytes[pos..].starts_with(b"PK\x05\x06")
                && u16_at(bytes, pos + 20).ok() == Some(bytes.len() - pos - 22)
        })
        .ok_or(BAD)?;
    let (count, base, end) = central(bytes, end)?;
    debit(&mut budget.files, count, "笔刷包内文件总数过多")?;
    if end.saturating_sub(base) > 4 * MIB {
        return Err(BAD.into());
    }
    let mut cursor = base;
    let mut paths = BTreeSet::new();
    let mut names = Vec::with_capacity(count);
    let mut spans = Vec::with_capacity(count);
    for _ in 0..count {
        let header = bytes.get(cursor..end).ok_or(BAD)?;
        if !header.starts_with(b"PK\x01\x02") || header.len() < 46 {
            return Err(BAD.into());
        }
        let n = u16_at(header, 28)?;
        let name_bytes = header.get(46..46 + n).ok_or(BAD)?;
        let name = std::str::from_utf8(name_bytes).map_err(|_| BAD)?;
        if !safe(name) || !paths.insert(name) {
            return Err("笔刷包包含不安全路径或重复文件名".into());
        }
        let flags = u16_at(header, 8)?;
        let compression = u16_at(header, 10)?;
        if flags & 0x41 != 0 || !matches!(compression, 0 | 8) || u16_at(header, 34)? != 0 {
            return Err("笔刷包仅支持未加密的存储或 Deflate 条目".into());
        }
        let start = u32_at(header, 42)?;
        let local = bytes.get(start..base).ok_or(BAD)?;
        if !local.starts_with(b"PK\x03\x04")
            || local.get(30..30 + n) != Some(name_bytes)
            || u16_at(local, 26)? != n
            || u16_at(local, 6)? != flags
            || u16_at(local, 8)? != compression
        {
            return Err(BAD.into());
        }
        let offset = 30 + n + u16_at(local, 28)?;
        let span = offset.checked_add(u32_at(header, 20)?).ok_or(BAD)?;
        if span > local.len() {
            return Err(BAD.into());
        }
        spans.push((start, start + span));
        let expanded = u32_at(header, 24)?;
        let max = if leaf(name).eq_ignore_ascii_case("properties.json")
            || leaf(name).eq_ignore_ascii_case("index.json")
        {
            MIB
        } else if name.to_ascii_lowercase().ends_with(".sut") {
            40 * MIB
        } else {
            24 * MIB
        };
        if expanded > max {
            return Err(Problem::Limit("笔刷包内单项尺寸过大"));
        }
        debit(&mut budget.expanded, expanded, "笔刷包的累计解压尺寸超限")?;
        cursor += 46 + n + u16_at(header, 30)? + u16_at(header, 32)?;
        names.push(name.to_string());
    }
    spans.sort_unstable();
    if cursor != end || spans.windows(2).any(|w| w[0].1 > w[1].0) {
        return Err(BAD.into());
    }
    Ok(names)
}

pub(crate) struct Pack<'a> {
    archive: ZipArchive<Cursor<&'a [u8]>>,
    pub(crate) names: Vec<String>,
    cache: BTreeMap<(usize, Use, bool), Parse<Texture>>,
}

impl<'a> Pack<'a> {
    pub(crate) fn open(bytes: &'a [u8], budget: &mut Budget) -> Parse<Self> {
        let names = directory(bytes, budget)?;
        let archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| BAD)?;
        if archive.len() != names.len() {
            return Err(BAD.into());
        }
        Ok(Self {
            archive,
            names,
            cache: BTreeMap::new(),
        })
    }

    pub(crate) fn read(&mut self, index: usize) -> Parse<Vec<u8>> {
        let file = self.archive.by_index(index).map_err(|_| BAD)?;
        if file.name_raw() != self.names.get(index).ok_or(BAD)?.as_bytes() {
            return Err(BAD.into());
        }
        let len = usize::try_from(file.size()).map_err(|_| BAD)?;
        if len > 40 * MIB {
            return Err(Problem::Limit("单项解压长度超限"));
        }
        let mut decoded = Vec::with_capacity(len.min(65536));
        file.take(len as u64 + 1)
            .read_to_end(&mut decoded)
            .map_err(|_| "笔刷包解压或校验失败")?;
        if decoded.len() != len {
            return Err("笔刷包实际长度与目录不一致".into());
        }
        Ok(decoded)
    }

    fn group(&mut self, budget: &mut Budget) -> Parse<Option<String>> {
        let Some(i) = self
            .names
            .iter()
            .position(|n| leaf(n).eq_ignore_ascii_case("index.json"))
        else {
            return Ok(None);
        };
        let properties = match settings::json(&self.read(i)?, budget) {
            Ok(v) => v,
            Err(Problem::Invalid(_)) => return Ok(None),
            Err(limit) => return Err(limit),
        };
        Ok(["display-name", "name", "title", "groupName"]
            .iter()
            .find_map(|&key| title(settings::text(&properties, key))))
    }

    fn locate(&self, reference: &str, directory: &str) -> Option<usize> {
        let beside = format!("{directory}{reference}");
        for wanted in [beside.as_str(), reference] {
            if let Some(i) = self.names.iter().position(|name| name == wanted) {
                return Some(i);
            }
        }
        let base = leaf(reference);
        let mut matches = self.names.iter().enumerate().filter(|(_, name)| {
            let file = leaf(name);
            !is_preview(name)
                && (file == base
                    || file.rsplit_once('.').is_some_and(|(stem, ext)| {
                        stem == base
                            && matches!(
                                ext.to_ascii_lowercase().as_str(),
                                "png" | "webp" | "jpeg" | "jpg"
                            )
                    }))
        });
        let (index, _) = matches.next()?;
        matches.next().is_none().then_some(index)
    }

    fn resolve(
        &mut self,
        reference: &AssetRef<'_>,
        dir: &str,
        role: Use,
        invert: bool,
        budget: &mut Budget,
    ) -> Parse<Option<Texture>> {
        let Some(index) = self.locate(&reference.0, dir) else {
            return Ok(None);
        };
        let key = (index, role, invert);
        if let Some(mask) = self.cache.get(&key) {
            return mask.clone().map(Some);
        }
        let image = self
            .read(index)
            .and_then(|bytes| mask::decode(&bytes, role, invert, budget));
        self.cache.insert(key, image.clone());
        image.map(Some)
    }
}

fn unpack(
    pack: &mut Pack<'_>,
    mut parent: Option<&mut Pack<'_>>,
    inherited: Option<String>,
    budget: &mut Budget,
    batch: &mut Batch,
) -> Parse<()> {
    let group = pack.group(budget)?.or(inherited);
    for index in 0..pack.names.len() {
        let name = pack.names[index].clone();
        if name.ends_with('/') || is_preview(&name) {
            continue;
        }
        let file = leaf(&name);
        let dir = &name[..name.len() - file.len()];
        let category = group
            .clone()
            .or_else(|| title(&dir.trim_end_matches('/').replace('/', " / ")));
        if file.eq_ignore_ascii_case("properties.json") {
            budget.candidate()?;
            let result = pack
                .read(index)
                .and_then(|raw| settings::json(&raw, budget))
                .and_then(|value| {
                    settings::painter(&value, budget, |path, role, invert, budget| {
                        let local = pack.resolve(path, dir, role, invert, budget)?;
                        if local.is_none()
                            && let Some(outer) = parent.as_deref_mut()
                        {
                            return outer.resolve(path, dir, role, invert, budget);
                        }
                        Ok(local)
                    })
                });
            batch.add(result.map(|mut preset| {
                preset.group = category;
                preset
            }))?;
        } else if parent.is_none()
            && (file.to_ascii_lowercase().ends_with(".prbr") || !file.contains('.'))
        {
            let data = pack.read(index)?;
            if !data.starts_with(b"PK\x03\x04") && !file.contains('.') {
                continue;
            }
            let before = batch.accepted.len() + batch.rejected;
            match Pack::open(&data, budget) {
                Ok(mut nested) => unpack(&mut nested, Some(pack), category, budget, batch)?,
                Err(Problem::Invalid(reason)) => batch.skip(reason),
                Err(limit) => return Err(limit),
            }
            if batch.accepted.len() + batch.rejected == before {
                batch.skip("子笔刷缺少属性");
            }
        }
    }
    Ok(())
}

pub(crate) fn painter(bytes: &[u8], budget: &mut Budget, batch: &mut Batch) -> Parse<()> {
    let mut pack = Pack::open(bytes, budget)?;
    unpack(&mut pack, None, None, budget, batch)
}
