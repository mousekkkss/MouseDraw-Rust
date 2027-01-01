use super::*;
use crate::operation::{Commit, Proposal};
use crate::protocol::Body;
use delta::Delta;
use mousedraw_workset::Context;
use std::collections::VecDeque;

struct Queued {
    op: Arc<Proposal>,
    bytes: usize,
}

/// Confirmed base and independent optimistic view. The latter may represent
/// additional unacknowledged work or an explicitly retained conflict draft.
pub struct Replica {
    context:Context,
    device: Device,
    host: Device,
    project: u64,
    ticket: u64,
    waiting: bool,
    budget: usize,
    head: Checkpoint,
    base: Option<Arc<Document>>,
    visible: Option<Arc<Document>>,
    visible_hash: Option<Digest>,
    last: u64,
    acknowledged: u64,
    inflight: u64,
    retire: Option<u64>,
    retire_sent: bool,
    queue: VecDeque<Queued>,
    bytes: usize,
    deferred: Option<Arc<Document>>,
    conflict: Option<String>,
    // A failed delivery does not reject a local edit or supersede an
    // overlapping-content conflict. Keep its warning until verified.
    unavailable: Option<String>,
    request: Option<Body>,
    ack: bool,
    counters: Stats,
}

impl Replica {
    pub fn new(device: Device, budget: usize) -> Result<Self> {
        Self::with_context(device,budget,Context::standalone())
    }
    pub fn with_context(device:Device,budget:usize,context:Context)->Result<Self>{
        context.checkpoint()?;
        check_budget(budget)?;
        if device == 0 {
            return Err("客户端设备编号必须非零".into());
        }
        Ok(Self {
            context,
            device,
            host: 0,
            project: 0,
            ticket: 0,
            waiting: true,
            budget,
            head: Checkpoint {
                revision: 0,
                hash: [0; 32],
            },
            base: None,
            visible: None,
            visible_hash: None,
            last: 0,
            acknowledged: 0,
            inflight: 0,
            retire: None,
            retire_sent: false,
            queue: VecDeque::new(),
            bytes: 0,
            deferred: None,
            conflict: None,
            unavailable: None,
            request: None,
            ack: false,
            counters: Stats::default(),
        })
    }
    pub fn doc(&self) -> Option<&Document> {
        self.visible.as_deref()
    }
    pub fn shared_doc(&self) -> Option<Arc<Document>> {
        self.visible.clone()
    }
    pub fn confirmed(&self) -> Option<&Document> {
        self.base.as_deref()
    }
    pub fn revision(&self) -> Revision {
        self.head.revision
    }
    /// Last issued and last confirmed local sequence. This includes
    /// retired IDs, so observers must forget abandoned operations at
    /// accept_authority() time. No change to any serialized message.
    #[cfg(feature="diagnostics")]
    pub fn diagnostic_sequences(&self)->(u64,u64){
        (self.last,self.acknowledged)
    }
    pub fn generation(&self) -> u64 {
        self.counters.generation
    }
    pub fn project(&self) -> u64 {
        self.project
    }
    pub fn ready(&self) -> bool {
        self.base.is_some()
    }
    pub fn pending(&self) -> usize {
        self.queue.len() + usize::from(self.deferred.is_some()) + usize::from(self.retire.is_some())
    }
    pub fn stats(&self) -> Stats {
        Stats {
            revision: self.revision(),
            pending: self.pending(),
            queued_bytes: self.bytes,
            peers: usize::from(!self.waiting && self.ready()),
            ..self.counters
        }
    }
    /// Delivery failures can block a handoff, but cannot justify
    /// replacing a local branch or retrying a rejected proposal.
    pub fn has_local_conflict(&self) -> bool {
        self.conflict.is_some()
    }
    pub fn conflict(&self) -> Option<&str> {
        self.conflict.as_deref().or(self.unavailable.as_deref())
    }
    pub fn device(&self) -> Device {
        self.device
    }
    fn message(&self, body: Body) -> Message {
        Message {
            project: self.project,
            device: self.device,
            ticket: self.ticket,
            body,
        }
    }
    fn hello(&self) -> Message {
        self.message(Body::Hello(self.ready().then_some(self.head)))
    }
    /// On reconnect keep the confirmed baseline, queue and sequence IDs.
    pub fn connect(&mut self) -> Message {
        self.ticket = self.ticket.wrapping_add(1).max(1);
        self.waiting = true;
        self.request = None;
        self.ack = false;
        self.retire_sent = false;
        self.inflight = 0;
        self.hello()
    }
    fn display(&mut self, next: Arc<Document>, hash: Digest) {
        if self
            .visible
            .as_ref()
            .is_none_or(|v| self.visible_hash != Some(hash) || Focus::of(v) != Focus::of(&next))
        {
            self.counters.generation += 1;
        }
        self.visible = Some(next);
        self.visible_hash = Some(hash);
    }
    fn blocked(&mut self, why: String) {
        if self.conflict.is_none() {
            self.counters.conflicts += 1;
        }
        self.conflict = Some(why);
    }
    pub fn mark_local(&mut self, after: Document, stroke: Option<Replay>) -> Result<()> {
        let before = self.visible.clone().ok_or("请先接收工程基准")?;
        self.mark_shared(&before, Arc::new(after), stroke)
    }
    /// A before snapshot is recommended whenever display and collaboration
    /// run on different threads. Never diff an older UI result as though it
    /// were an edit of a newly arrived remote state.
    pub fn mark_from(
        &mut self,
        before: &Document,
        after: Document,
        stroke: Option<Replay>,
    ) -> Result<()> {
        self.mark(before, || Arc::new(before.clone()), Arc::new(after), stroke)
    }
    pub fn mark_shared(
        &mut self,
        before: &Arc<Document>,
        after: Arc<Document>,
        stroke: Option<Replay>,
    ) -> Result<()> {
        self.mark(before, || before.clone(), after, stroke)
    }
    /// Only for an undo/redo candidate which has not reached the editor.
    /// Keep any existing unsent suffix. A fresh refusal cannot append to
    /// that suffix, replace the visible document or consume a sequence ID.
    pub fn try_history_step(&mut self, before: &Arc<Document>, candidate: Document) -> Result<()> {
        self.context.checkpoint()?;
        if !self.ready() || !self.visible.as_ref().is_some_and(|v| Arc::ptr_eq(v, before)) {
            return Err(crate::authority::STALE_STEP.into());
        }
        if self.conflict.is_some() {
            return Err("请先处理协作冲突".into());
        }
        candidate.validate()?;
        self.local(before, &Arc::new(candidate), None)
    }
    fn mark(
        &mut self,
        before: &Document,
        anchor: impl FnOnce() -> Arc<Document>,
        after: Arc<Document>,
        stroke: Option<Replay>,
    ) -> Result<()> {
        if !self.ready() {
            return Err("请先接收工程基准".into());
        }
        before.validate()?;
        after.validate()?;
        let result = self.local(before, &after, stroke);
        if let Err(why) = &result {
            // Queue saturation retains two COW endpoints, not a pile of
            // images. The deferred suffix can be sent as one checked delta.
            self.deferred.get_or_insert_with(anchor);
            // A failed proposal may itself have run out of directory
            // memory. Retain the new endpoint without another allocation
            // or hash. Only a successful rebuild can establish its digest.
            self.visible = Some(after);
            self.visible_hash = None;
            self.counters.generation += 1;
            if self.queue.is_empty() || why != LARGE {
                self.blocked(why.clone());
            }
        }
        result
    }
    fn at_limit(&self) -> bool {
        self.queue.len() >= MAX_PENDING || self.bytes >= payload_budget(self.budget)
    }
    fn local(&mut self, before: &Document, after: &Arc<Document>, stroke: Option<Replay>) -> Result<()> {
        if self.deferred.is_some() || self.at_limit() {
            return Err(LARGE.into());
        }
        mousedraw_legacy::transfer::check(self.visible.as_deref(),after,self.budget,&self.context)?;
        let seq = self.last.checked_add(1).ok_or(INVALID)?;
        let focus = Focus::of(after);
        let Some(mut op) = Proposal::prepare(self.device, seq, before, after, stroke, self.budget)?
        else {
            let visible = self.visible.as_mut().ok_or(INVALID)?;
            if focus.apply_shared(visible)? {
                self.counters.generation += 1;
            }
            return Ok(());
        };
        let next = if Some(op.base) == self.visible_hash {
            after.clone()
        } else {
            let current = self.visible.as_ref().ok_or(INVALID)?;
            let mut updated = op.apply(current, false, self.budget)?;
            op = op.rebased(current, &updated, self.budget)?;
            focus.apply(&mut updated);
            Arc::new(updated)
        };
        let hash = op.target;
        self.enqueue(op)?;
        self.display(next, hash);
        Ok(())
    }
    fn enqueue(&mut self, op: Proposal) -> Result<()> {
        self.context.checkpoint()?;
        let bytes = size(&op)?;
        if self.queue.len() >= MAX_PENDING
            || self.bytes.saturating_add(bytes) > payload_budget(self.budget)
        {
            return Err(LARGE.into());
        }
        self.queue.try_reserve(1).map_err(|_| MEMORY)?;
        self.last = op.seq;
        self.bytes += bytes;
        self.queue.push_back(Queued {
            op: Arc::new(op),
            bytes,
        });
        Ok(())
    }
    fn confirm(&mut self, seq: u64) -> Result<()> {
        if seq > self.last {
            return Err("本机设备编号已被另一会话使用".into());
        }
        while self.queue.front().is_some_and(|q| q.op.seq <= seq) {
            self.bytes -= self.queue.pop_front().unwrap().bytes;
        }
        self.acknowledged = self.acknowledged.max(seq);
        if self.inflight <= self.acknowledged {
            self.inflight = 0;
        }
        if self.retire.is_some_and(|v| v <= self.acknowledged) {
            self.retire = None;
            self.retire_sent = false;
        }
        Ok(())
    }
    fn rebuild(&mut self) -> Result<()> {
        let mut current = self.base.clone().ok_or(INVALID)?;
        let focus = self
            .visible
            .as_deref()
            .map(Focus::of)
            .unwrap_or_else(|| Focus::of(&current));
        let mut hash = self.head.hash;
        if self.deferred.is_none() {
            // The common case is an exact echo of one or more local strokes.
            // If the remaining chain is still exact, the current pixels are
            // already correct and no extra replay or display update is needed.
            let mut cursor = hash;
            let chain = self.queue.iter().all(|q| {
                let ok = q.op.base == cursor;
                cursor = q.op.target;
                ok
            });
            if chain && self.visible.is_some() && self.visible_hash == Some(cursor) {
                return Ok(());
            }
        }
        for queued in &self.queue {
            current = Arc::new(queued.op.apply(&current, false, self.budget)?);
            hash = delta::digest(&current)?;
        }
        if let Some(anchor) = &self.deferred {
            let local = self.visible.as_ref().ok_or(INVALID)?;
            // A blocked local edit is deliberately retained for the user.
            // Its optimistic view has never been authorised for transmission.
            mousedraw_legacy::transfer::check(Some(&current),local,self.budget,&self.context)?;
            let seq = self.last.checked_add(1).ok_or(INVALID)?;
            if let Some(op) = Proposal::prepare(self.device, seq, anchor, local, None, self.budget)?
            {
                let next = op.apply(&current, false, self.budget)?;
                let op = op.rebased(&current, &next, self.budget)?;
                hash = op.target;
                self.enqueue(op)?;
                current = Arc::new(next);
            }
        }
        focus.apply_shared(&mut current)?;
        self.deferred = None;
        self.display(current, hash);
        Ok(())
    }

    pub fn retry(&mut self) -> Result<()> {
        self.counters.retries += 1;
        if let Err(why) = self.rebuild() {
            self.blocked(why.clone());
            return Err(why);
        }
        self.conflict = None;
        self.inflight = 0;
        self.ack = true;
        Ok(())
    }
    /// Explicit conflict resolution. The caller receives the exact local
    /// branch, suitable for a separate project tab, before adopting the
    /// authority. Retire the abandoned IDs so delayed offers stay harmless.
    pub fn accept_authority(&mut self) -> Result<Document> {
        let mut current = self.base.clone().ok_or(INVALID)?;
        let old = self.doc().ok_or(INVALID)?.try_history_copy().ok_or(MEMORY)?;
        Focus::of(&old).apply_shared(&mut current)?;
        if self.last > self.acknowledged {
            self.retire = Some(self.last);
            self.retire_sent = false;
        }
        self.queue.clear();
        self.bytes = 0;
        self.deferred = None;
        self.conflict = None;
        self.inflight = 0;
        self.ack = true;
        self.display(current, self.head.hash);
        Ok(old)
    }
    fn install(&mut self, at: Checkpoint, mut next: Arc<Document>, through: u64) -> Result<()> {
        if self.ready() && at.revision < self.head.revision {
            return Ok(());
        }
        mousedraw_legacy::transfer::check(self.base.as_deref(),&next,self.budget,&self.context)?;
        let first = !self.ready();
        let initial = first.then(|| next.clone());
        Focus(next.layers.first().ok_or(INVALID)?.id, false).apply_shared(&mut next)?;
        if first {
            self.last = through;
        }
        self.confirm(through)?;
        self.head = at;
        self.base = Some(next);
        self.unavailable = None;
        self.ack = true;
        self.retire_sent = false;
        if let Some(initial) = initial {
            self.conflict = None;
            self.display(initial, at.hash);
            return Ok(());
        }
        if self.queue.is_empty() && self.deferred.is_none() {
            self.conflict = None;
        }
        if self.conflict.is_none()
            && (self.deferred.is_none() || self.queue.is_empty())
            && let Err(why) = self.rebuild()
        {
            self.blocked(why);
        }
        Ok(())
    }
    fn request_summary(&mut self) {
        let summary = self
            .base
            .as_ref()
            .and_then(|base| delta::summary(base, payload_budget(self.budget)).ok());
        self.request = Some(match summary {
            Some(s) if size(&s).is_ok_and(|n| n <= payload_budget(self.budget)) => {
                self.head.hash = s.digest;
                Body::Audit(self.head, Arc::new(s))
            }
            _ => Body::Full,
        });
    }
    fn accept_updates(&mut self, changes: Vec<Arc<Commit>>) -> Result<()> {
        let mut at = self.head;
        let mut current = self.base.clone().ok_or(INVALID)?;
        let mut confirmed = self.acknowledged;
        for change in changes {
            if change.revision <= at.revision {
                self.counters.duplicates += 1;
                continue;
            }
            if at.revision.checked_add(1) != Some(change.revision) {
                self.counters.retries += 1;
                self.request = Some(Body::Seen(self.head, true));
                return Ok(());
            }
            let op = &change.proposal;
            if op.base != at.hash {
                self.request_summary();
                return Ok(());
            }
            let Ok(next) = op.apply(&current, true, self.budget) else {
                // An architecture-specific raster difference must not turn
                // into a new local edit. Request exact authoritative pixels.
                self.request_summary();
                return Ok(());
            };
            current = Arc::new(next);
            at = Checkpoint {
                revision: change.revision,
                hash: op.target,
            };
            if op.device == self.device {
                confirmed = confirmed.max(op.seq);
            }
        }
        if at == self.head {
            self.ack = true;
            return Ok(());
        }
        self.install(at, current, confirmed)
    }
    fn accept_repair(&mut self, at: Checkpoint, through: u64, patch: &Delta) -> Result<()> {
        if at.revision < self.head.revision || patch.base != self.head.hash {
            self.counters.duplicates += 1;
            self.request = Some(Body::Seen(self.head, true));
            return Ok(());
        }
        let base = self.base.as_ref().ok_or(INVALID)?;
        let Ok(next) = delta::strict(base, patch, payload_budget(self.budget)) else {
            self.request = Some(Body::Full);
            return Ok(());
        };
        if delta::digest(canonical_view(&next)?.as_ref())? != at.hash {
            return Err(INVALID.into());
        }
        self.counters.repairs += 1;
        self.install(at, Arc::new(next), through)
    }
    pub fn receive(&mut self, msg: Message) -> Result<()> {
        msg.validate()?;
        if msg.ticket != self.ticket {
            self.counters.duplicates += 1;
            return Ok(());
        }
        if msg.device == self.device
            || msg.project == 0
            || (self.host != 0 && msg.device != self.host)
            || (self.project != 0 && msg.project != self.project)
        {
            return Err("主机或工程会话发生变化，已保留本机工程".into());
        }
        if !self.ready() && !matches!(msg.body, Body::Snapshot(..) | Body::Unavailable(_)) {
            self.waiting = true;
            return Ok(());
        }
        match msg.body {
            Body::Snapshot(at, through, bytes) => {
                if self.ready() && at.revision < self.head.revision {
                    self.counters.duplicates += 1;
                    self.ack = true;
                    return Ok(());
                }
                let next =
                    mousedraw_mds::decode_with_limit(&bytes, self.budget, &self.context)?;
                if delta::digest(canonical_view(&next)?.as_ref())? != at.hash {
                    return Err("初始工程摘要校验失败".into());
                }
                self.install(at, Arc::new(next), through)?;
                self.project = msg.project;
                self.host = msg.device;
            }
            Body::Updates(items) => self.accept_updates(items)?,
            Body::NeedSummary(at) => {
                if at.revision >= self.head.revision {
                    self.request_summary();
                } else {
                    self.ack = true;
                }
            }
            Body::Repair(at, through, patch) => self.accept_repair(at, through, &patch)?,
            Body::Receipt(at, through) => {
                if at == self.head {
                    // Every accepted edit advances the revision. A receipt
                    // without new pixels may retire abandoned IDs, never
                    // consume a queued edit whose commit we haven't seen.
                    if self.queue.front().is_some_and(|q| q.op.seq <= through) {
                        return Err(INVALID.into());
                    }
                    self.confirm(through)?;
                    // Only acknowledge the exact opening checkpoint. A
                    // repeated receipt must not cause an ACK loop. This
                    // control response also runs on a paused manual link.
                    self.ack |= self.waiting || self.unavailable.is_some();
                    self.unavailable = None;
                    if self.queue.is_empty() && self.deferred.is_none() {
                        self.conflict = None;
                        self.rebuild()?;
                    }
                } else if at.revision == self.head.revision {
                    self.request_summary();
                } else if at.revision > self.head.revision {
                    self.request = Some(Body::Seen(self.head, true));
                }
            }
            Body::Rejected(seq, why) => {
                if seq > self.acknowledged
                    && self.retire.is_none_or(|to| seq > to)
                    && self.queue.iter().any(|q| q.op.seq == seq)
                {
                    self.blocked(why);
                    self.inflight = 0;
                    self.request = Some(Body::Seen(self.head, true));
                }
            }
            Body::Unavailable(why) => {
                self.unavailable = Some(why.clone());
                self.waiting = true;
                return Err(why);
            }
            _ => return Err(INVALID.into()),
        }
        self.waiting = false;
        Ok(())
    }
    fn offer(&mut self) -> Option<Body> {
        if self.queue.is_empty() || self.conflict.is_some() || self.retire.is_some() {
            return None;
        }
        let group: Vec<_> = self
            .queue
            .iter()
            .take(MAX_BATCH)
            .map(|q| q.op.clone())
            .collect();
        self.inflight = group.last()?.seq;
        self.ack = false;
        Some(Body::Offer(self.head, group))
    }
    fn outgoing(&mut self, control_only: bool) -> Vec<Message> {
        if self.waiting || !self.ready() {
            return Vec::new();
        }
        let body = if let Some(request) = self.request.take() {
            request
        } else if let Some(to) = self.retire
            && !self.retire_sent
        {
            self.retire_sent = true;
            Body::Retire(self.head, to)
        } else if !control_only
            && self.inflight == 0
            && let Some(offer) = self.offer()
        {
            offer
        } else if self.ack {
            Body::Seen(self.head, false)
        } else {
            return Vec::new();
        };
        self.ack = false;
        vec![self.message(body)]
    }
    pub fn drain(&mut self) -> Vec<Message> {
        self.outgoing(false)
    }
    pub fn drain_control(&mut self) -> Vec<Message> {
        self.outgoing(true)
    }
    /// Call on transport timeout and periodically while idle. An empty
    /// queue sends a verified checkpoint instead of a duplicate snapshot.
    pub fn resend(&mut self) -> Message {
        if self.inflight != 0 || self.retire_sent || (self.waiting && self.ticket != 0) {
            self.counters.retries += 1;
        }
        if self.ticket == 0 {
            return self.connect();
        }
        if self.waiting || !self.ready() {
            return self.hello();
        }
        if self.base.as_ref().and_then(|d| delta::digest(d).ok()) != Some(self.head.hash) {
            self.request_summary();
        }
        let body = if let Some(req) = self.request.take() {
            req
        } else if let Some(to) = self.retire {
            self.retire_sent = true;
            Body::Retire(self.head, to)
        } else if let Some(batch) = self.offer() {
            batch
        } else {
            Body::Seen(self.head, true)
        };
        self.ack = false;
        self.message(body)
    }
}
