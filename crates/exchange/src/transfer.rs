//! The exact durable prefix on disk is the upload cursor. Each new chunk
//! extends that prefix only after a size, owner, offset and hash check.
use crate::{
    CHUNK, CONFLICT, DENIED, Entry, Hash, Host, INVALID, Reply, Result, browse::fresh, content,
    disk::Access, hash, io, names,
};
use mousedraw_workset::Context;
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom, Write};

#[derive(Serialize, Deserialize, PartialEq)]
struct Spec {
    device: u64,
    folder: String,
    name: String,
    len: u64,
    hash: Hash,
}

impl Spec {
    fn pack(&self) -> Result<Vec<u8>> {
        names::join(&self.folder, &self.name)?;
        content::size(&self.name, self.len)?;
        if self.device == 0 {
            return Err(DENIED.into());
        }
        postcard::to_allocvec(self).map_err(|_| INVALID.into())
    }
    fn id(bytes: &[u8]) -> u64 {
        u64::from_le_bytes(hash(bytes)[..8].try_into().unwrap()).max(1)
    }
}

fn meta(id: u64) -> String {
    format!("{id:016x}.meta")
}
fn data(id: u64) -> String {
    format!("{id:016x}.part")
}

impl Host {
    fn spec(&self, id: u64) -> Result<Spec> {
        let bytes = self.pending.get_state(&meta(id))?;
        let (spec, rest) = postcard::take_from_bytes::<Spec>(&bytes).map_err(|_| INVALID)?;
        if !rest.is_empty() || spec.pack()? != bytes || Spec::id(&bytes) != id {
            return Err(INVALID.into());
        }
        Ok(spec)
    }

    fn owned(&self, device: u64, id: u64) -> Result<Spec> {
        let spec = self.spec(id)?;
        if device != spec.device {
            return Err(DENIED.into());
        }
        Ok(spec)
    }

    fn admission(&self, device: u64, len: u64, ctx: &Context) -> Result<()> {
        let mut total = 0;
        let mut owned = 0;
        let mut reserved = len;
        for item in self.pending.list()? {
            let name = item.map_err(io)?.file_name();
            let Some(s) = name.to_str().and_then(|v| v.strip_suffix(".meta")) else {
                continue;
            };
            let id = u64::from_str_radix(s, 16).map_err(|_| INVALID)?;
            let spec = self.spec(id)?;
            total += 1;
            owned += usize::from(device == spec.device);
            let part = data(id);
            let have = if self.pending.exists(&part)? {
                self.pending.object(&part, Access::Read)?.len()?
            } else {
                0
            };
            reserved = reserved.saturating_add(spec.len.saturating_sub(have));
            if total >= 64 || owned >= 16 || reserved > 8u64 << 30 {
                return Err("未完成传输过多，请继续或取消已有任务".into());
            }
            if total % 16 == 0 {
                ctx.checkpoint()?;
            }
        }
        self.pending.free_space(reserved)
    }

    pub(super) fn begin(
        &self,
        device: u64,
        folder: String,
        name: String,
        len: u64,
        hash: Hash,
        ctx: &Context,
    ) -> Result<Reply> {
        let spec = Spec {
            device,
            folder,
            name,
            len,
            hash,
        };
        let descriptor = spec.pack()?;
        let transfer = Spec::id(&descriptor);
        let destination = self.root.locate(&spec.folder)?;
        if destination.exists(&spec.name)? {
            return Err(CONFLICT.into());
        }
        let record = meta(transfer);
        let part = data(transfer);
        if self.pending.exists(&record)? {
            if self.owned(device, transfer)? != spec {
                return Err(CONFLICT.into());
            }
        } else {
            if self.pending.exists(&part)? {
                return Err(CONFLICT.into());
            }
            self.admission(device, len, ctx)?;
            ctx.checkpoint()?;
            self.pending.put_state(&record, &descriptor)?;
        }
        if !self.pending.exists(&part)? {
            self.pending.put_state(&part, &[])?;
        }
        let current = self.pending.object(&part, Access::Read)?;
        let offset = current.len()?;
        if current.folder || offset > len {
            return Err(CONFLICT.into());
        }
        Ok(Reply::Progress { transfer, offset })
    }

    pub(super) fn upload(
        &self,
        device: u64,
        transfer: u64,
        offset: u64,
        bytes: &[u8],
        digest: Hash,
        ctx: &Context,
    ) -> Result<Reply> {
        let spec = self.owned(device, transfer)?;
        let end = offset.checked_add(bytes.len() as u64).ok_or(INVALID)?;
        if bytes.is_empty() || bytes.len() > CHUNK || end > spec.len || hash(bytes) != digest {
            return Err(INVALID.into());
        }
        let mut obj = self.pending.object(&data(transfer), Access::Write)?;
        mousedraw_workset::try_lock_exclusive(&obj.file).map_err(|_| CONFLICT)?;
        let have = obj.len()?;
        if have > spec.len || offset > have {
            return Err(CONFLICT.into());
        }
        obj.file.seek(SeekFrom::Start(offset)).map_err(io)?;
        if offset < have {
            // A lost acknowledgment can cause exact retransmission. Never
            // permit an overlapping write to change a verified prefix.
            if end > have {
                return Err(CONFLICT.into());
            }
            let mut previous = vec![0; bytes.len()];
            obj.file.read_exact(&mut previous).map_err(io)?;
            if previous != bytes {
                return Err(CONFLICT.into());
            }
            return Ok(Reply::Progress {
                transfer,
                offset: have,
            });
        }
        self.pending.free_space(bytes.len() as u64)?;
        ctx.checkpoint()?;
        if let Err(e) = obj.file.write_all(bytes).and_then(|_| obj.file.sync_data()) {
            let _ = obj.file.set_len(have);
            return Err(io(e));
        }
        Ok(Reply::Progress {
            transfer,
            offset: end,
        })
    }

    pub(super) fn commit(&mut self, device: u64, id: u64, ctx: &Context) -> Result<Entry> {
        let spec = self.owned(device, id)?;
        let destination = self.root.locate(&spec.folder)?;
        if destination.exists(&spec.name)? {
            return Err(CONFLICT.into());
        }
        let mut obj = self.pending.object(&data(id), Access::Move)?;
        if obj.folder || obj.len()? != spec.len {
            return Err("传输尚未完成".into());
        }
        let before = obj.signature()?;
        if content::checksum(&mut obj, ctx)? != spec.hash {
            return Err("完整文件摘要不一致".into());
        }
        content::inspect(&mut obj, &spec.name, true, self.budget, ctx)?;
        ctx.checkpoint()?;
        if obj.signature()? != before {
            return Err(CONFLICT.into());
        }
        destination.move_here(&obj, &spec.name)?;
        drop(obj);
        let _ = self.pending.remove_state(&meta(id));
        fresh(&destination, &spec.folder, &spec.name)
    }

    pub(super) fn cancel(&self, device: u64, id: u64) -> Result<()> {
        self.owned(device, id)?;
        if self.pending.exists(&data(id))? {
            self.pending.remove_state(&data(id))?;
        }
        self.pending.remove_state(&meta(id))
    }
}
