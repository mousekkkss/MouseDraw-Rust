//! A read-only decoder for ordinary SQLite table pages in brush archives.
//! No SQL engine, virtual tables, journal files or external paths are involved.
use super::super::{Budget, MIB, Parse, Problem, debit};
use std::collections::{BTreeMap, BTreeSet};

const BAD: &str = "子工具数据库记录无效";
const LIMIT: &str = "子工具参数总量超限";

pub(super) fn be(data: &[u8], pos: usize) -> Parse<usize> {
    let v = data.get(pos..pos + 4).ok_or(BAD)?;
    Ok(u32::from_be_bytes([v[0], v[1], v[2], v[3]]) as usize)
}

pub(super) fn short(data: &[u8], pos: usize) -> Parse<usize> {
    let v = data.get(pos..pos + 2).ok_or(BAD)?;
    Ok(u16::from_be_bytes([v[0], v[1]]) as usize)
}

pub(super) fn real(data: &[u8], pos: usize) -> Parse<f64> {
    let v = data.get(pos..pos + 8).ok_or(BAD)?;
    let number = f64::from_be_bytes(v.try_into().map_err(|_| BAD)?);
    number.is_finite().then_some(number).ok_or(BAD.into())
}

fn take<'a>(input: &mut &'a [u8], n: usize) -> Parse<&'a [u8]> {
    let result = input.get(..n).ok_or(BAD)?;
    *input = &input[n..];
    Ok(result)
}

fn varint(input: &mut &[u8]) -> Parse<u64> {
    let mut result = 0_u64;
    for _ in 0..8 {
        let byte = take(input, 1)?[0];
        result = (result << 7) | u64::from(byte & 127);
        if byte < 128 {
            return Ok(result);
        }
    }
    Ok((result << 8) | u64::from(take(input, 1)?[0]))
}

#[derive(Debug)]
pub(super) enum Field {
    Null,
    Integer(i64),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
}

impl Field {
    pub(super) fn int(&self) -> Option<i64> {
        match self {
            Self::Integer(v) => Some(*v),
            Self::Float(v) if v.fract() == 0.0 && v.abs() < (1_u64 << 53) as f64 => Some(*v as i64),
            Self::Text(v) if v.len() <= 22 => v.parse().ok(),
            _ => None,
        }
    }

    pub(super) fn number(&self) -> Option<f32> {
        match self {
            Self::Integer(v) => Some(*v as f32),
            Self::Float(v) if (*v as f32).is_finite() => Some(*v as f32),
            _ => None,
        }
    }

    pub(super) fn label(&self) -> Option<String> {
        match self {
            Self::Text(s) if s.len() <= 8192 => Some(s.trim_matches('\0').trim().to_owned()),
            Self::Bytes(raw) if raw.len() <= 8192 => {
                let enc = if !raw.contains(&0) {
                    1
                } else {
                    let zeros = raw
                        .chunks_exact(2)
                        .fold(0, |n, p| n + i32::from(p[1] == 0) - i32::from(p[0] == 0));
                    if zeros > 0 { 2 } else { 3 }
                };
                decode_text(raw, enc)
                    .ok()
                    .map(|s| s.trim_matches('\0').trim().to_owned())
            }
            _ => None,
        }
        .filter(|s| !s.is_empty())
    }

    pub(super) fn bytes(&self) -> Option<&[u8]> {
        if let Self::Bytes(bytes) = self {
            Some(bytes)
        } else {
            None
        }
    }
}

fn decode_text(bytes: &[u8], encoding: u8) -> Parse<String> {
    if encoding == 1 {
        return String::from_utf8(bytes.to_vec()).map_err(|_| BAD.into());
    }
    if !bytes.len().is_multiple_of(2) {
        return Err(BAD.into());
    }
    let data = bytes.chunks_exact(2).map(|v| {
        if encoding == 2 {
            u16::from_le_bytes([v[0], v[1]])
        } else {
            u16::from_be_bytes([v[0], v[1]])
        }
    });
    char::decode_utf16(data)
        .collect::<Result<String, _>>()
        .map_err(|_| BAD.into())
}

fn fields(input: &[u8], encoding: u8, budget: &mut Budget) -> Parse<Vec<Field>> {
    let mut header = input;
    let end = usize::try_from(varint(&mut header)?).map_err(|_| BAD)?;
    if !(2..=16_384).contains(&end) {
        return Err(BAD.into());
    }
    header = input.get(input.len() - header.len()..end).ok_or(BAD)?;
    let mut body = &input[end..];
    let mut values = Vec::new();
    while !header.is_empty() {
        debit(&mut budget.metadata, 1, LIMIT)?;
        if values.len() >= 2048 {
            return Err(BAD.into());
        }
        let tag = varint(&mut header)?;
        let value = match tag {
            0 => Field::Null,
            1..=6 => {
                let n = [0, 1, 2, 3, 4, 6, 8][tag as usize];
                let input = take(&mut body, n)?;
                let mut signed = [if input[0] >= 128 { 255 } else { 0 }; 8];
                signed[8 - n..].copy_from_slice(input);
                Field::Integer(i64::from_be_bytes(signed))
            }
            7 => Field::Float(real(take(&mut body, 8)?, 0)?),
            8 | 9 => Field::Integer((tag - 8) as i64),
            10 | 11 => return Err(BAD.into()),
            _ => {
                let size = usize::try_from((tag - 12) / 2).map_err(|_| BAD)?;
                let value = take(&mut body, size)?;
                if tag % 2 == 0 {
                    Field::Bytes(value.to_vec())
                } else {
                    if size > 2 * MIB {
                        return Err("子工具文字记录过大".into());
                    }
                    Field::Text(decode_text(value, encoding)?)
                }
            }
        };
        values.push(value);
    }
    if !body.is_empty() {
        return Err(BAD.into());
    }
    Ok(values)
}

#[derive(Debug)]
pub(super) struct Row {
    pub page: usize,
    pub key: i64,
    pub values: Vec<Field>,
}

pub(super) struct Db<'a> {
    pub data: &'a [u8],
    pub start: usize,
    pub size: usize,
    usable: usize,
    encoding: u8,
}

impl<'a> Db<'a> {
    pub(super) fn sut(data: &'a [u8]) -> Parse<Self> {
        if !data.starts_with(b"SQLite format 3\0") || data.len() < 100 {
            return Err("SUT 必须为普通 SQLite 子工具".into());
        }
        let size = match short(data, 16)? {
            1 => 65_536,
            n => n,
        };
        let encoding = be(data, 56)?;
        if !size.is_power_of_two()
            || !(512..=65536).contains(&size)
            || !data.len().is_multiple_of(size)
            || !(1..=3).contains(&encoding)
            || size - usize::from(data[20]) < 480
        {
            return Err(BAD.into());
        }
        Ok(Self {
            data,
            start: 0,
            size,
            usable: size - usize::from(data[20]),
            encoding: encoding as u8,
        })
    }

    pub(super) fn plain(data: &'a [u8], start: usize, size: usize, utf8: bool) -> Parse<Self> {
        if data.is_empty() || data.len() > 64 * MIB || start > 64 * MIB {
            return Err(BAD.into());
        }
        let encoding = if utf8 {
            1
        } else if data.windows(10).any(|s| s == b"C\0R\0E\0A\0T\0") {
            2
        } else if data.windows(10).any(|s| s == b"\0C\0R\0E\0A\0T") {
            3
        } else {
            1
        };
        let mut best = None;
        let mut score = 0;
        for candidate in [1024, 4096, 2048, 8192] {
            if (size != 0 && size != candidate) || !(data.len() + start).is_multiple_of(candidate) {
                continue;
            }
            let db = Self {
                data,
                start,
                size: candidate,
                usable: candidate,
                encoding,
            };
            let count = db.leaves().count();
            if count > score {
                best = Some(db);
                score = count;
            }
        }
        best.ok_or("找不到可用的子工具内容页".into())
    }

    pub(super) fn page(&self, id: usize) -> Parse<&'a [u8]> {
        let pos = id
            .checked_sub(1)
            .and_then(|i| i.checked_mul(self.size))
            .and_then(|v| v.checked_sub(self.start))
            .ok_or(BAD)?;
        self.data
            .get(pos..)
            .and_then(|v| v.get(..self.usable))
            .ok_or(BAD.into())
    }

    fn leaves(&self) -> impl Iterator<Item = usize> + '_ {
        let first = self.start.div_ceil(self.size) + 1;
        let end = (self.data.len() + self.start) / self.size;
        (first..=end).filter(|&id| {
            let Ok(page) = self.page(id) else {
                return false;
            };
            if page[0] != 13 || page[7] > 60 {
                return false;
            }
            let count = short(page, 3).unwrap_or(0);
            let offset = short(page, 5).unwrap_or(0);
            count > 0
                && offset >= 8 + 2 * count
                && offset < page.len()
                && (0..count).all(|i| {
                    short(page, 8 + 2 * i).is_ok_and(|ptr| ptr >= offset && ptr + 1 < page.len())
                })
        })
    }

    fn cell(
        &self,
        page: usize,
        mut input: &[u8],
        used: &mut BTreeSet<usize>,
        budget: &mut Budget,
    ) -> Parse<Row> {
        let n = usize::try_from(varint(&mut input)?).map_err(|_| BAD)?;
        let key = varint(&mut input)? as i64;
        if n < 2 || n > self.data.len() {
            return Err(BAD.into());
        }
        debit(&mut budget.records, n, "子工具记录总长度超限")?;
        let max = self.usable - 35;
        let values = if n <= max {
            fields(take(&mut input, n)?, self.encoding, budget)?
        } else {
            let min = (self.usable - 12) * 32 / 255 - 23;
            let local = min + (n - min) % (self.usable - 4);
            let local = if local > max { min } else { local };
            let mut joined = take(&mut input, local)?.to_vec();
            let mut pointer = be(input, 0)?;
            while joined.len() < n {
                if pointer == 0 || !used.insert(pointer) {
                    return Err("子工具溢出页缺失或成环".into());
                }
                let overflow = self.page(pointer)?;
                let count = (n - joined.len()).min(self.usable - 4);
                joined.extend_from_slice(&overflow[4..4 + count]);
                pointer = be(overflow, 0)?;
            }
            if pointer != 0 {
                return Err("子工具存在额外溢出页".into());
            }
            fields(&joined, self.encoding, budget)?
        };
        Ok(Row { page, key, values })
    }

    fn walk(
        &self,
        id: usize,
        used: &mut BTreeSet<usize>,
        rows: &mut Vec<Row>,
        max_rows: usize,
        depth: usize,
        budget: &mut Budget,
    ) -> Parse<()> {
        if depth > 24 || !used.insert(id) {
            return Err("子工具页树无效".into());
        }
        let page = self.page(id)?;
        let offset = if id == 1 { 100 } else { 0 };
        let header = page.get(offset..).ok_or(BAD)?;
        let branch = match header.first() {
            Some(5) => true,
            Some(13) => false,
            _ => return Err(BAD.into()),
        };
        let count = short(header, 3)?;
        let table = if branch { 12 } else { 8 };
        if header.len() < table + count * 2 {
            return Err(BAD.into());
        }
        let mut unique = BTreeSet::new();
        for i in 0..count {
            let pointer = short(header, table + i * 2)?;
            if pointer < offset + table + 2 * count || !unique.insert(pointer) {
                return Err(BAD.into());
            }
            let content = page.get(pointer..).ok_or(BAD)?;
            if branch {
                self.walk(be(content, 0)?, used, rows, max_rows, depth + 1, budget)?;
            } else {
                if rows.len() >= max_rows {
                    return Err(Problem::Limit("子工具数据行数过多"));
                }
                rows.push(self.cell(id, content, used, budget)?);
            }
        }
        if branch {
            self.walk(be(header, 8)?, used, rows, max_rows, depth + 1, budget)?;
        }
        Ok(())
    }

    pub(super) fn rows(&self, root: usize, max: usize, budget: &mut Budget) -> Parse<Vec<Row>> {
        let mut rows = Vec::new();
        self.walk(root, &mut BTreeSet::new(), &mut rows, max, 0, budget)?;
        Ok(rows)
    }

    pub(super) fn plain_rows(&self, budget: &mut Budget) -> Parse<Vec<Row>> {
        let mut rows = Vec::new();
        let mut used = BTreeSet::new();
        for id in self.leaves() {
            self.walk(id, &mut used, &mut rows, 8192, 0, budget)?;
        }
        Ok(rows)
    }
}

pub(super) struct Table {
    pub root: usize,
    columns: BTreeMap<String, usize>,
}

impl Table {
    pub(super) fn find(rows: &[Row], name: &str) -> Parse<Option<Self>> {
        let mut result = None;
        for row in rows {
            let [kind, label, table, root, definition] = row.values.as_slice() else {
                continue;
            };
            if !matches!(label, Field::Text(s) if s.eq_ignore_ascii_case(name)) {
                continue;
            }
            if !matches!(kind, Field::Text(s) if s == "table")
                || !matches!(table, Field::Text(s) if s.eq_ignore_ascii_case(name))
                || result.is_some()
            {
                return Err("不支持子工具视图、虚拟表或重复表".into());
            }
            let Some(root) = root
                .int()
                .and_then(|n| usize::try_from(n).ok())
                .filter(|i| *i > 0)
            else {
                return Err(BAD.into());
            };
            let Field::Text(sql) = definition else {
                return Err(BAD.into());
            };
            result = Some(Self {
                root,
                columns: columns(sql, name)?,
            });
        }
        Ok(result)
    }

    pub(super) fn get<'a>(&self, row: &'a Row, key: &str) -> &'a Field {
        self.columns
            .get(&key.to_ascii_lowercase())
            .and_then(|i| row.values.get(*i))
            .unwrap_or(&Field::Null)
    }
}

/// Read column order only. Never pass the supplied schema to a query engine.
fn columns(sql: &str, name: &str) -> Parse<BTreeMap<String, usize>> {
    if sql.len() > 65536 {
        return Err(BAD.into());
    }
    let (head, tail) = sql.split_once('(').ok_or(BAD)?;
    let trim = |c| matches!(c, '"' | '\'' | '`' | '[' | ']');
    let mut words = head.split_whitespace();
    if !words
        .next()
        .is_some_and(|w| w.eq_ignore_ascii_case("CREATE"))
        || !words
            .next()
            .is_some_and(|w| w.eq_ignore_ascii_case("TABLE"))
        || !words
            .next_back()
            .is_some_and(|v| v.trim_matches(trim).eq_ignore_ascii_case(name))
    {
        return Err("仅支持常规子工具数据表".into());
    }
    let body = tail
        .trim_end()
        .trim_end_matches(';')
        .trim_end()
        .strip_suffix(')')
        .ok_or(BAD)?;
    let mut map = BTreeMap::new();
    let (mut start, mut depth, mut quote) = (0, 0_u32, None);
    for (index, c) in body
        .char_indices()
        .chain(std::iter::once((body.len(), ',')))
    {
        if let Some(q) = quote {
            if c == q {
                quote = None;
            }
            continue;
        }
        match c {
            '\'' | '"' | '`' => quote = Some(c),
            '[' => quote = Some(']'),
            '(' => depth += 1,
            ')' => depth = depth.checked_sub(1).ok_or(BAD)?,
            ',' if depth == 0 => {
                let key = body[start..index]
                    .split_whitespace()
                    .next()
                    .ok_or(BAD)?
                    .trim_matches(trim)
                    .to_ascii_lowercase();
                start = index + 1;
                if matches!(
                    key.as_str(),
                    "constraint" | "primary" | "foreign" | "unique" | "check"
                ) {
                    continue;
                }
                if key.is_empty()
                    || key.len() > 128
                    || map.len() >= 2048
                    || map.insert(key, map.len()).is_some()
                {
                    return Err(BAD.into());
                }
            }
            _ => {}
        }
    }
    if depth != 0 || quote.is_some() || map.is_empty() {
        return Err(BAD.into());
    }
    Ok(map)
}
