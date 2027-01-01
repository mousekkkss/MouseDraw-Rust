use super::*;
use crate::operation::{Commit, Proposal};
use crate::protocol::Body;
use delta::Summary;
use mousedraw_workset::Context;
use std::collections::{BTreeMap, VecDeque};

const PEERS: usize = 128;
pub(super) const STALE_STEP: &str = "协作画面已更新，请重新选择撤销或重做";
#[cfg(test)]
mod bootstrap;
#[cfg(test)]
mod history_step;
struct Journal {
    item: Arc<Commit>,
    len: usize,
}

#[derive(Default)]
struct Peer {
    online: bool,
    ticket: u64,
    through: u64,
    seen: Option<Checkpoint>,
    dirty: bool,
    force: bool,
    summary: Option<Arc<Summary>>,
    notice: Option<Body>,
    conflict: Option<String>,
    unavailable: Option<String>,
}
impl Peer {
    fn update(&mut self, at: Checkpoint) {
        if self.seen.is_none_or(|v| v.revision <= at.revision) {
            self.seen = Some(at);
        }
    }
}

/// One authority for the lifetime of one project session. The project ID is
/// an epoch, not a file name. Generate a new ID if this state is discarded.
pub struct Authority {
    context:Context,
    project: u64,
    host: Device,
    budget: usize,
    doc: Arc<Document>,
    head: Checkpoint,
    host_seq: u64,
    peers: BTreeMap<Device, Peer>,
    journal: VecDeque<Journal>,
    journal_bytes: usize,
    snapshot: Option<Arc<[u8]>>,
    conflict: Option<(Arc<Document>, String)>,
    counters: Stats,
}

impl Authority {
    pub fn new(project: u64, host: Device, doc: Document, budget: usize) -> Result<Self> {
        Self::with_context(project,host,doc,budget,Context::standalone())
    }
    pub fn with_context(project:u64,host:Device,doc:Document,budget:usize,context:Context)->Result<Self>{
        Self::with_shared_context(project, host, Arc::new(doc), budget, context)
    }
    pub fn with_shared_context(project:u64,host:Device,doc:Arc<Document>,budget:usize,context:Context)->Result<Self>{
        context.checkpoint()?;
        if project == 0 || host == 0 {
            return Err("工程会话和主机设备编号必须非零".into());
        }
        check_budget(budget)?;
        doc.validate()?;
        mousedraw_legacy::transfer::check(None,&doc,budget,&context)?;
        let head = Checkpoint {
            revision: 0,
            hash: delta::digest(canonical_view(&doc)?.as_ref())?,
        };
        context.checkpoint()?;
        Ok(Self {
            context,
            project,
            host,
            budget,
            doc,
            head,
            host_seq: 0,
            peers: Default::default(),
            journal: Default::default(),
            journal_bytes: 0,
            snapshot: None,
            conflict: None,
            counters: Stats::default(),
        })
    }
    pub fn doc(&self) -> &Document {
        &self.doc
    }
    pub fn shared_doc(&self) -> Arc<Document> {
        self.doc.clone()
    }
    pub fn revision(&self) -> Revision {
        self.head.revision
    }
    pub fn generation(&self) -> u64 {
        self.counters.generation
    }
    pub fn project(&self) -> u64 {
        self.project
    }
    pub fn pending(&self) -> usize {
        self.peers
            .values()
            .filter(|p| p.online && (p.seen != Some(self.head) || p.force || p.notice.is_some()))
            .count()
            + usize::from(self.conflict.is_some())
    }
    pub fn stats(&self) -> Stats {
        Stats {
            revision: self.revision(),
            pending: self.pending(),
            queued_bytes: self.journal_bytes,
            peers: self.peers.values().filter(|p| p.online).count(),
            ..self.counters
        }
    }
    pub fn acknowledged(&self, peer: Device) -> Option<Revision> {
        self.peers.get(&peer)?.seen.map(|v| v.revision)
    }
    /// Observe only peer checkpoints matching the current version or a
    /// retained commit. A same-number hash mismatch is a repair request,
    /// not proof that authoritative pixels have been accepted.
    pub fn verified_acknowledgement(&self,device:Device)->Option<Revision>{
        let peer=self.peers.get(&device)?;
        if !peer.online{return None;}
        let at=peer.seen?;
        (at==self.head||self.journal.iter().rev().any(|j|
            j.item.revision==at.revision&&j.item.proposal.target==at.hash)).then_some(at.revision)
    }
    pub fn conflict(&self) -> Option<&str> {
        self.conflict
            .as_ref()
            .map(|(_, why)| why.as_str())
            .or_else(|| {
                self.peers
                    .values()
                    .filter(|p| p.online)
                    .find_map(|p| p.conflict.as_deref().or(p.unavailable.as_deref()))
            })
    }
    /// Local stale edits are retained apart from the authoritative state.
    /// A rejected *remote* document remains at that replica.
    pub fn take_conflict(&mut self) -> Option<Document> {
        self.try_take_conflict().ok().flatten()
    }
    /// Do not retire the conflict until an independent editable copy exists.
    pub fn try_take_conflict(&mut self) -> Result<Option<Document>> {
        let Some((doc, why)) = self.conflict.take() else { return Ok(None); };
        match Arc::try_unwrap(doc) {
            Ok(doc) => Ok(Some(doc)),
            Err(shared) => match shared.try_history_copy() {
                Some(copy) => Ok(Some(copy)),
                None => {
                    self.conflict = Some((shared, why));
                    Err(MEMORY.into())
                }
            },
        }
    }
    pub fn disconnect(&mut self, device: Device) {
        if let Some(peer) = self.peers.get_mut(&device) {
            peer.online = false;
            peer.summary = None;
            peer.notice = None;
            peer.dirty = false;
            peer.force = false;
        }
        if !self.peers.values().any(|p| p.online) {
            self.snapshot = None;
        }
    }
    pub fn repair(&mut self, device: Device) -> Result<()> {
        let peer = self
            .peers
            .get_mut(&device)
            .filter(|p| p.online)
            .ok_or("设备未连接")?;
        peer.force = true;
        peer.dirty = true;
        peer.summary = None;
        Ok(())
    }
    pub fn mark_local(&mut self, doc: Document, stroke: Option<Replay>) -> Result<()> {
        self.mark_from(&self.doc.clone(), doc, stroke)
    }
    pub fn mark_from(
        &mut self,
        before: &Document,
        after: Document,
        stroke: Option<Replay>,
    ) -> Result<()> {
        self.mark_shared(before, Arc::new(after), stroke)
    }
    pub fn mark_shared(
        &mut self,
        before: &Document,
        after: Arc<Document>,
        stroke: Option<Replay>,
    ) -> Result<()> {
        let result = self.local(before, &after, stroke);
        if let Err(why) = &result {
            self.counters.conflicts += 1;
            self.conflict = Some((after, why.clone()));
        }
        result
    }
    /// Commit an unpublished undo/redo candidate calculated from shared_doc().
    /// Unlike a local brush edit, a refused step has no user branch to save.
    pub fn try_history_step(&mut self, before: &Arc<Document>, candidate: Document) -> Result<()> {
        if !Arc::ptr_eq(before, &self.doc) {
            return Err(STALE_STEP.into());
        }
        self.local(before, &Arc::new(candidate), None)
    }
    fn local(&mut self, before: &Document, after: &Arc<Document>, stroke: Option<Replay>) -> Result<()> {
        self.context.checkpoint()?;
        if self.conflict.is_some() {
            return Err("请先取出未合并的本机修改".into());
        }
        let seq = self.host_seq.checked_add(1).ok_or(INVALID)?;
        let focus = Focus::of(after);
        let Some(op) = Proposal::prepare(self.host, seq, before, after, stroke, self.budget)?
        else {
            if focus.apply_shared(&mut self.doc)? {
                self.counters.generation += 1;
            }
            return Ok(());
        };
        if op.base == self.head.hash {
            // prepare() just proved both endpoints. Preserve the local
            // focus and the directory that the editor already published.
            mousedraw_legacy::transfer::check(Some(&self.doc),after,self.budget,&self.context)?;
            self.commit_checked(op, after.clone())?;
        } else {
            let next = op.apply(&self.doc, false, self.budget)?;
            self.commit(&op, next, focus)?;
        }
        self.host_seq = seq;
        Ok(())
    }
    fn commit(&mut self, op: &Proposal, mut next: Document, focus: Focus) -> Result<()> {
        mousedraw_legacy::transfer::check(Some(&self.doc),&next,self.budget,&self.context)?;
        let updated = op.rebased(&self.doc, &next, self.budget)?;
        focus.apply(&mut next);
        self.commit_checked(updated, Arc::new(next))
    }
    fn commit_checked(&mut self, updated: Proposal, next: Arc<Document>) -> Result<()> {
        let revision = self.head.revision.checked_add(1).ok_or(INVALID)?;
        let head = Checkpoint {
            revision,
            hash: updated.target,
        };
        let item = Arc::new(Commit {
            revision,
            proposal: Arc::new(updated),
        });
        let len = size(&item)?;
        if len > payload_budget(self.budget) {
            return Err(LARGE.into());
        }
        self.context.checkpoint()?;
        self.journal.try_reserve(1).map_err(|_| MEMORY)?;
        if head.hash != self.head.hash || Focus::of(&next) != Focus::of(&self.doc) {
            self.counters.generation += 1;
        }
        self.doc = next;
        self.head = head;
        self.snapshot = None;
        self.journal.push_back(Journal { item, len });
        self.journal_bytes += len;
        while self.journal.len() > 1
            && (self.journal_bytes > self.budget / 2 || self.journal.len() > MAX_PENDING)
        {
            if let Some(old) = self.journal.pop_front() {
                self.journal_bytes -= old.len;
            }
        }
        for peer in self.peers.values_mut().filter(|p| p.online) {
            peer.dirty = true;
        }
        Ok(())
    }
    /// 'device' must come from the transport's already bound connection.
    /// Never let a second connection impersonate a live peer.
    pub fn receive(&mut self, device: Device, msg: Message) -> Result<()> {
        msg.validate()?;
        if device == self.host
            || device != msg.device
            || (msg.project != self.project && !(msg.project == 0 && msg.is_handshake()))
        {
            return Err("协作设备或工程会话不匹配".into());
        }
        if !self.peers.contains_key(&device) && (!msg.is_handshake() || self.peers.len() >= PEERS) {
            return Err("请先建立设备会话，或检查参与设备数量".into());
        }
        let mut peer = self.peers.remove(&device).unwrap_or_default();
        let result = self.incoming(&mut peer, msg);
        self.peers.insert(device, peer);
        result
    }
    fn incoming(&mut self, p: &mut Peer, msg: Message) -> Result<()> {
        if !msg.is_handshake() && (!p.online || p.ticket != msg.ticket) {
            return Err("协作连接已过期".into());
        }
        match msg.body {
            Body::Hello(known) => {
                if known.is_some_and(|v| v.revision > self.head.revision) {
                    return Err("主机修订落后，请检查工程会话".into());
                }
                if p.online && msg.ticket < p.ticket {
                    self.counters.duplicates += 1;
                    return Ok(());
                }
                if p.ticket != 0 {
                    self.counters.retries += 1;
                }
                p.online = true;
                p.seen = known;
                p.ticket = msg.ticket;
                p.force = known.is_none();
                p.dirty = true;
                p.summary = None;
                p.notice = None;
            }
            Body::Seen(at, check) => {
                if at.revision > self.revision() {
                    return Err(INVALID.into());
                }
                p.update(at);
                // A new hello or an old revision alone cannot demonstrate
                // successful recovery. An exact acknowledgement clears the
                // failed delivery only, never a rejected local proposal.
                if at == self.head {
                    p.unavailable = None;
                }
                p.dirty = check || p.force || p.seen != Some(self.head);
            }
            Body::Audit(at, summary) => {
                if at.revision > self.revision() {
                    return Err(INVALID.into());
                }
                p.update(at);
                if p.seen == Some(at) {
                    p.summary = Some(summary);
                }
                p.dirty = true;
            }
            Body::Full => {
                p.force = true;
                p.dirty = true;
            }
            Body::Retire(at, to) => {
                if at.revision > self.revision()
                    || to > p.through.saturating_add(MAX_PENDING as u64)
                {
                    return Err(INVALID.into());
                }
                p.update(at);
                p.through = p.through.max(to);
                // A retirement can take the place of Seen when accepting
                // the host while disconnected. Require that same proof.
                if at == self.head { p.unavailable = None; }
                p.conflict = None;
                p.notice = None;
                p.dirty = true;
            }
            Body::Offer(at, ops) => {
                if at.revision > self.revision() {
                    return Err(INVALID.into());
                }
                p.update(at);
                p.dirty = true;
                for op in ops {
                    if op.seq <= p.through {
                        self.counters.duplicates += 1;
                        continue;
                    }
                    if p.through.checked_add(1) != Some(op.seq) {
                        // No unbounded reorder buffer. The sender keeps every
                        // unacknowledged operation and resends the missing head.
                        self.counters.retries += 1;
                        break;
                    }
                    let applied = op
                        .apply(&self.doc, false, self.budget)
                        .and_then(|next| self.commit(&op, next, Focus::of(&self.doc)));
                    if let Err(reason) = applied {
                        self.counters.conflicts += 1;
                        let why = reason.chars().take(512).collect::<String>();
                        p.conflict = Some(why.clone());
                        p.notice = Some(Body::Rejected(op.seq, why));
                        break;
                    }
                    p.through = op.seq;
                    p.conflict = None;
                    p.notice = None;
                }
            }
            _ => return Err(INVALID.into()),
        }
        Ok(())
    }
    fn bootstrap(&mut self, p: &Peer) -> Result<Body> {
        if self.snapshot.is_none() {
            self.context.checkpoint()?;
            // Keep the full logical attachment charge. Only a shared COW
            // page can justify retrying the original conservative guard.
            let assets = self.doc.assets.values().fold(0usize, |n, a| n.saturating_add(a.len()));
            let room = self.budget.checked_sub(assets).ok_or(LARGE)?;
            let mut limit = payload_budget(self.budget);
            if self.doc.stored_tiles().saturating_mul(mousedraw_canvas::tiles::BYTES) > room {
                if mousedraw_mds::tile_charge(&self.doc, room, &self.context)? > room {
                    return Err(LARGE.into());
                }
                // The newly admitted case must also fit the encoder and
                // a Vec-to-Arc handoff, independently of its source pages.
                let scratch = mousedraw_mds::snapshot_reservation(&self.doc);
                limit = limit.min(self.budget.saturating_sub(scratch) / 2);
            }
            let data = mousedraw_mds::encode_for_transfer(
                &self.doc, self.revision(), limit, self.budget, &self.context,
            )?.ok_or(LARGE)?;
            self.context.checkpoint()?;
            self.snapshot = Some(data.into());
        }
        Ok(Body::Snapshot(
            self.head,
            p.through,
            self.snapshot.as_ref().unwrap().clone(),
        ))
    }
    fn next(&mut self, p: &mut Peer) -> Result<Body> {
        if p.force || p.seen.is_none() {
            p.force = false;
            p.summary = None;
            return self.bootstrap(p);
        }
        let seen = p.seen.unwrap();
        if seen == self.head {
            p.summary = None;
            return Ok(Body::Receipt(self.head, p.through));
        }
        if let Some(summary) = p.summary.take()
            && summary.digest == seen.hash
        {
            self.counters.repairs += 1;
            return match delta::repair(canonical_view(&self.doc)?.as_ref(), &summary, payload_budget(self.budget))
            {
                Ok(patch) if size(&patch)? <= payload_budget(self.budget) => {
                    Ok(Body::Repair(self.head, p.through, Arc::new(patch)))
                }
                _ => self.bootstrap(p),
            };
        }
        let mut entries = Vec::new();
        let mut room = payload_budget(self.budget);
        let mut prev = seen;
        for j in self
            .journal
            .iter()
            .filter(|j| j.item.revision > seen.revision)
        {
            if entries.len() == MAX_BATCH
                || j.len > room
                || prev.revision.checked_add(1) != Some(j.item.revision)
                || j.item.proposal.base != prev.hash
            {
                break;
            }
            entries.push(j.item.clone());
            room -= j.len;
            prev = Checkpoint {
                revision: j.item.revision,
                hash: j.item.proposal.target,
            };
        }
        if entries.is_empty() {
            Ok(Body::NeedSummary(self.head))
        } else {
            Ok(Body::Updates(entries))
        }
    }
    fn outbound(&mut self, device: Device, control_only: bool) -> Vec<Message> {
        let Some(mut peer) = self.peers.remove(&device) else {
            return Vec::new();
        };
        let mut replies = Vec::new();
        let (host, project, ticket) = (self.host, self.project, peer.ticket);
        let mut send = |body| {
            replies.push(Message {
                device: host,
                project,
                ticket,
                body,
            })
        };
        if peer.online {
            if let Some(notice) = peer.notice.take() {
                send(notice);
            }
            if peer.dirty && (!control_only || (!peer.force && peer.seen == Some(self.head))) {
                peer.dirty = false;
                match self.next(&mut peer) {
                    Ok(body) => send(body),
                    Err(why) => {
                        peer.unavailable = Some(why.clone());
                        send(Body::Unavailable(why.chars().take(512).collect()));
                    }
                }
            }
        }
        self.peers.insert(device, peer);
        replies
    }
    pub fn drain(&mut self, device: Device) -> Vec<Message> {
        self.outbound(device, false)
    }
    pub fn drain_control(&mut self, device: Device) -> Vec<Message> {
        self.outbound(device, true)
    }
}

#[cfg(test)]
#[test]
fn verified_ack_excludes_unknown_digests_and_old_disconnected_peers(){
    let image=Document::new(32,32,mousedraw_canvas::Depth::Sixteen).unwrap();
    let mut host=Authority::new(88,1,image,DEFAULT_BUDGET).unwrap();
    let mut client=Replica::new(5,DEFAULT_BUDGET).unwrap();
    host.receive(5,client.connect()).unwrap();
    for m in host.drain(5){client.receive(m).unwrap();}
    let seen=client.drain().pop().unwrap();
    let mut damaged=seen.clone();
    let Body::Seen(at,_)=&mut damaged.body else{unreachable!()};
    at.hash[0]^=1;
    host.receive(5,damaged).unwrap();
    assert_eq!(host.acknowledged(5),Some(0));
    assert_eq!(host.verified_acknowledgement(5),None);
    host.receive(5,seen).unwrap();
    assert_eq!(host.verified_acknowledgement(5),Some(0));
    host.disconnect(5);
    assert_eq!(host.verified_acknowledgement(5),None);
}

#[cfg(test)]
mod receipt;
