//! Static LevelDB snapshot reader. Only CURRENT's active MANIFEST and its
//! tables and recovery logs contribute. No lock acquisition, repairs,
//! background compaction or directory writes. Keep the highest sequence,
//! including tombstones, before passing any records to the brush decoder.
use super::*;
use std::borrow::Cow;

const BAD: &str = "旧版数据库不完整、已损坏或版本不受支持";
const LARGE: &str = "旧版数据库超出单次迁移预算，请改用笔刷导出文件";
const MAX_VALUE: usize = 32 * MIB;
const MAGIC: u64 = 0xdb47_7524_8b80_fb57;
const MAX_SEQUENCE: u64 = (1_u64 << 56) - 1;

pub(super) struct Bytes<'a>(pub(super) &'a [u8]);

impl<'a> Bytes<'a> {
    pub(super) fn take(&mut self, n: usize) -> Parse<&'a [u8]> {
        let (part, tail) = self.0.split_at_checked(n).ok_or(BAD)?;
        self.0 = tail;
        Ok(part)
    }

    pub(super) fn byte(&mut self) -> Parse<u8> {
        Ok(self.take(1)?[0])
    }

    pub(super) fn u32(&mut self) -> Parse<u32> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().map_err(|_| BAD)?,
        ))
    }

    pub(super) fn u64(&mut self) -> Parse<u64> {
        Ok(u64::from_le_bytes(
            self.take(8)?.try_into().map_err(|_| BAD)?,
        ))
    }

    pub(super) fn var(&mut self) -> Parse<u64> {
        let mut v = 0;
        for shift in (0..=63).step_by(7) {
            let b = self.byte()?;
            if shift == 63 && b > 1 {
                return Err(BAD.into());
            }
            v |= u64::from(b & 127) << shift;
            if b < 128 {
                return Ok(v);
            }
        }
        Err(BAD.into())
    }

    pub(super) fn size(&mut self) -> Parse<usize> {
        usize::try_from(self.var()?).map_err(|_| BAD.into())
    }

    pub(super) fn span(&mut self) -> Parse<&'a [u8]> {
        let len = self.size()?;
        self.take(len)
    }

    fn handle(&mut self) -> Parse<(usize, usize)> {
        Ok((self.size()?, self.size()?))
    }
}

pub(super) fn snappy(data: &[u8], budget: &mut Budget) -> Parse<Vec<u8>> {
    let len = snap::raw::decompress_len(data).map_err(|_| BAD)?;
    if len > MAX_VALUE {
        return Err(Problem::Limit(LARGE));
    }
    debit(&mut budget.expanded, len, LARGE)?;
    snap::raw::Decoder::new()
        .decompress_vec(data)
        .map_err(|_| BAD.into())
}

fn masked(data: &[u8]) -> u32 {
    crc32c::crc32c(data)
        .rotate_right(15)
        .wrapping_add(0xa282_ead8)
}

fn log(bytes: &[u8], mut record: impl FnMut(&[u8]) -> Parse<()>) -> Parse<()> {
    let mut partial: Option<Vec<u8>> = None;
    for block in bytes.chunks(32768) {
        let mut data = Bytes(block);
        while data.0.len() >= 7 {
            let rest = data.0;
            let crc = data.u32()?;
            let len = u16::from_le_bytes(data.take(2)?.try_into().map_err(|_| BAD)?) as usize;
            let class = data.byte()?;
            if class == 0 && rest.iter().all(|&x| x == 0) {
                data.0 = &[];
                break;
            }
            let raw = data.take(len)?;
            if masked(&rest[6..7 + len]) != crc {
                return Err(BAD.into());
            }
            match class {
                1 if partial.is_none() => record(raw)?,
                2 if partial.is_none() => partial = Some(raw.to_vec()),
                3 | 4 => {
                    let buf = partial.as_mut().ok_or(BAD)?;
                    if buf.len() + raw.len() > MAX_VALUE {
                        return Err(Problem::Limit(LARGE));
                    }
                    buf.extend_from_slice(raw);
                    if class == 4 {
                        record(buf)?;
                        partial = None;
                    }
                }
                _ => return Err(BAD.into()),
            }
        }
        if data.0.iter().any(|&x| x != 0) {
            return Err(BAD.into());
        }
    }
    if partial.is_some() {
        return Err(BAD.into());
    }
    Ok(())
}

#[derive(Default)]
struct Version {
    tables: BTreeMap<u64, usize>,
    current: Option<u64>,
    previous: u64,
    comparator: bool,
}

fn version(data: &[u8], budget: &mut Budget) -> Parse<Version> {
    let mut v = Version::default();
    log(data, |record| {
        let mut bytes = Bytes(record);
        while !bytes.0.is_empty() {
            debit(&mut budget.metadata, 1, LARGE)?;
            match bytes.var()? {
                1 => {
                    let cmp = bytes.span()?;
                    if cmp != b"idb_cmp1" && cmp != b"leveldb.BytewiseComparator" {
                        return Err(BAD.into());
                    }
                    v.comparator = true;
                }
                2 => v.current = Some(bytes.var()?),
                3 | 4 => {
                    bytes.var()?;
                }
                5 => {
                    bytes.var()?;
                    bytes.span()?;
                }
                6 => {
                    bytes.var()?;
                    v.tables.remove(&bytes.var()?);
                }
                7 => {
                    bytes.var()?;
                    let number = bytes.var()?;
                    let size = bytes.size()?;
                    bytes.span()?;
                    bytes.span()?;
                    v.tables.insert(number, size);
                }
                9 => v.previous = bytes.var()?,
                _ => return Err(BAD.into()),
            }
        }
        Ok(())
    })?;
    if !v.comparator || v.current.is_none() {
        return Err(BAD.into());
    }
    Ok(v)
}

fn block<'a>(
    data: &'a [u8],
    (pos, len): (usize, usize),
    budget: &mut Budget,
) -> Parse<Cow<'a, [u8]>> {
    let mut bytes = Bytes(data.get(pos..).ok_or(BAD)?);
    let raw = bytes.take(len)?;
    let kind = bytes.byte()?;
    let expected = bytes.u32()?;
    if expected != masked(&data[pos..pos + len + 1]) {
        return Err(BAD.into());
    }
    match kind {
        0 => Ok(Cow::Borrowed(raw)),
        1 => Ok(Cow::Owned(snappy(raw, budget)?)),
        _ => Err(BAD.into()),
    }
}

fn walk(
    data: &[u8],
    budget: &mut Budget,
    mut visit: impl FnMut(&[u8], &[u8], &mut Budget) -> Parse<()>,
) -> Parse<()> {
    let body_len = data.len().checked_sub(4).ok_or(BAD)?;
    let count = Bytes(&data[body_len..]).u32()? as usize;
    if count == 0 || count > body_len / 4 {
        return Err(BAD.into());
    }
    let base = body_len - 4 * count;
    let mut restarts = Bytes(&data[base..body_len]);
    if restarts.u32()? != 0 {
        return Err(BAD.into());
    }
    let mut next = Some(0);
    let mut bytes = Bytes(&data[..base]);
    let mut key = Vec::new();
    while !bytes.0.is_empty() {
        debit(&mut budget.metadata, 1, LARGE)?;
        let offset = base - bytes.0.len();
        let shared = bytes.size()?;
        let suffix = bytes.size()?;
        let value = bytes.size()?;
        if shared > key.len() || suffix > 16_384 - shared {
            return Err(BAD.into());
        }
        if let Some(index) = next {
            if offset > index {
                return Err(BAD.into());
            }
            if offset == index {
                if shared != 0 {
                    return Err(BAD.into());
                }
                next = if restarts.0.is_empty() {
                    None
                } else {
                    Some(restarts.u32()? as usize)
                };
            }
        }
        key.truncate(shared);
        key.extend_from_slice(bytes.take(suffix)?);
        visit(&key, bytes.take(value)?, budget)?;
    }
    if base != 0 && next.is_some() {
        return Err(BAD.into());
    }
    Ok(())
}

type Live = BTreeMap<Vec<u8>, (u64, Option<Vec<u8>>)>;

struct Rows<F> {
    select: F,
    entries: Live,
}

impl<F: Fn(&[u8]) -> bool> Rows<F> {
    fn update(
        &mut self,
        sequence: u64,
        key: &[u8],
        value: Option<&[u8]>,
        budget: &mut Budget,
    ) -> Parse<()> {
        if sequence > MAX_SEQUENCE || key.len() > 16_384 {
            return Err(BAD.into());
        }
        if !(self.select)(key) {
            return Ok(());
        }
        if let Some((old, prior)) = self.entries.get(key) {
            if sequence == *old && prior.as_deref() != value {
                return Err(BAD.into());
            }
            if sequence <= *old {
                return Ok(());
            }
        }
        let n = value.map_or(0, <[u8]>::len);
        if n > MAX_VALUE {
            return Err(Problem::Limit(LARGE));
        }
        debit(&mut budget.records, n + key.len() + 64, LARGE)?;
        self.entries
            .insert(key.to_vec(), (sequence, value.map(<[u8]>::to_vec)));
        Ok(())
    }

    fn batch(&mut self, data: &[u8], budget: &mut Budget) -> Parse<()> {
        let mut bytes = Bytes(data);
        let start = bytes.u64()?;
        let count = bytes.u32()?;
        if start > MAX_SEQUENCE {
            return Err(BAD.into());
        }
        debit(&mut budget.metadata, count as usize, LARGE)?;
        for i in 0..count {
            let kind = bytes.byte()?;
            let key = bytes.span()?;
            let value = match kind {
                0 => None,
                1 => Some(bytes.span()?),
                _ => return Err(BAD.into()),
            };
            self.update(start + u64::from(i), key, value, budget)?;
        }
        if !bytes.0.is_empty() {
            return Err(BAD.into());
        }
        Ok(())
    }

    fn table(&mut self, data: &[u8], budget: &mut Budget) -> Parse<()> {
        let end = data.len().checked_sub(48).ok_or(BAD)?;
        let mut footer = Bytes(&data[end..]);
        footer.handle()?;
        let index = footer.handle()?;
        if footer.0.len() < 8 || Bytes(&data[end + 40..]).u64()? != MAGIC {
            return Err(BAD.into());
        }
        let directory = block(&data[..end], index, budget)?;
        let mut lower = 0;
        walk(&directory, budget, |_, handle, budget| {
            let mut info = Bytes(handle);
            let at = info.handle()?;
            if !info.0.is_empty() || at.0 < lower {
                return Err(BAD.into());
            }
            let payload = block(&data[..index.0], at, budget)?;
            lower = at.0 + at.1 + 5;
            walk(&payload, budget, |key, bytes, budget| {
                let (name, tag) = key.split_at(key.len().checked_sub(8).ok_or(BAD)?);
                let version = Bytes(tag).u64()?;
                let value = match version & 255 {
                    0 if bytes.is_empty() => None,
                    1 => Some(bytes),
                    _ => return Err(BAD.into()),
                };
                self.update(version >> 8, name, value, budget)
            })
        })
    }
}

pub(super) type Records = BTreeMap<Vec<u8>, Vec<u8>>;

pub(super) fn read(
    source: &mut Source<'_>,
    current: &str,
    budget: &mut Budget,
    select: impl Fn(&[u8]) -> bool,
) -> Parse<Records> {
    let dir = current.strip_suffix("CURRENT").ok_or(BAD)?;
    let pointer = source.read(current, 128)?;
    let name = std::str::from_utf8(&pointer)
        .map_err(|_| BAD)?
        .strip_suffix('\n')
        .ok_or(BAD)?;
    let number = name.strip_prefix("MANIFEST-").ok_or(BAD)?;
    if number.is_empty() || number.len() > 20 || !number.bytes().all(|c| c.is_ascii_digit()) {
        return Err(BAD.into());
    }
    let manifest = format!("{dir}{name}");
    let raw = source.read(&manifest, 8 * MIB)?;
    let mut v = version(&raw, budget)?;
    let mut rows = Rows {
        select,
        entries: BTreeMap::new(),
    };
    let mut seen_log = false;
    for path in source.names(Kind::Database) {
        let Some((number, ext)) = path.strip_prefix(dir).and_then(|s| s.rsplit_once('.')) else {
            continue;
        };
        if !number.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(id) = number.parse::<u64>() else {
            continue;
        };
        match ext {
            "sst" | "ldb" => {
                let Some(length) = v.tables.remove(&id) else {
                    continue;
                };
                let data = source.read(&path, MAX_FILE_BYTES)?;
                if data.len() != length {
                    return Err(BAD.into());
                }
                rows.table(&data, budget)?;
            }
            "log" if id >= v.current.ok_or(BAD)? || id != 0 && id == v.previous => {
                let data = source.read(&path, MAX_FILE_BYTES)?;
                log(&data, |raw| rows.batch(raw, budget))?;
                seen_log |= Some(id) == v.current;
            }
            _ => {}
        }
    }
    if !v.tables.is_empty()
        || (!seen_log && v.current != Some(0))
        || source.read(current, 128)? != pointer
        || source.read(&manifest, 8 * MIB)? != raw
    {
        return Err("请关闭旧版程序并选择完整的离线数据库备份".into());
    }
    Ok(rows
        .entries
        .into_iter()
        .filter_map(|(key, (_, value))| value.map(|v| (key, v)))
        .collect())
}
