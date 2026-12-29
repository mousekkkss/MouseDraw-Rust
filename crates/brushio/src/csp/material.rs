//! Local CSP assets. Protected chunks are skipped; only explicitly plain
//! records and their own embedded tiles can supply a brush mask.
use super::super::{
    Budget, MIB, Parse, Problem, debit,
    mask::{self, Use},
};
use super::database::{Db, Field, Row, Table, be, short};
use flate2::{Decompress, FlushDecompress, Status};
use mousedraw_ink::Texture;
use std::collections::BTreeSet;

const C2F: &[u8] = b"\x89C2F\r\n\x1a\n";
const CORRUPT: &str = "子工具素材块不完整或校验失败";
const TILE: &str = "笔尖图块目录或像素数据损坏";

fn le(data: &[u8], pos: usize) -> Parse<usize> {
    let bytes = data.get(pos..pos + 4).ok_or(CORRUPT)?;
    Ok(u32::from_le_bytes(bytes.try_into().map_err(|_| CORRUPT)?) as usize)
}

fn plain(data: &[u8]) -> Parse<&[u8]> {
    let mut rest = data.strip_prefix(C2F).ok_or("未知的 CSP 素材格式")?;
    let mut skipped = false;
    let mut result = None;
    for i in 0..128 {
        let size = le(rest, 0)?;
        let end = 8_usize
            .checked_add(size)
            .filter(|&n| n <= rest.len())
            .ok_or(CORRUPT)?;
        if crc32fast::hash(&rest[4..end]) as usize != le(rest, end)? {
            return Err(CORRUPT.into());
        }
        let body = &rest[8..end];
        match &rest[4..8] {
            b"HEAD" if i == 0 && size == 0 => {}
            b"dATA" if i > 0 && !skipped && size == 5130 && body.starts_with(&[1, 0]) => {
                skipped = true;
            }
            b"dATA" if skipped && result.is_none() && body.starts_with(&[0, 0]) => {
                result = Some(&body[2..]);
            }
            b"TAIL" if size == 0 && rest.len() == 12 => {
                return result.filter(|b| b.len() % 1024 == 0).ok_or(CORRUPT.into());
            }
            _ => return Err("素材中未找到受支持的普通内容区".into()),
        }
        rest = &rest[end + 4..];
    }
    Err(CORRUPT.into())
}

fn inner_records(db: &Db<'_>, budget: &mut Budget) -> Parse<Vec<Row>> {
    let modern = match db.size {
        4096 => true,
        1024 => false,
        _ => return Err("工具参数页版本不受支持".into()),
    };
    let mut pointer = if modern { 4 } else { 6 };
    let mut seen = BTreeSet::new();
    let mut contents = Vec::new();
    while pointer != 0 {
        if !seen.insert(pointer) || seen.len() > 2048 {
            return Err(CORRUPT.into());
        }
        let page = db.page(pointer)?;
        debit(&mut budget.records, page.len(), "工具参数总量超限")?;
        contents.extend_from_slice(&page[4..]);
        pointer = be(page, 0)?;
    }
    let (offset, count, missing) = if modern {
        let first = db.data.get(..3072).ok_or(CORRUPT)?;
        let offset = first
            .windows(16)
            .position(|s| s == b"SQLite format 3\0")
            .ok_or(CORRUPT)?;
        if short(first, offset + 16)? != db.size || be(first, 3068)? != 4 {
            return Err(CORRUPT.into());
        }
        let n = be(first, offset + 28)?.checked_sub(1).ok_or(CORRUPT)?;
        (offset + db.size - 3068, n, db.size)
    } else {
        let offset = (0..db.size)
            .find(|&pos| {
                let Some(page) = contents.get(pos..pos + db.size) else {
                    return false;
                };
                if !page.starts_with(&[13, 0, 0, 0, 1]) {
                    return false;
                }
                let cell = short(page, 5).unwrap_or_default();
                (10..db.size).contains(&cell) && short(page, 8).ok() == Some(cell)
            })
            .ok_or(CORRUPT)?;
        (offset, (contents.len() - offset) / db.size, db.size * 3)
    };
    let cells = count.checked_mul(db.size).ok_or(CORRUPT)?;
    let complete = contents
        .get(offset..)
        .and_then(|b| b.get(..cells))
        .ok_or(CORRUPT)?;
    Db::plain(complete, missing, db.size, false)?.plain_rows(budget)
}

pub(super) fn tool(bytes: &[u8], budget: &mut Budget) -> Parse<super::Data> {
    let outer = Db::plain(plain(bytes)?, 5120, 0, true)?;
    let contents = inner_records(&outer, budget)?;
    let nodes = Table::find(&contents, "Node")?.ok_or(CORRUPT)?;
    let variants = Table::find(&contents, "Variant")?.ok_or(CORRUPT)?;
    let mut names = Vec::new();
    let mut values = Vec::new();
    for row in contents {
        if row.page == nodes.root {
            names.push(row);
        } else if row.page == variants.root
            || (row.values.len() >= 40 && variants.get(&row, "BrushSize").number().is_some())
        {
            values.push(row);
        }
    }
    let mut assets = Vec::new();
    for row in outer.plain_rows(budget)? {
        if let [_, _, Field::Text(key), _, _, Field::Bytes(data), _, _] = row.values.as_slice() {
            if assets.len() >= 128 {
                return Err(Problem::Limit("子工具内嵌素材数量过多"));
            }
            if let Some(asset) = Asset::read(key, data) {
                assets.push(asset);
            }
        }
    }
    Ok((nodes, names, variants, values, assets))
}

fn raster(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xff\xd8\xff")
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(&b"WEBP"[..]))
}

fn tar_payload(mut tar: &[u8]) -> Option<&[u8]> {
    let mut chosen: Option<&[u8]> = None;
    for _ in 0..512 {
        let header = tar.get(..512)?;
        if header[0] == 0 {
            break;
        }
        let name = std::str::from_utf8(&header[..100])
            .ok()?
            .split('\0')
            .next()?
            .to_ascii_lowercase();
        let size = std::str::from_utf8(&header[124..136])
            .ok()?
            .split('\0')
            .next()?
            .trim();
        let len = usize::from_str_radix(size, 8)
            .ok()
            .filter(|&len| len <= 64 * MIB)?;
        let item = tar.get(512..512 + len)?;
        if matches!(header[156], 0 | b'0') {
            if matches!(
                name.as_str(),
                "data/material.layer" | "data/material_0.layer"
            ) && item.starts_with(C2F)
            {
                return Some(item);
            }
            if !["thumb", "preview", "icon"]
                .iter()
                .any(|n| name.contains(*n))
                && raster(item)
                && item.len() > chosen.map_or(0, |v| v.len())
            {
                chosen = Some(item);
            }
        }
        tar = tar.get(512 + len.next_multiple_of(512)..)?;
        if tar.is_empty() {
            break;
        }
    }
    chosen
}

pub(super) struct Asset {
    pub key: String,
    data: Vec<u8>,
}

impl Asset {
    pub(super) fn read(name: &str, data: &[u8]) -> Option<Self> {
        if name.len() > 8192 {
            return None;
        }
        let body = if raster(data) || data.starts_with(C2F) {
            data
        } else {
            tar_payload(data)?
        };
        Some(Self {
            key: name.replace('\\', "/").to_lowercase(),
            data: body.to_vec(),
        })
    }

    pub(super) fn mask(&self, role: Use, invert: bool, budget: &mut Budget) -> Parse<Texture> {
        if !self.data.starts_with(C2F) {
            return mask::decode(&self.data, role, invert, budget);
        }
        let db = Db::plain(plain(&self.data)?, 5120, 0, false)?;
        let mut result = None;
        for row in db.plain_rows(budget)? {
            if let [
                _,
                _,
                _,
                Field::Integer(_),
                Field::Bytes(header),
                Field::Bytes(pixels),
            ] = row.values.as_slice()
                && header.len() >= 190
            {
                if result.is_some() {
                    return Err("多图层素材不能作为单一笔尖".into());
                }
                result = layer(header, pixels, role, invert, budget)?;
            }
        }
        result.ok_or("子工具内嵌图层没有可用像素".into())
    }
}

fn tag(data: &[u8], pos: usize, label: &str) -> Parse<()> {
    if be(data, pos)? != label.len() {
        return Err(TILE.into());
    }
    for (i, unit) in label.bytes().enumerate() {
        if short(data, pos + 4 + i * 2)? != unit as usize {
            return Err(TILE.into());
        }
    }
    Ok(())
}

fn inflate(block: &[u8], count: usize, budget: &mut Budget) -> Parse<Vec<u8>> {
    debit(&mut budget.expanded, count, "笔尖图块解压总量超限")?;
    let mut pixels = vec![0; count + 1];
    let mut stream = Decompress::new(true);
    let state = stream
        .decompress(block, &mut pixels, FlushDecompress::Finish)
        .map_err(|_| TILE)?;
    if state != Status::StreamEnd
        || stream.total_out() != count as u64
        || stream.total_in() != block.len() as u64
    {
        return Err(TILE.into());
    }
    pixels.truncate(count);
    Ok(pixels)
}

fn layer(
    header: &[u8],
    mut data: &[u8],
    role: Use,
    invert: bool,
    budget: &mut Budget,
) -> Parse<Option<Texture>> {
    let init = 16 + be(header, 4)?;
    let sizes = init + be(header, 8)?;
    if be(header, 0)? != 16
        || init < 110
        || sizes < init + 42
        || sizes + be(header, 12)? != header.len()
    {
        return Err(TILE.into());
    }
    tag(header, 16, "Parameter")?;
    tag(header, init, "InitColor")?;
    tag(header, sizes, "BlockSize")?;
    if be(header, init + 26)? != 0 || be(header, init + 30)? != 0 {
        return Err("不支持带底色的笔尖图层".into());
    }
    let (width, height) = (be(header, 38)?, be(header, 42)?);
    let (cols, rows) = (be(header, 46)?, be(header, 50)?);
    if !(1..=16).contains(&cols)
        || !(1..=16).contains(&rows)
        || width > cols * 256
        || height > rows * 256
        || be(header, sizes + 26)? != cols * rows
        || be(header, 12)? != 34 + 4 * cols * rows
    {
        return Err(TILE.into());
    }
    let raw_size = match (be(header, 54)?, be(header, 62)?, be(header, 66)?) {
        (33, 4, 5) => 327680,
        (17, 1, 2) => 131072,
        (17, 1, 1) => 16384,
        (1, 0, 1) if be(header, 86)? == 32 && init >= 118 && be(header, 110)? == 1 => 8192,
        (1, 0, 1) => 65536,
        _ => return Err("无法读取该笔尖图层的像素类型".into()),
    };
    let area = budget.pixels(width as u32, height as u32)?;
    let native_color = matches!(role, Use::Head | Use::Color)
        && !invert
        && matches!(raw_size, 327680 | 131072 | 16384);
    if native_color {
        debit(&mut budget.pixels, area * 3, "彩色素材图层超出像素预算")?;
    }
    let mut coverage = vec![0_u16; if native_color { 0 } else { area }];
    let mut rgba = vec![[0_u16; 4]; if native_color { area } else { 0 }];
    let (mut tinted, mut visible, mut highlights) = (false, 0_usize, 0_usize);
    let mut visited = BTreeSet::new();
    for _ in 0..cols * rows {
        let n = be(data, 0)?;
        if !(104..=MIB).contains(&n) {
            return Err(TILE.into());
        }
        let block = data.get(..n).ok_or(TILE)?;
        data = &data[n..];
        tag(block, 4, "BlockDataBeginChunk")?;
        tag(block, n - 38, "BlockDataEndChunk")?;
        let id = be(block, 46)?;
        if id >= cols * rows
            || !visited.insert(id)
            || be(block, 54)? != 256
            || be(block, 58)? != 256
        {
            return Err(TILE.into());
        }
        let declared = be(header, sizes + 34 + 4 * id)?;
        if declared != 0 && declared != n {
            return Err(TILE.into());
        }
        if be(block, 62)? == 0 && n == 104 {
            continue;
        }
        let len = le(block, 70)?;
        if be(block, 62)? != 1
            || len < 6
            || len + 112 != n
            || be(block, 50)? != raw_size
            || be(block, 66)? != len + 4
        {
            return Err(TILE.into());
        }
        let pixels = inflate(&block[74..74 + len], raw_size, budget)?;
        let (x, y) = (id % cols * 256, id / cols * 256);
        for dy in 0..height.saturating_sub(y).min(256) {
            for dx in 0..width.saturating_sub(x).min(256) {
                let i = dy * 256 + dx;
                let bit = 128 >> (i & 7);
                let alpha = if raw_size <= 16384 {
                    if pixels[i >> 3] & bit == 0 { 0 } else { 255 }
                } else {
                    pixels[i]
                };
                let position = (y + dy) * width + x + dx;
                if native_color {
                    let [r, g, b] = match raw_size {
                        327680 => {
                            let c = &pixels[65536 + 4 * i..];
                            [c[2], c[1], c[0]]
                        }
                        131072 => [pixels[65536 + i]; 3],
                        _ => {
                            [if pixels[8192 + (i >> 3)] & bit == 0 {
                                0
                            } else {
                                255
                            }; 3]
                        }
                    };
                    if alpha > 10 {
                        visible += 1;
                        tinted |= r.max(g).max(b) - r.min(g).min(b) > 20;
                        highlights += usize::from(u16::from(r) + u16::from(g) + u16::from(b) > 384);
                    }
                    rgba[position] = [r, g, b, alpha].map(|v| u16::from(v) * 257);
                    continue;
                }
                let light = if role != Use::Paper {
                    255
                } else {
                    match raw_size {
                        327680 => {
                            let c = &pixels[65536 + 4 * i..];
                            ((u32::from(c[2]) * 299
                                + u32::from(c[1]) * 587
                                + u32::from(c[0]) * 114
                                + 500)
                                / 1000) as u8
                        }
                        131072 => pixels[65536 + i],
                        16384 if pixels[8192 + (i >> 3)] & bit == 0 => 0,
                        _ => 255,
                    }
                };
                let value = ((u32::from(alpha) * u32::from(light) * 257 + 127) / 255) as u16;
                coverage[position] = if invert { !value } else { value };
            }
        }
    }
    if native_color {
        if role == Use::Color || tinted || highlights * 100 > visible {
            return mask::colored(width as u32, height as u32, rgba).map(Some);
        }
        coverage = rgba.into_iter().map(|v| v[3]).collect();
    }
    if !coverage.iter().any(|v| *v != 0) {
        return Ok(None);
    }
    mask::texture(width as u32, height as u32, coverage).map(Some)
}
