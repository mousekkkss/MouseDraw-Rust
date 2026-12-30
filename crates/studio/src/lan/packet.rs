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

#[derive(Serialize, Deserialize, Clone, Copy)]
pub(super) enum Note {
    Policy(Policy),
    Pulse,
    Assist(bool),
    Folder(bool),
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
    pub rat_capable: bool,
    pub device: Option<u64>,
    pub decoder: mousedraw_coop::Decoder,
    out: VecDeque<Vec<u8>>,
    pub bytes: usize,
    pub policy: Policy,
    pub due: Instant,
    pub forced: bool,
    pub announced: bool,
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
            rat_capable: false,
            device: None,
            decoder: mousedraw_coop::Decoder::new(budget),
            out: VecDeque::new(),
            policy,
            bytes: 0,
            due: now + policy.interval(),
            forced: true,
            announced: false,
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
    pub fn activate(&mut self, now: Instant) -> bool {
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
        if let Note::Policy(_) = note {
            // Older peers ignore unknown fields of the existing Policy object.
            // Never send a new message kind until the peer advertises support.
            let mut data=serde_json::to_value(note).map_err(|_|PROTOCOL)?;
            data["Policy"]["ratRelay"]=1.into();
            return self.enqueue(SIGNAL,serde_json::to_vec(&data).map_err(|_|PROTOCOL)?);
        }
        self.enqueue(SIGNAL, serde_json::to_vec(&note).map_err(|_| PROTOCOL)?)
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
        let frames = msg.frames(budget)?;
        let need = frames.iter().map(|f| f.len() + 1).sum::<usize>();
        if frames.len() + self.out.len() > 1024 || need > self.cap.saturating_sub(self.bytes) {
            return Err(CONGESTED.into());
        }
        for chunk in frames {
            self.enqueue(DATA, chunk)?;
        }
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
    pub fn heartbeat(&mut self, now: Instant, serial: u64) -> Result<()> {
        if self.device.is_none() && now.duration_since(self.started) > Duration::from_secs(120) {
            return Err("等待协作工程响应超时".into());
        }
        if self.device.is_some()
            && self.bytes == 0
            && self
                .last_ping
                .is_none_or(|(_, t)| now.duration_since(t) > Duration::from_secs(3))
        {
            self.last_ping = Some((serial, now));
            self.signal(Note::Ping(serial))?;
        }
        Ok(())
    }
    pub fn pong(&mut self, seq: u64) {
        if let Some((id, t)) = self.last_ping
            && id == seq
        {
            self.latency = Some(t.elapsed());
        }
    }
}
