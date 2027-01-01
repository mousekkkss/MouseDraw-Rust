//! MouseDraw MDS 2. The durable unit is a manifest plus immutable data blocks.
//! A save freezes an existing copy-on-write Document. Call these blocking APIs
//! from a workset job, never from the drawing or input thread.
//!
//! A Stamp represents the file version observed by one successful load or
//! commit. Always use the returned Stamp for the *next* write, even after
//! the user draws again or undoes a change during that save. Mark the editor
//! clean only if its document identity and state still match the request.

#![forbid(unsafe_code)]

mod block;
mod directory;
mod fields;
mod read;
mod rebind;
mod store;
mod thumbnail;
mod write;

pub use block::MAGIC;
pub use read::{AttachmentProbe,ATTACHMENT_PREFIX,probe_attachment};
pub use read::{Reader, Summary, decode, decode_with_limit,tile_charge,plane_charge,document_charge,editable_postload_charge};
pub use store::journal::JournalCache;
pub use thumbnail::sample_flat_preview;
pub use store::{
    checkpoint, checkpoint_log, checkpoint_log_with_limit, compact, compact_with_limit, history, load, load_for_editing, load_for_placement, load_version,
    load_version_for_editing, load_version_with_limit, load_with_limit,
    preview, recover, recover_with_limit, save, save_with_limit, stamp,
    HISTORY_RESERVATION, history_from, history_with_limit, stamp_with_limit,
};
pub use write::{encode,encode_for_transfer,encode_embedded,encode_embedded_with_limit,embedded_reservation,
    compact_reservation,log_reservation,save_reservation,snapshot_reservation,write_snapshot};

/// A retained historical directory exceeded the caller's reservation.
/// Cancellation, damaged input and commit conflicts must not be retried.
pub fn compact_needs_more_memory(error:&str)->bool{error==write::COMPACT_LIMIT}

/// The precise directory estimate exceeded this job's reservation before
/// opening the destination. Retrying unchanged input needs a larger budget.
pub fn save_needs_more_memory(error: &str) -> bool {
    error == write::SAVE_LIMIT
}

/// Only an explicit writer refusal before publication may be retried
/// as transient memory pressure. Conflicts and I/O failures stay visible.
pub fn save_allocation_refused(error: &str) -> bool {
    error == write::LOW_MEMORY
}

use block::{Block, Hash, Head};
use directory::{Asset, Plane};
use mousedraw_canvas::{Coord, Document, Tile, tiles::TilesToken};
use mousedraw_workset::Context;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fmt,
    sync::{Arc, Mutex, Weak},
    time::SystemTime,
};

type Result<T> = std::result::Result<T, String>;
const LIMIT: usize = 8usize.saturating_mul(1 << 30);
const BUDGET: &str = "工程解码超过当前内存预算，请提高内存上限或按图层读取。原文件未修改";

// The project may have passed logical admission before the OS put the
// process under pressure. Reserve large buffers before any infallible
// growth, reusing existing workspace wherever possible.
fn prepare_buffer<T: Clone>(out: &mut Vec<T>, len: usize, value: T) -> Result<()> {
    if len > out.len() {
        out.try_reserve_exact(len - out.len()).map_err(|_| BUDGET)?;
    }
    out.resize(len, value);
    Ok(())
}
const CONFLICT: &str = "文件已被替换、修改或另一个保存任务抢先完成。请重新打开或另存为新文件";
const INVALID: &str = "MDS 2 工程目录或块引用无效";
const DAMAGED: &str = "MDS 2 数据块损坏或截断";
const DISK: &str = "磁盘可用空间不足，已停止写入。请清理空间或另存到其他磁盘";
const BUSY: &str = "工程正在被其他任务写入，请稍后重试";

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Version {
    /// Strictly increasing per file. This is independent of undo state.
    pub generation: u64,
    /// Opaque editor state number supplied by the caller.
    pub revision: u64,
    pub unix_ms: u64,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    /// New bytes sent to the destination, including commit records.
    /// Temporary staging, filesystem metadata and hardware overhead excluded.
    pub written_bytes: u64,
    pub encoded_blocks: u64,
    pub reused_blocks: u64,
    pub deduplicated_blocks: u64,
    pub shared_tiles: u64,
    pub encoded_tiles: u64,
    pub shared_planes: u64,
    pub shared_assets: u64,
    /// Out-of-line metadata values reused by unchanged COW identity.
    pub shared_fields: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FileInfo {
    len: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    #[cfg(unix)]
    inode: (u64, u64),
}

#[derive(Clone)]
pub struct Stamp {
    pub revision: u64,
    pub generation: u64,
    head: Head,
    incomplete: Option<Arc<Head>>,
    file: FileInfo,
    cache: Option<Arc<Cache>>,
}

impl Stamp {
    /// A newer, checksummed pointer references bytes beyond EOF. This
    /// version is diagnostic only. Open the returned document as a copy.
    pub fn incomplete_newer(&self)->Option<Version>{
        self.incomplete.as_ref().map(|h|h.version)
    }
    pub fn len(&self) -> u64 {
        self.file.len
    }
    pub fn is_empty(&self) -> bool {
        self.file.len == 0
    }
    pub fn digest(&self) -> [u8; 32] {
        self.head.root.digest
    }
    /// Memory estimate for validating this commit's directory only.
    pub fn directory_reservation(&self)->usize{
        directory::manifest_memory(self.head.root)
    }

    fn from_head(head: Head, file: FileInfo, cache: Option<Cache>) -> Self {
        Self {
            revision: head.version.revision,
            generation: head.version.generation,
            head,
            incomplete: None,
            file,
            cache: cache.map(Arc::new),
        }
    }
    fn with_incomplete(mut self,head:Option<Head>)->Self{
        self.incomplete=head.map(Arc::new);
        self
    }
}

impl PartialEq for Stamp {
    fn eq(&self, other: &Self) -> bool {
        self.head == other.head
            && self.incomplete == other.incomplete
            && self.file == other.file
            && self.revision == other.revision
            && self.generation == other.generation
    }
}
impl Eq for Stamp {}
impl fmt::Debug for Stamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stamp")
            .field("generation", &self.generation)
            .field("revision", &self.revision)
            .field("bytes", &self.file.len)
            .field("incomplete_newer",&self.incomplete_newer())
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct Saved {
    pub stamp: Stamp,
    pub stats: Stats,
}

/// A separate, unsaved document. No write capability to the original is
/// returned. Display warnings before the user chooses a fresh destination.
pub struct Recovery {
    pub doc: Document,
    pub warnings: Vec<String>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord, Clone, Debug)]
enum Axis {
    Pixels(u64),
    Mask(u64),
    Extra(String),
}

struct PlaneState {
    token: TilesToken,
    plane: Plane,
    pages: PageIndex,
}

mod page_index;
use page_index::PageIndex;

struct AssetState {
    token: Weak<[u8]>,
    parts: Asset,
}

// Store the digest once. Only the optional content index uses this key;
// decoder and relocation tables still compare every field of a Block.
// Always replace on a matching digest so the most recent accepted
// location wins, just as it did with a separate key and value.
#[derive(Clone, Copy, Debug)]
#[repr(transparent)]
struct DigestBlock(Block);

impl std::borrow::Borrow<Hash> for DigestBlock {
    fn borrow(&self) -> &Hash { &self.0.digest }
}
impl PartialEq for DigestBlock {
    fn eq(&self, other: &Self) -> bool { self.0.digest == other.0.digest }
}
impl Eq for DigestBlock {}
impl std::hash::Hash for DigestBlock {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(&self.0.digest, state);
    }
}

// Neither table retains a previous document's pixel or asset payloads.
// Never publish an entry into the shared ledger before commit.
type DigestTable = HashSet<DigestBlock>;
type Ledger = Arc<Mutex<DigestTable>>;
// This history accelerator is optional. Time spent editing a small file
// must not grow the resident hash table without reference to its size.
const LEDGER_LIMIT:usize=131_072;

#[derive(Default)]
struct Cache {
    ledger: Ledger,
    // First encoded revision of an application-private recovery chain.
    // Used only for the optional reuse decision after a durable save.
    journal_start: Option<u64>,
    planes: BTreeMap<Axis, Arc<PlaneState>>,
    assets: BTreeMap<String, Arc<AssetState>>,
    fields: BTreeMap<fields::Id, Arc<fields::State>>,
    selection: Option<(mousedraw_canvas::SelectionToken, Plane)>,
}

fn tick(ctx: &Context, n: usize) -> Result<()> {
    if n.is_multiple_of(32) || ctx.cancelled() {
        ctx.checkpoint()?;
    }
    Ok(())
}

fn io(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::StorageFull {
        DISK.into()
    } else {
        format!("MDS 2 文件读写失败（{e}）")
    }
}

#[cfg(test)]
mod tests;
