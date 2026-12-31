use super::{packet::*, *};
use mousedraw_mds as mds;
use mousedraw_workset::{Priority, Ticket};

struct Offer {
    peer: Peer,
    nonce: u64,
    ticket: Ticket<Vec<u8>>,
}
struct Download {
    nonce: u64,
    task: Task,
    total: usize,
    started: Instant,
    raw: Vec<u8>,
    size: [u32; 2],
}
struct Upload {
    peer: Peer,
    nonce: u64,
    sent: usize,
    data: Vec<u8>,
}
#[derive(Default)]
pub(super) struct Aid {
    running: Option<Offer>,
    incoming: Option<Download>,
    sending: Option<Upload>,
    decoding: Option<(Task, Ticket<Document>)>,
    pub allowed: bool,
}
#[derive(Clone, Copy)]
pub(super) struct Input {
    pub revision: u64,
    pub nonce: u64,
    pub layer: u64,
    pub task: Task,
    pub limit: u64,
}
pub(super) struct Runtime<'a> {
    pub doc: &'a Document,
    pub stats: Stats,
    pub pool: &'a Scheduler,
    pub budget: usize,
}
impl Aid {
    pub fn polling(&self) -> bool {
        self.running.is_some() || self.sending.is_some() || self.decoding.is_some()
    }
    pub fn deadline(&self) -> Option<Instant> {
        self.incoming.as_ref().map(|d| d.started + Duration::from_secs(300))
    }
    pub fn progress(&self) -> Option<String> {
        if self.running.is_some() {
            return Some("正在处理已确认的图层".into());
        }
        if let Some(u) = &self.sending {
            return Some(format!("返回结果  {}%", u.sent * 100 / u.data.len().max(1)));
        }
        if self.decoding.is_some() {
            return Some("正在核对结果".into());
        }
        self.incoming.as_ref().map(|d| {
            if d.total == 0 {
                "等待电脑处理".into()
            } else {
                format!("接收结果  {}%", d.raw.len() * 100 / d.total)
            }
        })
    }
    pub fn request(
        &mut self,
        link: &mut Link,
        rt: Runtime<'_>,
        layer: u64,
        task: Task,
    ) -> Result<()> {
        if !self.allowed {
            return Err("电脑尚未允许辅助计算".into());
        }
        if self.progress().is_some() {
            return Err("请等待上一个辅助任务".into());
        }
        if rt.stats.pending != 0 {
            return Err("请先完成同步，再提交辅助计算".into());
        }
        if rt
            .doc
            .layer(layer)
            .is_none_or(|l| l.group || l.pixels.is_empty())
        {
            return Err("请选择有内容的像素图层".into());
        }
        let needed = task.working_bytes(rt.doc.dimensions())?;
        if needed > rt.budget {
            return Err("结果所需内存超出平板当前预算".into());
        }
        let nonce = serial()?;
        link.signal(Note::Compute {
            nonce,
            revision: rt.stats.revision,
            layer,
            task,
            limit: rt.budget as u64,
        })?;
        let size = rt
            .doc
            .dimensions()
            .map(|n| n * if task == Task::Double { 2 } else { 1 });
        self.incoming = Some(Download {
            nonce,
            task,
            size,
            raw: vec![],
            started: Instant::now(),
            total: 0,
        });
        Ok(())
    }
    pub fn accept(&mut self, link: &mut Link, rt: Runtime<'_>, input: Input) -> Result<()> {
        let Input {
            nonce,
            revision,
            task,
            layer,
            limit,
        } = input;
        let queue = || -> Result<Ticket<Vec<u8>>> {
            if !self.allowed
                || self.progress().is_some()
                || nonce == 0
                || revision != rt.stats.revision
            {
                return Err(PROTOCOL.into());
            }
            let cap = rt.budget.min(usize::try_from(limit).map_err(|_| PROTOCOL)?);
            let required = task.working_bytes(rt.doc.dimensions())?;
            if required > cap {
                return Err(PROTOCOL.into());
            }
            let doc = rt.doc.clone();
            rt.pool.submit(
                Priority::Background,
                required.saturating_mul(2),
                move |ctx| {
                    let fresh = mousedraw_assist::compute(&doc, layer, task, cap, ctx)?;
                    let bytes = mds::encode(&fresh, revision, ctx)?;
                    if bytes.len() > cap {
                        return Err("结果超出传输预算".into());
                    }
                    Ok(bytes)
                },
            )
        };
        if let Ok(ticket) = queue() {
            self.running = Some(Offer {
                peer: link.id,
                nonce,
                ticket,
            });
        } else {
            link.signal(Note::Reject(nonce))?;
        }
        Ok(())
    }
    pub fn failed(&mut self, nonce: u64) -> bool {
        if self.incoming.as_ref().is_some_and(|d| d.nonce == nonce) {
            self.incoming = None;
            return true;
        }
        false
    }
    pub fn cancel(&mut self, links: &mut BTreeMap<Peer, Link>) {
        if let Some(request) = self.incoming.take()
            && let Some(l) = links.values_mut().next()
        {
            let _ = l.signal(Note::Cancel(request.nonce));
        }
        for (id, nonce) in self
            .running
            .take()
            .map(|o| (o.peer, o.nonce))
            .into_iter()
            .chain(self.sending.take().map(|u| (u.peer, u.nonce)))
        {
            if let Some(l) = links.get_mut(&id) {
                let _ = l.signal(Note::Reject(nonce));
            }
        }
        self.decoding = None;
    }
    pub fn gone(&mut self, peer: Peer, nonce: Option<u64>) {
        if self
            .running
            .as_ref()
            .is_some_and(|o| o.peer == peer && nonce.is_none_or(|id| id == o.nonce))
        {
            self.running = None;
        }
        if self
            .sending
            .as_ref()
            .is_some_and(|u| u.peer == peer && nonce.is_none_or(|id| id == u.nonce))
        {
            self.sending = None;
        }
        if nonce.is_none() {
            self.incoming = None;
        }
    }
    pub fn receive(&mut self, data: &[u8], pool: &Scheduler, cap: usize) -> Result<()> {
        if data.len() <= 24 || data.len() > 24 + PIECE {
            return Err(PROTOCOL.into());
        }
        let read = |start| u64::from_le_bytes(data[start..start + 8].try_into().unwrap());
        let nonce = read(0);
        let Some(req) = self.incoming.as_mut().filter(|it| it.nonce == nonce) else {
            return Ok(());
        };
        let offset = usize::try_from(read(8)).map_err(|_| PROTOCOL)?;
        let total = usize::try_from(read(16)).map_err(|_| PROTOCOL)?;
        let part = &data[24..];
        if offset != req.raw.len()
            || total > cap
            || (req.total != 0 && req.total != total)
            || offset + part.len() > total
        {
            return Err(PROTOCOL.into());
        }
        req.total = total;
        req.raw.try_reserve(part.len()).map_err(|_| PROTOCOL)?;
        req.raw.extend_from_slice(part);
        if req.raw.len() == total {
            let req = self.incoming.take().unwrap();
            self.decoding = Some((
                req.task,
                pool.submit(
                    Priority::Background,
                    cap.saturating_add(total),
                    move |ctx| {
                        let doc = mds::decode_with_limit(&req.raw, cap, ctx)?;
                        if doc.layers.len() != 1
                            || doc.active_layer().group
                            || doc.dimensions() != req.size
                            || !doc.assets.is_empty()
                            || !doc.planes.is_empty()
                            || !doc.metadata.is_empty()
                            || doc.active_layer().mask.is_some()
                            || !doc.active_layer().metadata.is_empty()
                        {
                            return Err(PROTOCOL.into());
                        }
                        Ok(doc)
                    },
                )?,
            ));
        }
        Ok(())
    }
    pub fn poll(&mut self, links: &mut BTreeMap<Peer, Link>) -> Result<Option<(Task, Document)>> {
        if let Some((kind, ticket)) = &mut self.decoding
            && let Some(r) = ticket.try_take()
        {
            let t = *kind;
            self.decoding = None;
            return r.map(|d| Some((t, d)));
        }
        if self.deadline().is_some_and(|due| Instant::now() >= due)
        {
            self.cancel(links);
            return Err("辅助任务超时，已取消".into());
        }
        if let Some(job) = &mut self.running
            && let Some(result) = job.ticket.try_take()
        {
            let Offer { peer, nonce, .. } = self.running.take().unwrap();
            match result {
                Ok(data) => {
                    self.sending = Some(Upload {
                        peer,
                        nonce,
                        sent: 0,
                        data,
                    })
                }
                Err(e) => {
                    if let Some(l) = links.get_mut(&peer) {
                        l.signal(Note::Reject(nonce))?;
                    }
                    return Err(e);
                }
            }
        }
        if let Some(upload) = &mut self.sending
            && let Some(l) = links.get_mut(&upload.peer)
            && l.bytes == 0
        {
            let end = (upload.sent + PIECE).min(upload.data.len());
            let mut chunk = Vec::with_capacity(end - upload.sent + 25);
            for field in [upload.nonce, upload.sent as u64, upload.data.len() as u64] {
                chunk.extend_from_slice(&field.to_le_bytes());
            }
            chunk.extend_from_slice(&upload.data[upload.sent..end]);
            l.enqueue(IMAGE, chunk)?;
            upload.sent = end;
            if upload.sent == upload.data.len() {
                self.sending = None;
            }
        }
        Ok(None)
    }
}
