//! Incremental capture. Only immutable pages that have lost their weak
//! identity are hashed. The digest ledger is updated *after* successful
//! publication, so cancelling a job can never publish a dangling address.
use crate::{
    AssetState, Axis, Cache, Context, DigestBlock, DigestTable, Document, PlaneState, Result, Stats, Version, block::*,
    directory::*, fields, io, store::space, thumbnail, tick,
};
use mousedraw_canvas::{Selection, Tile, Tiles};
use std::{
    collections::{BTreeMap, HashMap},
    io::{Cursor, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) fn version(generation: u64, revision: u64) -> Version {
    let unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    Version {
        generation,
        revision,
        unix_ms,
    }
}

pub(crate) const LOW_MEMORY: &str = "内存不足，未提交新修订。请释放空间后重试";

fn buffer<T>(n: usize) -> Result<Vec<T>> {
    let mut out = Vec::new();
    out.try_reserve_exact(n).map_err(|_| LOW_MEMORY)?;
    Ok(out)
}

/// Callers with a bounded alternative can try a smaller workspace.
/// The successful buffer is still empty, with capacity for `n` bytes.
pub(crate) fn scratch(n: usize) -> Option<Vec<u8>> {
    #[cfg(test)]
    let n = crate::tests::save_buffers::request(n);
    let mut out = Vec::new();
    out.try_reserve_exact(n).ok()?;
    Some(out)
}

pub(crate) struct Staged {
    pub head: Head,
    pub cache: Cache,
    pub stats: Stats,
    fresh: DigestTable,
}

impl Staged {
    pub fn verify(&self, input: &mut (impl Read + Seek), shift: u64, ctx: &Context) -> Result<()> {
        self.head.root.check(ROOT, u64::MAX)?;
        let end = self.head.root.end()?;
        let mut blocks = buffer(self.fresh.len())?;
        blocks.extend(self.fresh.iter().map(|entry| entry.0));
        blocks.sort_unstable_by_key(|b| b.at);
        let mut raw = Vec::new();
        let mut compressed = Vec::new();
        let mut window = [0u8; RAW_WINDOW];
        for (index, block) in blocks.into_iter().enumerate() {
            tick(ctx, index)?;
            let upper = if block == self.head.root { end } else { self.head.root.at };
            let n = block.raw as usize;
            if n > mousedraw_canvas::tiles::BYTES {
                // Do not pin the preceding tile's input and output while
                // checking a large attachment, cover or directory.
                raw = Vec::new();
                compressed = Vec::new();
            }
            if block.codec == 0 {
                block.verify_raw(input, shift, upper, &mut window, ctx)?;
                continue;
            }
            block.check(block.kind, upper)?;
            if n <= mousedraw_canvas::tiles::BYTES {
                if raw.len() < n { crate::prepare_buffer(&mut raw, n, 0).map_err(|_|LOW_MEMORY)?; }
                block.read_into_with_refusal(input, shift, &mut raw[..n], &mut compressed, LOW_MEMORY)?;
            } else {
                // A large asset or root must not grow the page scratch.
                let mut large = buffer(n)?;
                large.resize(n,0);
                block.read_into_with_refusal(input, shift, &mut large, &mut Vec::new(), LOW_MEMORY)?;
            }
        }
        if ctx.cancelled() { ctx.checkpoint()?; }
        Ok(())
    }

    fn single_commit_root(&self) -> bool {
        // Both stage() and Repack build one generation at a time. Preserve
        // the old "exclude every root" rule even if that ever changes.
        // Compare the actual block, including offset and lengths. The
        // set key is the contained digest and cannot disagree with it.
        let mut roots = self.fresh.iter().map(|entry| &entry.0).filter(|block| block.kind == ROOT);
        roots.next() == Some(&self.head.root) && roots.next().is_none()
    }

    pub fn publish(&mut self) {
        let pages=self.cache.planes.values().map(|p|p.pages.len())
            .chain(self.cache.assets.values().map(|a|a.parts.parts.len()))
            .chain(self.cache.fields.values().map(|f|f.data.parts.len()))
            .chain(self.cache.selection.iter().map(|(_,p)|p.count()))
            .fold(0usize,usize::saturating_add);
        let capacity=pages.saturating_mul(2).clamp(8192,crate::LEDGER_LIMIT);
        let mut ledger = self.cache.ledger.lock().unwrap_or_else(|e| e.into_inner());
        // Drop the buckets too when a formerly large project shrinks.
        // Re-encoding a block is safe; COW page identities are separate.
        if ledger.len().saturating_add(self.fresh.len()) > capacity
            || ledger.capacity()>capacity.saturating_mul(3) {
            *ledger=DigestTable::new();
        }
        let free=capacity-ledger.len();
        let n = free.min(self.fresh.len());
        // On a first save or after a reset, move the checked buckets instead
        // of keeping both maps live during a full rehash. Only take a normal
        // growth table, never a sparse or oversized staging reservation.
        if ledger.capacity() == 0
            && n == self.fresh.len()
            && self.fresh.capacity() < n.saturating_mul(2)
            && self.single_commit_root()
        {
            self.fresh.remove(&self.head.root.digest);
            std::mem::swap(&mut *ledger, &mut self.fresh);
            return;
        }
        if ledger.try_reserve(n).is_ok() {
            // HashSet::extend would keep an older location on a hit.
            for entry in self.fresh.drain().filter(|entry| entry.0.kind != ROOT).take(n) {
                ledger.replace(entry);
            }
        }
    }
}

pub(crate) enum Cover {
    Generate,
    Skip,
    Journal,
}

impl Cover {
    fn release_packed(&self, packed: &mut Vec<u8>) {
        // The cover has its own encoder. Even a single tile can otherwise
        // keep about 150 KiB of Snappy scratch live through the PNG peak.
        // Without a cover, retain modest buffers for the directory.
        if matches!(self, Self::Generate) || packed.capacity() > 256 << 10 {
            *packed = Vec::new();
        }
    }
}

#[cfg(test)]
#[test]
fn cover_releases_even_tile_sized_scratch_while_checkpoints_reuse_it() {
    let tile = snap::raw::max_compress_len(mousedraw_canvas::tiles::BYTES);
    for size in [tile, 256 << 10, (256 << 10) + 1] {
        let mut packed = Vec::with_capacity(size);
        Cover::Generate.release_packed(&mut packed);
        assert_eq!(packed.capacity(), 0);
        for mode in [Cover::Skip, Cover::Journal] {
            let mut packed = Vec::with_capacity(size);
            let capacity = packed.capacity();
            mode.release_packed(&mut packed);
            assert_eq!(packed.capacity(), if capacity > 256 << 10 { 0 } else { capacity });
        }
    }
}

const LOG_INLINE:usize=512<<10;

mod reservation;
#[cfg(test)]
mod ledger;
#[cfg(test)]
mod handoff;
pub use reservation::{compact_reservation,embedded_reservation,log_reservation,save_reservation};
pub(crate) use reservation::{check_log,check_save,rebind_cost,COMPACT_LIMIT,SAVE_LIMIT};

pub(crate) struct Capture<'a> {
    pub version: Version,
    pub previous: Option<Head>,
    pub prior: Option<&'a Cache>,
    pub at: u64,
    pub cover: Cover,
    pub disk: Option<&'a Path>,
}

struct Writer<'a, W> {
    out: &'a mut W,
    next: u64,
    disk: Option<&'a Path>,
    checked: u64,
    prior: Option<&'a Cache>,
    cache: Cache,
    pending: DigestTable,
    stats: Stats,
    ctx: &'a Context,
    encoder: snap::raw::Encoder,
    packed: Vec<u8>,
    visited: usize,
}

// Scoped to a single immutable Document in stage(). The source holds every
// tile alive until this table is dropped. Never put addresses in the stamp
// or consult them during a different save. The first page of a plane is
// only a lookup hint; reuse of the entire index requires a matching token.
#[derive(Default)]
struct CapturePages {
    pages: HashMap<*const Tile,Block>,
    first: HashMap<*const Tile,Arc<PlaneState>>,
    samples: Vec<mousedraw_canvas::Color>,
}

impl<W: Write> Writer<'_, W> {
    fn pulse(&mut self) -> Result<()> {
        self.visited += 1;
        tick(self.ctx, self.visited)
    }

    fn previous_field(&self,owner:&fields::Id,value:&Arc<str>)->Option<Arc<fields::State>>{
        let state=self.prior?.fields.get(owner)?;
        std::ptr::eq(state.token.as_ptr(),Arc::as_ptr(value)).then(||state.clone())
    }

    // Count a lower bound. A fresh file may still exceed the cap after JSON
    // escaping, in which case the bounded writer below triggers a retry.
    fn inline_minimum(&self,m:&Manifest)->usize{
        let mut bytes=0usize;
        for (layer,map) in std::iter::once((None,&m.metadata))
            .chain(m.layers.iter().map(|l|(Some(l.id),&l.metadata))){
            for (key,value) in map{
                let mut size=value.len()+2;
                if value.len()>=fields::THRESHOLD&&self.prior.is_some_and(|c|!c.fields.is_empty())
                    &&let Some(old)=self.previous_field(&(layer,key.clone()),value){
                    size=old.quoted_len;
                }
                bytes+=size+key.len()+3;
            }
        }
        bytes
    }

    fn spill(&mut self,layer:Option<u64>,values:&mut Metadata,refs:&mut Vec<fields::Field>)->Result<()>{
        for (key,value) in std::mem::take(values){
            if value.len()<fields::THRESHOLD{values.insert(key,value);continue;}
            self.ctx.checkpoint()?;
            if refs.len()>=fields::MAX_REFS{return Err(fields::DIRECTORY_FULL.into());}
            let id=(layer,key.clone());
            let state=if let Some(old)=self.previous_field(&id,&value){
                self.stats.shared_fields+=1;
                self.stats.reused_blocks+=old.data.parts.len()as u64;
                old
            }else{
                let mut parts=Vec::with_capacity(value.len().div_ceil(PART));
                for bytes in value.as_bytes().chunks(PART){
                    self.ctx.checkpoint()?;
                    parts.push(self.put(BLOB,bytes)?);
                }
                Arc::new(fields::State{
                    token:Arc::downgrade(&value),
                    data:Asset{parts},
                    quoted_len:fields::quoted(&value),
                })
            };
            refs.push(fields::Field{layer,key,data:state.data.clone()});
            self.cache.fields.insert(id,state);
        }
        Ok(())
    }

    fn directory(&mut self,mut body:Manifest,journal:bool)->Result<Vec<u8>>{
        body.check(self.next)?;
        let split=journal&&std::iter::once(&body.metadata).chain(body.layers.iter().map(|l|&l.metadata))
            .flat_map(|map|map.values()).filter(|value|value.len()>=fields::THRESHOLD)
            .map(|value|value.len()).sum::<usize>()>LOG_INLINE;
        if !split&&self.inline_minimum(&body)<=MAX_ROOT&&let Some(bytes)=fields::encode(&body)?{
            return Ok(bytes);
        }
        self.spill(None,&mut body.metadata,&mut body.fields)?;
        for layer in &mut body.layers{
            self.spill(Some(layer.id),&mut layer.metadata,&mut body.fields)?;
        }
        body.check(self.next)?;
        fields::encode(&body)?.ok_or_else(||fields::DIRECTORY_FULL.into())
    }

    fn put(&mut self, kind: u8, bytes: &[u8]) -> Result<Block> {
        self.put_at(kind, bytes, None)
    }

    fn put_at(&mut self, kind: u8, bytes: &[u8], previous: Option<&Block>) -> Result<Block> {
        let raw = u32::try_from(bytes.len()).map_err(|_| crate::INVALID)?;
        let key = digest(kind, bytes);
        if let Some(&DigestBlock(block)) = self.pending.get(&key) {
            self.stats.deduplicated_blocks += 1;
            return Ok(block);
        }
        if let Some(&DigestBlock(block)) = self
            .cache
            .ledger
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
        {
            self.stats.reused_blocks += 1;
            return Ok(block);
        }
        // The bounded history ledger may have been cleared. An expired
        // weak identity still has a location in this file's checked stamp.
        // Only the same axis/coordinate (or its complete index) supplies
        // this hint, and only a full digest of the new bytes can accept it.
        if self.prior.is_some()
            && let Some(&block) = previous
            && block.digest == key
            && block.raw == raw
            && block.check(kind, self.next).is_ok()
        {
            self.stats.reused_blocks += 1;
            return Ok(block);
        }
        let unit = match kind {
            RGBA => 8,
            ALPHA => 2,
            _ => 0,
        };
        let mut unbuffered = false;
        let (codec, payload) = if unit != 0 && bytes.len() >= unit
            && bytes.chunks_exact(unit).all(|b| b == &bytes[..unit])
        {
            (2, &bytes[..unit])
        } else if kind == THUMB {
            (0, bytes)
        } else {
            let size = snap::raw::max_compress_len(bytes.len());
            #[cfg(test)]
            let size = if size > self.packed.capacity() {
                crate::tests::raw_blocks::packed_request(size)
            } else { size };
            let extra = size.saturating_sub(self.packed.len());
            if self.packed.try_reserve_exact(extra).is_err() {
                // Only a failed scratch allocation may bypass compression.
                // The original immutable bytes are already a valid codec 0
                // payload, including the short final part of an attachment.
                if kind != BLOB && bytes.len() < RAW_WINDOW { return Err(LOW_MEMORY.into()); }
                self.packed = Vec::new();
                unbuffered = true;
                (0, bytes)
            } else {
                self.packed.resize(size, 0);
                let n = self.encoder.compress(bytes, &mut self.packed)
                    .map_err(|_| "工程分块压缩失败")?;
                if n < bytes.len() { (1, &self.packed[..n]) } else { (0, bytes) }
            }
        };
        let block = Block {
            at: self.next,
            stored: payload.len() as u32,
            raw,
            codec,
            kind,
            digest: key,
        };
        block.check(kind, u64::MAX)?;
        let end = block.end()?;
        if let Some(dir) = self.disk
            && (unbuffered || end > self.checked)
        {
            // The raw fallback can be much larger than the normal payload.
            // Check its actual cost even inside a previously sampled range.
            space(dir, u64::from(block.stored))?;
            self.checked = if unbuffered { end } else { end.saturating_add(4 << 20) };
        }
        if unbuffered {
            for (i, part) in payload.chunks(RAW_WINDOW).enumerate() {
                tick(self.ctx, i)?;
                self.out.write_all(part).map_err(io)?;
            }
            if self.ctx.cancelled() { self.ctx.checkpoint()?; }
        } else {
            self.out.write_all(payload).map_err(io)?;
        }
        self.pending.try_reserve(1).map_err(|_| LOW_MEMORY)?;
        self.pending.replace(DigestBlock(block));
        self.next = end;
        self.stats.written_bytes += u64::from(block.stored);
        self.stats.encoded_blocks += 1;
        self.stats.encoded_tiles += u64::from(matches!(kind, RGBA | ALPHA));
        Ok(block)
    }

    fn cover(&mut self, doc: &Document) -> Result<Option<Block>> {
        match thumbnail::render(doc, self.ctx) {
            Ok(png) => png.as_deref().map(|bytes| self.put(THUMB, bytes)).transpose(),
            Err(error) if error == LOW_MEMORY => self.stream_cover(doc).map(Some),
            Err(error) => Err(error),
        }
    }

    /// Write a raw THUMB block into staging only. Its digest is unknown
    /// until the final byte, so even a repeated cover needs fresh readback
    /// verification at this offset. Never publish a partial ledger entry.
    fn stream_cover(&mut self, doc: &Document) -> Result<Block> {
        use sha2::{Digest, Sha256};
        let ctx = self.ctx;
        let plan = thumbnail::Stream::plan(doc, ctx)?;
        let raw = u32::try_from(plan.len).map_err(|_| crate::INVALID)?;
        let mut block = Block {
            at: self.next, stored: raw, raw, codec: 0, kind: THUMB, digest: [0; 32],
        };
        block.check(THUMB, u64::MAX)?;
        let end = block.end()?;
        // The stored PNG may be much larger than an ordinary compressed
        // cover. Always check its actual size, even inside a sampled range.
        if let Some(dir) = self.disk { space(dir, u64::from(raw))?; }
        self.pending.try_reserve(1).map_err(|_| LOW_MEMORY)?;
        let mut hash = Sha256::new().chain_update([THUMB]);
        let mut left = plan.len;
        let out = &mut *self.out;
        plan.write(ctx, |bytes| {
            left = left.checked_sub(bytes.len()).ok_or(crate::INVALID)?;
            let mut rest = bytes;
            while !rest.is_empty() {
                if ctx.cancelled() { ctx.checkpoint()?; }
                match out.write(rest) {
                    Ok(0) => return Err(crate::DISK.into()),
                    Ok(n) => rest = rest.get(n..).ok_or(crate::INVALID)?,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(e) => return Err(io(e)),
                }
            }
            hash.update(bytes);
            Ok(())
        })?;
        if left != 0 { return Err(crate::INVALID.into()); }
        ctx.checkpoint()?;
        block.digest = hash.finalize().into();
        self.pending.replace(DigestBlock(block));
        self.next = end;
        self.checked = end;
        self.stats.written_bytes += u64::from(raw);
        self.stats.encoded_blocks += 1;
        #[cfg(test)]
        if std::env::var_os("MD_PRESSURE_MODE").is_some() {
            eprintln!("bounded_cover streamed {raw}");
        }
        Ok(block)
    }

    fn index(&mut self, data: &[u8]) -> Result<Plane> {
        self.index_at(data, None)
    }

    fn index_at(&mut self, data: &[u8], previous: Option<&Block>) -> Result<Plane> {
        Ok(Plane {
            index: if data.is_empty() {
                None
            } else {
                Some(self.put_at(INDEX, data, previous)?)
            },
        })
    }

    fn tiles(&mut self, key: Axis, tiles: &Tiles, shared:&mut CapturePages) -> Result<Plane> {
        let first=tiles.iter().next().map(|(_,page)|Arc::as_ptr(page));
        let prior = self.prior.and_then(|c| c.planes.get(&key)).cloned();
        if let Some(state) = &prior
            && state.token.matches(tiles)
        {
            self.stats.shared_planes += 1;
            self.stats.shared_tiles += state.pages.len() as u64;
            self.stats.reused_blocks +=
                state.pages.len() as u64 + u64::from(state.plane.index.is_some());
            if let Some(first)=first {shared.first.insert(first,state.clone());}
            self.cache.planes.insert(key, state.clone());
            return Ok(state.plane);
        }
        if let Some(first)=first
            && let Some(state)=shared.first.get(&first)
            && state.token.matches(tiles)
        {
            self.stats.shared_planes+=1;
            self.stats.shared_tiles+=state.pages.len() as u64;
            self.stats.deduplicated_blocks+=state.pages.len() as u64+1;
            self.cache.planes.insert(key,state.clone());
            return Ok(state.plane);
        }
        let count = tiles.len();
        let mut index = buffer(count.checked_mul(ENTRY).ok_or(LOW_MEMORY)?)?;
        let mut pages = crate::PageIndex::new(count, LOW_MEMORY)?;
        let mut cursor = prior.as_ref().map(|p| p.pages.ordered(count));
        for (coord, tile) in tiles.iter() {
            self.pulse()?;
            let old = cursor.as_mut().and_then(|find| find(&coord));
            let address=Arc::as_ptr(tile);
            let block = if let Some((token, block)) = old
                && tile.matches_storage(token)
            {
                self.stats.shared_tiles += 1;
                self.stats.reused_blocks += 1;
                *block
            } else if let Some(&block)=shared.pages.get(&address) {
                self.stats.shared_tiles+=1;
                self.stats.deduplicated_blocks+=1;
                block
            } else {
                let view = if let Some(pixels) = tile.contiguous_pixels() {
                    pixels
                } else {
                    crate::prepare_buffer(&mut shared.samples, mousedraw_canvas::PIXELS, [0;4]).map_err(|_| LOW_MEMORY)?;
                    tile.copy_pixels(&mut shared.samples);
                    shared.samples.as_slice()
                };
                #[cfg(target_endian = "little")]
                let bytes = bytemuck::cast_slice(view);
                #[cfg(target_endian = "big")]
                let bytes = &view
                    .iter()
                    .flatten()
                    .flat_map(|v| v.to_le_bytes())
                    .collect::<Vec<_>>();
                let block = self.put_at(RGBA, bytes, old.map(|(_, block)| block))?;
                shared.pages.try_reserve(1).map_err(|_| LOW_MEMORY)?;
                shared.pages.insert(address,block);
                block
            };
            record(&mut index, coord, block);
            pages.append(coord, (Arc::downgrade(tile), block));
        }
        let plane = self.index_at(&index, prior.as_ref().and_then(|p| p.plane.index.as_ref()))?;
        let state=Arc::new(PlaneState{token:tiles.token(),plane,pages});
        if let Some(first)=first {shared.first.insert(first,state.clone());}
        self.cache.planes.insert(key,state);
        Ok(plane)
    }

    fn selection(&mut self, selection: &Selection) -> Result<A16> {
        let plane = if let Some((token, plane)) = self.prior.and_then(|c| c.selection.as_ref())
            && token.matches(selection)
        {
            self.stats.shared_planes += 1;
            self.stats.shared_tiles += plane.count() as u64;
            self.stats.reused_blocks += plane.count() as u64 + u64::from(plane.index.is_some());
            *plane
        } else {
            // Selection::iter sorts by coordinate tuple (x,y). Plane
            // records on disk are canonical row-major (y,x).
            let iter = selection.iter();
            let count = iter.size_hint().1.ok_or(LOW_MEMORY)?;
            #[cfg(test)]
            let count = crate::tests::selection_cache::request(count);
            let mut pages = buffer(count)?;
            pages.extend(iter);
            pages.sort_unstable_by_key(|(p, _)| [p[1], p[0]]);
            let mut index = buffer(pages.len().checked_mul(ENTRY).ok_or(LOW_MEMORY)?)?;
            #[cfg(target_endian = "big")]
            let mut encoded = buffer::<u16>(mousedraw_canvas::PIXELS)?;
            for (coord, values) in pages {
                self.pulse()?;
                #[cfg(target_endian = "little")]
                let bytes = bytemuck::cast_slice(values);
                #[cfg(target_endian = "big")]
                let bytes = {
                    encoded.clear();
                    encoded.extend(values.iter().map(|v| v.to_le()));
                    bytemuck::cast_slice(&encoded)
                };
                record(&mut index, coord, self.put(ALPHA, bytes)?);
            }
            self.index(&index)?
        };
        self.cache.selection = Some((selection.token(), plane));
        Ok(A16 {
            plane,
            base: selection.base(),
        })
    }

    fn asset(&mut self, key: &str, bytes: &Arc<[u8]>) -> Result<Asset> {
        if let Some(state) = self.prior.and_then(|c| c.assets.get(key))
            && std::ptr::eq(state.token.as_ptr(), Arc::as_ptr(bytes))
        {
            self.stats.reused_blocks += state.parts.parts.len() as u64;
            self.stats.shared_assets += 1;
            self.cache.assets.insert(key.to_owned(), state.clone());
            return Ok(state.parts.clone());
        }
        if bytes.len().div_ceil(PART) > 4096 {
            return Err("单个附件超过 4 GiB".into());
        }
        let mut parts = Vec::with_capacity(bytes.len().div_ceil(PART));
        for part in bytes.chunks(PART) {
            self.ctx.checkpoint()?;
            parts.push(self.put(BLOB, part)?);
        }
        let asset = Asset { parts };
        self.cache.assets.insert(
            key.to_owned(),
            Arc::new(AssetState {
                token: Arc::downgrade(bytes),
                parts: asset.clone(),
            }),
        );
        Ok(asset)
    }
}

pub(crate) fn stage(
    output: &mut impl Write,
    doc: &Document,
    capture: Capture<'_>,
    ctx: &Context,
) -> Result<Staged> {
    #[cfg(feature = "save-trace")]
    let profile = (matches!(capture.cover, Cover::Generate)
        && std::env::var_os("MD_TEST_CYCLES").is_some()).then(std::time::Instant::now);
    ctx.checkpoint()?;
    doc.validate()?;
    fields::preflight(doc)?;
    let Capture {
        version,
        previous,
        prior,
        at,
        cover,
        disk,
    } = capture;
    // A volume can report free space on Windows even for a missing
    // descendant. Check the staging directory once before any payload,
    // independently of the periodic space checks on individual blocks.
    if let Some(dir) = disk
        && !std::fs::metadata(dir).map_err(io)?.is_dir()
    {
        return Err(io(std::io::ErrorKind::NotADirectory.into()));
    }
    let mut w = Writer {
        out: output,
        next: at,
        checked: at,
        disk,
        prior,
        ctx,
        cache: Cache {
            ledger: prior.map(|c| c.ledger.clone()).unwrap_or_default(),
            ..Default::default()
        },
        pending: DigestTable::new(),
        stats: Stats::default(),
        encoder: snap::raw::Encoder::new(),
        packed: Vec::new(),
        visited: 0,
    };
    let mut shared=CapturePages::default();
    let mut layers = buffer(doc.layers.len())?;
    for l in &doc.layers {
        w.pulse()?;
        let pixels = w.tiles(Axis::Pixels(l.id), &l.pixels,&mut shared)?;
        let mask = l
            .mask
            .as_ref()
            .map(|m| w.tiles(Axis::Mask(l.id), m,&mut shared))
            .transpose()?;
        layers.push(LayerInfo::capture(l, pixels, mask));
    }
    let mut planes = BTreeMap::new();
    for (key, tiles) in &doc.planes {
        w.pulse()?;
        planes.insert(key.clone(), w.tiles(Axis::Extra(key.clone()), tiles,&mut shared)?);
    }
    drop(shared);
    let selection = doc.selection.as_ref().map(|s| w.selection(s)).transpose()?;
    let mut assets = BTreeMap::new();
    // A fresh journal or Save As has no prior commit. A sequence of
    // aliases should not cause repeated scans of a full embedded original.
    // Keys are valid only for this borrowed, immutable source snapshot.
    let mut originals=HashMap::<*const [u8],Arc<AssetState>>::new();
    for (key, data) in &doc.assets {
        w.pulse()?;
        let ptr=Arc::as_ptr(data);
        if let Some(state)=originals.get(&ptr){
            w.stats.shared_assets+=1;
            w.stats.reused_blocks+=state.parts.parts.len()as u64;
            assets.insert(key.clone(),state.parts.clone());
            w.cache.assets.insert(key.clone(),state.clone());
        }else{
            assets.insert(key.clone(),w.asset(key,data)?);
            if doc.assets.len()>1{
                originals.insert(ptr,w.cache.assets.get(key).ok_or(crate::INVALID)?.clone());
            }
        }
    }
    drop(originals);
    cover.release_packed(&mut w.packed);
    let journal=matches!(cover,Cover::Journal);
    #[cfg(feature = "save-trace")]
    let planes_us = profile.map(|t| t.elapsed().as_micros()).unwrap_or(0);
    let preview = match cover {
        Cover::Generate => w.cover(doc)?,
        Cover::Skip|Cover::Journal => None,
    };
    #[cfg(feature = "save-trace")]
    let rendered = profile.map(|t| t.elapsed().as_micros()).unwrap_or(0);
    let manifest = Manifest {
        version,
        previous: previous.map(|p| p.root),
        preview,
        size: doc.dimensions(),
        dpi: doc.dpi,
        depth: doc.depth,
        paper: doc.paper,
        active: doc.active,
        edit_mask: doc.edit_mask,
        layers,
        selection,
        planes,
        assets,
        metadata: doc.metadata.clone(),
        fields: Vec::new(),
    };
    let bytes = w.directory(manifest,journal)?;
    let root = w.put(ROOT, &bytes)?;
    if journal {
        w.cache.journal_start = prior.and_then(|cache| cache.journal_start)
            .or_else(|| previous.is_none().then_some(w.next));
    }
    let head = Head {
        root,
        version,
        preview,
        slot: previous.map_or(0, |h| 1 - h.slot),
    };
    ctx.checkpoint()?;
    #[cfg(feature = "save-trace")]
    if let Some(t) = profile {
        eprintln!("cycle_stage {} {} {} {} {} {} {} {}", version.revision, planes_us,
            rendered - planes_us, t.elapsed().as_micros() - rendered, w.stats.encoded_tiles,
            w.stats.shared_tiles, w.stats.written_bytes, w.stats.shared_planes);
    }
    Ok(Staged {
        head,
        cache: w.cache,
        stats: w.stats,
        fresh: w.pending,
    })
}

/// A self-contained, single-version copy for Android document providers or
/// transport. Use save() for files so large projects need no output buffer.
pub fn encode(doc: &Document, revision: u64, ctx: &Context) -> Result<Vec<u8>> {
    encode_memory(doc,revision,Cover::Generate,usize::MAX,ctx)
}

/// A complete, single-generation snapshot with a revision and cover.
/// The encoded message and strict decode working set have separate limits.
/// None means the output would exceed its cap or the local strict reader
/// could not admit it. The remote reader must still enforce its own budget.
pub fn encode_for_transfer(
    doc: &Document, revision: u64, limit: usize, budget: usize, ctx: &Context,
) -> Result<Option<Vec<u8>>> {
    ctx.checkpoint()?;
    let budget = budget.min(crate::LIMIT);
    let limit = limit.min(budget);
    if limit <= START as usize { return Ok(None); }
    let Some(bytes) = encode_capped(doc, revision, Cover::Generate, limit, ctx)? else {
        ctx.checkpoint()?;
        return Ok(None);
    };
    match crate::read::admit_transfer(&bytes, budget, ctx) {
        Ok(()) => Ok(Some(bytes)),
        Err(e) if e == crate::BUDGET => Ok(None),
        Err(e) => Err(e),
    }
}

/// Extra scratch for a fresh single-version capture. Shared input pages
/// and the caller's sink are accounted for separately by the work pool.
pub fn snapshot_reservation(doc:&Document)->usize{
    let mut json=4096usize;
    let mut parts=0usize;
    let mut names=0usize;
    for map in std::iter::once(&doc.metadata).chain(doc.layers.iter().map(|l|&l.metadata)){
        for (name,value) in map{
            names=names.saturating_add(name.len()+256);
            let n=value.len().div_ceil(PART);
            if value.len()>=fields::THRESHOLD{parts=parts.saturating_add(n);}
            let cost=value.len().saturating_mul(6).max(128+n*320);
            json=json.saturating_add(name.len().saturating_mul(6)).saturating_add(cost);
        }
    }
    for layer in &doc.layers{
        names=names.saturating_add(layer.name.len()+384);
        json=json.saturating_add(1600).saturating_add(layer.name.len().saturating_mul(6));
    }
    for key in doc.planes.keys(){
        names=names.saturating_add(key.len()+192);
        json=json.saturating_add(key.len().saturating_mul(6)).saturating_add(384);
    }
    for (key,data) in &doc.assets{
        let n=data.len().div_ceil(PART);
        parts=parts.saturating_add(n);
        names=names.saturating_add(key.len()+256);
        json=json.saturating_add(key.len().saturating_mul(6)).saturating_add(128+n*320);
    }
    let selection=doc.selection.as_ref().map_or(0,|s|s.bytes()/(mousedraw_canvas::PIXELS*2));
    let pages=doc.stored_tiles().saturating_add(selection).saturating_add(parts);
    let render=if mousedraw_canvas::style::present(doc){24usize<<20}else{8usize<<20};
    render.saturating_add(json.min(MAX_ROOT)*4)
        .saturating_add(names.saturating_mul(3))
        .saturating_add(pages.saturating_mul(768))
}

/// Stream one generation with its cover to a caller-owned, empty, seekable
/// temporary destination. The caller must discard it on *any* error, and
/// sync and publish only after success. Use save() for an existing file.
pub fn write_snapshot<W:Write+Seek>(
    mut sink:W,doc:&Document,revision:u64,budget:usize,ctx:&Context,
)->Result<()>{
    ctx.checkpoint()?;
    if budget<snapshot_reservation(doc){return Err("完整工程快照超过本次内存额度".into());}
    if sink.seek(SeekFrom::End(0)).map_err(io)?!=0{
        return Err("工程快照需要空白临时文件，已有内容未修改".into());
    }
    sink.seek(SeekFrom::Start(START)).map_err(io)?;
    let staged=stage(&mut sink,doc,Capture{
        version:version(1,revision),previous:None,prior:None,at:START,
        cover:Cover::Generate,disk:None,
    },ctx)?;
    sink.flush().map_err(io)?;
    ctx.checkpoint()?;
    // No valid pointer before the complete body and final cancellation
    // boundary. An error on either slot still requires discarding the
    // entire temporary file. Flush does not guarantee durable publication.
    staged.head.write(&mut sink)?;
    Head{slot:1,..staged.head}.write(&mut sink)?;
    sink.flush().map_err(io)?;
    sink.seek(SeekFrom::End(0)).map_err(io)?;
    Ok(())
}

/// Limit the *encoded* capture only. Use encode_embedded_with_limit on a
/// bounded worker. Originals need no duplicate cover in the gallery.
pub fn encode_embedded(doc:&Document,limit:usize,ctx:&Context)->Result<Vec<u8>>{
    encode_memory(doc,0,Cover::Skip,limit,ctx)
}

/// Encode a standalone original under both a delivery-size limit and a
/// temporary workspace limit. Caller accounts for the input snapshot.
pub fn encode_embedded_with_limit(doc:&Document,limit:usize,budget:usize,ctx:&Context)->Result<Vec<u8>>{
    let max=reservation::embedded_room(doc,limit,budget,ctx)?;
    encode_embedded(doc,max,ctx)
}
struct Limited<'a>{
    out:&'a mut Cursor<Vec<u8>>,
    limit:usize,
    exceeded:bool,
}
impl Write for Limited<'_>{
    fn write(&mut self,bytes:&[u8])->std::io::Result<usize>{
        let failure=||std::io::Error::other("嵌入原稿超出当前内存预算");
        let end=(self.out.position() as usize).checked_add(bytes.len()).ok_or_else(failure)?;
        if end>self.limit{
            self.exceeded=true;
            return Err(failure());
        }
        let buf=self.out.get_mut();
        if end>buf.capacity(){
            let n=end.max(buf.capacity().saturating_mul(2)).min(self.limit);
            buf.try_reserve_exact(n-buf.len()).map_err(|_|failure())?;
        }
        self.out.write(bytes)
    }
    fn flush(&mut self)->std::io::Result<()>{self.out.flush()}
}
fn encode_memory(doc:&Document,revision:u64,cover:Cover,limit:usize,ctx:&Context)->Result<Vec<u8>>{
    encode_capped(doc,revision,cover,limit,ctx)?
        .ok_or_else(||io(std::io::Error::other("嵌入原稿超出当前内存预算")))
}
fn encode_capped(doc:&Document,revision:u64,cover:Cover,limit:usize,ctx:&Context)->Result<Option<Vec<u8>>>{
    let mut output = Cursor::new(Vec::new());
    output.seek(SeekFrom::Start(START)).map_err(io)?;
    let mut sink = Limited{out:&mut output,limit,exceeded:false};
    let staged = stage(
        &mut sink,
        doc,
        Capture {
            version: version(1, revision),
            previous: None,
            prior: None,
            at: START,
            cover,
            disk: None,
        },
        ctx,
    );
    if sink.exceeded { return Ok(None); }
    let staged = staged?;
    staged.head.write(&mut output)?;
    Head {
        slot: 1,
        ..staged.head
    }
    .write(&mut output)?;
    Ok(Some(output.into_inner()))
}

#[test]
fn transfer_limit_precedes_growth_and_keeps_cover_revision_and_cancellation() {
    use mousedraw_canvas::Depth;
    use std::sync::atomic::AtomicBool;

    let mut output = Cursor::new(Vec::new());
    output.set_position(START);
    let mut bounded = Limited { out: &mut output, limit: START as usize + 64, exceeded: false };
    assert!(bounded.write_all(&[9; 65]).is_err());
    assert!(bounded.exceeded);
    assert_eq!(output.get_ref().capacity(), 0);
    assert_eq!(output.position(), START);

    let mut d = Document::new(128, 128, Depth::Sixteen).unwrap();
    let mut seed = 63u32;
    for y in 0..128 {
        for word in d.active_mut().pixels.row_mut(0, y, 128).iter_mut().flatten() {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            *word = (seed >> 16) as u16;
        }
    }
    let ctx = Context::standalone();
    let room = 8 << 20;
    assert!(encode_for_transfer(&d, 101, 32 << 10, room, &ctx).unwrap().is_none());
    let bytes = encode_for_transfer(&d, 101, room, room, &ctx).unwrap().unwrap();
    assert!(bytes.len() > 32 << 10);
    let mut reader = crate::Reader::new(Cursor::new(bytes.as_slice())).unwrap();
    assert_eq!(reader.summary().version.revision, 101);
    assert!(!reader.preview().unwrap().is_empty());
    assert!(reader.document(room, &ctx).unwrap().current_plane().tile([0, 0]).unwrap()
        .same_pixels(d.current_plane().tile([0, 0]).unwrap()));
    let stopped = Context::from_stop(Arc::new(AtomicBool::new(true)));
    assert!(encode_for_transfer(&d, 101, room, room, &stopped).is_err());
}

// Compaction streams one sparse plane directory and one pixel block at a
// time. No historical Document or full-size image is decoded into memory.
#[derive(Default)]
pub(crate) struct Repack {
    pub head: Option<Head>,
    pub cache: Cache,
    pub stats: Stats,
    mapped: HashMap<Block, Block>,
}

// Both callers have already ruled out a hit. The directory budget does
// not guarantee one contiguous allocation while the old buckets are live.
fn remember_move(mapped: &mut HashMap<Block, Block>, old: Block, new: Block) -> Result<()> {
    if mapped.len() == mapped.capacity() {
        #[cfg(test)]
        let growth = crate::tests::repack_map::request(old.kind, mapped.len());
        #[cfg(not(test))]
        let growth = 1;
        mapped.try_reserve(growth).map_err(|_| LOW_MEMORY)?;
    }
    mapped.insert(old, new);
    Ok(())
}

impl<W: Write> Writer<'_, W> {
    fn relocate(
        &mut self,
        source: &mut (impl Read + Seek),
        old: Block,
        mapped: &mut HashMap<Block, Block>,
    ) -> Result<Block> {
        self.pulse()?;
        if let Some(&new) = mapped.get(&old) {
            self.stats.reused_blocks += 1;
            return Ok(new);
        }
        if mapped.len() >= 1_048_576 {
            return Err("整理所需的分块索引超过预算，请减少保留版本数".into());
        }
        let bytes = old.read(source)?;
        if old.kind == THUMB {
            thumbnail::validate(&bytes)?;
        }
        let new = self.put(old.kind, &bytes)?;
        drop(bytes);
        remember_move(mapped, old, new)?;
        Ok(new)
    }
    fn move_plane(
        &mut self,
        source: &mut (impl Read + Seek),
        plane: &mut Plane,
        grid: [u32; 2],
        kind: u8,
        mapped: &mut HashMap<Block, Block>,
    ) -> Result<()> {
        let Some(old) = plane.index else {
            return Ok(());
        };
        let entries = plane.entries(source, grid, kind)?;
        if let Some(&new) = mapped.get(&old) {
            self.stats.reused_blocks += entries.len() as u64 + 1;
            plane.index = Some(new);
            return Ok(());
        }
        let mut bytes = buffer(old.raw as usize)?;
        for (coord, block) in entries {
            record(&mut bytes, coord, self.relocate(source, block, mapped)?);
        }
        let new = self.put(INDEX, &bytes)?;
        drop(bytes);
        remember_move(mapped, old, new)?;
        plane.index = Some(new);
        Ok(())
    }
}

impl Repack {
    pub fn push(
        &mut self,
        source: &mut (impl Read + Seek),
        mut body: Manifest,
        output: &mut std::fs::File,
        dir: &Path,
        ctx: &Context,
    ) -> Result<()> {
        let at = self.head.map_or(Ok(START), |head| head.root.end())?;
        output.seek(SeekFrom::Start(at)).map_err(io)?;
        let mut writer = Writer {
            out: &mut *output,
            next: at,
            checked: at,
            disk: Some(dir),
            prior: None,
            ctx,
            cache: Cache {
                ledger: self.cache.ledger.clone(),
                ..Default::default()
            },
            pending: DigestTable::new(),
            stats: self.stats,
            encoder: snap::raw::Encoder::new(),
            packed: Vec::new(),
            visited: 0,
        };
        let grid = body.grid();
        for layer in &mut body.layers {
            writer.move_plane(source, &mut layer.pixels, grid, RGBA, &mut self.mapped)?;
            if let Some(mask) = &mut layer.mask {
                writer.move_plane(source, mask, grid, RGBA, &mut self.mapped)?;
            }
        }
        for plane in body.planes.values_mut() {
            writer.move_plane(source, plane, grid, RGBA, &mut self.mapped)?;
        }
        if let Some(s) = &mut body.selection {
            writer.move_plane(source, &mut s.plane, grid, ALPHA, &mut self.mapped)?;
        }
        for asset in body.assets.values_mut().chain(body.fields.iter_mut().map(|v|&mut v.data)) {
            for block in &mut asset.parts {
                *block = writer.relocate(source, *block, &mut self.mapped)?;
            }
        }
        if let Some(cover) = body.preview {
            body.preview = Some(writer.relocate(source, cover, &mut self.mapped)?);
        }
        body.previous = self.head.map(|h| h.root);
        body.check(writer.next)?;
        let bytes = fields::encode(&body)?.ok_or(fields::DIRECTORY_FULL)?;
        let root = writer.put(ROOT, &bytes)?;
        let head = Head {
            root,
            version: body.version,
            preview: body.preview,
            slot: self.head.map_or(0, |h| 1 - h.slot),
        };
        let mut staged = Staged {
            head,
            cache: writer.cache,
            stats: writer.stats,
            fresh: writer.pending,
        };
        drop((writer.packed, writer.encoder));
        staged.verify(output, 0, ctx)?;
        staged.publish();
        head.write(output)?;
        if self.head.is_none() {
            Head { slot: 1, ..head }.write(output)?;
        }
        self.stats = staged.stats;
        self.stats.written_bytes += if self.head.is_none() {
            START
        } else {
            SLOT as u64
        };
        self.head = Some(head);
        Ok(())
    }

    /// Preserve weak COW identities across a successful file replacement.
    pub fn rebind(&mut self, source: &Cache) -> Result<()> {
        let mapped = &self.mapped;
        let translate = |block: &Block| mapped.get(block).copied().ok_or_else(|| crate::INVALID.to_owned());
        let plane = |p: Plane| -> Result<Plane> {
            Ok(Plane {
                index: p.index.as_ref().map(translate).transpose()?,
            })
        };
        for (axis, old) in &source.planes {
            let pages = old.pages.rebind(&translate)?;
            self.cache.planes.insert(
                axis.clone(),
                Arc::new(PlaneState {
                    token: old.token.clone(),
                    plane: plane(old.plane)?,
                    pages,
                }),
            );
        }
        for (key, old) in &source.assets {
            let mut parts = Vec::new();
            for block in &old.parts.parts {
                parts.push(translate(block)?);
            }
            self.cache.assets.insert(
                key.clone(),
                Arc::new(AssetState {
                    token: old.token.clone(),
                    parts: Asset { parts },
                }),
            );
        }
        for (id,old) in &source.fields{
            let mut parts=Vec::with_capacity(old.data.parts.len());
            for block in &old.data.parts{parts.push(translate(block)?);}
            self.cache.fields.insert(id.clone(),Arc::new(fields::State{
                token:old.token.clone(),data:Asset{parts},quoted_len:old.quoted_len,
            }));
        }
        if let Some((token, p)) = &source.selection {
            self.cache.selection = Some((token.clone(), plane(*p)?));
        }
        Ok(())
    }
}
