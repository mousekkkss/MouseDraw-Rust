use crate::{
    assets::Kind,
    codec::{Bytes, Pages},
    directory::{Block, Directory},
    *,
};
use mousedraw_canvas::{Depth, Tiles, rgba16};
use mousedraw_workset::Context;
use std::{
    collections::HashMap,
    fs::File,
    io::{Cursor, Read, Seek, SeekFrom},
    path::Path,
    sync::Arc,
};

/// Import an explicitly selected project. No operation writes to the source.
/// The byte budget includes decoded pages, resident attachments, directory
/// overhead and the transient buffers needed for decompression.
pub fn read(path: &Path, repair: bool, budget: usize, ctx: &Context) -> Result<Imported> {
    ctx.checkpoint()?;
    let mut file = File::open(path).map_err(io)?;
    let intent=if repair{Intent::Repair}else{Intent::Open};
    path_reader(&mut file,intent,budget,ctx)
}

/// Validate the locked handle selected for transfer, never a new file
/// reached by resolving its name again. A sanitised copy is not authority
/// to send the bytes from which it was derived.
pub fn read_for_transfer(file:&mut File,budget:usize,ctx:&Context)->Result<Imported>{
    ctx.checkpoint()?;
    file.rewind().map_err(io)?;
    path_reader(file,Intent::Transfer,budget,ctx)
}

/// Render the selected file without resolving its path again. Reading the
/// logical legacy rows alone is insufficient for active vector masks.
pub fn read_for_preview(file:&mut File,budget:usize,ctx:&Context)->Result<Document>{
    ctx.checkpoint()?;
    file.rewind().map_err(io)?;
    Ok(path_reader(file,Intent::Preview,budget,ctx)?.doc)
}

fn path_reader(file:&mut File,intent:Intent,budget:usize,ctx:&Context)->Result<Imported>{
    let original = file.metadata().map_err(io)?;
    if !original.is_file() {
        return Err("请选择一个工程文件".into());
    }
    let result=decode(&mut *file,original.len(),intent,budget,ctx)?;
    let current=file.metadata().map_err(io)?;
    if current.len()!=original.len() || current.modified().ok()!=original.modified().ok() {
        return Err("读取期间原工程发生变化，请重新打开".into());
    }
    Ok(result)
}

/// Strictly decode the supplied bytes in place. The enclosing project owns
/// the input slice. No intermediate file or path from its metadata is used.
pub fn from_bytes(data:&[u8],budget:usize,ctx:&Context)->Result<Imported>{
    decode(Cursor::new(data),data.len() as u64,Intent::Open,budget,ctx)
}

enum Intent{Open,Repair,Preview,Transfer,Embedded,Crop([usize;2])}

pub fn object(data:&[u8],budget:usize,ctx:&Context)->Result<Imported>{
    transfer::embedded(data,budget,ctx)?;
    decode(Cursor::new(data),data.len() as u64,Intent::Embedded,budget,ctx)
}

pub(crate) fn cropped(data:&[u8],size:[usize;2],budget:usize,ctx:&Context)->Result<Document>{
    transfer::embedded(data,budget,ctx)?;
    Ok(decode(Cursor::new(data),data.len() as u64,Intent::Crop(size),budget,ctx)?.doc)
}

fn decode(mut file:impl Read+Seek,total:u64,intent:Intent,budget:usize,ctx:&Context)->Result<Imported>{
    ctx.checkpoint()?;
    let repair=matches!(intent,Intent::Repair);
    let mut budget = Budget(budget);
    let mut dir=directory::checked(&mut file,total,repair,&mut budget,matches!(intent,Intent::Transfer).then_some(ctx))?;
    if let Intent::Crop(size)=intent
        && (dir.mdraw||size!=[dir.width,dir.height]||nonnull(&dir.root,"cropSource").is_some()){
        return Err("裁剪原稿的尺寸或嵌套关系与记录不符".into());
    }
    let labels = manifest::inspect(&mut dir)?;
    let kinds = assets::uses(&dir)?;
    assets::check_work(&kinds,budget.0)?;
    ctx.checkpoint()?;
    let mut images = vec![false; dir.logical()];
    for layer in manifest::list(&dir.root, "layers")? {
        *images.get_mut(count(&layer["image"])?).ok_or(INVALID)? = true;
    }
    let mut reader = Reader {
        images,
        file,
        budget,
        ctx,
        repair,
        warnings: Vec::new(),
        losses: 0,
        intact: 0,
    };
    let attachments = reader.attachments(&mut dir, &kinds)?;
    let planes = if dir.mdraw {
        reader.png_planes(&dir, &labels)?
    } else {
        reader.tile_planes(&dir, &labels)?
    };
    if reader.intact == 0 {
        return Err("所有图层的原图块均已损坏，目录无法还原像素".into());
    }
    if reader.losses != 0 {
        reader.warnings.push(format!(
            "修复副本共有 {} 个受损区域或附件，原件未修改",
            reader.losses
        ));
    }
    ctx.checkpoint()?;
    // Never trust a restored default tile as the target of an old undo
    // operation. Previews and read-only transport checks need no bindings.
    let trace_source=(reader.losses==0&&!matches!(intent,Intent::Preview|Intent::Transfer)).then_some(ctx);
    let mut result = manifest::build(
        dir,
        planes,
        attachments,
        reader.warnings,
        &mut reader.budget,
        trace_source,
    )?;
    {
        let records:mousedraw_fill::archive::Index=kinds.iter().enumerate().filter_map(|(id,kind)|{
            if let Kind::Pattern(size)=kind
                && result.doc.assets.get(&assets::key(id)).is_some_and(|v|!v.is_empty()){
                Some((id,*size))
            }else{None}
        }).collect();
        if !records.is_empty(){
            let value=serde_json::to_string(&records).map_err(|_|INVALID)?;
            reader.budget.spend(value.len())?;
            result.doc.metadata.insert(mousedraw_fill::archive::INDEX.into(),value.into());
        }
        let notes=if repair{
            mousedraw_refine::repair_with_limit(&mut result.doc,reader.budget.0,ctx)?
        }else{
            mousedraw_refine::sanitize_with_limit(&mut result.doc,reader.budget.0,ctx)?
        };
        // An original must be returned byte-for-byte. Never hand the
        // unsanitized payload to the save dialog after cleaning its copy.
        if matches!(intent,Intent::Transfer|Intent::Embedded|Intent::Crop(_))&&!notes.is_empty(){
            return Err(transfer::PRIVATE.into());
        }
        result.warnings.extend(notes);
        if matches!(intent,Intent::Transfer){
            transfer::check(None,&result.doc,reader.budget.0,ctx)?;
        }
        if matches!(intent,Intent::Embedded|Intent::Crop(_)|Intent::Preview){
            complete_masks(&mut result.doc,false,reader.budget.0,ctx)?;
            result.doc.validate()?;
        }
    }
    ctx.checkpoint()?;
    Ok(result)
}

struct Reader<'a, F> {
    images: Vec<bool>,
    file: F,
    budget: Budget,
    ctx: &'a Context,
    repair: bool,
    warnings: Vec<String>,
    losses: usize,
    intact: usize,
}

fn raw(file: &mut (impl Read+Seek), block: &Block) -> Result<Vec<u8>> {
    file.seek(SeekFrom::Start(block.offset)).map_err(io)?;
    let mut bytes = vec![0; block.size];
    file.read_exact(&mut bytes).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            PAYLOAD.to_string()
        } else {
            io(e)
        }
    })?;
    if hash(&bytes) != block.digest {
        return Err(PAYLOAD.into());
    }
    Ok(bytes)
}

#[derive(Clone, Copy)]
enum Loss {
    High,
    Low,
}

type Cached = (Pages, Option<Loss>);
type AssetBytes = Vec<Arc<[u8]>>;

impl<F:Read+Seek> Reader<'_,F> {
    fn damage(&mut self, message: String) {
        self.losses += 1;
        if self.losses <= 64 {
            self.warnings.push(message);
        }
    }

    fn attachment(&mut self, dir: &Directory, i: usize, kind: Kind) -> Result<Arc<[u8]>> {
        let entry = &dir.assets[i];
        self.budget.spend(entry.size)?;
        self.budget.need(entry.size.saturating_add(MAX_BLOCK * 3))?;
        let mut bytes = Vec::with_capacity(entry.size);
        for (part, &id) in entry.parts.iter().enumerate() {
            self.ctx.checkpoint()?;
            let block = raw(&mut self.file, &dir.blocks[id])?;
            if let Kind::Margin(w, h) = kind {
                let cell = part % grid(w, h);
                let x = cell % w.div_ceil(SIDE) * SIDE;
                let y = cell / w.div_ceil(SIDE) * SIDE;
                codec::decode(&block, (w - x).min(SIDE), (h - y).min(SIDE))?;
            }
            bytes.extend_from_slice(&block);
        }
        assets::nested(kind, &bytes, self.budget.0, self.ctx)?;
        Ok(bytes.into())
    }

    fn attachments(&mut self, dir: &mut Directory, kinds: &[Kind]) -> Result<AssetBytes> {
        let mut values = Vec::new();
        let mut damaged = false;
        for (i, &kind) in kinds.iter().enumerate() {
            let before=self.budget.0;
            match self.attachment(dir, i, kind) {
                Ok(bytes) => values.push(bytes),
                Err(e) if self.repair && e == PAYLOAD => {
                    self.ctx.checkpoint()?;
                    self.budget.0=before;
                    values.push(Arc::from([]));
                    self.damage(format!("附件 {} 校验失败", i + 1));
                    damaged = true;
                }
                Err(e) => return Err(format!("附件 {} 读取失败，{e}", i + 1)),
            }
        }
        if damaged {
            repair::attachments(dir,kinds,&mut values,&mut self.warnings,&mut self.budget,self.ctx)?;
        }
        Ok(values)
    }

    fn piece(&mut self, block: &Block, w: usize, h: usize) -> Result<Option<Bytes>> {
        let decoded = raw(&mut self.file, block).and_then(|data| codec::decode(&data, w, h));
        match decoded {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if self.repair && e == PAYLOAD => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn pages(
        &mut self,
        dir: &Directory,
        high: usize,
        low: Option<usize>,
        w: usize,
        h: usize,
    ) -> Result<Cached> {
        self.budget.need(w * h * 16 + 8)?;
        let Some(top) = self.piece(&dir.blocks[high], w, h)? else {
            return Ok((Pages::default(), Some(Loss::High)));
        };
        let bottom = match low {
            Some(id) if id != high => self.piece(&dir.blocks[id], w, h)?,
            _ => None,
        };
        let loss = (low.is_some_and(|id| id != high) && bottom.is_none()).then_some(Loss::Low);
        let scratch = w * h * if bottom.is_some() { 8 } else { 4 };
        self.budget.spend(scratch)?;
        let pages = Pages::make(&top, bottom.as_ref(), w, h, &mut self.budget)?;
        self.budget.0 += scratch;
        Ok((pages, loss))
    }

    fn tile_planes(&mut self, dir: &Directory, labels: &[String]) -> Result<Vec<Option<Tiles>>> {
        // The same encoded bytes may represent multiple edge geometries.
        // Include both byte planes and the clipped rectangle in the key.
        let mut cache = HashMap::new();
        let logical = dir.logical();
        let cols = dir.width.div_ceil(SIDE);
        let mut result = Vec::with_capacity(logical);
        for (i, name) in labels.iter().enumerate() {
            let mut tiles = Tiles::default();
            for (cell, &high) in dir.streams[i].iter().enumerate() {
                self.ctx.checkpoint()?;
                let col = cell % cols;
                let row = cell / cols;
                let (x, y) = (col * SIDE, row * SIDE);
                let (w, h) = ((dir.width - x).min(SIDE), (dir.height - y).min(SIDE));
                let low = (dir.depth == Depth::Sixteen).then(|| dir.streams[logical + i][cell]);
                let key = (high, low, w, h);
                let (pages, loss) = match cache.entry(key) {
                    std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                    std::collections::hash_map::Entry::Vacant(e) => {
                        self.budget.spend(192)?;
                        let data = self
                            .pages(dir, high, low, w, h)
                            .map_err(|e| format!("{name}，面 {i}，像素 ({x}, {y})，{e}"))?;
                        e.insert(data)
                    }
                };
                if !matches!(loss, Some(Loss::High)) && self.images[i] {
                    self.intact += 1;
                }
                if let Some(loss) = loss {
                    let action = match loss {
                        Loss::High => "主块损坏，已替换为透明块",
                        Loss::Low => "低位损坏，已用高字节重复近似",
                    };
                    self.damage(format!("{name}，面 {i}，区域 ({x}, {y}) {w}×{h}，{action}"));
                }
                pages.put(&mut tiles, col, row, &mut self.budget)?;
            }
            result.push(Some(tiles));
        }
        Ok(result)
    }

    fn png_planes(&mut self, dir: &Directory, labels: &[String]) -> Result<Vec<Option<Tiles>>> {
        let (width, height) = (dir.width, dir.height);
        let mut planes = Vec::with_capacity(labels.len());
        for (i, (block, name)) in dir.blocks.iter().zip(labels).enumerate() {
            self.ctx.checkpoint()?;
            let scratch = block
                .size
                .saturating_add(width * height * 12)
                .saturating_add(1 << 20);
            self.budget.need(scratch)?;
            let image = raw(&mut self.file, block).and_then(|bytes| png(bytes, width, height, self.ctx));
            let image = match image {
                Ok(image) => image,
                Err(e) if self.repair && e == PAYLOAD => {
                    self.damage(format!("{name} 的 PNG 损坏，已用透明图替代"));
                    planes.push(Some(Tiles::default()));
                    continue;
                }
                Err(e) => return Err(format!("{name}，{e}")),
            };
            if self.images[i] {
                self.intact += 1;
            }
            self.budget.spend(image.len())?;
            let mut tiles = Tiles::default();
            for y in (0..height).step_by(SIDE) {
                for x in (0..width).step_by(SIDE) {
                    self.ctx.checkpoint()?;
                    let pages = Pages::pixels(
                        (width - x).min(SIDE),
                        (height - y).min(SIDE),
                        &mut self.budget,
                        |dx, dy| rgba16(image.get_pixel((x + dx) as u32, (y + dy) as u32).0),
                    )?;
                    pages.put(&mut tiles, x / SIDE, y / SIDE, &mut self.budget)?;
                }
            }
            self.budget.0 += image.len();
            planes.push(Some(tiles));
        }
        Ok(planes)
    }
}

// Decoders can finish after the last image row without consuming IEND.
// The archive hash alone cannot detect a truncated PNG packed that way.
fn png_chunks(bytes: &[u8], ctx: &Context) -> Result<()> {
    let mut remaining = bytes.get(8..).ok_or(PAYLOAD)?;
    let mut seen_data = false;
    let mut after_data = false;
    let mut chunks = 0usize;
    while remaining.len() >= 12 {
        if chunks.is_multiple_of(1024) {
            ctx.checkpoint()?;
        }
        let size = u32::from_be_bytes(remaining[..4].try_into().unwrap()) as usize;
        if size > remaining.len() - 12 {
            return Err(PAYLOAD.into());
        }
        let kind = &remaining[4..8];
        if (chunks == 0) != (kind == b"IHDR") || (chunks == 0 && size != 13) {
            return Err(PAYLOAD.into());
        }
        let mut crc = crc32fast::Hasher::new();
        for part in remaining[4..8 + size].chunks(1 << 20) {
            if size >= 1 << 20 {
                ctx.checkpoint()?;
            }
            crc.update(part);
        }
        if crc.finalize().to_be_bytes() != remaining[8 + size..12 + size] {
            return Err(PAYLOAD.into());
        }
        remaining = &remaining[12 + size..];
        match kind {
            b"IEND" if seen_data && size == 0 && remaining.is_empty() => return Ok(()),
            b"IDAT" if !after_data => seen_data = true,
            b"IDAT" | b"IEND" | b"acTL" | b"fcTL" | b"fdAT" => return Err(PAYLOAD.into()),
            _ if seen_data => after_data = true,
            _ => {}
        }
        chunks += 1;
    }
    Err(PAYLOAD.into())
}

fn png(bytes: Vec<u8>, w: usize, h: usize, ctx: &Context) -> Result<image::RgbaImage> {
    if bytes.get(..8) != Some(b"\x89PNG\r\n\x1a\n")
        || bytes.len() < 33
        || bytes[24] > 8
        || bytes[16..20] != (w as u32).to_be_bytes()
        || bytes[20..24] != (h as u32).to_be_bytes()
    {
        return Err(PAYLOAD.into());
    }
    png_chunks(&bytes, ctx)?;
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes.as_slice()), image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(w as u32);
    limits.max_image_height = Some(h as u32);
    limits.max_alloc = Some((w * h * 12 + (1 << 20)) as u64);
    reader.limits(limits);
    let decoded = reader.decode().map_err(|_| PAYLOAD)?;
    drop(bytes);
    if decoded.width() as usize != w || decoded.height() as usize != h {
        return Err(PAYLOAD.into());
    }
    Ok(decoded.into_rgba8())
}
