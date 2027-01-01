use super::*;

// A short link interruption with an established peer should not make the
// next stroke wait a full second. One early attempt per revision, with a
// cooldown on a flapping idle link. Failed handshakes and rejected packets
// always keep the original exponential backoff.
fn transient_delay(last: Option<(u64, Instant)>, revision: u64, device: u64,
                   now: Instant) -> Option<Duration> {
    if last.is_some_and(|(prior, at)| prior == revision && now.saturating_duration_since(at) < Duration::from_secs(8)) {
        return None;
    }
    Some(Duration::from_millis(160 + device % 64))
}

#[test]
fn transient_reconnect_is_bounded_and_jittered_without_idle_polling() {
    let now = Instant::now();
    let last = Some((17, now));
    assert!(transient_delay(last, 17, 9, now + Duration::from_secs(7)).is_none());
    assert!(transient_delay(last, 17, 9, now + Duration::from_secs(8)).is_some());
    for id in [1, 88, u64::MAX] {
        let ms = transient_delay(last, 18, id, now).unwrap().as_millis();
        assert!((160..224).contains(&ms));
    }
}

impl Worker {
    fn retry(&mut self) {
        if self.state.host() || !self.links.is_empty() {
            return;
        }
        self.failures = self.failures.saturating_add(1);
        self.retry_at = Some(Instant::now() + Duration::from_millis(500 << self.failures.min(6)));
    }
    fn detach(&mut self, link: Link) {
        self.rat.detach(link.id);
        if let Some(device) = link.device {
            #[cfg(feature="diagnostics")]
            self.observations.detach(device);
            if let State::Host(h) = &mut self.state {
                h.disconnect(device);
            }
            self.files.disconnected(link.id, device);
            if !self.state.host() {
                self.library(files::Update::Offline);
            }
            let _ = self.io.send.try_send(Reply::Point(device, None));
        }
        self.aid.gone(link.id, None);
        if !self.state.host() {
            self.aid.allowed = false;
        }
        self.report = true;
        self.retry();
    }
    pub(super) fn event(&mut self, event: Event) {
        match event {
            Event::Connected { peer } => {
                let mut link = Link::new(peer, self.policy, self.budget);
                if let State::Guest(r) = &mut self.state {
                    link.begin_guest();
                    self.retry_at = None;
                    if let Err(e) = link
                        .send(&r.connect(), self.budget)
                        .and_then(|_| link.signal(Note::Policy(self.policy)))
                    {
                        self.endpoint.disconnect(peer);
                        self.hint(e);
                        self.retry();
                        return;
                    }
                }
                self.links.insert(peer, link);
                self.report = true;
            }
            Event::Message { peer, bytes } => {
                let Some(mut link) = self.links.remove(&peer) else {
                    return;
                };
                self.received += bytes.len() as u64;
                match self.packet(&mut link, &bytes) {
                    Ok(()) => {
                        self.links.insert(peer, link);
                    }
                    Err(why) => {
                        self.endpoint.disconnect(peer);
                        self.hint(why);
                        self.detach(link);
                    }
                }
            }
            Event::Disconnected { peer, reason } => {
                if let Some(link) = self.links.remove(&peer) {
                    let known = link.device.is_some();
                    self.detach(link);
                    if !self.state.host() {
                        if known && self.links.is_empty() && self.failures == 1 {
                            let now = Instant::now();
                            let revision = self.state.stats().revision;
                            if let Some(delay) = transient_delay(self.fast_retry, revision, self.id, now) {
                                self.fast_retry = Some((revision, now));
                                self.retry_at = Some(now + delay);
                            }
                        }
                        self.hint(reason);
                    }
                }
            }
            Event::Failed(why) => {
                self.hint(why);
                self.retry();
            }
        }
    }
    fn packet(&mut self, l: &mut Link, bytes: &[u8]) -> Result<()> {
        let Some((&tag, data)) = bytes.split_first() else {
            return Err(PROTOCOL.into());
        };
        if tag == DATA {
            if let Some(msg) = l.decoder.push(data)? {
                self.message(l, msg)?;
            }
            return Ok(());
        }
        let device = l.device.ok_or(PROTOCOL)?;
        match tag {
            FILES => self.files.from_peer(l.id, device, data),
            RAT=>{
                if let Err(reason)=self.rat.receive(l,device,self.state.host(),self.budget,data){
                    // An invalid optional service must not interrupt drawing
                    // or force a replay of unrelated document operations.
                    self.hint(reason);
                    self.report=true;
                }
                Ok(())
            }
            SIGNAL=>{
                let note=Note::decode(data)?;
                if matches!(note, Note::Policy(_)) {
                    let value:serde_json::Value=serde_json::from_slice(data).map_err(|_|PROTOCOL)?;
                    if !self.state.host() {
                        if !l.opening_policy && value["Policy"]["opening"] == 1 { return Ok(()); }
                        l.opening_policy = false;
                        return self.note(l, device, note);
                    }
                    l.rat_capable=value["Policy"]["ratRelay"]==1;
                    if value["Policy"]["drawingPlace"] == 1
                        && l.handoff == handoff::Capability::Unknown
                    {
                        l.handoff = handoff::Capability::Advertised;
                    }
                    self.report=true;
                }
                self.note(l,device,note)
            }
            IMAGE if !self.state.host() => self.aid.receive(data, &self.pool, self.budget),
            _ => Err(PROTOCOL.into()),
        }
    }
    fn message(&mut self, l: &mut Link, msg: Message) -> Result<()> {
        let device = msg.device();
        let first = l.device.is_none();
        if l.device.is_some_and(|id| id != device) || device == self.id || device == 0 {
            return Err(PROTOCOL.into());
        }
        if first
            && self
                .links
                .values()
                .any(|other| other.device == Some(device))
        {
            return Err("该设备已有连接，请先退出之前的协作连接".into());
        }
        let before = self.state.stats();
        let personal = if self.personal {
            // Retain the exact previous state through receive. An ACK
            // usually leaves it untouched and needs no directory copy.
            self.state.shared_doc()
        } else {
            None
        };
        let payload = !msg.is_control();
        let hello = msg.is_handshake();
        match &mut self.state {
            State::Host(h) => {
                if first && !hello {
                    return Err(PROTOCOL.into());
                }
                h.receive(device, msg)?;
                if hello || payload {
                    l.forced = true;
                    l.through = Some(h.revision());
                }
                if !hello
                    && let Some(target) = l.through
                    && h.verified_acknowledgement(device).is_some_and(|a| a >= target)
                {
                    l.through = None;
                }
            }
            State::Guest(r) => {
                r.receive(msg)?;
                if !r.ready() {
                    return Ok(());
                }
            }
        }
        #[cfg(feature="diagnostics")]
        if !hello&&!first{self.observations.received(device,&self.state);}
        l.device = Some(device);
        l.last = Instant::now();
        if first {
            self.failures = 0;
            self.report = true;
            self.hint("已连接，正在核对工程");
        }
        let after = self.state.stats();
        // A final acknowledgement often changes only the pending count.
        // Report it on this pass rather than after the telemetry interval.
        self.report |= before.pending != after.pending || before.revision != after.revision;
        if after.generation != before.generation {
            if let (Some(previous), Some(now)) = (personal, self.state.doc())
                && let Err(e) = self.history.record(&previous, now, self.budget)
            {
                self.hint(e);
            }
            self.publish();
        }
        Ok(())
    }
    fn note(&mut self, l: &mut Link, device: u64, note: Note) -> Result<()> {
        match note {
            Note::Policy(policy) => {
                if self.state.host() && std::mem::take(&mut l.opening_policy) {
                    let agreed = l.policy.at_join(policy);
                    l.confirm_policy = agreed != policy.sane();
                    l.change(agreed);
                } else {
                    // A newer explicit choice supersedes a queued echo.
                    l.confirm_policy = false;
                    l.change(policy);
                }
                if !self.state.host() {
                    self.policy = l.policy;
                    let _ = self.io.send.try_send(Reply::Policy(l.policy));
                }
            }
            Note::Pulse => {
                l.forced = true;
            }
            Note::PlaceReady if !self.state.host() => {
                // Enqueued after any opening policy echo by pump_link.
                l.awaiting_policy = false;
                l.handoff = handoff::Capability::Ready;
                self.report = true;
            }
            Note::Place(place) => {
                let stats = self.state.stats();
                if l.handoff == handoff::Capability::Ready && !self.fork
                    && place.revision == stats.revision && stats.pending == 0
                    && self.state.conflict().is_none()
                    && self.state.doc().is_some_and(|doc| place.matches(doc))
                {
                    if l.place.is_none() {
                        self.hint("收到接画位置，可在「局域网同步」中选择接着画");
                    }
                    l.place = Some(place);
                    self.report = true;
                }
            }
            Note::Assist(allow) if !self.state.host() => {
                self.aid.allowed = allow;
                self.report = true;
            }
            Note::Folder(allow) if !self.state.host() => {
                self.files.shared(allow);
                self.library(files::Update::Grant(allow));
            }
            Note::Point(mut id, pt) => {
                if l.policy.mode != Mode::Live {
                    return Ok(());
                }
                if self.state.host() {
                    id = device;
                    for link in self
                        .links
                        .values_mut()
                        .filter(|c| c.device.is_some() && c.policy.mode == Mode::Live)
                    {
                        let _ = link.signal(Note::Point(id, pt));
                    }
                }
                if id != self.id {
                    let _ = self.io.send.try_send(Reply::Point(id, pt));
                    self.io.wake.notify();
                }
            }
            Note::Ping(seq) => {
                // A split read can deliver the guest policy and its
                // heartbeat in the same poll. Keep the confirmation
                // ahead of the reply even before the next pump.
                if self.state.host() && l.confirm_policy {
                    l.send_policy(l.policy, true)?;
                    l.confirm_policy = false;
                }
                l.signal(Note::Pong(seq))?;
            }
            Note::Pong(seq) => l.pong(seq),
            Note::Compute {
                nonce,
                revision,
                layer,
                task,
                limit,
            } if self.state.host() => {
                let rt = Runtime {
                    doc: self.state.doc().ok_or(PROTOCOL)?,
                    stats: self.state.stats(),
                    budget: self.budget,
                    pool: &self.pool,
                };
                self.aid.accept(
                    l,
                    rt,
                    Input {
                        nonce,
                        revision,
                        layer,
                        task,
                        limit,
                    },
                )?;
            }
            Note::Reject(id) if !self.state.host() => {
                if self.aid.failed(id) {
                    self.hint("电脑未接受任务，请检查辅助权限、同步修订和可用内存");
                }
            }
            Note::Cancel(id) if self.state.host() => self.aid.gone(l.id, Some(id)),
            _ => return Err(PROTOCOL.into()),
        }
        Ok(())
    }
    pub(super) fn pump(&mut self) {
        let now = Instant::now();
        if self.retry_at.is_some_and(|t| t <= now) {
            self.retry_at = None;
            if self.endpoint.reconnect().is_err() {
                self.retry();
            }
        }
        self.ping = self.ping.wrapping_add(1);
        let mut failed = Vec::new();
        let mut reserved = self.links.values().map(|l| l.bytes).sum::<usize>();
        for (&peer, l) in self.links.iter_mut() {
            let before = l.bytes;
            // Keep at most one large snapshot in the application outbox.
            // Small control messages for other tablets remain independent.
            let room = reserved < self.budget / 4;
            match Self::pump_link(
                &mut self.state,
                l,
                now,
                self.ping,
                &self.endpoint,
                self.budget,
                self.aid.allowed,
                self.files.enabled,
                room,
            ) {
                Ok(count) => self.sent += count,
                Err(e) => failed.push((peer, e)),
            }
            reserved = reserved.saturating_sub(before) + l.bytes;
        }
        for (peer, reason) in failed {
            if let Some(link) = self.links.remove(&peer) {
                self.endpoint.disconnect(peer);
                self.detach(link);
                self.hint(reason);
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn pump_link(
        state: &mut State,
        l: &mut Link,
        now: Instant,
        ping: u64,
        endpoint: &Endpoint,
        budget: usize,
        allow: bool,
        files: bool,
        room: bool,
    ) -> Result<u64> {
        let mut sent = l.flush(endpoint)?;
        if l.bytes > 0 {
            return Ok(sent);
        }
        let Some(device) = l.device else {
            l.heartbeat(now, ping)?;
            return Ok(sent);
        };
        let ready = l.activate(now) || l.through.is_some();
        let mut outgoing = match state {
            State::Host(h) => {
                if ready && room {
                    if l.forced {
                        l.through = Some(h.revision());
                        l.forced = false;
                    }
                    let packets = h.drain(device);
                    if h.verified_acknowledgement(device) == Some(h.revision()) {
                        l.through = None;
                    }
                    packets
                } else {
                    h.drain_control(device)
                }
            }
            State::Guest(r) => {
                let send = ready && room;
                let mut packets = if send { r.drain() } else { r.drain_control() };
                if send && r.pending() == 0 {
                    l.forced = false;
                }
                if send
                    && packets.is_empty()
                    && r.conflict().is_none()
                    && now >= l.reconcile_at(r.pending())
                {
                    packets.push(r.resend());
                    l.last_reconcile = now;
                }
                packets
            }
        };
        for m in outgoing.drain(..) {
            l.send(&m, budget)?;
        }
        if !l.announced && state.host() && room {
            l.signal(Note::Assist(allow))?;
            l.signal(Note::Folder(files))?;
            l.announced = true;
        }
        // Never send a signal before the guest has its document identity.
        if state.host() && l.announced && l.confirm_policy {
            l.send_policy(l.policy, true)?;
            l.confirm_policy = false;
        }
        // Queue the capability reply behind the initial document. Older
        // clients ignore the optional Policy field and never see new notes.
        if state.host() && l.announced && l.handoff == handoff::Capability::Advertised {
            l.signal(Note::PlaceReady)?;
            l.handoff = handoff::Capability::Ready;
        }
        if l.announced || !state.host() {
            l.heartbeat(now, ping)?;
        }
        sent += l.flush(endpoint)?;
        Ok(sent)
    }
}
