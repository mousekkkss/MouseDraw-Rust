//! Compatibility copies are staged beside the destination. The first
//! pass leaves room for a bounded directory; compact the payload forward
//! once the deduplicated block list is known. Peak disk space is one copy
//! plus the reserved directory. Never replace an existing path.

use crate::*;
use mousedraw_canvas::Depth;
use mousedraw_workset::Context;
use serde_json::json;
use std::{
    collections::HashMap,
    fs::File,
    io::{Cursor, Read, Seek, SeekFrom, Write},
    path::Path,
};
use tempfile::NamedTempFile;

struct Store {
    tmp: NamedTempFile,
    known: HashMap<Hash, usize>,
    unique: Vec<(usize, Hash)>,
    size: u64,
}

impl Store {
    fn new(path: &Path) -> Result<Self> {
        let folder = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tmp = NamedTempFile::new_in(folder).map_err(io)?;
        tmp.seek(SeekFrom::Start(HEAD_LIMIT as u64)).map_err(io)?;
        Ok(Self {
            tmp,
            known: HashMap::new(),
            unique: Vec::new(),
            size: 0,
        })
    }

    fn add(&mut self, bytes: &[u8]) -> Result<usize> {
        if !(2..=MAX_BLOCK).contains(&bytes.len()) {
            return Err(RANGE.into());
        }
        let digest = hash(bytes);
        if let Some(&i) = self.known.get(&digest) {
            return Ok(i);
        }
        let i = self.unique.len();
        if i == MAX_REFS {
            return Err(RANGE.into());
        }
        self.tmp.write_all(bytes).map_err(io)?;
        self.size += bytes.len() as u64;
        self.known.insert(digest, i);
        self.unique.push((bytes.len(), digest));
        Ok(i)
    }

    fn commit(mut self, path: &Path, header: &[u8], ctx: &Context) -> Result<()> {
        let file = self.tmp.as_file_mut();
        file.rewind().map_err(io)?;
        file.write_all(header).map_err(io)?;
        let mut from = HEAD_LIMIT as u64;
        let mut to = header.len() as u64;
        let mut bytes = vec![0u8; MAX_BLOCK];
        for &(len, _) in &self.unique {
            ctx.checkpoint()?;
            // The destination of each complete block ends at or before the
            // next source. Read the whole block before overwriting its prefix.
            file.seek(SeekFrom::Start(from)).map_err(io)?;
            file.read_exact(&mut bytes[..len]).map_err(io)?;
            file.seek(SeekFrom::Start(to)).map_err(io)?;
            file.write_all(&bytes[..len]).map_err(io)?;
            from += len as u64;
            to += len as u64;
        }
        file.set_len(to).map_err(io)?;
        file.sync_all().map_err(io)?;
        verify_bytes(file, header, &self.unique, ctx)?;
        ctx.checkpoint()?;
        self.tmp.persist_noclobber(path).map_err(|e| io(e.error))?;
        Ok(())
    }
}

fn verify_bytes(
    file: &mut File,
    header: &[u8],
    blocks: &[(usize, Hash)],
    ctx: &Context,
) -> Result<()> {
    file.rewind().map_err(io)?;
    let mut scratch = vec![0; MAX_BLOCK];
    for part in header.chunks(MAX_BLOCK) {
        ctx.checkpoint()?;
        file.read_exact(&mut scratch[..part.len()]).map_err(io)?;
        if &scratch[..part.len()] != part {
            return Err("写入后的 MDS 目录校验失败".into());
        }
    }
    for &(len, digest) in blocks {
        ctx.checkpoint()?;
        file.read_exact(&mut scratch[..len]).map_err(io)?;
        if hash(&scratch[..len]) != digest {
            return Err("写入后的 MDS 载荷校验失败".into());
        }
    }
    if file.read(&mut scratch[..1]).map_err(io)? != 0 {
        return Err(INVALID.into());
    }
    Ok(())
}

fn directory_bytes(
    doc: &Document,
    root: &Value,
    streams: &[Vec<usize>],
    unique: &[(usize, Hash)],
    cover: &[u8],
) -> Result<Vec<u8>> {
    let json = serde_json::to_vec(root).map_err(|_| INVALID)?;
    let refs = streams.iter().map(Vec::len).sum::<usize>();
    let len = HEADER + cover.len() + json.len() + refs * 4 + unique.len() * 36;
    if len > HEAD_LIMIT || cover.len() > COVER_LIMIT || refs > MAX_REFS {
        return Err(RANGE.into());
    }
    let flags =
        u16::from(root.get("assets").is_some()) | (u16::from(doc.depth == Depth::Sixteen) << 1);
    let mut out = Vec::with_capacity(len);
    out.extend_from_slice(MAGIC);
    for value in [len, 0, json.len(), cover.len(), unique.len(), streams.len()] {
        out.extend_from_slice(&(value as u32).to_le_bytes());
    }
    for value in [SIDE as u16, flags, doc.width as u16, doc.height as u16] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&doc.dpi.to_le_bytes());
    let layers = manifest::list(root, "layers")?.len() as u16;
    out.extend_from_slice(&layers.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(cover);
    out.extend_from_slice(&json);
    for stream in streams {
        for &id in stream {
            out.extend_from_slice(&(id as u32).to_le_bytes());
        }
    }
    for &(size, digest) in unique {
        out.extend_from_slice(&(size as u32).to_le_bytes());
        out.extend_from_slice(&digest);
    }
    let crc = crc32fast::hash(&out[16..]);
    out[12..16].copy_from_slice(&crc.to_le_bytes());
    Ok(out)
}

fn check_header(parts:&[(&[u8],Vec<usize>)], bytes: &[u8], size: u64, limit:usize, ctx: &Context) -> Result<()> {
    let mut remaining=Budget(limit);
    remaining.spend(bytes.len())?;
    let mut dir = directory::open(&mut Cursor::new(bytes), size, false, &mut remaining)?;
    manifest::inspect(&mut dir)?;
    let kinds=assets::uses(&dir)?;
    assets::check_work(&kinds,limit)?;
    if kinds.len()!=parts.len(){return Err(MISSING.into());}
    for (i, kind) in kinds.into_iter().enumerate() {
        let content = parts[i].0;
        assets::nested(kind, content, remaining.0, ctx)?;
        if let assets::Kind::Margin(w, h) = kind {
            let mut pos = 0;
            for (part, &id) in dir.assets[i].parts.iter().enumerate() {
                ctx.checkpoint()?;
                let cell = part % grid(w, h);
                let x = cell % w.div_ceil(SIDE) * SIDE;
                let y = cell / w.div_ceil(SIDE) * SIDE;
                let end = pos + dir.blocks[id].size;
                codec::decode(
                    content.get(pos..end).ok_or(MISSING)?,
                    (w - x).min(SIDE),
                    (h - y).min(SIDE),
                )?;
                pos = end;
            }
        }
    }
    Ok(())
}

/// Write an independent MDS 1 snapshot to a new path. Supplying no cover
/// generates one from the frozen pixels. Existing files are never replaced.
pub fn write(path: &Path, doc: &Document, cover: &[u8], ctx: &Context) -> Result<()> {
    write_with_limit(path,doc,cover,256<<20,ctx)
}

/// Only measure the lengths of resident data and cache directories here.
/// A foreground save request never parses the JSON or touches a pixel.
pub fn write_reservation(doc:&Document)->usize{
    let mut fields=doc.metadata.values().fold(0usize,|n,v|n.saturating_add(v.len()));
    let mut scratch=0;
    for layer in &doc.layers{
        fields=layer.metadata.values().fold(fields,|n,v|n.saturating_add(v.len()));
        if layer.metadata.get(mousedraw_canvas::effect::STACK)
            .is_some_and(|data|data.contains("Liquify")){
            // At most one packed mesh is inflated for compatibility checks.
            scratch=scratch.max(50<<20);
        }
        if layer.metadata.contains_key(mousedraw_canvas::vector_mask::BASE)
            && let Some(cache)=doc.planes.get(&mousedraw_canvas::vector_mask::key(layer.id)){
            // A16 masks and intermediate selection operations are reused one
            // layer at a time. Include additional room for edge geometry.
            scratch=scratch.max(cache.len().saturating_mul(mousedraw_canvas::tiles::BYTES)
                .saturating_add(8<<20));
        }
    }
    let attachment=if doc.assets.is_empty(){0}else{32<<20};
    let refs=grid(doc.width as usize,doc.height as usize)
        .saturating_mul(doc.layers.len()+doc.planes.len()+1)
        .saturating_mul(if doc.depth==Depth::Sixteen{2}else{1})
        .min(MAX_REFS);
    (16usize<<20).saturating_add(attachment).saturating_add(scratch)
        .saturating_add(fields.saturating_mul(24)).saturating_add(refs*160)
        .min(512<<20)
}

/// As with write(), but reserve scratch space from the caller's work pool.
pub fn write_with_limit(path:&Path,doc:&Document,cover:&[u8],budget:usize,ctx:&Context)->Result<()>{
    ctx.checkpoint()?;
    if path.try_exists().map_err(io)? {
        return Err("兼容导出只写入新文件，请选择尚不存在的文件名".into());
    }
    if budget<8<<20{return Err(BUDGET.into());}
    let limit=budget.saturating_sub(4<<20);
    // Screen injected settings and optional image metadata before any
    // compatibility snapshot or temporary file is published.
    let mut copy;
    let doc=if doc.metadata.get("mds1.root").is_some_and(|value|
        value.contains("\"nai\"")||value.contains("\"boxes\"")||value.contains("\\u")){
        copy=doc.clone();
        mousedraw_refine::sanitize_with_limit(&mut copy,limit,ctx)?;
        &copy
    }else{doc};
    transfer::check(None,doc,limit,ctx)?;
    let mut plan = export::plan(doc,limit,ctx)?;
    let cover = cover::make(doc, cover, limit,ctx)?;
    let mut store = Store::new(path)?;
    let mut high = Vec::new();
    let mut low = Vec::new();
    for plane in &plan.planes {
        let mut upper = Vec::new();
        let mut lower = Vec::new();
        for y in (0..doc.height).step_by(SIDE) {
            for x in (0..doc.width).step_by(SIDE) {
                ctx.checkpoint()?;
                let w = (doc.width - x).min(SIDE as u32);
                let h = (doc.height - y).min(SIDE as u32);
                let (a, b) = plane.cell(x, y, w, h, doc.depth)?;
                let index = store.add(&codec::encode(&a, w as usize))?;
                upper.push(index);
                if !b.is_empty() {
                    lower.push(if a == b {
                        index
                    } else {
                        store.add(&codec::encode(&b, w as usize))?
                    });
                }
            }
        }
        high.push(upper);
        if !lower.is_empty() {
            low.push(lower);
        }
    }
    high.extend(low);
    let mut assets = Vec::with_capacity(plan.parts.len());
    for (bytes, sizes) in &plan.parts {
        let mut pos = 0;
        let mut parts = Vec::with_capacity(sizes.len());
        for &size in sizes {
            ctx.checkpoint()?;
            let end = pos + size;
            parts.push(store.add(bytes.get(pos..end).ok_or(MISSING)?)?);
            pos = end;
        }
        assets.push(json!({"size":bytes.len(), "parts":parts}));
    }
    if !assets.is_empty() {
        plan.root["assets"] = Value::Array(assets);
    }
    let header = directory_bytes(doc, &plan.root, &high, &store.unique, &cover)?;
    drop(plan.root);
    drop(high);
    store.known=HashMap::new();
    check_header(&plan.parts, &header, header.len() as u64 + store.size, limit, ctx)?;
    store.commit(path, &header, ctx)
}
