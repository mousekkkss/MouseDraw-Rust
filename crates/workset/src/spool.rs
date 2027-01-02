use crate::{
    Context,
    codec::{Codec, Header, Key, Kind, SCRATCH_MEMORY},
    scheduler::ColdRead,
};
use mousedraw_canvas::{
    Coord, Document, EDGE, MAX_LAYERS, MAX_SIDE, Selection, SelectionPage, SelectionToken, Tile, Tiles,
};
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, Weak,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
};

mod buffers;
mod underlay;
#[cfg(any(test, feature = "diagnostics"))]
mod decode_trace;
mod ownership;
mod records;
mod pending;
#[cfg(feature = "heap-trace")]
pub(crate) mod spill_time;
use pending::Pending;
mod recall;
use ownership::Account;
use recall::{Prior, Recent};

// Armed by the synthetic shallow-memory harness before creating its workers.
// No environment lookups, owned messages or source names on a refusal path.
#[cfg(any(feature = "diagnostics", feature = "heap-trace"))]
pub(super) static TRACE_WRITER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

macro_rules! writer_note {
    ($stage:expr, $($fields:tt)*) => {{
        #[cfg(feature = "diagnostics")]
        if TRACE_WRITER.load(Ordering::Relaxed) {
            let _ = writeln!(std::io::stderr().lock(), "lean_step writer stage={} {}",
                $stage, format_args!($($fields)*));
        }
    }};
}

mod snapshot;
pub use snapshot::FirstCapture;
mod verified;
pub use verified::VerifiedThaw;

// Item timings are nested inside the wall-clock phases, not added to
// them. The ordinary build evaluates only the original expression.
macro_rules! spill_item {
    ($kind:ident, $op:expr) => {{
        #[cfg(feature = "heap-trace")]
        let _item = spill_time::item(spill_time::Item::$kind);
        $op
    }};
}

// Observe the existing Result before '?' converts it. In particular a
// scratch allocation can be refused even when the restore charge fits.
macro_rules! writer_result {
    ($writer:expr, $stage:literal, $operation:expr) => {{
        let result = $operation;
        if let Err(reason) = &result {
            if *reason == SCRATCH_MEMORY {
                $writer.scratch_refused($stage);
            }
            #[cfg(feature = "diagnostics")]
            $writer.problem($stage, reason);
        }
        result
    }};
}

mod a16;

// No counters, environment checks or formatting in ordinary builds.
macro_rules! trace_decode {
    ($event:expr) => {{
        #[cfg(any(test, feature = "diagnostics"))]
        { $event; }
    }};
}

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

struct Disk {
    account: Account,
    // The cache is owned by Spool, never by the segments it references.
    recent: Weak<Recent>,
    // The index holds a weak segment handle and a stable slot number.
    blocks: Mutex<HashMap<Key, Location>>,
    stale: AtomicUsize,
    // Per spool, not per segment or layer. Count verified archives only.
    index_fallbacks: AtomicUsize,
    scratch_restarts: AtomicUsize,
    // The last denied stage and page ordinal only. No document values,
    // filenames, new strings or locks in the failing allocator.
    scratch_stage: AtomicUsize,
}

// During undo a restored version can leave the archive directory before
// entering the opposite history queue. Some of its bytes are then still
// paid for by a sibling in the same segment. Share the original record
// without extending the lifetime of that segment.
// A lookup only offers a candidate. An unchanged, still-live COW page can
// be verified against the original encoded bytes. Other inputs always
// compare the entire decoded payload, including hidden color channels.
struct Location {
    segment: Weak<Segment>,
    slot: usize,
}

impl Disk {
    // Additional entropy coding saves scarce space but costs CPU on a
    // cold read. Leave large spools on the fast path while at least two
    // GiB of their configured allowance remain.
    fn compact_writes(&self) -> bool {
        self.account.remaining() <= 2 << 30
    }

    fn find(&self, key: Key) -> Option<Stored> {
        let index = lock(&self.blocks);
        let entry = index.get(&key)?;
        Some(Stored {
            segment: entry.segment.upgrade()?,
            slot: entry.slot,
        })
    }

    fn publish(&self, blocks: &Pending) {
        let mut index = lock(&self.blocks);
        if self.stale.load(Ordering::Relaxed) > (index.len() / 3).max(128) {
            self.stale.store(0, Ordering::Relaxed);
            index.retain(|_, entry| entry.segment.strong_count() > 0);
        }
        for (segment, slot) in blocks.locations() {
            // Index growth is optional. The verified directory owns the file.
            if index.len() == index.capacity() && index.try_reserve(1).is_err() { break; }
            let Some(record) = segment.records.get(slot) else { break; };
            index.insert(record.header.key, Location { segment: Arc::downgrade(segment), slot });
            segment.published.fetch_add(1, Ordering::Relaxed);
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
        if !self.disk.account.reserve(bytes) {
            if let Some(recent) = self.disk.recent.upgrade() {
                recent.release();
            }
            if !self.disk.account.reserve(bytes) {
                writer_note!("quota", "request={} limit={}", bytes, self.disk.account.limit());
                return Err(FULL.into());
            }
        }
        Ok(self.size.fetch_add(bytes, Ordering::Relaxed))
    }
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.disk.account.release(*self.size.get_mut());
    }
}

// A segment is private to one writer until it has been synced and verified.
// Splitting large archives bounds the space retained by a shared old page.
struct Segment {
    file: Mutex<File>,
    charge: Charge,
    published: AtomicUsize,
    records: records::Records,
}

impl Segment {
    fn open(disk: &Arc<Disk>) -> Result<Arc<Self>, String> {
        let file = disk.account.create_file()?;
        Ok(Arc::new(Self {
            file: Mutex::new(file),
            published: AtomicUsize::new(0),
            records: records::Records::default(),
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
        #[cfg(test)]
        tests::selection::append(header);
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

impl Drop for Segment {
    fn drop(&mut self) {
        // A sibling may still own this file after an entire archive has
        // gone away. Count only published entries, once at final release.
        let n = *self.published.get_mut();
        if n != 0 { self.charge.disk.stale.fetch_add(n, Ordering::Relaxed); }
    }
}

// The address in a segment's non-moving metadata remains the deduplication
// identity even when a later lookup reacquires the segment from the index.
struct Record {
    offset: u64,
    header: Header,
    identity: Identity,
}

#[derive(Clone)]
struct Stored {
    segment: Arc<Segment>,
    slot: usize,
}

impl std::ops::Deref for Stored {
    type Target = Record;
    #[inline]
    fn deref(&self) -> &Record {
        self.segment.records.get(self.slot).expect("published segment slot")
    }
}

// Sharing this small witness with the index neither pins a segment nor
// retains pixel data. The Weak handle prevents address-reuse matches.
struct Identity {
    proof: Option<[u8; 32]>,
    // Consecutive undo snapshots usually share most blocks. Follow the
    // currently live copy even when the original has long since been evicted.
    resident: Mutex<Resident>,
}

enum Resident {
    Rgba(Weak<Tile>),
    Selection(Weak<SelectionPage>),
}

impl Resident {
    fn same_live(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Rgba(a), Self::Rgba(b)) => a.ptr_eq(b) && a.strong_count() != 0,
            (Self::Selection(a), Self::Selection(b)) => a.ptr_eq(b) && a.strong_count() != 0,
            _ => false,
        }
    }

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

impl Record {
    fn read_at(&self, segment: &Segment, codec: &mut Codec) -> Result<(), String> {
        let mut file = lock(&segment.file);
        file.seek(SeekFrom::Start(self.offset)).map_err(|_| BAD)?;
        #[cfg(test)]
        tests::selection::read(self.header);
        codec.read(&mut *file, self.header)
    }
}

impl Stored {
    fn id(&self) -> usize { std::ptr::from_ref::<Record>(self) as usize }

    fn same_record(&self, other: &Stored) -> bool {
        self.slot == other.slot && Arc::ptr_eq(&self.segment, &other.segment)
    }

    fn read(&self, codec: &mut Codec) -> Result<(), String> {
        self.read_at(&self.segment, codec)
    }

    fn load(&self, codec: &mut Codec) -> Result<(), String> {
        #[cfg(feature = "heap-trace")]
        let _item = spill_time::item(spill_time::Item::Prior);
        self.read(codec)?;
        // A cold read can install a new resident or admit a deduplication
        // candidate reused by a later verified thaw. Establish provenance
        // on these same bytes before decode can swap its scratch buffers.
        // The decoder still checks both CRCs, including for unproven pages.
        if let Some(proof) = &self.identity.proof {
            codec.verify_identity(self.header, proof)?;
        }
        codec.decode(self.header)
    }

    // This is legal only after Writer::finish has synced, read back and
    // decoded the original. Never use an encoded proof to construct pixels
    // or to deduplicate different inputs with equal CRC keys.
    fn verify(&self, codec: &mut Codec) -> Result<(), String> {
        #[cfg(feature = "heap-trace")]
        let _item = spill_time::item(spill_time::Item::Prior);
        self.read(codec)?;
        match &self.identity.proof {
            Some(proof) => codec.verify_live(self.header, proof),
            None => codec.decode(self.header),
        }
    }

    fn matches(&self, tile: &Arc<Tile>) -> bool {
        matches!(&*lock(&self.identity.resident), Resident::Rgba(page) if tile.matches_storage(page))
    }

    fn tile(&self, codec: &mut Codec, compact: bool, mode: ColdRead,
        projection: Option<(&Arc<Tile>, [u16; 3])>,
        #[cfg(any(test, feature = "diagnostics"))] trace: &mut decode_trace::Trace,
    ) -> Result<Arc<Tile>, String> {
        // Keep the upgraded immutable page alive through verification.
        // Neither disk I/O nor hashing runs under the resident lock.
        if self.identity.proof.is_some() {
            let live = match &*lock(&self.identity.resident) {
                Resident::Rgba(live) => live.upgrade(),
                Resident::Selection(_) => return Err(BAD.into()),
            };
            if let Some(page) = live {
                trace_decode!(trace.stage = "verify_live");
                self.verify(codec)?;
                trace_decode!(trace.proven += 1);
                return Ok(page);
            }
        }
        trace_decode!(trace.stage = "load");
        self.load(codec)?;
        trace_decode!(trace.stage = "identity");
        let Resident::Rgba(live) = &mut *lock(&self.identity.resident) else {
            return Err(BAD.into());
        };
        reuse(live, || {
            // Only the final, locked upgrade can establish an actual miss.
            trace_decode!(trace.miss());
            let tile = if let Some((base, tint)) = projection {
                trace_decode!(trace.projection_tries += 1);
                if let Some(tile) = codec.restore_multiply(base, tint) {
                    trace_decode!(trace.projections += 1);
                    tile
                } else {
                    codec.restore_tile(compact, mode)?
                }
            } else {
                codec.restore_tile(compact, mode)?
            };
            trace_decode!(trace.restored(&tile));
            Ok(tile)
        })
    }

    fn selection(&self, codec: &mut Codec) -> Result<Arc<SelectionPage>, String> {
        // Exactly like a live tile, an immutable A16 page already decoded
        // from a durable record needs verification, not a second decode.
        // Hold a strong witness through the read but never the mutex.
        if self.identity.proof.is_some() {
            let live = match &*lock(&self.identity.resident) {
                Resident::Selection(live) => live.upgrade(),
                Resident::Rgba(_) => return Err(BAD.into()),
            };
            if let Some(page) = live {
                self.verify(codec)?;
                return Ok(page);
            }
        }
        #[cfg(test)]
        tests::selection::decoding();
        self.load(codec)?;
        let Resident::Selection(live) = &mut *lock(&self.identity.resident) else {
            return Err(BAD.into());
        };
        reuse(live, || SelectionPage::new(codec.selection()?))
    }
}

type Plane = Vec<(Coord, Stored)>;
const _: () = assert!(MAX_LAYERS * 2 <= u32::MAX as usize);
const _: () = assert!(MAX_PAGES <= u32::MAX as usize);

#[derive(Default)]
struct Directory {
    pool: Weak<buffers::Pool>,
    planes: Vec<Arc<Plane>>,
    selection: Plane,
    pages: usize,
    raw_bytes: usize,
    disk_bytes: u64,
    repeated: bool,
}

// These indexes accelerate the writer, but none is the owner of an input,
// a staged block, or its charge. Drop all three together if no slot fits.
mod buckets;
use buckets::WriteIndex;

impl WriteIndex {
    // Match the reader's bounded lookup size. Never trade a refused
    // allocation for quadratic scans of a million-page document.
    const SCAN_PAGES: usize = 8192;

    #[inline]
    fn growth() -> usize {
        #[cfg(test)]
        if tests::write_index::refuse() { return usize::MAX; }
        1
    }

    fn remember<K: std::hash::Hash + Eq, V>(
        table: &mut HashMap<K, V>, key: K, value: V,
    ) -> bool {
        if table.len() == table.capacity() {
            if let Some(existing) = table.get_mut(&key) {
                *existing = value;
                return true;
            }
            if table.try_reserve(Self::growth()).is_err() { return false; }
        }
        table.insert(key, value);
        true
    }

    fn first(seen: &mut HashSet<usize>, id: usize) -> Option<bool> {
        if seen.len() == seen.capacity() {
            if seen.contains(&id) { return Some(false); }
            seen.try_reserve(Self::growth()).ok()?;
        }
        Some(seen.insert(id))
    }

    // A directory slot or a file handle is mandatory. Before
    // refusing one, release the optional tables and ask only for the slot.
    fn slot<T>(index: &mut Option<Self>, entries: &mut Vec<T>) -> Result<(), String> {
        if entries.len() == entries.capacity() && entries.try_reserve(1).is_err() {
            writer_note!("slot_retry", "len={} width={} index={}",
                entries.len(), size_of::<T>(), index.is_some());
            *index = None;
            entries.try_reserve_exact(1).map_err(|_| NO_MEMORY)?;
        }
        Ok(())
    }
}

struct Writer<'a> {
    disk: &'a Arc<Disk>,
    context: &'a Context,
    // History can have thousands of tiles. Throttle by a bounded working
    // unit, while still checking cancellation before every block.
    history: bool,
    // True only for the immediately preceding sibling of a bounded,
    // synchronous freeze_run. Never set for an external snapshot.
    sibling: bool,
    unreserved_initial: bool,
    compact_writes: bool,
    work: std::cell::Cell<std::time::Instant>,
    last_yield: Option<std::cell::Cell<std::time::Instant>>,
    codec: buffers::Workspace,
    created: Pending,
    // All input planes remain borrowed and immutable for the whole operation.
    inputs: &'a [Tiles],
    selection_pages: usize,
    index: Option<WriteIndex>,
    #[cfg(feature = "heap-trace")]
    borrowed_local: usize,
    directory: Directory,
}

const DENIED: [&str; 5] = ["unknown", "scratch_pixels", "scratch_selection", "readback", "expand"];
const STAGE_RANGE: usize = MAX_PAGES + 1;

impl<'a> Writer<'a> {
    #[cold]
    fn scratch_refused(&self, stage: &'static str) {
        let kind = DENIED.iter().position(|&s| s == stage).unwrap_or(0);
        let key = 1 + kind * STAGE_RANGE + self.directory.pages.min(MAX_PAGES);
        self.disk.scratch_stage.store(key, Ordering::Relaxed);
    }

    #[cfg(feature = "diagnostics")]
    #[cold]
    fn problem(&self, stage: &'static str, reason: &str) {
        let kind = match reason {
            NO_MEMORY => "memory",
            SCRATCH_MEMORY => "scratch",
            BAD => "directory",
            FULL => "quota",
            WRITE => "write",
            TOO_LARGE => "page_limit",
            _ => "other",
        };
        writer_note!(stage,
            "kind={} pages={} planes={} new={} scratch={} index={} local={} aliases={} counted={}",
            kind, self.directory.pages, self.directory.planes.len(), self.created.len(),
            self.codec.reserved(), self.index.is_some(),
            self.index.as_ref().map_or(0, |v| v.entries(|g| g.local.len())),
            self.index.as_ref().map_or(0, |v| v.entries(|g| g.aliases.len())),
            self.index.as_ref().map_or(0, |v| v.entries(|g| g.counted.len())));
    }

    fn new(disk: &'a Arc<Disk>, context: &'a Context, pool: Weak<buffers::Pool>, inputs: &'a [Tiles]) -> Self {
        Self {
            disk,
            context,
            history: false,
            sibling: false,
            unreserved_initial: false,
            compact_writes: disk.compact_writes(),
            work: std::cell::Cell::new(std::time::Instant::now()),
            last_yield: None,
            codec: buffers::Workspace::take(pool.clone()),
            created: Pending::default(),
            inputs,
            selection_pages: 0,
            index: Some(WriteIndex::default()),
            #[cfg(feature = "heap-trace")]
            borrowed_local: 0,
            directory: Directory { pool, ..Directory::default() },
        }
    }

    fn with_selection(mut self, selection: Option<&Selection>) -> Self {
        self.selection_pages = selection.map_or(0, |s| {
            s.shared_pages().size_hint().1.unwrap_or(usize::MAX)
        });
        self
    }

    // Count all references here, including the unfinished plane and masks.
    #[cold]
    fn permits_scan(&self) -> bool {
        if self.directory.pages >= WriteIndex::SCAN_PAGES || self.context.cancelled() {
            return false;
        }
        let Some(left) = WriteIndex::SCAN_PAGES.checked_sub(self.selection_pages) else { return false; };
        self.inputs.iter().try_fold(left, |n, plane| n.checked_sub(plane.len())).is_some()
    }

    #[cold]
    fn reclaimable_index(&self) -> Option<&WriteIndex> {
        self.index.as_ref().filter(|index| !index.is_empty() && self.permits_scan())
    }

    #[cold]
    fn reclaim_index(&mut self, _stage: &'static str) -> bool {
        let Some(_index) = self.reclaimable_index() else { return false; };
        writer_note!(_stage, "pages={} local={} aliases={} counted={} scratch={}",
            self.directory.pages, _index.entries(|g| g.local.len()), _index.entries(|g| g.aliases.len()), _index.entries(|g| g.counted.len()),
            self.codec.reserved());
        self.index = None;
        true
    }

    // The very first RGBA capture can be denied after a failed early
    // reservation. Reclaim only unused bucket storage. No scan, restart
    // or new key is necessary and no published record can be affected.
    #[cold]
    fn reclaim_initial_groups(&mut self) -> bool {
        if !self.unreserved_initial || self.directory.pages != 0 || !self.permits_scan()
            || !self.index.as_mut().is_some_and(WriteIndex::release_empty_groups)
        { return false; }
        self.scratch_refused("scratch_pixels");
        writer_note!("empty_groups_retry", "pages=0");
        true
    }

    // An alias or scratch allocation may already have retired the index.
    // A fresh dense leaf can still be split once, within the same scan
    // budget. Never retry an unchanged request without freeing memory.
    #[cold]
    fn record_retry(&mut self, can_split: bool) -> bool {
        if self.index.is_some() { return self.reclaim_index("record_retry"); }
        if !can_split || self.directory.pages == 0 || !self.permits_scan() { return false; }
        writer_note!("record_split", "pages={}", self.directory.pages);
        true
    }

    fn capture(
        &mut self, retry: &'static str, mut read: impl FnMut(&mut Codec) -> Result<Key, String>,
    ) -> Result<Key, String> {
        match read(&mut self.codec) {
            Err(error) if error == SCRATCH_MEMORY
                && (self.reclaim_initial_groups() || self.reclaim_index(retry)) => {
                drop(error);
                self.context.checkpoint()?;
                read(&mut self.codec)
            }
            result => result,
        }
    }

    fn step(&self) -> Result<(), String> {
        if !self.history { return self.context.checkpoint(); }
        // A 16K document can have thousands of tiny compressed blocks, or
        // very slow raw tiles. Keep the same cancellation boundaries while
        // yielding by actual work, never by the number of empty directories.
        if self.work.get().elapsed() < std::time::Duration::from_millis(2)
            && !self.context.cancelled()
        {
            return Ok(());
        }
        self.context.checkpoint_spill(self.last_yield.as_ref())?;
        self.work.set(std::time::Instant::now());
        Ok(())
    }

    #[cold]
    fn local_refused(&mut self, key: Key, id: u32) {
        // Keep exactly the previous bounded fallback as a last resort.
        // A spare slot can only reference the same append-only record.
        if self.history && self.permits_scan()
            && self.index.as_mut().is_some_and(|index| index.borrow_local(key, id))
        {
            #[cfg(feature = "heap-trace")]
            { self.borrowed_local += 1; }
            return;
        }
        #[cfg(feature = "diagnostics")]
        if let Some(index) = &self.index {
            writer_note!("local_fallback", "pages={} len={}", self.directory.pages, index.entries(|g| g.local.len()));
        }
        self.index = None;
    }

    fn stage(&mut self, key: Key, original: Resident) -> Result<Stored, String> {
        // The table stores the newest block for a key. A collision must
        // see the same candidate and the same full-byte comparison.
        let local = match &self.index {
            Some(index) => index.local(&key)
                .map(|i| self.created.get(i as usize).ok_or(BAD)).transpose()?,
            None if self.directory.pages >= WriteIndex::SCAN_PAGES => {
                writer_note!("scan_local", "pages={}", self.directory.pages);
                return Err(NO_MEMORY.into());
            }
            None => self.created.newest(key)?,
        };
        let candidate = local.or_else(|| self.disk.find(key));
        if let Some(block) = candidate {
            // Always verify the bytes of cached pages against the live input.
            // A collision or a stale damaged page falls back to a fresh write.
            // Only a borrow of the very same immutable page may take the
            // short path. The CRC index alone cannot establish identity.
            if block.identity.proof.is_some()
                && original.same_live(&lock(&block.identity.resident))
                && block.verify(&mut self.codec).is_ok()
            {
                return Ok(block);
            }
            if block.load(&mut self.codec).is_ok() && self.codec.same() {
                let mut live = lock(&block.identity.resident);
                if live.expired() {
                    *live = original;
                }
                drop(live);
                return Ok(block);
            }
        }
        let mut header = writer_result!(self, "compress",
            spill_item!(Compress, self.codec.compress(key, self.compact_writes)))?;
        if self.created.files.last()
            .is_none_or(|run| run.segment.size() + header.bytes() > SEGMENT_BYTES)
        {
            // Sample again at each segment boundary. A single very large
            // operation can itself move the store out of the fast tier.
            if !self.compact_writes && self.disk.compact_writes() {
                self.compact_writes = true;
                header = writer_result!(self, "recompress", spill_item!(Compress, self.codec.compress(key, true)))?;
            }
            writer_result!(self, "segments", WriteIndex::slot(&mut self.index, &mut self.created.files))?;
            let segment = writer_result!(self, "segment_open", Segment::open(self.disk))?;
            self.created.open(segment);
        }
        let segment = Arc::clone(&self.created.files.last().ok_or(WRITE)?.segment);
        let offset = writer_result!(self, "append", spill_item!(Append, segment.append(header, &self.codec)))?;
        #[cfg(feature = "heap-trace")]
        spill_time::wrote(header.bytes());
        let slot = self.created.next_slot();
        let _retained = writer_result!(self, "record_slot", segment.records.insert_with_retry(slot, Record {
            offset,
            header,
            identity: Identity {
                proof: self.codec.proof(header),
                resident: Mutex::new(original),
            },
        }, |request| match request {
            records::Retry::KeepIndex => self.reclaimable_index().is_some(),
            records::Retry::Fallback { can_split } => self.record_retry(can_split),
        }))?;
        #[cfg(feature = "diagnostics")]
        if _retained && let Some(index) = &self.index {
            writer_note!("record_retained", "pages={} slot={} local={} aliases={} counted={} scratch={}",
                self.directory.pages, slot, index.entries(|g| g.local.len()),
                index.entries(|g| g.aliases.len()), index.entries(|g| g.counted.len()), self.codec.reserved());
        }
        let block = Stored { segment, slot };
        let id = self.created.len() as u32;
        if let Some(index) = &mut self.index && !index.remember_local(key, id) {
            self.local_refused(key, id);
        }
        self.created.committed();
        Ok(block)
    }

    fn page(&mut self, coord: Coord, block: &Stored, prefix: &[(Coord, Stored)]) -> Result<(), String> {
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
        let id = block.id();
        let first = self.index.as_mut().and_then(|x| WriteIndex::first(&mut x.edit(&id).counted, id));
        let unique = if let Some(first) = first { first } else {
            #[cfg(feature = "diagnostics")]
            if self.index.is_some() {
                writer_note!("counted_fallback", "pages={}", directory.pages);
            }
            self.index = None;
            if directory.pages > WriteIndex::SCAN_PAGES {
                writer_note!("scan_counted", "pages={}", directory.pages);
                return Err(NO_MEMORY.into());
            }
            // Include the unfinished plane as well as every completed
            // plane and prior selection page. Count block identity, not CRC.
            !directory.planes.iter().flat_map(|p| p.iter())
                .chain(prefix).chain(&directory.selection)
                .any(|(_, old)| old.same_record(block))
        };
        if unique {
            directory.disk_bytes += block.header.bytes();
        } else {
            directory.repeated = true;
        }
        Ok(())
    }

    fn alias(&self, tile: &Arc<Tile>, prefix: &Plane) -> Result<Option<Stored>, String> {
        if let Some(index) = &self.index {
            let id = Arc::as_ptr(tile) as usize;
            let Some(&[plane, page]) = index.get(&id).aliases.get(&id) else {
                return Ok(None);
            };
            // The unfinished plane moves into this exact slot at completion.
            let planes = &self.directory.planes;
            let entries = if plane as usize == planes.len() {
                prefix
            } else {
                planes.get(plane as usize).ok_or(BAD)?.as_ref()
            };
            return Ok(Some(entries.get(page as usize).ok_or(BAD)?.1.clone()));
        }
        if self.directory.pages >= WriteIndex::SCAN_PAGES {
            writer_note!("scan_alias", "pages={}", self.directory.pages);
            return Err(NO_MEMORY.into());
        }
        // The block's weak witness can point at another equal page. Use
        // the original COW inputs, so a reduced alias budget remains exact
        // even after all three indexes were discarded mid-plane.
        let written = self.directory.planes.iter().map(Arc::as_ref).chain([prefix]);
        for (plane, stored) in self.inputs.iter().zip(written) {
            for ((coord, original), (key, block)) in plane.iter().zip(stored) {
                if coord != *key { return Err(BAD.into()); }
                if Arc::ptr_eq(original, tile) { return Ok(Some(block.clone())); }
            }
        }
        Ok(None)
    }

    // Plane coordinates are emitted in (row, column) order. A one-tile
    // edit detaches the root, but its immutable neighbours still correspond
    // to the previous snapshot. Never infer identity from a coordinate.
    fn plane(&mut self, prior: Option<&Plane>) -> Result<(), String> {
        let inputs = self.inputs;
        let tiles = inputs.get(self.directory.planes.len()).ok_or(BAD)?;
        let n = tiles.len();
        if n > MAX_PAGES - self.directory.pages {
            return Err(TOO_LARGE.into());
        }
        // A duplicated layer or mask can repeat a whole COW tree. Keep
        // just one directory for adjacent identical roots in this write.
        // Count every reference and keep the fallback scan bound intact.
        if let Some(prev) = self.directory.planes.len().checked_sub(1)
            && tiles.same(&inputs[prev])
        {
            let shared = Arc::clone(&self.directory.planes[prev]);
            for (i, (coord, block)) in shared.iter().enumerate() {
                self.step()?;
                self.page(*coord, block, &shared[..i])?;
            }
            writer_result!(self, "shared_plane", WriteIndex::slot(&mut self.index, &mut self.directory.planes))?;
            self.directory.planes.push(shared);
            return Ok(());
        }
        let mut plane = Vec::new();
        if plane.try_reserve_exact(n).is_err() {
            writer_note!("plane_retry", "pages={} len={} index={}", self.directory.pages, n, self.index.is_some());
            self.index = None;
            writer_result!(self, "plane_entries", plane.try_reserve_exact(n).map_err(|_| NO_MEMORY))?;
        }
        let mut prev = prior.into_iter().flatten().peekable();
        for (coord, tile) in tiles.iter() {
            self.step()?;
            let existing = self.alias(tile, &plane)?;
            let remember = existing.is_none();
            let block = if let Some(block) = existing {
                block
            } else if let Some((_, old)) = {
                while prev.peek().is_some_and(|(p, _)| (p[1], p[0]) < (coord[1], coord[0])) {
                    prev.next();
                }
                prev.next_if(|(p, _)| *p == coord)
            } && Arc::ptr_eq(&old.segment.charge.disk, self.disk)
                && old.matches(tile) && (self.sibling || old.verify(&mut self.codec).is_ok())
            {
                old.clone()
            } else {
                let key = writer_result!(self, "scratch_pixels",
                    self.capture("pixels_retry", |codec| spill_item!(Pixels, codec.pixels(tile))))?;
                self.stage(key, Resident::Rgba(Arc::downgrade(tile)))?
            };
            let slot = [self.directory.planes.len() as u32, plane.len() as u32];
            let id = Arc::as_ptr(tile) as usize;
            if remember && let Some(index) = &mut self.index
                && !WriteIndex::remember(&mut index.edit(&id).aliases, id, slot)
            {
                writer_note!("aliases_fallback", "pages={} len={}", self.directory.pages, index.entries(|g| g.aliases.len()));
                self.index = None;
            }
            self.page(coord, &block, &plane)?;
            plane.push((coord, block));
        }
        writer_result!(self, "plane_slot", WriteIndex::slot(&mut self.index, &mut self.directory.planes))?;
        self.directory.planes.push(Arc::new(plane));
        Ok(())
    }

    // Reusing a verified plane requires the same live COW tree and the
    // same scratch disk. Validate each encoded block before parking this
    // version. Damaged blocks fall back to a fresh write from live pixels.
    fn unchanged(&mut self, stored: &Arc<Plane>) -> Result<bool, String> {
        for (_, block) in stored.iter() {
            self.step()?;
            // Validate a shared block once per bounded operation. Siblings
            // only reference the immutable, validated directory directly
            // preceding them in the same call. No trust crosses calls.
            if !Arc::ptr_eq(&block.segment.charge.disk, self.disk)
                || (!self.sibling && !self.index.as_ref().is_some_and(|x|
                    x.get(&block.id()).counted.contains(&block.id()))
                    && block.verify(&mut self.codec).is_err())
            {
                return Ok(false);
            }
        }
        for (i, (coord, block)) in stored.iter().enumerate() {
            if self.index.is_none() { self.step()?; }
            self.page(*coord, block, &stored[..i])?;
        }
        writer_result!(self, "prior_plane", WriteIndex::slot(&mut self.index, &mut self.directory.planes))?;
        self.directory.planes.push(Arc::clone(stored));
        Ok(true)
    }

    fn finish(mut self) -> Result<Archive, String> {
        let scanned = self.index.is_none();
        self.index = None;
        #[cfg(feature = "heap-trace")]
        if self.borrowed_local != 0 && TRACE_WRITER.load(Ordering::Relaxed) {
            let _ = writeln!(std::io::stderr().lock(),
                "lean_step writer stage=local_retained count={}", self.borrowed_local);
        }
        #[cfg(feature = "heap-trace")]
        spill_time::phase(spill_time::Phase::Sync);
        for run in &self.created.files {
            self.step()?;
            writer_result!(self, "sync", run.segment.sync())?;
        }
        #[cfg(feature = "heap-trace")]
        spill_time::phase(spill_time::Phase::Readback);
        self.codec.begin_validation();
        #[cfg(test)]
        if self.history && !self.created.files.is_empty() { snapshot::tests::before_readback()?; }
        for (segment, slot) in self.created.locations() {
            self.step()?;
            let record = segment.records.get(slot).ok_or(BAD)?;
            writer_result!(self, "readback", spill_item!(Read, record.read_at(segment, &mut self.codec)))?;
            writer_result!(self, "expand", spill_item!(Expand, self.codec.decode(record.header)))?;
        }
        #[cfg(feature = "heap-trace")]
        spill_time::phase(spill_time::Phase::Publish);
        self.context.checkpoint()?;
        self.disk.publish(&self.created);
        if scanned { self.disk.index_fallbacks.fetch_add(1, Ordering::Relaxed); }
        Ok(Archive(Arc::new(self.directory)))
    }
}

/// All in-process writers in a scratch directory count live segments and
/// pending writes together. Each independently opened spool applies its own
/// limit to that total. Opening a spool never scans or deletes existing files.
#[derive(Clone)]
pub struct Spool {
    buffers: Arc<buffers::Pool>,
    disk: Arc<Disk>,
    recent: Arc<Recent>,
}

#[derive(Default)]
struct Previous<'a> {
    frozen: Option<&'a FrozenDocument>,
    recent: Option<recall::Restored>,
    sibling: bool,
    source: Weak<Document>,
    active_pages: usize,
}

impl Spool {
    /// Test harness hook. No writer tracing is compiled into normal builds.
    #[doc(hidden)]
    #[inline]
    pub fn trace_writer(_enabled: bool) {
        #[cfg(any(feature = "diagnostics", feature = "heap-trace"))]
        TRACE_WRITER.store(_enabled, Ordering::Relaxed);
        #[cfg(feature = "heap-trace")]
        spill_time::enable(_enabled);
    }

    /// Microseconds from the synthetic writer probe's monotonic origin.
    #[cfg(feature = "heap-trace")]
    #[doc(hidden)]
    pub fn writer_clock_us() -> u64 { spill_time::clock_us() }

    pub fn new(root: impl AsRef<Path>, limit_bytes: u64) -> Result<Self, String> {
        let root = root.as_ref();
        if root.as_os_str().is_empty() {
            return Err("缺少暂存目录".into());
        }
        fs::create_dir_all(root).map_err(|_| WRITE)?;
        let root = root.canonicalize().map_err(|_| WRITE)?;
        let account = Account::open(root, limit_bytes).inspect_err(|_e| {
            writer_note!("account", "memory={}", _e == NO_MEMORY);
        })?;
        let recent = Arc::new(Recent::default());
        Ok(Self {
            buffers: Arc::default(),
            disk: Arc::new(Disk {
                account,
                recent: Arc::downgrade(&recent),
                blocks: Mutex::default(),
                stale: AtomicUsize::new(0),
                index_fallbacks: AtomicUsize::new(0),
                scratch_restarts: AtomicUsize::new(0),
                scratch_stage: AtomicUsize::new(0),
            }),
            recent,
        })
    }

    /// Number of complete, verified writes that had to discard their
    /// temporary lookup tables. A refusal or cancellation is not a success.
    #[doc(hidden)]
    pub fn index_fallbacks(&self) -> usize {
        self.disk.index_fallbacks.load(Ordering::Relaxed)
    }

    /// Verified archives that needed a fresh writer after a scratch
    /// allocation failed. Never include cancelled or incomplete attempts.
    #[doc(hidden)]
    pub fn scratch_restarts(&self) -> usize {
        self.disk.scratch_restarts.load(Ordering::Relaxed)
    }

    /// A diagnostic hint, independent of success accounting. Even a
    /// recovered refusal may supply the most recent stage.
    #[doc(hidden)]
    pub fn last_scratch_failure(&self) -> Option<(&'static str, usize)> {
        let key = self.disk.scratch_stage.load(Ordering::Relaxed).checked_sub(1)?;
        Some((DENIED[key / STAGE_RANGE], key % STAGE_RANGE))
    }

    pub fn used_bytes(&self) -> u64 {
        self.disk.account.used()
    }
    pub fn limit_bytes(&self) -> u64 {
        self.disk.account.limit()
    }

    /// Lowering the limit cannot invalidate a user-owned history entry.
    /// New writes that no longer fit return an error until space is freed.
    pub fn set_limit(&self, limit_bytes: u64) {
        self.disk.account.set_limit(limit_bytes);
    }

    /// Reclaim dead directory entries. File space is released automatically
    /// with the last archive or reader, even if this method is never called.
    pub fn collect(&self) {
        self.release_buffers();
        self.recent.release();
        let mut blocks = lock(&self.disk.blocks);
        self.disk.stale.store(0, Ordering::Relaxed);
        blocks.retain(|_, entry| entry.segment.strong_count() > 0);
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
        let mut writer = Writer::new(&self.disk, context, Weak::new(), planes).with_selection(selection);
        for _ in planes {
            writer.plane(None)?;
        }
        if let Some(alpha) = selection {
            writer.selection(alpha)?;
        }
        writer.finish()
    }

    /// Freeze the sparse pixel, layer mask and A16 selection planes. Only
    /// lightweight document metadata and page descriptors are retained in RAM.
    pub fn freeze(&self, doc: &Document, context: &Context) -> Result<FrozenDocument, String> {
        self.freeze_inner(Cow::Borrowed(doc), Previous::default(), None, context)
    }

    /// Sum deterministic in-memory representations, never compressed file
    /// lengths. Still count all aliases, selection and extension planes.
    /// A fresh expansion needs at most one extra temporary tile at a time.
    pub fn restore_charge(doc: &Document) -> usize {
        planes(doc).fold(doc.selection.as_ref().map_or(0, Selection::bytes), |sum, plane| {
            sum.saturating_add(plane_charge(plane))
        })
    }

    /// A cheap full estimate usually suffices. Under pressure an exact
    /// COW identity can be charged once across several separate planes.
    /// The writer and reader must preserve those identities even after
    /// every original allocation has gone away.
    pub fn fits_history(doc: &Document, limit: usize) -> bool {
        Self::restore_charge(doc) <= limit || alias_charge(doc, limit).is_some()
    }

    /// Only the bounded history/hibernation path opts into repacking on
    /// restore. General-purpose Archive and freeze retain their raw contract.
    pub fn freeze_history(&self, doc: &Document, prior: Option<&FrozenDocument>,
        limit: usize, context: &Context) -> Result<FrozenDocument, String>
    {
        self.freeze_one(Cow::Borrowed(doc), Previous {
            frozen: prior, recent: self.recent.find(doc), sibling: false, source: Weak::new(), active_pages: 0,
        }, limit, context)
    }

    /// Consume a worker's immutable snapshot. Its original document
    /// remains in the editor until the returned receipt is adopted.
    /// Transfer the already allocated directory to the archive, including
    /// on a repeat write after a cached segment exhausts the quota.
    pub fn freeze_owned_history(&self, doc: Document, prior: Option<&FrozenDocument>,
        limit: usize, context: &Context) -> Result<FrozenDocument, String>
    {
        let recent = self.recent.find(&doc);
        self.freeze_one(Cow::Owned(doc), Previous {
            frozen: prior, recent, sibling: false, source: Weak::new(), active_pages: 0,
        }, limit, context)
    }

    /// Park up to four immutable neighbours as one operation. A sibling
    /// is never supplied by the caller. Each new or changed block still
    /// passes through sync and read-back. No output escapes on failure.
    pub fn freeze_run(&self, docs: &[Document], prior: Option<&FrozenDocument>,
        limit: usize, context: &Context) -> Result<Vec<FrozenDocument>, String>
    {
        if !(1..=4).contains(&docs.len()) { return Err(TOO_LARGE.into()); }
        let mut ready = Vec::new();
        ready.try_reserve_exact(docs.len()).map_err(|_| NO_MEMORY)?;
        for doc in docs {
            let saved = self.freeze_neighbour(Cow::Borrowed(doc), ready.last(), prior, limit, context)?;
            ready.push(saved);
        }
        context.checkpoint()?;
        Ok(ready)
    }

    /// Materialize at most one additional layer directory at a time. Only
    /// neighbours verified in this very call qualify for the sibling path.
    /// Keep identities paired with their receipts even on a queue of redo
    /// entries. An interrupted or incomplete run drops every pending receipt.
    pub fn freeze_owned_run<K>(
        &self,
        mut docs: impl ExactSizeIterator<Item = Result<(K, Document), String>>,
        prior: Option<&FrozenDocument>,
        limit: usize,
        context: &Context,
    ) -> Result<Vec<(K, FrozenDocument)>, String> {
        let count = docs.len();
        if !(1..=4).contains(&count) { return Err(TOO_LARGE.into()); }
        let mut ready = Vec::<(K, FrozenDocument)>::new();
        ready.try_reserve_exact(count).map_err(|_| NO_MEMORY)?;
        for _ in 0..count {
            context.checkpoint()?;
            let (key, doc) = docs.next().ok_or(TOO_LARGE)??;
            let saved = if count == 1 {
                self.freeze_owned_history(doc, prior, limit, context)?
            } else {
                let sibling = ready.last().map(|(_, saved)| saved);
                self.freeze_neighbour(Cow::Owned(doc), sibling, prior, limit, context)?
            };
            ready.push((key, saved));
        }
        context.checkpoint()?;
        Ok(ready)
    }

    fn freeze_neighbour(&self, doc: Cow<'_, Document>, sibling: Option<&FrozenDocument>,
        prior: Option<&FrozenDocument>, limit: usize, context: &Context)
        -> Result<FrozenDocument, String>
    {
        self.freeze_one(doc, Previous {
            frozen: sibling.or(prior), recent: None, sibling: sibling.is_some(), source: Weak::new(), active_pages: 0,
        }, limit, context)
    }

    fn freeze_one(&self, source: Cow<'_, Document>, previous: Previous<'_>,
        limit: usize, context: &Context) -> Result<FrozenDocument, String>
    {
        context.checkpoint()?;
        let doc = source.as_ref();
        let charge = Self::history_charge(planes(doc), doc.selection.as_ref(), limit)?;
        self.freeze_inner(source, previous, Some(charge), context)
    }

    fn history_charge<'a>(roots: impl Iterator<Item = &'a Tiles> + Clone,
        selection: Option<&Selection>, limit: usize)
        -> Result<(usize, usize, PlaneCharges), String>
    {
        let mut charge = selection.map_or(0, Selection::bytes);
        let mut tokens = Vec::new();
        let count = roots.clone().count();
        tokens.try_reserve_exact(count).map_err(|_| {
            writer_note!("charge_tokens", "planes={} limit={}", count, limit);
            NO_MEMORY
        })?;
        for plane in roots.clone() {
            let bytes = plane_charge(plane);
            charge = charge.checked_add(bytes).ok_or_else(|| {
                writer_note!("charge_overflow", "charged={} add={} limit={}", charge, bytes, limit);
                NO_MEMORY
            })?;
            tokens.push((plane.token(), bytes));
        }
        let restore = if charge > limit {
            alias_roots(roots, selection, limit).ok_or_else(|| {
                writer_note!("history_charge", "full={} limit={} planes={}", charge, limit, count);
                NO_MEMORY
            })?
        } else { charge };
        Ok((restore, charge, tokens))
    }

    fn freeze_inner(&self, doc: Cow<'_, Document>, previous: Previous<'_>,
        charge: Option<(usize, usize, PlaneCharges)>, context: &Context) -> Result<FrozenDocument, String>
    {
        context.checkpoint()?;
        doc.validate()?;
        let hints = charge.as_ref().and_then(|_| underlay::Hints::capture(&doc));
        let mut metadata = doc.into_owned();
        // No plane data is retained here. Reuse one empty root for every
        // metadata slot rather than allocating a new Arc per layer/mask.
        let empty = Tiles::default();
        let count = planes(&metadata).count();
        let mut planes = Vec::new();
        planes.try_reserve_exact(count).map_err(|_| {
            writer_note!("plane_roots", "planes={}", count);
            NO_MEMORY
        })?;
        for layer in &mut metadata.layers {
            planes.push(std::mem::replace(&mut layer.pixels, empty.clone()));
            if let Some(mask) = &mut layer.mask {
                planes.push(std::mem::replace(mask, empty.clone()));
            }
        }
        for extra in metadata.planes.values_mut() {
            planes.push(std::mem::replace(extra, empty.clone()));
        }
        let selection = metadata.selection.take();
        self.commit_history(Arc::new(metadata), &planes, selection.as_ref(), hints,
            previous, charge, context)
    }

    fn commit_history(&self, metadata: Arc<Document>, planes: &[Tiles],
        selection: Option<&Selection>, hints: Option<underlay::Hints>, previous: Previous<'_>,
        charge: Option<(usize, usize, PlaneCharges)>, context: &Context) -> Result<FrozenDocument, String>
    {
        if planes.len() > MAX_LAYERS * 2 {
            return Err("暂存图层数量超出上限".into());
        }
        let write = |prior: Option<Prior<'_>>, restart: bool| -> Result<Archive, String> {
            #[cfg(feature = "heap-trace")]
            spill_time::phase(spill_time::Phase::Encode);
            let pool = if charge.is_some() { Arc::downgrade(&self.buffers) } else { Weak::new() };
            let mut writer = Writer::new(&self.disk, context, pool, planes).with_selection(selection);
            writer.history = charge.is_some();
            let initial = writer.history && prior.is_none()
                && snapshot::large_initial_write(planes.iter().map(Tiles::len));
            if initial || writer.history && previous.active_pages >= 512 {
                writer.last_yield = Some(std::cell::Cell::new(writer.work.get()));
            }
            // Even an empty active layer can follow thousands of other
            // pages. Claim its first workspace before allocating the index.
            if initial || restart || writer.history && snapshot::anticipate_capture(previous.active_pages,
                prior.map_or(0, |p| p.pages().page_count()))
            {
                let _ready = writer.codec.anticipate_plane();
                writer.unreserved_initial = initial && !restart && !previous.sibling && !_ready;
                writer_note!("early_page", "ready={} reserved={} active={}",
                    _ready, writer.codec.reserved(), previous.active_pages);
                // Only repeat work if the second writer can actually
                // secure a full page before touching the first record.
                if restart && !_ready { return Err(SCRATCH_MEMORY.into()); }
            }
            if writer.history { writer.index = Some(WriteIndex::for_history(planes)); }
            writer.sibling = previous.sibling;
            let aliases = charge.as_ref().is_some_and(|(n, full, _)| n < full);
            for (i, plane) in planes.iter().enumerate() {
                writer.step()?;
                // A prior plane may reference a different backing block from
                // another plane with the same live page. Under a shared budget
                // visit every entry through Writer::alias to unify them.
                if !aliases && let Some(prev) = prior
                    && prev.matches(i, plane)
                    && writer.unchanged(&prev.pages().0.planes[i])?
                {
                    continue;
                }
                let old = prior.as_ref().and_then(|prev| prev.pages().0.planes.get(i)).map(Arc::as_ref);
                writer.plane(old)?;
            }
            if let Some(alpha) = selection {
                writer.selection(alpha)?;
            }
            writer.finish()
        };
        let normal = previous.frozen.map(Prior::Frozen);
        let attempt = if let Some(recent) = previous.recent {
            // On a full disk, release the old candidate and reuse the
            // original input planes. Never rebuild the document directory.
            let result = write(Some(Prior::Restored(&recent)), false);
            drop(recent);
            match result {
                Err(reason) if reason == FULL => write(normal, false),
                other => other,
            }
        } else { write(normal, false) };
        let pages = match attempt {
            // All unpublished records, temporary indexes and borrowed
            // codec slots have been returned. Use only the same immutable
            // roots, with one new cancellation point. No I/O, corruption
            // or budget refusal can trigger this restart.
            Err(reason) if reason == SCRATCH_MEMORY && charge.is_some() && !previous.sibling => {
                drop(reason);
                context.checkpoint()?;
                writer_note!("scratch_restart", "active={}", previous.active_pages);
                let pages = write(normal, true)?;
                self.disk.scratch_restarts.fetch_add(1, Ordering::Relaxed);
                pages
            }
            result => result?,
        };
        let (restore, references, tokens) = charge
            .unwrap_or_else(|| (pages.raw_bytes(), pages.raw_bytes(), Vec::new()));
        #[cfg(feature = "heap-trace")]
        spill_time::verified(pages.page_count());
        Ok(FrozenDocument(Arc::new(Frozen {
            hints,
            tokens,
            references,
            restore,
            metadata,
            source: previous.source,
            selection: selection.map(Selection::base),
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
        self.decode(context, context.prefer_compact_tiles(), &[], None)
    }

    fn decode(&self, context: &Context, compact: bool, shared: &[Option<Tiles>],
        candidate: Option<(&underlay::Hints, &Tiles)>) -> Result<Vec<Tiles>, String>
    {
        #[cfg(any(test, feature = "diagnostics"))]
        let mut trace = decode_trace::Trace::new(compact, self.0.repeated);
        context.checkpoint()?;
        let mut codec = buffers::Workspace::take(self.0.pool.clone());
        let mode = context.cold_read(self.page_count());
        trace_decode!(trace.mode = Some(mode));
        let mut decoded = HashMap::<usize, Arc<Tile>>::new();
        // Addresses are unique while the whole directory is borrowed.
        // An overflow only costs extra reads. Never carry a successful
        // verification to another request.
        let mut checked = HashSet::<usize>::new();
        let mut out = Vec::new();
        trace_decode!(trace.stage = "directory");
        out.try_reserve_exact(self.plane_count()).map_err(|_| NO_MEMORY)?;
        for (i, plane) in self.0.planes.iter().enumerate() {
            if let Some(Some(live)) = shared.get(i) {
                // Never trust a live directory in lieu of scratch integrity.
                // Recheck every retained header and its validated disk payload.
                for (_, block) in plane.iter() {
                    trace_decode!(trace.stage = "checkpoint");
                    context.checkpoint()?;
                    trace_decode!(trace.stage = "kind");
                    if block.header.key.kind != Kind::Rgba { return Err(BAD.into()); }
                    let id = block.id();
                    if !self.0.repeated || (!checked.contains(&id) && !decoded.contains_key(&id)) {
                        trace_decode!(trace.stage = "verify_shared");
                        block.verify(&mut codec)?;
                        trace_decode!(trace.verified_shared += 1);
                        if self.0.repeated && checked.len() < 8192 && checked.try_reserve(1).is_ok() {
                            checked.insert(id);
                        }
                    }
                    trace_decode!(trace.shared += 1);
                }
                out.push(live.clone());
                continue;
            }
            trace_decode!(trace.stage = "directory");
            context.checkpoint()?;
            let under = candidate.filter(|(hints, _)| mode == ColdRead::Tight && hints.plane == i);
            let tiles = Tiles::try_load_present(plane.as_slice(), |coord, block| -> Result<Option<Arc<Tile>>, String> {
                let project = || under.and_then(|(hints, base)| hints.projection(coord, base));
                trace_decode!(trace.stage = "checkpoint");
                context.checkpoint()?;
                trace_decode!(trace.stage = "kind");
                if block.header.key.kind != Kind::Rgba {
                    return Err(BAD.into());
                }
                let id = block.id();
                // The output planes own each decoded page. The directory
                // only needs a lookup accelerator for repeated entries.
                // When full, a fresh check still reuses the exact weak
                // identity through Stored::tile, including after a COW split.
                let tile = if !self.0.repeated {
                    block.tile(&mut codec, compact, mode, project(),
                        #[cfg(any(test, feature = "diagnostics"))] &mut trace,
                    )?
                } else if let Some(tile) = decoded.get(&id) {
                    trace_decode!(trace.cached += 1);
                    Arc::clone(tile)
                } else {
                    trace_decode!(trace.checked_again(&checked, id));
                    let tile = block.tile(&mut codec, compact, mode, project(),
                        #[cfg(any(test, feature = "diagnostics"))] &mut trace,
                    )?;
                    if decoded.len() < 8192 && decoded.try_reserve(1).is_ok() {
                        decoded.insert(id, Arc::clone(&tile));
                    }
                    tile
                };
                trace_decode!(trace.tiles += 1);
                Ok(Some(tile))
            })?.ok_or(NO_MEMORY)?;
            out.push(tiles);
        }
        trace_decode!(trace.stage = "checkpoint");
        context.checkpoint()?;
        trace_decode!(trace.stage = "ok");
        Ok(out)
    }
}

fn planes(doc: &Document) -> impl Iterator<Item = &Tiles> + Clone {
    doc.layers.iter().flat_map(|l| std::iter::once(&l.pixels).chain(l.mask.iter()))
        .chain(doc.planes.values())
}

fn page_charge(page: &Tile) -> usize {
    page.restore_payload_bytes().saturating_add(512).min(mousedraw_canvas::tiles::BYTES)
}

fn alias_charge(doc: &Document, limit: usize) -> Option<usize> {
    alias_roots(planes(doc), doc.selection.as_ref(), limit)
}

fn alias_roots<'a>(roots: impl Iterator<Item = &'a Tiles> + Clone,
    selection: Option<&Selection>, limit: usize) -> Option<usize>
{
    let mut total = selection.map_or(0, Selection::bytes);
    let mut seen = Some(HashSet::new());
    let mut count = 0;
    for plane in roots.clone() {
        for (_, page) in plane.iter() {
            if count == MAX_PAGES {
                writer_note!("charge_max_pages", "pages={}", count);
                return None;
            }
            let first = if let Some(first) = seen.as_mut()
                .and_then(|s| WriteIndex::first(s, Arc::as_ptr(page) as usize))
            {
                first
            } else {
                #[cfg(feature = "diagnostics")]
                if seen.is_some() {
                    writer_note!("charge_fallback", "pages={} charged={} limit={}", count, total, limit);
                }
                seen = None;
                if count >= WriteIndex::SCAN_PAGES {
                    writer_note!("charge_scan", "pages={} charged={} limit={}", count, total, limit);
                    return None;
                }
                !roots.clone().flat_map(Tiles::iter).take(count)
                    .any(|(_, prior)| Arc::ptr_eq(page, prior))
            };
            count += 1;
            let bytes = if first {
                page_charge(page)
            } else {
                // The RGBA buffer is shared, the additional link is not.
                512
            };
            total = total.checked_add(bytes).or_else(|| {
                writer_note!("alias_overflow", "pages={} charged={} add={}", count, total, bytes);
                None
            })?;
            if total > limit {
                writer_note!("alias_limit", "pages={} charged={} limit={} unique={}", count, total, limit, first);
                return None;
            }
        }
    }
    #[cfg(feature = "diagnostics")]
    if total > limit {
        writer_note!("selection_limit", "charged={} limit={}", total, limit);
    }
    (total <= limit).then_some(total)
}

fn plane_charge(plane: &Tiles) -> usize {
    plane.iter().fold(0usize, |cost, (_, page)| {
        // Row indexing can only improve on a consecutive-run index.
        // A pinned expansion may increase the estimate, never reduce it.
        cost.saturating_add(page_charge(page))
    })
}

type PlaneCharges = Vec<(mousedraw_canvas::tiles::TilesToken, usize)>;

struct Frozen {
    hints: Option<underlay::Hints>,
    tokens: PlaneCharges,
    references: usize,
    restore: usize,
    metadata: Arc<Document>,
    source: Weak<Document>,
    selection: Option<u16>,
    pages: Archive,
}

#[derive(Clone)]
pub struct FrozenDocument(Arc<Frozen>);

/// A single read request. Holds immutable directory handles only while
/// this restore is pending. The archive itself keeps only weak identities.
pub struct HistoryRead {
    archive: FrozenDocument,
    underlay: Option<Tiles>,
    shared: Vec<Option<Tiles>>,
    selection: Option<SelectionToken>,
    bytes: usize,
}

impl HistoryRead {
    pub fn restore_bytes(&self) -> usize { self.bytes }

    pub fn thaw_with_limit(self, context: &Context, limit: usize) -> Result<Document, String> {
        if self.bytes > limit { return Err(NO_MEMORY.into()); }
        let mut doc = self.archive.thaw_shared(context, &self.shared, self.underlay.as_ref())?;
        if let (Some(token), Some(mask)) = (&self.selection, &mut doc.selection) {
            // No strong root during queueing, file I/O or scheduler waits.
            // The normal decoder already verified and normalized every page.
            mask.reuse_identical_directory(token);
            if context.cancelled() { context.checkpoint()?; }
        }
        Ok(doc)
    }
}

impl FrozenDocument {
    /// Reserve new buffers only for changed planes. No pixel or file reads
    /// on the caller's thread. Freeze-time charges cannot grow on promotion.
    /// A later edit detaches from our exact pinned root via copy-on-write.
    pub fn history_read(&self, doc: &Document) -> HistoryRead {
        // Two independent upper bounds. Only subtract live plane charges
        // from the per-reference total. A shared tile might also occur in
        // an edited plane so never subtract them from the unique total.
        let mut bytes = self.0.references;
        let mut shared = Vec::new();
        // Sharing is optional. Reserve its index in one operation or
        // retain the original complete restore charge and verify on disk.
        let count = self.0.tokens.len();
        #[cfg(test)]
        let count = recall::reservation(0, count);
        if shared.try_reserve_exact(count).is_ok() {
            for ((token, charge), live) in self.0.tokens.iter().zip(planes(doc)) {
                shared.push(if token.matches(live) {
                    bytes -= charge;
                    Some(live.clone())
                } else { None });
            }
        }
        // Borrow just the active COW root for this pending read. A
        // successful full-plane match already has a cheaper path.
        let underlay = self.0.hints.as_ref()
            .filter(|h| !matches!(shared.get(h.plane), Some(Some(_))))
            .and_then(|h| h.borrow(doc));
        // Do not discount selection bytes. A live identity is only a hint
        // to avoid hashing an unchanged selection on the next MDS save.
        let selection = self.selection_candidate(doc);
        HistoryRead { archive: self.clone(), shared, underlay, selection, bytes: bytes.min(self.restore_bytes()) }
    }

    /// Upper bound for freshly allocated pixel buffers during thaw.
    pub fn restore_bytes(&self) -> usize {
        self.0.restore
    }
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
        if self.restore_bytes() > limit {
            return Err(NO_MEMORY.into());
        }
        self.thaw_shared(context, &[], None)
    }

    fn thaw_shared(&self, context: &Context, shared: &[Option<Tiles>], underlay: Option<&Tiles>) -> Result<Document, String> {
        let compact = self.restore_bytes() < self.raw_bytes() || context.prefer_compact_tiles();
        // Allocate the layer tree before decoding the potentially much
        // larger payload. A refused tile can still return NO_MEMORY.
        context.checkpoint()?;
        let mut doc = self.0.metadata.try_history_copy().ok_or(NO_MEMORY)?;
        let candidate = self.0.hints.as_ref().zip(underlay);
        let mut planes = self.0.pages.decode(context, compact, shared, candidate)?.into_iter();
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
            doc.selection = Some(self.0.pages.read_selection(context, doc.dimensions(), base)?);
        }
        context.checkpoint()?;
        doc.validate()?;
        Ok(doc)
    }
}

#[cfg(test)]
mod tests;
