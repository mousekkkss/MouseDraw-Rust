//! Open validates the manifest without inflating paint, masks or assets.
//! Each accessor subsequently verifies just the data it consumes.
use crate::{
    AssetState, Axis, BUDGET, Cache, Context, DAMAGED, Document, INVALID, LIMIT, PlaneState,
    Result, Version, block::*, directory::*, fields, io, thumbnail, tick,
};
use mousedraw_canvas::{Coord, Depth, Layer, PIXELS, Selection, SelectionPage, Tile, Tiles};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::File,
    io::{Cursor, Read, Seek},
    path::Path,
    sync::Arc,
};
mod styled;
mod sharing;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageMode { Strict, Placement, Editable }

pub use sharing::{tile_charge,plane_charge,document_charge,editable_postload_charge};
#[derive(Clone,Copy,PartialEq)]
enum Channel{Paint,Mask,Vector}
type Part=(u32,usize,Channel,Block);

/// Prefix needed for an attachment probe, including both commit headers.
pub const ATTACHMENT_PREFIX:usize=STRIDE as usize+SLOT;

/// A bounded routing hint for transfer checks. No branch authenticates a
/// payload or authorizes opening it; the consumer still verifies its data.
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum AttachmentProbe{Project,SecondaryOnly,Text,Binary}

pub fn probe_attachment(name:&str,prefix:&[u8])->AttachmentProbe{
    if prefix.starts_with(MAGIC)||prefix.starts_with(b"MDS\x1a0001")||prefix.starts_with(b"MDRAW001"){
        return AttachmentProbe::Project;
    }
    // Metadata and compressed samples in an ordinary image may happen to
    // contain an eight-byte marker. A real redundant header is stronger
    // evidence, even if the first bytes also match a known image format.
    let image=prefix.starts_with(b"\x89PNG\r\n\x1a\n")||prefix.starts_with(b"\xff\xd8\xff")
        ||prefix.starts_with(b"II*\0")||prefix.starts_with(b"MM\0*")
        ||prefix.starts_with(b"GIF87a")||prefix.starts_with(b"GIF89a")
        ||prefix.starts_with(b"RIFF")&&prefix.get(8..12)==Some(b"WEBP".as_slice());
    if prefix.get(STRIDE as usize..STRIDE as usize+8)==Some(MAGIC.as_slice())
        &&(!image||Head::valid_backup(prefix)){
        return AttachmentProbe::SecondaryOnly;
    }
    if image{return AttachmentProbe::Binary;}
    let raw=prefix.strip_prefix(&[239,187,191]).unwrap_or(prefix);
    let initial=raw.iter().take(512).find(|c|!c.is_ascii_whitespace()).copied();
    let named=name.rsplit_once('.').is_some_and(|(_,s)|s.eq_ignore_ascii_case("json")||s.eq_ignore_ascii_case("txt"));
    // Whitespace can take up a full block before the first JSON token.
    if named||matches!(initial,None|Some(b'{'|b'['|b'"')){
        AttachmentProbe::Text
    }else{AttachmentProbe::Binary}
}

#[derive(Clone, Debug)]
pub struct Summary {
    pub version: Version,
    pub width: u32,
    pub height: u32,
    pub dpi: f32,
    pub depth: Depth,
    pub layers: Vec<(u64, String)>,
    pub has_preview: bool,
    /// Conservative unshared estimate. Full and per-layer reads can prove
    /// a smaller working set by checking the referenced indexes on demand.
    pub required_bytes: usize,
}

pub struct Reader<R = File> {
    pub(crate) input: R,
    pub(crate) head: Head,
    pub(crate) incomplete: Option<Head>,
    pub(crate) body: Manifest,
    last_index: Option<(Block, Vec<(Coord, Block)>)>,
}

impl Reader<File> {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::new(File::open(path).map_err(io)?)
    }
}

impl<R: Read + Seek> Reader<R> {
    pub fn new(input: R) -> Result<Self> {
        Self::new_with_limit(input, LIMIT)
    }

    /// Check the manifest's expanded cost before allocating its payload.
    /// Pass the same budget to document() and previous_with_limit() when
    /// reading untrusted or externally supplied projects.
    pub fn new_with_limit(mut input: R, budget: usize) -> Result<Self> {
        let (head,incomplete) = Head::current(&mut input)?;
        let mut reader=Self::at(input, head, budget.min(LIMIT))?;
        reader.incomplete=incomplete;
        Ok(reader)
    }

    /// A newer, checksummed pointer exists but the supplied stream ended
    /// early. This remains a property of the source when browsing history.
    pub fn incomplete_newer(&self)->Option<Version>{
        self.incomplete.map(|h|h.version)
    }

    pub(crate) fn at(mut input: R, head: Head, budget: usize) -> Result<Self> {
        if manifest_memory(head.root) > budget {
            return Err(BUDGET.into());
        }
        let body = Manifest::read(&mut input, head.root)?;
        if body.version != head.version || body.preview != head.preview {
            return Err(INVALID.into());
        }
        Ok(Self {
            input,
            body,
            head,
            incomplete: None,
            last_index: None,
        })
    }

    pub fn summary(&self) -> Summary {
        Summary {
            version: self.head.version,
            width: self.body.size[0],
            height: self.body.size[1],
            dpi: self.body.dpi,
            depth: self.body.depth,
            layers: self
                .body
                .layers
                .iter()
                .map(|l| (l.id, l.name.clone()))
                .collect(),
            has_preview: self.head.preview.is_some(),
            required_bytes: self.body.required(self.head.root),
        }
    }
    /// Read an inline document field, e.g. a short recovery title. Use
    /// read_metadata for arbitrary fields, including out-of-line values.
    pub fn metadata(&self, key: &str) -> Option<&str> {
        self.body.metadata.get(key).map(AsRef::as_ref)
    }

    /// Inspect the checked on-disk JSON, including any earlier occurrences
    /// of duplicate map keys. Unlike document(), this never opens a tile.
    pub fn visit_manifest(
        &mut self,budget:usize,ctx:&Context,inspect:impl FnOnce(&str,usize)->Result<()>,
    )->Result<()>{
        ctx.checkpoint()?;
        self.last_index=None;
        let root=self.head.root;
        let free=budget.min(LIMIT).checked_sub(manifest_memory(root)).ok_or(BUDGET)?;
        if (root.raw as usize).saturating_mul(2)>free{return Err(BUDGET.into());}
        let bytes=root.read(&mut self.input)?;
        ctx.checkpoint()?;
        inspect(std::str::from_utf8(&bytes).map_err(|_|DAMAGED)?,free-bytes.len())?;
        ctx.checkpoint()
    }

    /// Visit names, UTF-8 properties and nested projects of a compact
    /// single-revision snapshot without loading its drawing pages. The
    /// callback receives key, bytes, whether the value is binary, and the
    /// remaining scratch budget. Projects and possible text attachments
    /// supply all bytes. Other binary data supply only the first verified
    /// block. No compressed block is decoded without a cap.
    pub fn visit_embedded(
        &mut self,budget:usize,ctx:&Context,
        mut inspect:impl FnMut(&str,&[u8],bool,usize)->Result<()>,
    )->Result<()>{
        use std::io::SeekFrom;
        const SINGLE:&str="内嵌工程包含额外版本或未提交数据，请先另存为完整的单版本副本";
        ctx.checkpoint()?;
        if self.body.previous.is_some()||self.head.version.generation!=1
            ||self.input.seek(SeekFrom::End(0)).map_err(io)?!=self.head.root.end()?{
            return Err(SINGLE.into());
        }
        self.last_index=None;
        self.input.rewind().map_err(io)?;
        for slot in 0..2{
            let mut sector=[0u8;STRIDE as usize];
            self.input.read_exact(&mut sector).map_err(io)?;
            if slot==1&&sector.iter().all(|v|*v==0){continue;}
            if sector[..SLOT]!=self.head.wire()[..]||sector[SLOT..].iter().any(|b|*b!=0){
                return Err(SINGLE.into());
            }
        }
        let free=budget.min(LIMIT).checked_sub(manifest_memory(self.head.root)).ok_or(BUDGET)?;
        self.visit_manifest(budget,ctx,|text,available|inspect("",text.as_bytes(),false,available))?;
        let mut work=budget.saturating_mul(3).min(1<<30);
        for field in &self.body.fields{
            ctx.checkpoint()?;
            let n=field.data.len();
            work=work.checked_sub(n).ok_or(BUDGET)?;
            if fields::cost(n)>free{return Err(BUDGET.into());}
            let mut loader=Loader::new(&mut self.input,self.body.grid(),false,ctx);
            let text=loader.field(field)?;
            drop(loader);
            inspect(&field.key,text.as_bytes(),false,free-n)?;
        }
        for (name,asset) in &self.body.assets{
            ctx.checkpoint()?;
            let Some(first)=asset.parts.first()else{inspect(name,&[],true,free)?;continue};
            let n=first.raw as usize;
            work=work.checked_sub(n).ok_or(BUDGET)?;
            if n.saturating_mul(2)>free{return Err(BUDGET.into());}
            let start=first.read(&mut self.input)?;
            let complete=matches!(probe_attachment(name,&start),AttachmentProbe::Project|AttachmentProbe::Text);
            if !complete||asset.parts.len()==1{
                inspect(name,&start,true,free-n)?;
                continue;
            }
            let size=asset.len();
            work=work.checked_sub(size-n).ok_or(BUDGET)?;
            if size.saturating_add(PART*2)>free{return Err(BUDGET.into());}
            let mut bytes=Vec::new();
            bytes.try_reserve_exact(size).map_err(|_|BUDGET)?;
            bytes.extend_from_slice(&start);
            drop(start);
            for part in asset.parts.iter().skip(1){
                ctx.checkpoint()?;
                bytes.extend_from_slice(&part.read(&mut self.input)?);
            }
            inspect(name,&bytes,true,free-size)?;
        }
        ctx.checkpoint()
    }

    /// Read a single checked UTF-8 value without opening pixels, other
    /// fields or attachments. None as owner selects document metadata.
    pub fn read_metadata(&mut self,layer:Option<u64>,key:&str,budget:usize,ctx:&Context)->Result<Option<Arc<str>>>{
        ctx.checkpoint()?;
        let map=if let Some(id)=layer{&self.info(id)?.metadata}else{&self.body.metadata};
        if let Some(text)=map.get(key){
            if text.len()>budget{return Err(BUDGET.into());}
            return Ok(Some(text.clone()));
        }
        let Some(field)=self.body.fields.iter().find(|r|r.layer==layer&&r.key==key)else{return Ok(None);};
        if fields::cost(field.data.len())>budget{return Err(BUDGET.into());}
        let mut loader=Loader::new(&mut self.input,self.body.grid(),false,ctx);
        loader.field(field).map(Some)
    }

    pub fn preview(&mut self) -> Result<Vec<u8>> {
        cover(&mut self.input, self.head)
    }

    /// Before using an old embedded thumbnail, check if its generation
    /// predates mandatory projection of an editable vector mask. In that
    /// case the application must render a fully opened, completed document
    /// or omit the preview. Never fall back to the embedded thumbnail.
    pub fn needs_mask_projection(&mut self,budget:usize,ctx:&Context)->Result<bool>{
        use mousedraw_canvas::{effect,vector_mask};
        ctx.checkpoint()?;
        let free=budget.min(LIMIT).checked_sub(manifest_memory(self.head.root)).ok_or(BUDGET)?;
        let mut cached=HashSet::new();
        for layer in &self.body.layers{
            ctx.checkpoint()?;
            if thumbnail::incomplete_mask(layer.id,&layer.metadata,&self.body.planes){return Ok(true);}
            if !self.body.fields.is_empty()&&layer.metadata.contains_key(vector_mask::BASE){
                cached.insert(layer.id);
            }
        }
        // Only oversized out-of-line layer rows need a read. Decode one at
        // a time and let go of the field cache before reading the next.
        for field in &self.body.fields{
            let Some(id)=field.layer else{continue};
            if field.key==vector_mask::BASE{return Ok(true);}
            if field.key!=effect::OLD_ROW||cached.contains(&id){continue;}
            ctx.checkpoint()?;
            if fields::cost(field.data.len())>free{return Err(BUDGET.into());}
            let mut loader=Loader::new(&mut self.input,self.body.grid(),false,ctx);
            if thumbnail::active_mask(&loader.field(field)?){return Ok(true);}
        }
        Ok(false)
    }

    /// Composite a display-only, straight RGBA8 preview directly from the
    /// verified paint and mask planes. Coordinates stay in source space so
    /// dissolve, clipped layers and group masks match the canvas renderer.
    /// No unrelated asset, selection, extension plane or history payload
    /// is decoded. Active vector masks and appearance metadata are included.
    /// The budget includes the output. Complex trees may yield a smaller
    /// result. Fall back to preview() if this method exceeds the allowance.
    pub fn preview_pixels(
        &mut self,
        edge: u32,
        budget: usize,
        ctx: &Context,
    ) -> Result<(Coord, Vec<u8>)> {
        use mousedraw_canvas::{EDGE, SIDE, rgba8, sample, sample_span, tiles};
        ctx.checkpoint()?;
        if edge == 0 {
            return Err(INVALID.into());
        }
        self.last_index = None;
        let mut free = budget
            .min(LIMIT)
            .checked_sub(manifest_memory(self.head.root).saturating_mul(2))
            .and_then(|n| n.checked_sub(512 << 10))
            .ok_or(BUDGET)?;
        let mut doc = self.body.shell();
        if !self.body.fields.is_empty(){
            use mousedraw_canvas::{effect,vector_mask};
            let mut loader=Loader::new(&mut self.input,self.body.grid(),false,ctx);
            for field in &self.body.fields{
                let Some(id)=field.layer else{continue;};
                if !matches!(field.key.as_str(),effect::OLD_ROW|effect::ADJUSTMENT|vector_mask::BASE){continue;}
                free=free.checked_sub(fields::cost(field.data.len())).ok_or(BUDGET)?;
                doc.layer_mut(id).ok_or(INVALID)?.metadata.insert(field.key.clone(),loader.field(field)?);
            }
        }
        let styled=mousedraw_canvas::style::present(&doc);
        // Feather reads adjacent raw mask pixels even for plain paint. A
        // narrow preview can skip every sample in such a neighbour.
        let halo=!styled&&doc.layers.iter().any(|l|l.visible&&l.opacity!=0&&l.mask_halo()!=0);
        let [w, h] = doc.dimensions();
        let [nx, ny] = self.body.grid();
        let groups = doc.layers.iter().filter(|l| l.group && l.visible).count();
        let visits = if doc.layers.iter().any(|l| l.clip) {
            groups + 1
        } else {
            1
        };
        let cost = doc
            .layers
            .len()
            .saturating_mul(groups + 1)
            .saturating_mul(visits);
        let max_pixels = 128_000_000usize / cost.max(1);
        if max_pixels == 0 {
            return Err(BUDGET.into());
        }
        let span = w.max(h);
        let mut long = edge.min(span).min(1920);
        let dims = |long: u32| [w, h].map(|n| ((n * long + span / 2) / span).max(1));
        let initial = dims(long);
        let area = (initial[0] * initial[1]) as usize;
        if area > max_pixels {
            let ratio = (max_pixels as f64 / area as f64).sqrt();
            long = ((long as f64 * ratio) as u32).max(1);
        }
        let size = dims(long);
        let [width, height] = size;
        let len = (width * height * 4) as usize;
        free = free.checked_sub(len).ok_or(BUDGET)?;

        // Each source tile owns a contiguous rectangle in the output.
        // Some source tiles have no samples at the requested scale.
        let source = |p: u32, n: u32, d: u32| (2 * p + 1) * d / (2 * n);
        let ranges = |out: u32, n: u32, tiles: u32| {
            let mut ranges = vec![0..0; tiles as usize];
            for p in 0..out {
                let target = &mut ranges[(source(p, out, n) / EDGE) as usize];
                if target.start == target.end {
                    target.start = p;
                }
                target.end = p + 1;
            }
            ranges
        };
        let xs = ranges(width, w, nx);
        let ys = ranges(height, h, ny);
        let mut planes = vec![];
        use Channel::*;
        let mut pages = 0usize;
        let mut largest = 0usize;
        for (i, info) in self.body.layers.iter().enumerate() {
            let layer = &doc.layers[i];
            let mut visible = true;
            let mut current = Some(layer);
            while let Some(row) = current {
                if !row.visible || row.opacity == 0 || !styled && row.fill_opacity == 0 {
                    visible = false;
                    break;
                }
                current = row
                    .parent
                    .and_then(|id| doc.layers.iter().find(|l| l.id == id));
            }
            if !visible {
                continue;
            }
            if thumbnail::incomplete_mask(layer.id,&layer.metadata,&self.body.planes){
                return Err("请先完整打开工程重建矢量蒙版，无法安全显示局部预览".into());
            }
            let vector=if layer.metadata.contains_key(mousedraw_canvas::vector_mask::BASE) {
                let key=mousedraw_canvas::vector_mask::key(layer.id);
                let plane=self.body.planes.get(&key).copied();
                if plane.is_some(){doc.planes.insert(key,Default::default());}
                plane
            }else{None};
            for (mask, plane) in [(Paint, Some(info.pixels)), (Mask, info.mask),(Vector,vector)] {
                let Some(plane) = plane else {
                    continue;
                };
                if mask==Paint && layer.group || mask==Mask && (!layer.mask_enabled || layer.mask_density == 0)
                {
                    continue;
                }
                if plane.count() == 0 {
                    continue;
                }
                pages = pages.checked_add(plane.count()).ok_or(BUDGET)?;
                largest = largest.max(plane.count());
                planes.push((i, mask, plane));
            }
        }
        // Reserve the largest transient index and its compressed input
        // separately from the sortable descriptors retained for rendering.
        free = free
            .checked_sub(largest.saturating_mul(2 * ENTRY + size_of::<(Coord, Block)>()))
            .and_then(|n| n.checked_sub(pages.saturating_mul(size_of::<Part>())))
            .ok_or(BUDGET)?;
        let mut index: Vec<Part> = Vec::new();
        index.try_reserve_exact(pages).map_err(|_| BUDGET)?;
        for (i, mask, plane) in planes {
            ctx.checkpoint()?;
            for ([x, y], block) in plane.entries(&mut self.input, [nx, ny], RGBA)? {
                if styled||(halo&&mask==Mask)||!xs[x as usize].is_empty() && !ys[y as usize].is_empty() {
                    index.push((y * nx + x, i, mask, block));
                }
            }
        }
        ctx.checkpoint()?;
        index.sort_unstable_by_key(|e| e.0);
        if styled||halo{
            let view=styled::View{size,xs:&xs,ys:&ys,free,budget,ctx,halo};
            return view.paint(&mut self.input,&mut doc,&index).map(|pixels|(size,pixels));
        }
        let empty = rgba8(sample(&doc, 0, 0, true));
        let mut pixels = Vec::new();
        crate::prepare_buffer(&mut pixels, len, 0)?;
        if empty != [0; 4] {
            for dst in pixels.chunks_exact_mut(4) {
                dst.copy_from_slice(&empty);
            }
        }
        // Limit aggregate decompression too. Repeated solid and shared pages
        // can reuse one verified tile without pinning an unbounded cache.
        let mut reads = budget
            .saturating_mul(24)
            .checked_div(tiles::BYTES)
            .unwrap_or(0)
            .min(32768);
        let mut last: Option<(Block, Arc<Tile>)> = None;
        let mut scratch = [[0u16; 4]; SIDE];
        for (j, region) in index.chunk_by(|a, b| a.0 == b.0).enumerate() {
            tick(ctx, j)?;
            if !region.iter().any(|part| part.2==Paint) {
                continue;
            }
            let coord = [region[0].0 % nx, region[0].0 / nx];
            let xr = xs[coord[0] as usize].clone();
            let yr = ys[coord[1] as usize].clone();
            if region.len() > free / (tiles::BYTES + 1024) {
                return Err(BUDGET.into());
            }
            for &(_, i, mask, block) in region {
                let tile = if let Some((old, tile)) = &last
                    && *old == block
                {
                    tile.clone()
                } else {
                    if ctx.cancelled() {
                        ctx.checkpoint()?;
                    }
                    reads = reads.checked_sub(1).ok_or(BUDGET)?;
                    let tile = Arc::new(decode_tile(&block.read(&mut self.input)?)?);
                    last = Some((block, tile.clone()));
                    tile
                };
                let layer = &mut doc.layers[i];
                let plane = match mask {
                    Paint=>&mut layer.pixels,
                    Mask=>layer.mask.as_mut().ok_or(INVALID)?,
                    Vector=>doc.planes.get_mut(&mousedraw_canvas::vector_mask::key(layer.id)).ok_or(INVALID)?,
                };
                plane.set(coord, Some(tile));
            }
            for y in yr {
                let sy = source(y, height, h);
                let origin = coord[0] * EDGE;
                let rows = w <= width * 3;
                if rows {
                    let count = (w - origin).min(EDGE) as usize;
                    sample_span(&doc, origin, sy, true, &mut scratch[..count]);
                }
                for x in xr.clone() {
                    let sx = source(x, width, w);
                    let value = if rows {
                        scratch[(sx - origin) as usize]
                    } else {
                        sample(&doc, sx, sy, true)
                    };
                    let at = (4 * (y * width + x)) as usize;
                    pixels[at..at + 4].copy_from_slice(&rgba8(value));
                }
            }
            for &(_, i, mask, _) in region {
                let layer = &mut doc.layers[i];
                let plane = match mask {
                    Paint=>&mut layer.pixels,
                    Mask=>layer.mask.as_mut().ok_or(INVALID)?,
                    Vector=>doc.planes.get_mut(&mousedraw_canvas::vector_mask::key(layer.id)).ok_or(INVALID)?,
                };
                plane.set(coord, None);
            }
        }
        ctx.checkpoint()?;
        Ok((size, pixels))
    }

    pub fn previous(&mut self) -> Result<bool> {
        self.previous_with_limit(LIMIT)
    }

    /// Reject oversized history before decoding it. On failure the current
    /// revision remains selected and can still be read or retried.
    pub fn previous_with_limit(&mut self, budget: usize) -> Result<bool> {
        let Some(root) = self.body.previous else {
            return Ok(false);
        };
        // Drop the optional tile lookup first. The current manifest has to
        // survive a failed read, so both directories count against this cap.
        self.last_index = None;
        let free=budget.saturating_sub(manifest_memory(self.head.root));
        let (head,body)=Self::prior(&mut self.input,self.head,root,free)?;
        self.head = head;
        self.body = body;
        Ok(true)
    }

    fn prior(input:&mut R,current:Head,root:Block,free:usize)->Result<(Head,Manifest)>{
        if manifest_memory(root)>free{return Err(BUDGET.into());}
        let body=Manifest::read(input,root)?;
        if body.version.generation.checked_add(1)!=Some(current.version.generation){
            return Err("工程历史目录不连续".into());
        }
        let head=Head{version:body.version,root,preview:body.preview,slot:1-current.slot};
        Ok((head,body))
    }

    /// A one-way scan does not need to retain the old revision on error.
    /// Drop both caches before allocating the next root. Large adjacent
    /// revisions then cost only the largest directory, not their sum.
    pub(crate) fn into_previous(self,budget:usize)->Result<Option<Self>>{
        let Self{mut input,head,incomplete,body,last_index}=self;
        let Some(root)=body.previous else{return Ok(None);};
        drop(last_index);
        drop(body);
        let (head,body)=Self::prior(&mut input,head,root,budget)?;
        Ok(Some(Self{input,head,incomplete,body,last_index:None}))
    }

    fn info(&self, id: u64) -> Result<&LayerInfo> {
        self.body
            .layers
            .iter()
            .find(|l| l.id == id)
            .ok_or_else(|| "工程中没有这个图层".into())
    }

    /// Returns None for a missing sparse page. Missing mask pages inherit
    /// the layer's mask_default, which may be opaque.
    pub fn read_tile(
        &mut self,
        id: u64,
        mask: bool,
        coord: Coord,
        ctx: &Context,
    ) -> Result<Option<Arc<Tile>>> {
        ctx.checkpoint()?;
        let grid = self.body.grid();
        if coord[0] >= grid[0] || coord[1] >= grid[1] {
            return Err("请求的图块在画布外".into());
        }
        let info = self.info(id)?;
        let plane = if mask {
            info.mask.ok_or("该图层没有蒙版")?
        } else {
            info.pixels
        };
        let Some(key) = plane.index else {
            return Ok(None);
        };
        // Pan requests usually stay on one layer. Hold just this index,
        // and never depend on another file or a process-global tile cache.
        if self.last_index.as_ref().is_none_or(|(old, _)| *old != key) {
            self.last_index = None;
            self.last_index = Some((key, plane.entries(&mut self.input, grid, RGBA)?));
        }
        let entries = &self.last_index.as_ref().ok_or(INVALID)?.1;
        let Ok(index) = entries.binary_search_by_key(&[coord[1], coord[0]], |(p, _)| [p[1], p[0]])
        else {
            return Ok(None);
        };
        ctx.checkpoint()?;
        let block = entries[index].1;
        Ok(Some(Arc::new(decode_tile(&block.read(&mut self.input)?)?)))
    }

    pub fn read_layer(&mut self, id: u64, budget: usize, ctx: &Context) -> Result<Layer> {
        ctx.checkpoint()?;
        self.last_index = None;
        let info = self.info(id)?.clone();
        let count = info.pixels.count() + info.mask.unwrap_or_default().count();
        let required=fields::required(&self.body.fields,Some(id));
        let estimate=count.saturating_mul(mousedraw_canvas::tiles::BYTES + 512).saturating_add(required);
        let mut loader = Loader::new(&mut self.input, self.body.grid(), false, ctx);
        if estimate>budget {
            loader.admit_shared(estimate,budget,std::iter::once(info.pixels).chain(info.mask), PageMode::Strict)?;
        }
        let mut layer=loader.layer(&info)?;
        for field in self.body.fields.iter().filter(|r|r.layer==Some(id)){
            layer.metadata.insert(field.key.clone(),loader.field(field)?);
        }
        Ok(layer)
    }

    pub fn read_asset(&mut self, key: &str, budget: usize, ctx: &Context) -> Result<Arc<[u8]>> {
        ctx.checkpoint()?;
        self.last_index = None;
        let asset = self.body.assets.get(key).ok_or("工程中没有这个附件")?;
        if asset.len().saturating_mul(2) > budget {
            return Err(BUDGET.into());
        }
        let mut loader = Loader::new(&mut self.input, self.body.grid(), false, ctx);
        loader.asset(asset)
    }

    pub fn document(&mut self, budget: usize, ctx: &Context) -> Result<Document> {
        Ok(self.materialize(budget, false, ctx)?.0)
    }

    pub(crate) fn materialize(
        &mut self,
        budget: usize,
        repair: bool,
        ctx: &Context,
    ) -> Result<(Document, Cache, Vec<String>)> {
        self.materialize_checked(budget, repair, ctx, PageMode::Strict)
    }

    pub(crate) fn materialize_checked(
        &mut self, budget: usize, repair: bool, ctx: &Context, mode: PageMode,
    ) -> Result<(Document, Cache, Vec<String>)> {
        #[cfg(test)]
        let mut timing = crate::tests::load_profile::Clock::start();
        ctx.checkpoint()?;
        self.last_index = None;
        let mut loader = Loader::new(&mut self.input, self.body.grid(), repair, ctx);
        loader.admit_document(&self.body, self.head.root, budget, mode)?;
        // Keep the scope of shared cold descriptors inside one verified
        // local editing load. External streams and repair stay unchanged.
        if mode != PageMode::Strict && !repair && loader.compact {
            loader.cold_batch = Some(Default::default());
        }
        #[cfg(test)]
        let admission = timing.lap();
        let mut doc = self.body.shell();
        if let Some(thumb) = self.body.preview {
            let checked = loader
                .block(thumb)
                .and_then(|bytes| thumbnail::validate(&bytes));
            if let Err(e) = checked {
                if e == BUDGET { return Err(e); }
                loader.warn(format!("封面无法读取，重新保存时会重建。{e}"))?;
            }
        }
        #[cfg(test)]
        let preview = timing.lap();
        for (layer, info) in doc.layers.iter_mut().zip(&self.body.layers) {
            *layer = loader.layer(info)?;
        }
        #[cfg(test)]
        let layers = timing.lap();
        loader.restore_fields(&self.body.fields,&mut doc)?;
        let mut damaged_extras=HashSet::new();
        for (name, &plane) in &self.body.planes {
            let key = Axis::Extra(name.clone());
            let before=loader.faults;
            let tiles = loader.tiles(key, plane, false, || format!("扩展面“{name:.96}”"))?;
            if loader.faults!=before{damaged_extras.insert(name.as_str());}
            doc.planes.insert(name.clone(), tiles);
        }
        if !damaged_extras.is_empty(){
            for layer in &mut doc.layers{
                if damaged_extras.contains(mousedraw_canvas::vector_mask::key(layer.id).as_str()){
                    loader.protect_mask(layer);
                }
            }
        }
        if let Some(s) = self.body.selection {
            doc.selection = Some(loader.selection(s, self.body.size)?);
        }
        // A single attachment may appear as an embedded original, a
        // duplicate layer and a historical reference. Reuse the same
        // allocation, retaining independent document keys and COW tokens.
        let mut originals=HashMap::new();
        for (key, asset) in &self.body.assets {
            ctx.checkpoint()?;
            let data=originals.entry(asset.parts.as_slice()).or_insert_with(||loader.asset(asset));
            match data.clone() {
                Ok(data) => {
                    loader.cache.assets.insert(
                        key.clone(),
                        Arc::new(AssetState {
                            token: Arc::downgrade(&data),
                            parts: asset.clone(),
                        }),
                    );
                    doc.assets.insert(key.clone(), data);
                }
                Err(e) if e==BUDGET=>return Err(e),
                Err(e) => loader.warn(format!("附件“{key:.96}”不完整，未载入。{e}"))?,
            }
        }
        ctx.checkpoint()?;
        doc.validate()?;
        if loader.hidden!=0{
            // Reserve space independently of the truncated detail list.
            let at=loader.warnings.len().min(1);
            loader.warnings.insert(at,format!("修复副本中有 {} 个图层的蒙版不完整，已暂时隐藏并保留图层像素。请核对遮挡范围后再显示。",loader.hidden));
        }
        #[cfg(test)]
        timing.loaded(admission, preview, layers, loader.compact, loader.retained_left.is_some());
        Ok((doc, loader.cache, loader.warnings))
    }
}

pub(crate) fn cover(input: &mut (impl Read + Seek), head: Head) -> Result<Vec<u8>> {
    let preview = head.preview.ok_or("这个工程修订没有封面")?;
    let bytes = preview.read(input)?;
    thumbnail::validate(&bytes)?;
    Ok(bytes)
}

fn decode_tile(bytes: &[u8]) -> Result<Tile> {
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(bytes.len()/8).map_err(|_| BUDGET)?;
    pixels.extend(bytes
        .chunks_exact(8)
        .map(|p| {
            [
                u16::from_le_bytes([p[0], p[1]]),
                u16::from_le_bytes([p[2], p[3]]),
                u16::from_le_bytes([p[4], p[5]]),
                u16::from_le_bytes([p[6], p[7]]),
            ]
        }));
    Tile::from_pixels(pixels).ok_or_else(|| DAMAGED.into())
}

#[cfg(test)]
#[test]
fn only_a_verified_duplicate_can_replace_a_digest_location() {
    let pixel = [53u8, 10, 15, 43, 1, 0, 0, 0];
    let first = Block {
        at: START, stored: 8, raw: (PIXELS * 8) as u32, codec: 2,
        kind: RGBA, digest: digest(RGBA, &pixel.repeat(PIXELS)),
    };
    let second = Block { at: START + 8, ..first };
    let damaged = Block { at: START + 16, ..first };
    let mut bytes = vec![0; START as usize];
    bytes.extend_from_slice(&pixel);
    bytes.extend_from_slice(&pixel);
    bytes.extend_from_slice(&[0; 8]);
    let mut input = Cursor::new(bytes);
    let ctx = Context::standalone();
    let mut loader = Loader::new(&mut input, [3, 1], false, &ctx);
    let a = loader.page(first, false).unwrap();
    let b = loader.page(second, false).unwrap();
    assert_eq!(a.pixel(0), [2613, 11023, 1, 0]);
    assert!(a.same_pixels(&b));
    assert!(Arc::ptr_eq(&a, &loader.page(first, false).unwrap()));
    assert_eq!(loader.page(damaged, false).err().as_deref(), Some(DAMAGED));
    assert_eq!(loader.seen.len(), 2);
    let ledger = loader.cache.ledger.lock().unwrap();
    assert_eq!(ledger.len(), 1);
    assert_eq!(ledger.get(&first.digest).unwrap().0, second);
}

struct Loader<'a, R> {
    input: &'a mut R,
    grid: Coord,
    repair: bool,
    compact: bool,
    ctx: &'a Context,
    seen: HashMap<Block, Arc<Tile>>,
    samples: Vec<mousedraw_canvas::Color>,
    compressed: Vec<u8>,
    planes: HashMap<Block, (Tiles, Arc<PlaneState>, bool)>,
    pages_left: usize,
    uniform_left: usize,
    retained_left: Option<usize>,
    cold_batch: Option<mousedraw_canvas::tiles::ColdBatch>,
    damaged: HashSet<Block>,
    texts: HashMap<Vec<Block>,(Arc<str>,usize)>,
    cache: Cache,
    warnings: Vec<String>,
    warning_bytes: usize,
    faults: usize,
    hidden: usize,
    visited: usize,
}

impl<'a, R: Read + Seek> Loader<'a, R> {
    // The sender preflights the directory using precisely the receiver's
    // strict accounting. No decoded pixel buffers or editor exemptions.
    fn admit_document(&mut self, body: &Manifest, root: Block, budget: usize, mode: PageMode) -> Result<()> {
        let mut estimate = body.required(root);
        if estimate > budget && body.assets.len() > 1 {
            estimate = sharing::shared_attachments(body, root, estimate, budget, self.ctx)?;
        }
        if estimate > budget {
            let planes = body.layers.iter()
                .flat_map(|layer| std::iter::once(layer.pixels).chain(layer.mask))
                .chain(body.planes.values().copied());
            self.admit_shared(estimate, budget, planes, if self.repair { PageMode::Strict } else { mode })?;
        }
        Ok(())
    }

    fn new(input: &'a mut R, grid: Coord, repair: bool, ctx: &'a Context) -> Self {
        Self {
            input,
            grid,
            repair,
            compact: ctx.prefer_compact_tiles(),
            ctx,
            seen: HashMap::new(),
            samples: Vec::new(),
            compressed: Vec::new(),
            planes: HashMap::new(),
            pages_left: usize::MAX,
            uniform_left: 0,
            retained_left: None,
            cold_batch: None,
            damaged: HashSet::new(),
            texts: HashMap::new(),
            cache: Cache::default(),
            warnings: Vec::new(),
            warning_bytes: 0,
            faults: 0,
            hidden: 0,
            visited: 0,
        }
    }
    fn warn(&mut self, message: String) -> Result<()> {
        if self.ctx.cancelled() {
            self.ctx.checkpoint()?;
        }
        if !self.repair {
            return Err(message);
        }
        // One damaged shared block may be referenced thousands of times.
        // Charge the diagnostic list itself, independently of the number
        // of references, and never truncate the names in the document.
        self.faults+=1;
        const CAP:usize=(64<<10)-256;
        if self.warning_bytes<CAP {
            let cost=message.capacity()+2*std::mem::size_of::<String>();
            if self.warning_bytes+cost+256>CAP {
                self.warnings.push("其余损坏位置过多，已截断列表。请保留原件".into());
                self.warning_bytes=CAP;
            } else {
                self.warning_bytes+=cost;
                self.warnings.push(message);
            }
        }
        Ok(())
    }
    fn pulse(&mut self) -> Result<()> {
        self.visited += 1;
        tick(self.ctx, self.visited)
    }
    fn remember(&mut self, block: Block) {
        let mut ledger=self.cache.ledger.lock().unwrap_or_else(|e|e.into_inner());
        // Optional cache entries may be omitted. The checked index and
        // document always remain authoritative.
        if ledger.len()<crate::LEDGER_LIMIT && ledger.try_reserve(1).is_ok() {
            ledger.replace(crate::DigestBlock(block));
        }
    }
    fn block(&mut self, block: Block) -> Result<Vec<u8>> {
        let data = block.read(self.input)?;
        self.remember(block);
        Ok(data)
    }
    fn page(&mut self, block: Block, cold: bool) -> Result<Arc<Tile>> {
        #[cfg(test)]
        let mut timing = crate::tests::load_profile::Clock::start();
        if let Some(tile) = self.seen.get(&block) {
            #[cfg(test)]
            timing.reused(block);
            return Ok(tile.clone());
        }
        if self.damaged.contains(&block){return Err(DAMAGED.into());}
        // Only the fixed eight-byte RGBA encoding gets the dedicated
        // slots. All descriptor, integrity and retained-byte checks below
        // apply regardless of which counter is consumed.
        if block.codec == 2 && self.uniform_left != 0 {
            self.uniform_left -= 1;
        } else {
            self.pages_left = self.pages_left.checked_sub(1).ok_or(BUDGET)?;
        }
        // A raw page keeps the destination of the verified read. A
        // compact page leaves it for the next iteration. A damaged read
        // cannot escape this scratch buffer or enter the shared ledger.
        block.check(RGBA, u64::MAX)?;
        self.seen.try_reserve(1).map_err(|_| BUDGET)?;
        crate::prepare_buffer(&mut self.samples, mousedraw_canvas::PIXELS, [0; 4])?;
        #[cfg(test)]
        let prepare = timing.lap();
        if let Err(error) = block.read_into(self.input, 0, bytemuck::cast_slice_mut(&mut self.samples),
            &mut self.compressed)
        {
            if self.repair && error == DAMAGED {
                self.damaged.try_reserve(1).map_err(|_| BUDGET)?;
                self.damaged.insert(block);
            }
            return Err(error);
        }
        #[cfg(test)]
        let read = timing.lap();
        self.remember(block);
        #[cfg(target_endian = "big")]
        for v in self.samples.iter_mut().flatten() { *v = u16::from_le(*v); }
        #[cfg(test)]
        let ledger = timing.lap();
        // Avoid reserving a group for a tiny document or when only
        // the last few KiB remain available to the layout.
        let compressed = if self.seen.len() >= 32 && self.retained_left.is_none_or(|v| v >= 4096)
            && let Some(batch) = &mut self.cold_batch
        {
            #[cfg(test)]
            { timing.batch = true; }
            // read_into has verified the entire expanded body and its
            // digest. The solid codec can only repeat this exact word.
            if block.codec == 2 {
                Some(batch.uniform(self.samples[0]))
            } else {
                batch.compact(&self.samples, self.compact)
            }
        } else if self.compact || cold {
            Tile::compact_samples(&self.samples, self.compact).map(|page| {
                let bytes = page.buffer_bytes();
                (page, bytes)
            })
        } else { None };
        #[cfg(test)]
        let packed = compressed.is_some();
        let (page, charge) = match compressed {
            Some(record) => record,
            None => (Tile::from_pixels(std::mem::take(&mut self.samples)).ok_or(DAMAGED)?,
                mousedraw_canvas::tiles::BYTES),
        };
        #[cfg(test)]
        let convert = timing.lap();
        if let Some(remaining) = &mut self.retained_left {
            // The index reserves the decode workspace and reference maps.
            // Charge a verified representation before retaining any page.
            // The group owner charges the whole slab once, even if its
            // last few slots never get used. A repeated block is in seen.
            *remaining = remaining.checked_sub(charge).ok_or(BUDGET)?;
        }
        let tile = Arc::new(page);
        self.seen.insert(block, tile.clone());
        #[cfg(test)]
        timing.page(block, [prepare, read, ledger, convert], cold || self.compact, packed, charge);
        Ok(tile)
    }
    fn field(&mut self,field:&fields::Field)->Result<Arc<str>>{
        self.pulse()?;
        let key=&field.data.parts;
        let (text,quoted_len)=if let Some(shared)=self.texts.get(key){shared.clone()}else{
            let mut bytes=Vec::new();
            bytes.try_reserve_exact(field.data.len()).map_err(|_|BUDGET)?;
            for &part in key{
                self.ctx.checkpoint()?;
                bytes.extend(self.block(part)?);
            }
            // A UTF-8 sequence may straddle a chunk boundary.
            let s=std::str::from_utf8(&bytes).map_err(|_|DAMAGED)?;
            let item=(Arc::<str>::from(s),fields::quoted(s));
            self.texts.insert(key.clone(),item.clone());
            item
        };
        self.cache.fields.insert((field.layer,field.key.clone()),Arc::new(fields::State{
            token:Arc::downgrade(&text),data:field.data.clone(),quoted_len,
        }));
        Ok(text)
    }
    fn restore_fields(&mut self,fields:&[fields::Field],doc:&mut Document)->Result<()>{
        if fields.is_empty(){return Ok(());}
        let layers:BTreeMap<_,_>=doc.layers.iter().enumerate().map(|(i,l)|(l.id,i)).collect();
        for record in fields{
            match self.field(record){
                Ok(text)=>{
                    let dest=if let Some(id)=record.layer{
                        &mut doc.layers[*layers.get(&id).ok_or(INVALID)?].metadata
                    }else{&mut doc.metadata};
                    dest.insert(record.key.clone(),text);
                }
                Err(e) if e==BUDGET=>return Err(e),
                Err(e)=>{
                    let owner=record.layer.map_or_else(||"工程".to_owned(),|n|format!("图层 {n}"));
                    let key:String=record.key.chars().take(96).collect();
                    self.warn(format!("{owner}的扩展字段“{key}”未能恢复，已保留可读像素。{e}"))?;
                    if let Some(id)=record.layer && record.key==mousedraw_canvas::vector_mask::BASE{
                        self.protect_mask(&mut doc.layers[*layers.get(&id).ok_or(INVALID)?]);
                    }
                }
            }
        }
        Ok(())
    }
    fn entries(
        &mut self,
        plane: Plane,
        kind: u8,
        label: &impl Fn() -> String,
    ) -> Result<Vec<(Coord, Block)>> {
        self.pulse()?;
        match plane.entries(self.input, self.grid, kind) {
            Ok(entries) => {
                if let Some(index) = plane.index {
                    self.remember(index);
                }
                Ok(entries)
            }
            Err(e) => {
                if e == BUDGET { return Err(e); }
                self.warn(format!("{}的索引损坏，已恢复为默认面。{e}", label()))?;
                Ok(Vec::new())
            }
        }
    }
    fn tiles(&mut self, key: Axis, plane: Plane, cold: bool, label: impl Fn() -> String) -> Result<Tiles> {
        if let Some(index)=plane.index
            && let Some((tiles,state,incomplete))=self.planes.get(&index)
        {
            self.ctx.checkpoint()?;
            // Reusing a recovered plane after the diagnostics cap was
            // reached must not make it appear intact to another consumer.
            self.faults+=usize::from(*incomplete);
            self.cache.planes.insert(key,state.clone());
            return Ok(tiles.clone());
        }
        let before=self.warning_bytes;
        let faults=self.faults;
        let entries = self.entries(plane, RGBA, &label)?;
        let mut pages = crate::PageIndex::new(entries.len(), BUDGET)?;
        // Directory rows and weak stamp entries are both reserved before
        // pixel decoding. A damaged block is skipped only in repair mode.
        let tiles = Tiles::try_load_present(&entries, |[x, y], &block| -> Result<_> {
            self.pulse()?;
            match self.page(block, cold) {
                Ok(tile) => {
                    pages.append([x, y], (Arc::downgrade(&tile), block));
                    Ok(Some(tile))
                }
                Err(e) if e == BUDGET => Err(e),
                Err(e) => {
                    self.warn(format!(
                        "{}的图块 ({x},{y}) 损坏，已使用默认值。{e}", label()
                    ))?;
                    Ok(None)
                }
            }
        })?.ok_or(BUDGET)?;
        drop(entries);
        let state=Arc::new(PlaneState{token:tiles.token(),plane,pages});
        // Keep individual diagnostics for every damaged reference until
        // the report is full. Only this load owns the strong plane handle.
        if let Some(index)=plane.index && self.warning_bytes==before {
            self.planes.try_reserve(1).map_err(|_| BUDGET)?;
            self.planes.insert(index,(tiles.clone(),state.clone(),self.faults!=faults));
        }
        self.cache.planes.insert(key,state);
        Ok(tiles)
    }
    fn protect_mask(&mut self,layer:&mut Layer){
        if layer.visible{
            layer.visible=false;
            self.hidden+=1;
        }
    }
    fn layer(&mut self, info: &LayerInfo) -> Result<Layer> {
        let mut layer = info.layer();
        layer.pixels = self.tiles(Axis::Pixels(info.id), info.pixels, !layer.visible, || {
            format!("图层“{:.96}”", info.name)
        })?;
        if let Some(mask) = info.mask {
            let before=self.faults;
            layer.mask = Some(self.tiles(Axis::Mask(info.id), mask, !layer.visible || !layer.mask_enabled, || {
                format!("图层“{:.96}”的蒙版", info.name)
            })?);
            if layer.mask_enabled && layer.mask_density!=0 && self.faults!=before {
                self.protect_mask(&mut layer);
            }
        }
        Ok(layer)
    }
    fn selection_page(&mut self, block: Block) -> Result<Arc<SelectionPage>> {
        block.check(ALPHA, u64::MAX)?;
        let mut words = Vec::new();
        let count = PIXELS;
        #[cfg(test)]
        let count = crate::tests::selection_cache::request(count);
        crate::prepare_buffer(&mut words, count, 0u16)?;
        // Verify the little-endian bytes in their final allocation. The
        // compressed scratch is shared with the layer decoder for this load.
        block.read_into(self.input, 0, bytemuck::cast_slice_mut(&mut words), &mut self.compressed)?;
        #[cfg(target_endian = "big")]
        for v in &mut words {
            *v = u16::from_le(*v);
        }
        let page = Arc::new(SelectionPage::new(words)?);
        self.remember(block);
        Ok(page)
    }
    fn selection(&mut self, s: A16, size: Coord) -> Result<Selection> {
        let entries = self.entries(s.plane, ALPHA, &|| "选区".into())?;
        let mut selection = Selection::new(size, s.base);
        // Keep only a few verified blocks from this one selection. Equality
        // includes the address, codec and lengths, not just the digest.
        // Admission and COW still charge every logical page in full.
        let mut recent: [Option<(Block, Arc<SelectionPage>)>; 4] = std::array::from_fn(|_| None);
        let mut next = 0;
        for ([x, y], block) in entries {
            self.pulse()?;
            if let Some((_, page)) = recent.iter().flatten().find(|(key, _)| *key == block) {
                selection.set_shared_page([x, y], Arc::clone(page))?;
                continue;
            }
            match self.selection_page(block) {
                Ok(page) => {
                    selection.set_shared_page([x, y], Arc::clone(&page))?;
                    recent[next] = Some((block, page));
                    next = (next + 1) % recent.len();
                }
                Err(e) if e == BUDGET => return Err(e),
                Err(e) => self.warn(format!("选区图块 ({x},{y}) 损坏，已恢复为默认选区。{e}"))?,
            }
        }
        self.cache.selection = Some((selection.token(), s.plane));
        Ok(selection)
    }
    fn asset(&mut self, asset: &Asset) -> Result<Arc<[u8]>> {
        let Some((&head,tail))=asset.parts.split_first()else{return Ok(Arc::from([]));};
        self.ctx.checkpoint()?;
        // Decode the first part before reserving space for the whole file.
        // Every later part is no larger than half the final length, since
        // non-final blocks are full. Assembly and Vec-to-Arc handoff each
        // fit within the two payload lengths charged by the reader.
        let mut data=self.block(head)?;
        self.ctx.checkpoint()?;
        data.try_reserve_exact(asset.len()-data.len()).map_err(|_|BUDGET)?;
        for &part in tail {
            self.ctx.checkpoint()?;
            data.extend_from_slice(&self.block(part)?);
        }
        self.ctx.checkpoint()?;
        Ok(data.into())
    }
}

pub fn decode(bytes: &[u8], ctx: &Context) -> Result<Document> {
    decode_with_limit(bytes, LIMIT, ctx)
}

/// Only for freshly encoded output. Checking the directory is not a
/// substitute for decoding and verifying every payload on the receiver.
pub(crate) fn admit_transfer(bytes: &[u8], budget: usize, ctx: &Context) -> Result<()> {
    ctx.checkpoint()?;
    let mut reader = Reader::new_with_limit(Cursor::new(bytes), budget)?;
    let mut loader = Loader::new(&mut reader.input, reader.body.grid(), false, ctx);
    loader.admit_document(&reader.body, reader.head.root, budget, PageMode::Strict)?;
    ctx.checkpoint()
}

pub fn decode_with_limit(bytes: &[u8], budget: usize, ctx: &Context) -> Result<Document> {
    ctx.checkpoint()?;
    let mut input = Cursor::new(bytes);
    let head = Head::read(&mut input)?;
    Reader::at(input, head, budget)?.document(budget, ctx)
}
