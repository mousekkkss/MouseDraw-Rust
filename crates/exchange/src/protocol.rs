use crate::{INVALID, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

pub const CHUNK: usize = 256 << 10;
pub const MAX_FRAME: usize = 1 << 20;
pub const PAGE: usize = 64;
pub const MAX_BATCH: usize = 32;
pub type Hash = [u8; 32];

pub fn hash(bytes: &[u8]) -> Hash {
    Sha256::digest(bytes).into()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub path: String,
    pub name: String,
    pub folder: bool,
    pub len: u64,
    pub modified_ms: u64,
    /// Opaque optimistic concurrency token, not a host pathname.
    pub version: Hash,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrashItem {
    pub token: String,
    pub entry: Entry,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub id: u64,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    List {
        folder: String,
        after: Option<String>,
    },
    Read {
        path: String,
        version: Hash,
        offset: u64,
    },
    Begin {
        folder: String,
        name: String,
        len: u64,
        hash: Hash,
    },
    Upload {
        transfer: u64,
        offset: u64,
        #[serde(with = "serde_bytes")]
        data: Vec<u8>,
        hash: Hash,
    },
    Commit {
        transfer: u64,
    },
    Cancel {
        transfer: u64,
    },
    Folder {
        folder: String,
        name: String,
    },
    Rename {
        path: String,
        version: Hash,
        name: String,
    },
    Trash {
        path: String,
        version: Hash,
    },
    TrashList {
        after: Option<String>,
    },
    Restore {
        token: String,
    },
    Batch {
        ops: Vec<Mutation>,
    },
    ReadBatch {
        pages: Vec<ReadPart>,
    },
    Check {
        path: String,
        version: Hash,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mutation {
    Folder {
        folder: String,
        name: String,
    },
    Rename {
        path: String,
        version: Hash,
        name: String,
    },
    Trash {
        path: String,
        version: Hash,
    },
    Restore {
        token: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadPart {
    pub path: String,
    pub version: Hash,
    pub offset: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Response {
    pub id: u64,
    pub result: std::result::Result<Reply, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reply {
    Listing {
        items: Vec<Entry>,
        next: Option<String>,
    },
    Chunk {
        offset: u64,
        total: u64,
        #[serde(with = "serde_bytes")]
        data: Vec<u8>,
        hash: Hash,
    },
    Progress {
        transfer: u64,
        offset: u64,
    },
    Entry(Entry),
    Trashed(TrashItem),
    Trash {
        items: Vec<TrashItem>,
        next: Option<String>,
    },
    Cancelled,
    Batch(Vec<std::result::Result<Change, String>>),
    Chunks(Vec<std::result::Result<ChunkData, String>>),
    Checked(Hash),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    Entry(Entry),
    Trashed(TrashItem),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChunkData {
    pub offset: u64,
    pub total: u64,
    #[serde(with = "serde_bytes")]
    pub data: Vec<u8>,
    pub hash: Hash,
}

fn pack<T: Serialize>(magic: &[u8; 4], value: &T) -> Result<Vec<u8>> {
    let mut frame = magic.to_vec();
    frame.extend(postcard::to_allocvec(value).map_err(|_| INVALID)?);
    if frame.len() > MAX_FRAME {
        return Err(INVALID.into());
    }
    Ok(frame)
}

fn unpack<T: DeserializeOwned>(magic: &[u8; 4], bytes: &[u8]) -> Result<T> {
    if bytes.len() > MAX_FRAME || !bytes.starts_with(magic) {
        return Err(INVALID.into());
    }
    let (value, rest) = postcard::take_from_bytes(&bytes[4..]).map_err(|_| INVALID)?;
    if !rest.is_empty() {
        return Err(INVALID.into());
    }
    Ok(value)
}

impl Request {
    pub(crate) fn check(&self) -> Result<()> {
        if self.id == 0 {
            return Err(INVALID.into());
        }
        match &self.action {
            Action::Batch { ops } if ops.is_empty() || ops.len() > MAX_BATCH => Err(INVALID.into()),
            Action::ReadBatch { pages } if pages.is_empty() || pages.len() > 3 => {
                Err(INVALID.into())
            }
            Action::Upload { data, .. } if data.is_empty() || data.len() > CHUNK => {
                Err(INVALID.into())
            }
            _ => Ok(()),
        }
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.check()?;
        pack(b"MXQ1", self)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let value: Self = unpack(b"MXQ1", bytes)?;
        value.check()?;
        Ok(value)
    }
}

impl Response {
    fn check(&self) -> Result<()> {
        if self.id == 0 {
            return Err(INVALID.into());
        }
        let valid = |at: u64, total: u64, bytes: &[u8], digest: &Hash| {
            bytes.len() <= CHUNK
                && at
                    .checked_add(bytes.len() as u64)
                    .is_some_and(|n| n <= total)
                && (at == total || !bytes.is_empty())
                && hash(bytes) == *digest
        };
        match &self.result {
            Ok(Reply::Chunk {
                offset,
                total,
                data,
                hash,
            }) if !valid(*offset, *total, data, hash) => return Err(INVALID.into()),
            Ok(Reply::Chunks(items)) => {
                if items.len() > 3 {
                    return Err(INVALID.into());
                }
                for part in items.iter().flatten() {
                    if !valid(part.offset, part.total, &part.data, &part.hash) {
                        return Err(INVALID.into());
                    }
                }
            }
            Ok(Reply::Batch(items)) if items.len() > MAX_BATCH => return Err(INVALID.into()),
            Ok(Reply::Listing { items, .. }) if items.len() > PAGE => return Err(INVALID.into()),
            Ok(Reply::Trash { items, .. }) if items.len() > PAGE => return Err(INVALID.into()),
            _ => {}
        }
        Ok(())
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        self.check()?;
        pack(b"MXR1", self)
    }
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let value: Self = unpack(b"MXR1", bytes)?;
        value.check()?;
        Ok(value)
    }
}
