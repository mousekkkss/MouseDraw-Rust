use crate::{
    CHUNK, CONFLICT, ChunkData, DENIED, Entry, Hash, Host, INVALID, IO, PAGE, Reply, Result,
    TrashItem, content,
    disk::{Access, Dir, Object},
    hash, io, names,
};
use mousedraw_workset::Context;
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom};

#[derive(Serialize, Deserialize)]
struct Stored {
    item: TrashItem,
    signature: Hash,
}

fn names_after(dir: &Dir, after: Option<&str>, trash: bool, ctx: &Context) -> Result<Vec<String>> {
    let mut names = Vec::new();
    for (i, item) in dir.list()?.enumerate() {
        if i >= 65536 {
            return Err("目录项目过多，请先分文件夹整理".into());
        }
        if i.is_multiple_of(512) {
            ctx.checkpoint()?;
        }
        let Ok(name) = item.map_err(io)?.file_name().into_string() else {
            continue;
        };
        let key = if trash {
            let Some(id) = name.strip_suffix(".meta") else {
                continue;
            };
            if names::token(id).is_err() {
                continue;
            }
            id.to_owned()
        } else {
            if names::leaf(&name).is_err() {
                continue;
            }
            name
        };
        if after.is_none_or(|prior| key.as_str() > prior) {
            names.push(key);
        }
    }
    names.sort_unstable();
    Ok(names)
}

fn entry(obj: &Object, parent: &str, name: &str) -> Result<Entry> {
    let path = names::join(parent, name)?;
    if !obj.folder {
        names::extension(name)?;
    }
    Ok(Entry {
        version: obj.version(&path)?,
        path,
        name: name.to_owned(),
        folder: obj.folder,
        len: if obj.folder { 0 } else { obj.len()? },
        modified_ms: obj.updated()?,
    })
}

pub(crate) fn fresh(dir: &Dir, parent: &str, name: &str) -> Result<Entry> {
    entry(&dir.object(name, Access::Read)?, parent, name)
}

struct TreeGuard {
    left: usize,
    projects: Vec<(Dir, Object, Hash)>,
}

impl TreeGuard {
    fn verify(&self) -> Result<()> {
        for (_, file, version) in &self.projects {
            if file.version("")? != *version {
                return Err(CONFLICT.into());
            }
        }
        Ok(())
    }
    fn inspect(&mut self, dir: &Dir, relative: &str, budget: usize, ctx: &Context) -> Result<()> {
        for item in dir.list()? {
            self.left = self.left.checked_sub(1).ok_or("文件夹过大，请分批移动")?;
            ctx.checkpoint()?;
            let name = item
                .map_err(io)?
                .file_name()
                .into_string()
                .map_err(|_| DENIED)?;
            let path = names::join(relative, &name)?;
            let mut child = dir.object(&name, Access::Read)?;
            if child.folder {
                self.inspect(&dir.directory(&child, &name)?, &path, budget, ctx)?;
            } else {
                let before = child.version("")?;
                content::inspect(&mut child, &name, true, budget, ctx)?;
                if child.version("")? != before {
                    return Err(CONFLICT.into());
                }
                if names::extension(&name)? == "mds" {
                    // Preserve the shared lock until the parent directory has
                    // moved. Dir pins the descriptor backing the relative path.
                    self.projects.push((dir.clone(), child, before));
                }
            }
        }
        Ok(())
    }
}

fn ensure_movable(
    dir: &Dir,
    obj: &mut Object,
    physical: &str,
    logical: &str,
    budget: usize,
    ctx: &Context,
) -> Result<TreeGuard> {
    let (_, name) = names::split(logical)?;
    let mut guard = TreeGuard {
        left: 4096,
        projects: Vec::new(),
    };
    if obj.folder {
        guard.inspect(&dir.directory(obj, physical)?, logical, budget, ctx)?;
    } else {
        content::inspect(obj, name, true, budget, ctx)?;
    }
    Ok(guard)
}

impl Host {
    pub(super) fn list(&self, folder: &str, after: Option<&str>, ctx: &Context) -> Result<Reply> {
        let dir = self.root.locate(folder)?;
        if let Some(cursor) = after {
            names::leaf(cursor)?;
        }
        let mut items = Vec::new();
        let mut next = None;
        for (i, name) in names_after(&dir, after, false, ctx)?
            .into_iter()
            .enumerate()
        {
            if i.is_multiple_of(32) {
                ctx.checkpoint()?;
            }
            let Ok(mut obj) = dir.object(&name, Access::Read) else {
                continue;
            };
            if !obj.folder && content::inspect(&mut obj, &name, false, self.budget, ctx).is_err() {
                continue;
            }
            let Ok(record) = entry(&obj, folder, &name) else {
                continue;
            };
            if items.len() == PAGE {
                next = items.last().map(|e: &Entry| e.name.clone());
                break;
            }
            items.push(record);
        }
        Ok(Reply::Listing { items, next })
    }

    pub(super) fn read(
        &mut self,
        path: &str,
        version: Hash,
        offset: u64,
        ctx: &Context,
    ) -> Result<ChunkData> {
        ctx.checkpoint()?;
        let (parent, name) = names::split(path)?;
        names::extension(name)?;
        let dir = self.root.locate(parent)?;
        let mut obj = dir.object(name, Access::Read)?;
        self.validated(&mut obj, path, version, ctx)?;
        let total = obj.len()?;
        if offset > total {
            return Err(INVALID.into());
        }
        obj.file.seek(SeekFrom::Start(offset)).map_err(io)?;
        let mut data = vec![0; (total - offset).min(CHUNK as u64) as usize];
        obj.file.read_exact(&mut data).map_err(io)?;
        if obj.version(path)? != version {
            return Err(CONFLICT.into());
        }
        Ok(ChunkData {
            offset,
            total,
            hash: hash(&data),
            data,
        })
    }

    pub(super) fn check(&mut self, path: &str, version: Hash, ctx: &Context) -> Result<Hash> {
        let (parent, name) = names::split(path)?;
        names::extension(name)?;
        let dir = self.root.locate(parent)?;
        let mut obj = dir.object(name, Access::Read)?;
        self.validated(&mut obj, path, version, ctx)
    }

    pub(super) fn folder(&self, parent: &str, name: &str) -> Result<Entry> {
        names::join(parent, name)?;
        let dir = self.root.locate(parent)?;
        dir.make(name)?;
        fresh(&dir, parent, name)
    }

    pub(super) fn rename(
        &self,
        path: &str,
        version: Hash,
        new: &str,
        ctx: &Context,
    ) -> Result<Entry> {
        let (parent, name) = names::split(path)?;
        let logical = names::join(parent, new)?;
        let dir = self.root.locate(parent)?;
        let mut obj = dir.object(name, Access::Move)?;
        if obj.version(path)? != version {
            return Err(CONFLICT.into());
        }
        if !obj.folder && names::extension(name)? != names::extension(new)? {
            return Err(DENIED.into());
        }
        let held = ensure_movable(&dir, &mut obj, name, &logical, self.budget, ctx)?;
        ctx.checkpoint()?;
        held.verify()?;
        if obj.version(path)? != version {
            return Err(CONFLICT.into());
        }
        dir.move_here(&obj, new)?;
        drop(held);
        drop(obj);
        fresh(&dir, parent, new)
    }

    pub(super) fn trash(&self, path: &str, version: Hash, ctx: &Context) -> Result<TrashItem> {
        let (parent, name) = names::split(path)?;
        let dir = self.root.locate(parent)?;
        let mut obj = dir.object(name, Access::Move)?;
        let original = entry(&obj, parent, name)?;
        if original.version != version {
            return Err(CONFLICT.into());
        }
        let held = ensure_movable(&dir, &mut obj, name, path, self.budget, ctx)?;
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).map_err(|_| IO)?;
        let token = format!("{:032x}", u128::from_le_bytes(random));
        let record = Stored {
            item: TrashItem {
                token: token.clone(),
                entry: original,
            },
            signature: obj.signature()?,
        };
        let receipt = format!("{token}.meta");
        let target = format!("{token}.item");
        let bytes = postcard::to_allocvec(&record).map_err(|_| INVALID)?;
        ctx.checkpoint()?;
        if obj.version(path)? != version {
            return Err(CONFLICT.into());
        }
        self.trash.put_state(&receipt, &bytes)?;
        let publish = || {
            held.verify()?;
            if obj.version(path)? != version {
                return Err(CONFLICT.into());
            }
            self.trash.move_here(&obj, &target)
        };
        if let Err(e) = publish() {
            if self.trash.exists(&target) == Ok(false) {
                let _ = self.trash.remove_state(&receipt);
            }
            return Err(e);
        }
        dir.sync()?;
        Ok(record.item)
    }

    fn stored(&self, token: &str) -> Result<Stored> {
        names::token(token)?;
        let bytes = self.trash.get_state(&format!("{token}.meta"))?;
        let (saved, rest) = postcard::take_from_bytes::<Stored>(&bytes).map_err(|_| INVALID)?;
        let entry = &saved.item.entry;
        let (_, name) = names::split(&entry.path)?;
        if !entry.folder {
            names::extension(name)?;
        }
        if !rest.is_empty() || name != entry.name || saved.item.token != token {
            return Err(INVALID.into());
        }
        Ok(saved)
    }

    pub(super) fn trash_list(&self, after: Option<&str>, ctx: &Context) -> Result<Reply> {
        if let Some(cursor) = after {
            names::token(cursor)?;
        }
        let mut items = Vec::new();
        let mut next = None;
        for token in names_after(&self.trash, after, true, ctx)? {
            let Ok(saved) = self.stored(&token) else {
                continue;
            };
            let Ok(obj) = self.trash.object(&format!("{token}.item"), Access::Read) else {
                continue;
            };
            if obj.signature()? != saved.signature {
                continue;
            }
            if items.len() == PAGE {
                next = items.last().map(|e: &TrashItem| e.token.clone());
                break;
            }
            items.push(saved.item);
        }
        Ok(Reply::Trash { items, next })
    }

    pub(super) fn restore(&self, token: &str, ctx: &Context) -> Result<Entry> {
        let saved = self.stored(token)?;
        let path = &saved.item.entry.path;
        let (parent, name) = names::split(path)?;
        let dest = self.root.locate(parent)?;
        let item = format!("{token}.item");
        let mut obj = self.trash.object(&item, Access::Move)?;
        if obj.folder != saved.item.entry.folder || obj.signature()? != saved.signature {
            return Err(CONFLICT.into());
        }
        let held = ensure_movable(&self.trash, &mut obj, &item, path, self.budget, ctx)?;
        ctx.checkpoint()?;
        held.verify()?;
        if obj.signature()? != saved.signature {
            return Err(CONFLICT.into());
        }
        dest.move_here(&obj, name)?;
        drop(held);
        drop(obj);
        let _ = self.trash.remove_state(&format!("{token}.meta"));
        fresh(&dest, parent, name)
    }
}
