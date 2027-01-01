//! Each connection owns an ordered document decoder and a bounded outbox.
//! Reliable operations stay in the replica until the authority acknowledges.
//! Pen cursors are transient and may be replaced when the link is congested.
use super::*;
use mousedraw_wire::{Endpoint, SendError};

pub(super) const DATA: u8 = 1;
pub(super) const SIGNAL: u8 = 2;
pub(super) const IMAGE: u8 = 3;
pub(super) const FILES: u8 = 4;
pub(super) const RAT: u8 = 5;
pub(super) const PROTOCOL: &str = "对端协作数据无效或版本不兼容";
const CONGESTED: &str = "同步通道繁忙，正在保留本机修改并重新对账";
pub(super) const PIECE: usize = 256 << 10;
const PING: Duration = Duration::from_secs(3);
const HANDSHAKE: Duration = Duration::from_secs(120);

#[derive(Serialize, Deserialize, Clone, Copy)]
pub(super) enum Note {
    Policy(Policy),
    Pulse,
    Assist(bool),
    Folder(bool),
    PlaceReady,
    Place(handoff::Place),
    Point(u64, Option<[f32; 2]>),
    Ping(u64),
    Pong(u64),
    Compute {
        nonce: u64,
        revision: u64,
        layer: u64,
        task: Task,
        limit: u64,
    },
    Cancel(u64),
    Reject(u64),
}
impl Note {
    pub(super) fn decode(data: &[u8]) -> Result<Self> {
        if data.len() > 512 {
            return Err(PROTOCOL.into());
        }
        let note: Note = serde_json::from_slice(data).map_err(|_| PROTOCOL)?;
        if let Self::Point(_, Some([x, y])) = note
            && (!x.is_finite() || !y.is_finite() || x.abs().max(y.abs()) > 262144.)
        {
            return Err(PROTOCOL.into());
        }
        Ok(note)
    }
}
pub(super) struct Link {
    pub id: Peer,
    pub handoff: handoff::Capability,
    pub place: Option<handoff::Place>,
    pub rat_capable: bool,
    pub device: Option<u64>,
    pub decoder: mousedraw_coop::Decoder,
    out: VecDeque<Vec<u8>>,
    pub bytes: usize,
    pub policy: Policy,
    pub due: Instant,
    pub forced: bool,
    pub announced: bool,
    // A document ACK can be delivered before the host has even read
    // the following policy packet. Control traffic must still flow.
    pub awaiting_policy: bool,
    // The host reconciles the first automatic policy exactly once. A
    // guest that explicitly changed its policy ignores a late opening echo.
    pub opening_policy: bool,
    pub confirm_policy: bool,
    pub through: Option<u64>,
    pub last: Instant,
    pub last_ping: Option<(u64, Instant)>,
    pub latency: Option<Duration>,
    pub started: Instant,
    pub last_reconcile: Instant,
    pub congested: bool,
    cap: usize,
}
impl Link {
    pub fn new(id: Peer, policy: Policy, budget: usize) -> Self {
        let now = Instant::now();
        Self {
            id,
            handoff: Default::default(),
            place: None,
            rat_capable: false,
            device: None,
            decoder: mousedraw_coop::Decoder::new(budget),
            out: VecDeque::new(),
            policy,
            bytes: 0,
            due: now + policy.interval(),
            forced: true,
            announced: false,
            awaiting_policy: false,
            opening_policy: true,
            confirm_policy: false,
            through: None,
            last: now,
            last_ping: None,
            latency: None,
            started: now,
            last_reconcile: now,
            congested: false,
            cap: budget + 2 * 1024 * 1024,
        }
    }
    pub fn change(&mut self, policy: Policy) {
        self.policy = policy.sane();
        self.due = Instant::now() + self.policy.interval();
    }
    pub fn begin_guest(&mut self) {
        // The host needs the initial forced delivery. The guest sends
        // its hello explicitly and must not force its offline edits.
        self.forced = false;
        self.awaiting_policy = true;
    }
    pub fn activate(&mut self, now: Instant) -> bool {
        if self.awaiting_policy { return self.forced; }
        if self.policy.mode == Mode::Interval && now >= self.due {
            self.due = now + self.policy.interval();
            self.forced = true;
        }
        self.forced || self.policy.continuous()
    }
    pub fn enqueue(&mut self, kind: u8, mut data: Vec<u8>) -> Result<()> {
        if self.out.len() >= 1024 || data.len() + 1 > self.cap.saturating_sub(self.bytes) {
            return Err(CONGESTED.into());
        }
        data.insert(0, kind);
        self.bytes += data.len();
        self.out.push_back(data);
        Ok(())
    }
    pub fn signal(&mut self, note: Note) -> Result<()> {
        if matches!(note, Note::Point(..)) && !self.out.is_empty() {
            return Ok(());
        }
        if let Note::Policy(policy) = note {
            return self.send_policy(policy, false);
        }
        self.enqueue(SIGNAL, serde_json::to_vec(&note).map_err(|_| PROTOCOL)?)
    }

    pub fn send_policy(&mut self, policy: Policy, opening: bool) -> Result<()> {
        // Older peers ignore unknown fields of the existing Policy object.
        let mut data = serde_json::to_value(Note::Policy(policy)).map_err(|_| PROTOCOL)?;
        data["Policy"]["ratRelay"] = 1.into();
        data["Policy"]["drawingPlace"] = 1.into();
        if opening { data["Policy"]["opening"] = 1.into(); }
        self.enqueue(SIGNAL, serde_json::to_vec(&data).map_err(|_| PROTOCOL)?)
    }
    pub fn clear_rat(&mut self){
        self.out.retain(|data|{
            if data.first()==Some(&RAT){
                self.bytes=self.bytes.saturating_sub(data.len());
                false
            }else{true}
        });
    }
    pub fn revoke_rat(&mut self,mut data:Vec<u8>){
        // A single small revocation must fit even when the normal frame
        // budget is full. Keep it behind any outstanding handshake traffic.
        self.clear_rat();
        if data.len()<=64{
            data.insert(0,RAT);
            self.bytes+=data.len();
            self.out.push_back(data);
        }
    }
    pub fn send(&mut self, msg: &Message, budget: usize) -> Result<()> {
        if self.out.len() >= 1024 { return Err(CONGESTED.into()); }
        let room = self.cap.saturating_sub(self.bytes);
        let frames = msg.tagged_frames(budget, DATA, room)?.ok_or(CONGESTED)?;
        if frames.len() + self.out.len() > 1024 {
            return Err(CONGESTED.into());
        }
        self.bytes += frames.iter().map(Vec::len).sum::<usize>();
        self.out.extend(frames);
        Ok(())
    }
    pub fn flush(&mut self, endpoint: &Endpoint) -> Result<u64> {
        self.congested = false;
        let mut sent = 0;
        while let Some(data) = self.out.pop_front() {
            let n = data.len();
            match endpoint.send(self.id, data) {
                Ok(()) => {
                    self.bytes -= n;
                    sent += n as u64;
                }
                Err(SendError::Busy(data)) => {
                    self.congested = true;
                    self.out.push_front(data);
                    break;
                }
                Err(SendError::Oversize(_)) => return Err(PROTOCOL.into()),
                Err(SendError::Offline(_)) => return Err("连接已断开".into()),
            }
            if sent >= 4 << 20 {
                break;
            }
        }
        Ok(sent)
    }
    pub fn reconcile_at(&self, pending: usize) -> Instant {
        self.last.max(self.last_reconcile) + Duration::from_secs(if pending > 0 { 4 } else { 15 })
    }

    pub fn next_heartbeat(&self) -> Instant {
        if self.device.is_none() {
            self.started + HANDSHAKE
        } else {
            self.last_ping.map_or(self.started, |(_, at)| at + PING)
        }
    }

    pub fn heartbeat(&mut self, now: Instant, serial: u64) -> Result<()> {
        if now < self.next_heartbeat() {
            return Ok(());
        }
        if self.device.is_none() {
            return Err("等待协作工程响应超时".into());
        }
        if self.bytes == 0 {
            self.last_ping = Some((serial, now));
            self.signal(Note::Ping(serial))?;
        }
        Ok(())
    }
    pub fn pong(&mut self, seq: u64) {
        if let Some((id, t)) = self.last_ping
            && id == seq
        {
            // A matching heartbeat was sent after the guest's hello,
            // policy and first document. This also supports older hosts
            // with no optional PlaceReady capability.
            self.awaiting_policy = false;
            self.latency = Some(t.elapsed());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capability_stays_an_optional_policy_field_for_older_peers() {
        let policy = Policy { mode: Mode::Interval, seconds: 17 };
        let legacy = serde_json::to_vec(&Note::Policy(policy)).unwrap();
        assert!(matches!(Note::decode(&legacy), Ok(Note::Policy(p)) if p == policy));
        let mut link = Link::new(1, policy, 8 << 20);
        link.signal(Note::Policy(policy)).unwrap();
        assert_eq!(link.out.len(), 1);
        assert!(link.handoff == handoff::Capability::Unknown && link.place.is_none());
        let (&kind, bytes) = link.out[0].split_first().unwrap();
        assert_eq!(kind, SIGNAL);
        let value: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        assert_eq!(value["Policy"]["drawingPlace"], 1);
        assert_eq!(value["Policy"]["ratRelay"], 1);
        #[derive(Deserialize)]
        enum Legacy { Policy(Policy) }
        let Legacy::Policy(old) = serde_json::from_slice(bytes).unwrap();
        assert_eq!(old, policy);
    }

    #[test]
    fn guest_keeps_due_timers_behind_the_first_matching_heartbeat() {
        for mode in [Mode::Manual, Mode::Once, Mode::Interval, Mode::Live] {
            let mut link = Link::new(1, Policy::default(), 8 << 20);
            link.begin_guest();
            link.device = Some(2);
            let now = link.started;
            assert!(!link.activate(now));
            link.change(Policy { mode, seconds: 1 });
            let later = now + Duration::from_secs(30);
            link.heartbeat(now, 17).unwrap();
            link.pong(16);
            assert!(link.awaiting_policy && !link.activate(later));
            link.pong(17);
            assert!(!link.awaiting_policy);
            assert_eq!(link.activate(later), matches!(mode, Mode::Live | Mode::Interval));
        }
    }

    #[test]
    fn idle_timers_distinguish_handshake_heartbeat_and_reconciliation() {
        let mut link = Link::new(1, Policy::default(), 8 << 20);
        let start = link.started;
        assert_eq!(link.next_heartbeat(), start + HANDSHAKE);
        link.heartbeat(start + PING, 1).unwrap();
        assert!(link.out.is_empty());
        assert!(link.heartbeat(start + HANDSHAKE, 2).is_err());
        link.device = Some(2);
        link.heartbeat(start, 3).unwrap();
        assert_eq!(link.next_heartbeat(), start + PING);
        assert_eq!(link.out.len(), 1);
        link.last_reconcile = start + Duration::from_secs(2);
        assert_eq!(link.reconcile_at(1), start + Duration::from_secs(6));
        link.last = start + Duration::from_secs(9);
        assert_eq!(link.reconcile_at(0), start + Duration::from_secs(24));
    }
}
