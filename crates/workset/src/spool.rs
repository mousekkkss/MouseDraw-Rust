use crate::{
    Context,
    codec::{Codec, Header, Key, Kind},
};
use mousedraw_canvas::{
    Coord, Document, EDGE, MAX_LAYERS, MAX_SIDE, Selection, SelectionPage, Tile, Tiles,
};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

const SEGMENT_BYTES: u64 = 16 << 20;
const MAX_PAGES: usize = 1_048_576;
const BAD: &str = "暂存图块目录无效";
const FULL: &str = "暂存盘额度不足，已保留内存原件";
const WRITE: &str = "暂存写入失败，请检查磁盘空间和访问权限";
const TOO_LARGE: &str = "暂存页数超出上限";
const NO_MEMORY: &str = "恢复所需内存超出预算，已保留暂存数据";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct Account {
    used: u64,
    limit: u64,
}

struct Disk {
    root: PathBuf,
    account: Mutex<Account>,
    // Only weak handles live in the deduplication index. The cache can
    // never retain a tile's pixels or keep unwanted disk data alive.
    blocks: Mutex<HashMap<Key, Weak<Block>>>,
    stale: AtomicUsize,
}

impl Disk {
    fn find(&self, key: Key) -> Option<Arc<Block>> {
        lock(&self.blocks).get(&key).and_then(Weak::upgrade)
    }

    fn publish(&self, blocks: &[Arc<Block>]) {
        let mut index = lock(&self.blocks);
        if self.stale.load(Ordering::Relaxed) > (index.len() / 3).max(128) {
            self.stale.store(0, Ordering::Relaxed);
            index.retain(|_, block| block.strong_count() > 0);
        }
        for block in blocks {
            index.insert(block.header.key, Arc::downgrade(block));
        }
    }
}

/// Failed reservations, short writes, cancellation and successful reclamation
/// all follow the same RAII path. A charge lives as long as its file segment.
struct Charge {
    disk: Arc<Disk>,
    size: AtomicU64,
}

impl Charge {
    fn reserve(&self, bytes: u64) -> Result<u64, String> {
        let mut account = lock(&self.disk.account);
        if bytes > account.limit.saturating_sub(account.used) {
            return Err(FULL.into());
        }
        account.used += bytes;
        Ok(self.size.fetch_add(bytes, Ordering::Relaxed))
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        lock(&self.disk.account).used -= *self.size.get_mut();
    }
}

// A segment is private to one writer until it has been synced and verified.
// Splitting large archives bounds the space retained by a shared old page.
struct Segment {
    file: Mutex<File>,
    charge: Charge,
}

impl Segment {
    fn open(disk: &Arc<Disk>) -> Result<Arc<Self>, String> {
        let file = tempfile::tempfile_in(&disk.root).map_err(|_| WRITE)?;
        Ok(Arc::new(Self {
            file: Mutex::new(file),
            charge: Charge {
                disk: Arc::clone(disk),
                size: AtomicU64::new(0),
            },
        }))
    }

    fn size(&self) -> u64 {
        self.charge.size.load(Ordering::Relaxed)
    }

    fn append(&self, header: Header, codec: &Codec) -> Result<u64, String> {
        let pos = self.charge.reserve(header.bytes())?;
        let mut file = lock(&self.file);
        file.seek(SeekFrom::Start(pos)).map_err(|_| WRITE)?;
        file.write_all(&header.wire()).map_err(|_| WRITE)?;
        file.write_all(codec.payload(header)).map_err(|_| WRITE)?;
        Ok(pos)
    }

    fn sync(&self) -> Result<(), String> {
        let file = lock(&self.file);
        file.sync_data().map_err(|_| WRITE)?;
        if file.metadata().map_err(|_| WRITE)?.len() != self.size() {
            return Err(WRITE.into());
        }
        Ok(())
    }
}

struct Block {
    segment: Arc<Segment>,
    offset: u64,
    header: Header,
    // Consecutive undo snapshots usually share most blocks. Follow the
    // currently live copy even when the original has long since been evicted.
    resident: Mutex<Resident>,
}

enum Resident {
    Rgba(Weak<Tile>),
    Selection(Weak<SelectionPage>),
}

impl Resident {
    fn expired(&self) -> bool {
        match self {
            Self::Rgba(page) => page.strong_count() == 0,
            Self::Selection(page) => page.strong_count() == 0,
        }
    }
}

fn reuse<T>(
    live: &mut Weak<T>,
    decode: impl FnOnce() -> Result<T, String>,
) -> Result<Arc<T>, String> {
    if let Some(page) = live.upgrade() {
        return Ok(page);
    }
    let page = Arc::new(decode()?);
    *live = Arc::downgrade(&page);
    Ok(page)
}

impl Drop for Block {
    fn drop(&mut self) {
        self.segment
            .charge
            .disk
            .stale
            .fetch_add(1, Ordering::Relaxed);
    }
}

impl Block {
    fn load(&self, codec: &mut Codec) -> Result<(), String> {
        {
            let mut file = lock(&self.segment.file);
            file.seek(SeekFrom::Start(self.offset)).map_err(|_| BAD)?;
            codec.read(&mut *file, self.header)?;
        }
        codec.decode(self.header)
    }

    fn tile(&self, codec: &mut Codec, compact: bool) -> Result<Arc<Tile>, String> {
        // Check the backing bytes on every restore, even on a cache hit.
        // File I/O is outside this block's short allocation lock.
        self.load(codec)?;
        let Resident::Rgba(live) = &mut *lock(&self.resident) else {
            return Err(BAD.into());
        };
        reuse(live, || {
            let page = codec.tile()?;
            Ok(if compact {
                page.compact_for_memory().unwrap_or(page)
            } else {
                page
            })
        })
    }

    fn selection(&self, codec: &mut Codec) -> Result<Arc<SelectionPage>, String> {
        self.load(codec)?;
        let Resident::Selection(live) = &mut *lock(&self.resident) else {
            return Err(BAD.into());
        };
        reuse(live, || SelectionPage::new(codec.selection()?))
    }
}

type Plane = Vec<(Coord, Arc<Block>)>;

#[derive(Default)]
struct Directory {
    planes: Vec<Plane>,
    selection: Plane,
    pages: usize,
    raw_bytes: usize,
    disk_bytes: u64,
}

struct Writer<'a> {
    disk: &'a Arc<Disk>,
    context: &'a Context,
    codec: Codec,
    files: Vec<Arc<Segment>>,
    created: Vec<Arc<Block>>,
    local: HashMap<Key, Arc<Block>>,
    // All input planes remain borrowed and immutable for the whole operation.
    aliases: HashMap<usize, Arc<Block>>,
    counted: HashSet<usize>,
    directory: Directory,
}

impl<'a> Writer<'a> {
    fn new(disk: &'a Arc<Disk>, context: &'a Context) -> Self {
        Self {
            disk,
            context,
            codec: Codec::new(),
            files: Vec::new(),
            created: Vec::new(),
            local: HashMap::new(),
            aliases: HashMap::new(),
            counted: HashSet::new(),
            directory: Directory::default(),
        }
    }

    fn stage(&mut self, key: Key, original: Resident) -> Result<Arc<Block>, String> {
        let candidate = self
            .local
            .get(&key)
            .cloned()
            .or_else(|| self.disk.find(key));
        if let Some(block) = candidate {
            // Always verify the bytes of cached pages against the live input.
            // A collision or a stale damaged page falls back to a fresh write.
            if block.load(&mut self.codec).is_ok() && self.codec.same() {
                let mut live = lock(&block.resident);
                if live.expired() {
                    *live = original;
                }
                drop(live);
                return Ok(block);
            }
        }
        let header = self.codec.compress(key)?;
        if self
            .files
            .last()
            .is_none_or(|s| s.size() + header.bytes() > SEGMENT_BYTES)
        {
            self.files.push(Segment::open(self.disk)?);
        }
        let segment = Arc::clone(self.files.last().ok_or(WRITE)?);
        let offset = segment.append(header, &self.codec)?;
        let block = Arc::new(Block {
            segment,
            offset,
            header,
            resident: Mutex::new(original),
        });
        self.local.insert(key, Arc::clone(&block));
        self.created.push(Arc::clone(&block));
        Ok(block)
    }

    fn page(&mut self, coord: Coord, block: &Arc<Block>) -> Result<(), String> {
        if coord.iter().any(|&c| c >= MAX_SIDE.div_ceil(EDGE)) {
            return Err(BAD.into());
        }
        let directory = &mut self.directory;
        if directory.pages == MAX_PAGES {
            return Err(TOO_LARGE.into());
        }
        directory.pages += 1;
        directory.raw_bytes = directory
            .raw_bytes
            .checked_add(block.header.key.kind.length())
            .ok_or(TOO_LARGE)?;
        if self.counted.insert(Arc::as_ptr(block) as usize) {
            directory.disk_bytes += block.header.bytes();
        }
        Ok(())
    }

    fn plane(&mut self, tiles: &Tiles) -> Result<(), String> {
        let n = tiles.len();
        if n > MAX_PAGES - self.directory.pages {
            return Err(TOO_LARGE.into());
        }
        let mut plane = Vec::new();
        plane.try_reserve_exact(n).map_err(|_| TOO_LARGE)?;
        for (coord, tile) in tiles.iter() {
            self.context.checkpoint()?;
            let id = Arc::as_ptr(tile) as usize;
            let block = if let Some(block) = self.aliases.get(&id) {
                Arc::clone(block)
            } else {
                let key = self.codec.pixels(tile);
                let block = self.stage(key, Resident::Rgba(Arc::downgrade(tile)))?;
                self.aliases.insert(id, Arc::clone(&block));
                block
            };
            self.page(coord, &block)?;
            plane.push((coord, block));
        }
        self.directory.planes.push(plane);
        Ok(())
    }

    fn selection(&mut self, selection: &Selection) -> Result<(), String> {
        for (coord, page) in selection.shared_pages() {
            self.context.checkpoint()?;
            let key = self.codec.mask(page.values())?;
            let block = self.stage(key, Resident::Selection(Arc::downgrade(page)))?;
            self.page(coord, &block)?;
            self.directory.selection.push((coord, block));
        }
        Ok(())
    }

    fn finish(mut self) -> Result<Archive, String> {
        for file in &self.files {
            self.context.checkpoint()?;
            file.sync()?;
        }
        for block in &self.created {
            self.context.checkpoint()?;
            block.load(&mut self.codec)?;
        }
        self.context.checkpoint()?;
        self.disk.publish(&self.created);
        Ok(Archive(Arc::new(self.directory)))
    }
}

/// A local scratch area with a shared hard byte quota for all snapshots and
/// outstanding writes. Opening a spool does not scan or delete existing files.
#[derive(Clone)]
pub struct Spool {
    disk: Arc<Disk>,
}

impl Spool {
    pub fn new(root: impl AsRef<Path>, limit_bytes: u64) -> Result<Self, String> {
        let root = root.as_ref();
        if root.as_os_str().is_empty() {
            return Err("缺少暂存目录".into());
        }
        fs::create_dir_all(root).map_err(|_| WRITE)?;
        let root = root.canonicalize().map_err(|_| WRITE)?;
        if !root.is_dir() {
            return Err("暂存位置必须是目录".into());
        }
        Ok(Self {
            disk: Arc::new(Disk {
                root,
                account: Mutex::new(Account {
                    used: 0,
                    limit: limit_bytes,
                }),
                blocks: Mutex::default(),
                stale: AtomicUsize::new(0),
            }),
        })
    }

    pub fn used_bytes(&self) -> u64 {
        lock(&self.disk.account).used
    }
    pub fn limit_bytes(&self) -> u64 {
        lock(&self.disk.account).limit
    }

    /// Lowering the limit cannot invalidate a user-owned history entry.
    /// New writes that no longer fit return an error until space is freed.
    pub fn set_limit(&self, limit_bytes: u64) {
        lock(&self.disk.account).limit = limit_bytes;
    }

    /// Reclaim dead directory entries. File space is released automatically
    /// with the last archive or reader, even if this method is never called.
    pub fn collect(&self) {
        let mut blocks = lock(&self.disk.blocks);
        self.disk.stale.store(0, Ordering::Relaxed);
        blocks.retain(|_, handle| handle.strong_count() > 0);
        blocks.shrink_to_fit();
    }

    /// Store, synchronize and verify any number of pixel or mask planes.
    /// Inputs stay untouched on cancellation, disk failure and quota overflow.
    pub fn store(&self, planes: &[Tiles], context: &Context) -> Result<Archive, String> {
        self.pack(planes, None, context)
    }

    fn pack(
        &self,
        planes: &[Tiles],
        selection: Option<&Selection>,
        context: &Context,
    ) -> Result<Archive, String> {
        context.checkpoint()?;
        if planes.len() > MAX_LAYERS * 2 {
            return Err("暂存图层数量超出上限".into());
        }
        let mut writer = Writer::new(&self.disk, context);
        for tiles in planes {
            writer.plane(tiles)?;
        }
        if let Some(alpha) = selection {
            writer.selection(alpha)?;
        }
        writer.finish()
    }

    /// Freeze the sparse pixel, layer mask and A16 selection planes. Only
    /// lightweight document metadata and page descriptors are retained in RAM.
    pub fn freeze(&self, doc: &Document, context: &Context) -> Result<FrozenDocument, String> {
        context.checkpoint()?;
        doc.validate()?;
        let mut metadata = doc.clone();
        let mut planes = Vec::with_capacity(metadata.layers.len() * 2);
        for layer in &mut metadata.layers {
            planes.push(std::mem::take(&mut layer.pixels));
            if let Some(mask) = &mut layer.mask {
                planes.push(std::mem::take(mask));
            }
        }
        for extra in metadata.planes.values_mut() {
            planes.push(std::mem::take(extra));
        }
        let selection = metadata.selection.take();
        let pages = self.pack(&planes, selection.as_ref(), context)?;
        Ok(FrozenDocument(Arc::new(Frozen {
            metadata,
            selection: selection.map(|s| s.base()),
            pages,
        })))
    }
}

/// A cheap clone with immutable references to verified, compressed blocks.
#[derive(Clone)]
pub struct Archive(Arc<Directory>);

impl Archive {
    pub fn plane_count(&self) -> usize {
        self.0.planes.len()
    }
    pub fn page_count(&self) -> usize {
        self.0.pages
    }
    /// Conservative full pixel cost, counting aliases as separate pages.
    pub fn raw_bytes(&self) -> usize {
        self.0.raw_bytes
    }
    /// Unique serialized block bytes referenced by this archive. Use
    /// Spool::used_bytes to measure actual shared segments and pending writes.
    pub fn disk_bytes(&self) -> u64 {
        self.0.disk_bytes
    }

    pub fn restore(&self, context: &Context) -> Result<Vec<Tiles>, String> {
        self.restore_with_limit(context, usize::MAX)
    }

    pub fn restore_with_limit(
        &self,
        context: &Context,
        limit: usize,
    ) -> Result<Vec<Tiles>, String> {
        if self.raw_bytes() > limit {
            return Err(NO_MEMORY.into());
        }
        context.checkpoint()?;
        let mut codec = Codec::new();
        let compact = context.prefer_compact_tiles();
        let mut decoded = HashMap::<usize, Arc<Tile>>::new();
        let mut out = Vec::with_capacity(self.plane_count());
        for plane in &self.0.planes {
            let mut tiles = Tiles::default();
            for (coord, block) in plane {
                context.checkpoint()?;
                if block.header.key.kind != Kind::Rgba {
                    return Err(BAD.into());
                }
                let id = Arc::as_ptr(block) as usize;
                let tile = if let Some(tile) = decoded.get(&id) {
                    Arc::clone(tile)
                } else {
                    let tile = block.tile(&mut codec, compact)?;
                    decoded.insert(id, Arc::clone(&tile));
                    tile
                };
                tiles.set(*coord, Some(tile));
            }
            out.push(tiles);
        }
        context.checkpoint()?;
        Ok(out)
    }
}

struct Frozen {
    metadata: Document,
    selection: Option<u16>,
    pages: Archive,
}

#[derive(Clone)]
pub struct FrozenDocument(Arc<Frozen>);

impl FrozenDocument {
    pub fn raw_bytes(&self) -> usize {
        self.0.pages.raw_bytes()
    }
    pub fn disk_bytes(&self) -> u64 {
        self.0.pages.disk_bytes()
    }
    pub fn page_count(&self) -> usize {
        self.0.pages.page_count()
    }

    pub fn thaw(&self, context: &Context) -> Result<Document, String> {
        self.thaw_with_limit(context, usize::MAX)
    }

    pub fn thaw_with_limit(&self, context: &Context, limit: usize) -> Result<Document, String> {
        let mut planes = self.0.pages.restore_with_limit(context, limit)?.into_iter();
        let mut doc = self.0.metadata.clone();
        for layer in &mut doc.layers {
            layer.pixels = planes.next().ok_or(BAD)?;
            if let Some(mask) = &mut layer.mask {
                *mask = planes.next().ok_or(BAD)?;
            }
        }
        for extra in doc.planes.values_mut() {
            *extra = planes.next().ok_or(BAD)?;
        }
        if planes.next().is_some() {
            return Err(BAD.into());
        }
        if let Some(base) = self.0.selection {
            let mut selection = Selection::new(doc.dimensions(), base);
            let mut codec = Codec::new();
            for (coord, block) in &self.0.pages.0.selection {
                context.checkpoint()?;
                if block.header.key.kind != Kind::Selection {
                    return Err(BAD.into());
                }
                selection.set_shared_page(*coord, block.selection(&mut codec)?)?;
            }
            doc.selection = Some(selection);
        }
        context.checkpoint()?;
        doc.validate()?;
        Ok(doc)
    }
}

#[cfg(test)]
mod tests;
