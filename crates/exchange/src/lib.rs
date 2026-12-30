//! Restricted project-directory operations for an authenticated peer.
//! No network listener, ambient default directory, shell or public unlink.
//! Dispatch serially on a background worker. The device ID comes from the
//! authenticated transport, never from an untrusted request body.
#![deny(unsafe_op_in_unsafe_fn)]

mod browse;
pub mod client;
mod content;
mod disk;
mod names;
mod protocol;
mod transfer;

use disk::{Access, Dir, Object};
use mousedraw_workset::Context;
pub use protocol::*;
use std::{
    collections::{HashMap, VecDeque},
    path::Path,
};

type Result<T> = std::result::Result<T, String>;
const INVALID: &str = "共享请求无效或超过大小限制";
const DENIED: &str = "共享范围不允许该路径、链接或文件类型";
const DISABLED: &str = "电脑端尚未授权共享目录";
const IO: &str = "共享目录读写失败，请检查本机授权和可用空间";
const CONFLICT: &str = "项目已变化或目标同名，请刷新列表并选择新名称";
const BUSY: &str = "此目录已被另一个共享会话使用";

fn io(error: std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::AlreadyExists => CONFLICT,
        std::io::ErrorKind::NotFound => "找不到共享项目，请刷新列表",
        std::io::ErrorKind::PermissionDenied => DENIED,
        _ => IO,
    }
    .into()
}

#[derive(Default)]
pub struct Share {
    host: Option<Host>,
}

struct Receipt {
    device: u64,
    id: u64,
    request: Hash,
    response: Vec<u8>,
}

struct Host {
    root: Dir,
    budget: usize,
    trash: Dir,
    pending: Dir,
    _session: Object,
    checked: HashMap<Hash, Hash>,
    receipts: VecDeque<Receipt>,
}

impl Share {
    /// Explicit local authorization only. Do not bind this argument to any
    /// network field. The selected folder must already exist.
    pub fn authorize(root: impl AsRef<Path>) -> Result<Self> {
        let root = Dir::authorize(root.as_ref())?;
        let control = root.private(names::INTERNAL)?;
        let lock = "session";
        let session = if control.exists(lock)? {
            control.object(lock, Access::Write)?
        } else {
            control.object(lock, Access::Create)?
        };
        mousedraw_workset::try_lock_exclusive(&session.file).map_err(|_| BUSY)?;
        let trash = control.private("trash")?;
        let pending = control.private("pending")?;
        Ok(Self {
            host: Some(Host {
                root,
                trash,
                pending,
                budget: content::MAX_BUDGET,
                _session: session,
                checked: HashMap::new(),
                receipts: VecDeque::new(),
            }),
        })
    }
    /// Per-operation decode cap supplied by the owning background job.
    pub fn set_budget(&mut self, bytes: usize) {
        if let Some(host) = &mut self.host {
            let budget = bytes.min(content::MAX_BUDGET);
            if host.budget != budget {
                host.budget = budget;
                host.checked.clear();
            }
        }
    }
    pub fn enabled(&self) -> bool {
        self.host.is_some()
    }
    pub fn revoke(&mut self) {
        self.host = None;
    }
    /// Discard per-connection retry receipts. Resumable transfers on disk
    /// remain bound to the authenticated device.
    pub fn disconnect(&mut self, device: u64) {
        if let Some(host) = &mut self.host {
            host.receipts.retain(|r| r.device != device);
        }
    }
    pub fn handle(&mut self, device: u64, bytes: &[u8], ctx: &Context) -> Result<Vec<u8>> {
        if device == 0 {
            return Err(DENIED.into());
        }
        let request = Request::decode(bytes)?;
        let id = request.id;
        let Some(host) = &mut self.host else {
            return Response {
                id,
                result: Err(DISABLED.into()),
            }
            .encode();
        };
        ctx.checkpoint()?;
        let mutating = !matches!(
            request.action,
            Action::List { .. }
                | Action::Read { .. }
                | Action::Check { .. }
                | Action::TrashList { .. }
                | Action::ReadBatch { .. }
        );
        let key = hash(bytes);
        if let Some(cached) = host
            .receipts
            .iter()
            .find(|r| r.device == device && r.id == id)
        {
            if cached.request == key {
                return Ok(cached.response.clone());
            }
            return Response {
                id,
                result: Err("请求编号重复且内容不同".into()),
            }
            .encode();
        }
        let result = host.dispatch(device, request.action, ctx);
        let keep = mutating && result.is_ok();
        let response = Response { id, result }.encode()?;
        if keep {
            while host.receipts.len() >= 128
                || host
                    .receipts
                    .iter()
                    .map(|v| v.response.len())
                    .sum::<usize>()
                    + response.len()
                    > 2 * MAX_FRAME
            {
                if host.receipts.pop_front().is_none() {
                    break;
                }
            }
            host.receipts.push_back(Receipt {
                device,
                id,
                request: key,
                response: response.clone(),
            });
        }
        Ok(response)
    }
}

impl Host {
    fn dispatch(&mut self, device: u64, action: Action, ctx: &Context) -> Result<Reply> {
        match action {
            Action::List { folder, after } => self.list(&folder, after.as_deref(), ctx),
            Action::Read {
                path,
                version,
                offset,
            } => {
                let chunk = self.read(&path, version, offset, ctx)?;
                Ok(Reply::Chunk {
                    offset,
                    total: chunk.total,
                    data: chunk.data,
                    hash: chunk.hash,
                })
            }
            Action::Begin {
                folder,
                name,
                len,
                hash,
            } => self.begin(device, folder, name, len, hash, ctx),
            Action::Upload {
                transfer,
                offset,
                data,
                hash,
            } => self.upload(device, transfer, offset, &data, hash, ctx),
            Action::Commit { transfer } => self.commit(device, transfer, ctx).map(Reply::Entry),
            Action::Cancel { transfer } => {
                self.cancel(device, transfer)?;
                Ok(Reply::Cancelled)
            }
            Action::Folder { folder, name } => self.folder(&folder, &name).map(Reply::Entry),
            Action::Rename {
                path,
                version,
                name,
            } => self.rename(&path, version, &name, ctx).map(Reply::Entry),
            Action::Trash { path, version } => self.trash(&path, version, ctx).map(Reply::Trashed),
            Action::TrashList { after } => self.trash_list(after.as_deref(), ctx),
            Action::Restore { token } => self.restore(&token, ctx).map(Reply::Entry),
            Action::Check { path, version } => self.check(&path, version, ctx).map(Reply::Checked),
            Action::Batch { ops } => {
                let mut results = Vec::with_capacity(ops.len());
                for op in ops {
                    results.push(ctx.checkpoint().and_then(|_| match op {
                        Mutation::Folder { folder, name } => {
                            self.folder(&folder, &name).map(Change::Entry)
                        }
                        Mutation::Rename {
                            path,
                            version,
                            name,
                        } => self.rename(&path, version, &name, ctx).map(Change::Entry),
                        Mutation::Trash { path, version } => {
                            self.trash(&path, version, ctx).map(Change::Trashed)
                        }
                        Mutation::Restore { token } => self.restore(&token, ctx).map(Change::Entry),
                    }));
                }
                Ok(Reply::Batch(results))
            }
            Action::ReadBatch { pages } => {
                let results = pages
                    .iter()
                    .map(|p| self.read(&p.path, p.version, p.offset, ctx))
                    .collect();
                Ok(Reply::Chunks(results))
            }
        }
    }

    fn validated(
        &mut self,
        obj: &mut Object,
        path: &str,
        expected: Hash,
        ctx: &Context,
    ) -> Result<Hash> {
        if obj.folder || obj.version(path)? != expected {
            return Err(CONFLICT.into());
        }
        let (_, name) = names::split(path)?;
        names::extension(name)?;
        if let Some(&known) = self.checked.get(&expected) {
            return Ok(known);
        }
        content::inspect(obj, name, true, self.budget, ctx)?;
        let digest = content::checksum(obj, ctx)?;
        if obj.version(path)? != expected {
            return Err(CONFLICT.into());
        }
        if self.checked.len() >= 1024 {
            self.checked.clear();
        }
        self.checked.insert(expected, digest);
        Ok(digest)
    }
}

#[cfg(test)]
mod tests;
