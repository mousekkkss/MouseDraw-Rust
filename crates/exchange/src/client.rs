//! A single-peer, single-flight transport-independent transfer queue.
//! Call on a worker. Never infer local upload paths from a network frame.
use crate::{
    Action, CHUNK, CONFLICT, DENIED, Entry, Hash, INVALID, PAGE, Reply, Request, Response, Result,
    content,
    disk::{Access, Dir},
    hash, io, names,
};
use mousedraw_workset::Context;
use std::{
    collections::{HashSet, VecDeque},
    io::{Read, Seek, SeekFrom, Write},
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub total: usize,
    pub completed: usize,
    pub current: String,
    pub offset: u64,
    pub len: u64,
    pub busy: bool,
    pub upload: bool,
}

pub struct Client {
    downloads: PathBuf,
    budget: usize,
    queue: VecDeque<Job>,
    active: Option<Active>,
    pending: Option<Request>,
    recent: VecDeque<u64>,
    progress: Progress,
    completed: Vec<PathBuf>,
    uploaded: Vec<Entry>,
}

enum Job {
    Download(Entry),
    Upload(PathBuf, String),
}
enum Active {
    Down(Download),
    Up(Upload),
}
enum Done {
    Local(PathBuf),
    Remote(Entry),
}

fn filename(path: &Path) -> Result<&str> {
    if !path.is_absolute()
        || path
            .components()
            .any(|p| matches!(p, Component::ParentDir | Component::CurDir))
    {
        return Err(DENIED.into());
    }
    path.file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| DENIED.into())
}

impl Client {
    pub fn new(downloads: PathBuf) -> Self {
        Self {
            downloads,
            budget: content::MAX_BUDGET,
            queue: VecDeque::new(),
            active: None,
            pending: None,
            recent: VecDeque::new(),
            progress: Progress::default(),
            completed: Vec::new(),
            uploaded: Vec::new(),
        }
    }
    pub fn busy(&self) -> bool {
        self.progress.busy
    }
    /// Decode cap for local upload checks and final download publication.
    pub fn set_budget(&mut self, bytes: usize) {
        self.budget = bytes.min(content::MAX_BUDGET);
    }
    pub fn waiting(&self) -> Option<u64> {
        self.pending.as_ref().map(|p| p.id)
    }
    pub fn progress(&self) -> Progress {
        self.progress.clone()
    }
    pub fn take_completed(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.completed)
    }
    pub fn take_uploaded(&mut self) -> Vec<Entry> {
        std::mem::take(&mut self.uploaded)
    }

    fn start(&mut self, queue: VecDeque<Job>, upload: bool) -> Result<()> {
        if self.busy() {
            return Err("当前传输尚未结束".into());
        }
        if queue.is_empty() || queue.len() > 256 {
            return Err(INVALID.into());
        }
        let mut targets = HashSet::new();
        for job in &queue {
            let name = match job {
                Job::Download(e) => {
                    if e.folder || names::split(&e.path)?.1 != e.name {
                        return Err(DENIED.into());
                    }
                    content::size(&e.name, e.len)?;
                    e.name.as_str()
                }
                Job::Upload(path, folder) => {
                    let name = filename(path)?;
                    names::extension(name)?;
                    names::join(folder, name)?;
                    name
                }
            };
            if !targets.insert(name.to_lowercase()) {
                return Err(CONFLICT.into());
            }
        }
        self.progress = Progress {
            total: queue.len(),
            busy: true,
            upload,
            ..Progress::default()
        };
        self.queue = queue;
        Ok(())
    }
    pub fn start_download(&mut self, entries: Vec<Entry>) -> Result<()> {
        self.start(entries.into_iter().map(Job::Download).collect(), false)
    }
    pub fn start_upload(&mut self, paths: Vec<PathBuf>, folder: String) -> Result<()> {
        names::folder(&folder)?;
        if paths.len() > 256 {
            return Err(INVALID.into());
        }
        self.start(
            paths
                .into_iter()
                .map(|p| Job::Upload(p, folder.clone()))
                .collect(),
            true,
        )
    }
    fn remember(&mut self, id: u64) {
        if self.recent.len() >= 32 {
            self.recent.pop_front();
        }
        self.recent.push_back(id);
    }
    /// Stop scheduling. Both peers retain verified prefixes for restart.
    pub fn cancel(&mut self) {
        if let Some(pending) = self.pending.take() {
            self.remember(pending.id);
        }
        self.queue.clear();
        self.active = None;
        self.progress.busy = false;
    }
    /// Reconcile lost acknowledgments with the same authenticated peer.
    pub fn reconnect(&mut self) {
        let pending = self.pending.take();
        if let Some(Active::Up(up)) = &mut self.active {
            if matches!(
                pending.as_ref().map(|p| &p.action),
                Some(Action::Commit { .. })
            ) {
                up.probe = Some(Probe::Listing(None));
            }
            up.transfer = None;
        }
        if let Some(pending) = pending {
            self.remember(pending.id);
        }
    }
    /// Retries return the exact in-flight request, including its original ID.
    pub fn next(&mut self, id: u64, ctx: &Context) -> Result<Option<Request>> {
        if !self.busy() {
            return Ok(None);
        }
        if let Some(pending) = &self.pending {
            return Ok(Some(pending.clone()));
        }
        if id == 0 || self.recent.contains(&id) {
            return Err(INVALID.into());
        }
        let action = match self.prepare(ctx) {
            Ok(a) => a,
            Err(e) => {
                self.cancel();
                return Err(e);
            }
        };
        let request = Request { id, action };
        self.pending = Some(request.clone());
        Ok(Some(request))
    }
    fn prepare(&mut self, ctx: &Context) -> Result<Action> {
        ctx.checkpoint()?;
        if self.active.is_none() {
            self.active = Some(match self.queue.pop_front().ok_or(INVALID)? {
                Job::Download(entry) => Active::Down(Download::new(&self.downloads, entry)?),
                Job::Upload(path, folder) => {
                    Active::Up(Upload::new(path, folder, self.budget, ctx)?)
                }
            });
        }
        let (name, offset, len, action) = match self.active.as_ref().ok_or(INVALID)? {
            Active::Down(d) => (&d.entry.name, d.offset, d.entry.len, d.request()),
            Active::Up(u) => (&u.name, u.offset, u.len, u.request()?),
        };
        self.progress.current = name.clone();
        self.progress.offset = offset;
        self.progress.len = len;
        Ok(action)
    }
    pub fn accept(&mut self, response: Response, ctx: &Context) -> Result<()> {
        if self.recent.contains(&response.id) {
            return Ok(());
        }
        if self.waiting() != Some(response.id) {
            return Err(INVALID.into());
        }
        let request = self.pending.take().ok_or(INVALID)?;
        self.remember(request.id);
        let result = self.apply(request.action, response.result, ctx);
        if result.is_err() {
            self.cancel();
        }
        result
    }
    fn apply(&mut self, action: Action, result: Result<Reply>, ctx: &Context) -> Result<()> {
        ctx.checkpoint()?;
        let reply = result?;
        let done = match self.active.as_mut().ok_or(INVALID)? {
            Active::Down(d) => {
                let path = d.accept(action, reply, self.budget, ctx)?;
                self.progress.offset = d.offset;
                path.map(Done::Local)
            }
            Active::Up(u) => {
                let receipt = u.accept(action, reply)?;
                self.progress.offset = u.offset;
                receipt.map(Done::Remote)
            }
        };
        if let Some(done) = done {
            match done {
                Done::Local(path) => self.completed.push(path),
                Done::Remote(entry) => self.uploaded.push(entry),
            }
            self.progress.completed += 1;
            self.progress.busy = !self.queue.is_empty();
            self.active = None;
        }
        Ok(())
    }
}

fn private_dir(path: &Path) -> Result<Dir> {
    let name = filename(path)?;
    if path.try_exists().map_err(io)? {
        return Dir::authorize(path);
    }
    let parent = path.parent().ok_or(DENIED)?;
    private_dir(parent)?.private(name)
}

struct Download {
    entry: Entry,
    target: PathBuf,
    root: Dir,
    parts: Dir,
    part: String,
    offset: u64,
}

impl Download {
    fn new(downloads: &Path, entry: Entry) -> Result<Self> {
        let root = private_dir(downloads)?;
        if root.exists(&entry.name)? {
            return Err(CONFLICT.into());
        }
        let target = downloads.join(&entry.name);
        let parts = root.private(".mousedraw-downloads")?;
        let digest = hash(&postcard::to_allocvec(&entry).map_err(|_| INVALID)?);
        let part = format!(
            "{:032x}.part",
            u128::from_le_bytes(digest[..16].try_into().unwrap())
        );
        if !parts.exists(&part)? {
            parts.put_state(&part, &[])?;
        }
        let obj = parts.object(&part, Access::Read)?;
        let offset = obj.len()?;
        if obj.folder || offset > entry.len {
            return Err(CONFLICT.into());
        }
        parts.free_space(entry.len - offset)?;
        Ok(Self {
            entry,
            target,
            root,
            parts,
            part,
            offset,
        })
    }
    fn request(&self) -> Action {
        let path = self.entry.path.clone();
        let version = self.entry.version;
        if self.offset == self.entry.len {
            Action::Check { path, version }
        } else {
            Action::Read {
                path,
                version,
                offset: self.offset,
            }
        }
    }
    fn accept(
        &mut self,
        action: Action,
        reply: Reply,
        budget: usize,
        ctx: &Context,
    ) -> Result<Option<PathBuf>> {
        match (action, reply) {
            (
                Action::Read { .. },
                Reply::Chunk {
                    offset,
                    total,
                    data,
                    hash: digest,
                },
            ) => {
                if total != self.entry.len
                    || offset != self.offset
                    || offset >= total
                    || data.len() != (total - offset).min(CHUNK as u64) as usize
                    || hash(&data) != digest
                {
                    return Err(INVALID.into());
                }
                self.parts.free_space(data.len() as u64)?;
                let mut obj = self.parts.object(&self.part, Access::Write)?;
                mousedraw_workset::try_lock_exclusive(&obj.file).map_err(|_| CONFLICT)?;
                if obj.len()? != offset {
                    return Err(CONFLICT.into());
                }
                obj.file.seek(SeekFrom::Start(offset)).map_err(io)?;
                if let Err(e) = obj.file.write_all(&data).and_then(|_| obj.file.sync_data()) {
                    let _ = obj.file.set_len(offset);
                    return Err(io(e));
                }
                self.offset += data.len() as u64;
                Ok(None)
            }
            (Action::Check { .. }, Reply::Checked(digest)) => {
                let mut obj = self.parts.object(&self.part, Access::Move)?;
                if obj.folder || obj.len()? != self.entry.len {
                    return Err(CONFLICT.into());
                }
                let before = obj.signature()?;
                if content::checksum(&mut obj, ctx)? != digest {
                    drop(obj);
                    self.parts.remove_state(&self.part)?;
                    return Err("下载文件摘要不一致，请重新下载".into());
                }
                content::inspect(&mut obj, &self.entry.name, true, budget, ctx)?;
                ctx.checkpoint()?;
                if obj.signature()? != before {
                    return Err(CONFLICT.into());
                }
                self.root.move_here(&obj, &self.entry.name)?;
                Ok(Some(self.target.clone()))
            }
            _ => Err(INVALID.into()),
        }
    }
}

enum Probe {
    Listing(Option<String>),
    Verify(Entry),
}

struct Upload {
    name: String,
    folder: String,
    source: Dir,
    version: Hash,
    digest: Hash,
    len: u64,
    offset: u64,
    transfer: Option<u64>,
    probe: Option<Probe>,
}

impl Upload {
    fn new(path: PathBuf, folder: String, budget: usize, ctx: &Context) -> Result<Self> {
        let name = filename(&path)?.to_owned();
        let source = Dir::authorize(path.parent().ok_or(DENIED)?)?;
        let mut obj = source.object(&name, Access::Read)?;
        if obj.folder {
            return Err(DENIED.into());
        }
        let len = obj.len()?;
        content::size(&name, len)?;
        let version = obj.version(&name)?;
        content::inspect(&mut obj, &name, true, budget, ctx)?;
        let digest = content::checksum(&mut obj, ctx)?;
        if obj.version(&name)? != version {
            return Err(CONFLICT.into());
        }
        Ok(Self {
            name,
            folder,
            source,
            version,
            digest,
            len,
            offset: 0,
            transfer: None,
            probe: None,
        })
    }
    fn request(&self) -> Result<Action> {
        if let Some(probe) = &self.probe {
            return Ok(match probe {
                Probe::Listing(after) => Action::List {
                    folder: self.folder.clone(),
                    after: after.clone(),
                },
                Probe::Verify(e) => Action::Check {
                    path: e.path.clone(),
                    version: e.version,
                },
            });
        }
        let Some(transfer) = self.transfer else {
            return Ok(Action::Begin {
                folder: self.folder.clone(),
                name: self.name.clone(),
                len: self.len,
                hash: self.digest,
            });
        };
        let mut obj = self.source.object(&self.name, Access::Read)?;
        if obj.version(&self.name)? != self.version {
            return Err(CONFLICT.into());
        }
        if self.offset == self.len {
            return Ok(Action::Commit { transfer });
        }
        let offset = self.offset;
        let mut data = vec![0; (self.len - offset).min(CHUNK as u64) as usize];
        obj.file.seek(SeekFrom::Start(offset)).map_err(io)?;
        obj.file.read_exact(&mut data).map_err(io)?;
        if obj.version(&self.name)? != self.version {
            return Err(CONFLICT.into());
        }
        Ok(Action::Upload {
            transfer,
            offset,
            hash: hash(&data),
            data,
        })
    }
    fn matching(&self, entry: &Entry) -> Result<()> {
        if entry.folder
            || entry.name != self.name
            || entry.len != self.len
            || entry.path != names::join(&self.folder, &self.name)?
        {
            return Err(CONFLICT.into());
        }
        Ok(())
    }
    fn accept(&mut self, action: Action, reply: Reply) -> Result<Option<Entry>> {
        match (action, reply) {
            (Action::Begin { .. }, Reply::Progress { transfer, offset }) => {
                if transfer == 0 || offset > self.len {
                    return Err(INVALID.into());
                }
                self.transfer = Some(transfer);
                self.offset = offset;
            }
            (
                Action::Upload {
                    transfer,
                    offset,
                    data,
                    ..
                },
                Reply::Progress {
                    transfer: id,
                    offset: next,
                },
            ) => {
                if id != transfer || next != offset + data.len() as u64 || next > self.len {
                    return Err(INVALID.into());
                }
                self.offset = next;
            }
            (Action::Commit { .. }, Reply::Entry(entry)) => {
                self.matching(&entry)?;
                return Ok(Some(entry));
            }
            // Commit may have been published just before a disconnect. Verify
            // both identity and content before treating a duplicate as success.
            (Action::List { after, .. }, Reply::Listing { items, next }) => {
                if items.len() > PAGE {
                    return Err(INVALID.into());
                }
                if let Some(entry) = items.iter().find(|e| e.name == self.name) {
                    self.matching(entry)?;
                    self.probe = Some(Probe::Verify(entry.clone()));
                } else if let Some(cursor) = next {
                    names::leaf(&cursor)?;
                    if after.is_some_and(|a| a >= cursor)
                        || items.last().is_none_or(|e| e.name != cursor)
                    {
                        return Err(INVALID.into());
                    }
                    self.probe = if cursor < self.name {
                        Some(Probe::Listing(Some(cursor)))
                    } else {
                        None
                    };
                } else {
                    self.probe = None;
                }
            }
            (Action::Check { .. }, Reply::Checked(digest)) => {
                let Some(Probe::Verify(entry)) = self.probe.take() else {
                    return Err(INVALID.into());
                };
                if digest != self.digest {
                    return Err(CONFLICT.into());
                }
                return Ok(Some(entry));
            }
            _ => return Err(INVALID.into()),
        }
        Ok(None)
    }
}
