use super::*;
use crate::operation::{Commit, Proposal};
use delta::{Delta, Summary};

// Fine contacts, material ceilings and flat deposition affect the positional
// postcard layout. Reject other versions even on the initial hello.
const MAGIC: [u8; 4] = *b"MDC6";
const HEADER: usize = 16;
/// Leaves a byte for application multiplexing even on a 4 MiB transport.
pub const MAX_FRAME: usize = (4 << 20) - 1;
const CHUNK: usize = MAX_FRAME - HEADER;

#[derive(Clone, Serialize, Deserialize)]
pub struct Message {
    pub(crate) device: Device,
    pub(crate) project: u64,
    pub(crate) ticket: u64,
    pub(crate) body: Body,
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) enum Body {
    Hello(Option<Checkpoint>),
    Offer(
        Checkpoint,
        #[serde(deserialize_with = "batch")] Vec<Arc<Proposal>>,
    ),
    Seen(Checkpoint, bool),
    Audit(Checkpoint, Arc<Summary>),
    Full,
    Retire(Checkpoint, u64),
    NeedSummary(Checkpoint),
    Receipt(Checkpoint, u64),
    Updates(#[serde(deserialize_with = "batch")] Vec<Arc<Commit>>),
    Repair(Checkpoint, u64, Arc<Delta>),
    Snapshot(Checkpoint, u64, #[serde(with = "binary")] Arc<[u8]>),
    Rejected(u64, String),
    Unavailable(String),
}
fn batch<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> std::result::Result<Vec<T>, D::Error> {
    bounded::<D, T, MAX_BATCH>(d)
}
// Check announced counts before allocating or decoding the first element.
pub(crate) fn bounded<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>, const MAX: usize>(
    d: D,
) -> std::result::Result<Vec<T>, D::Error> {
    struct List<T, const LIMIT: usize>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>, const LIMIT: usize> serde::de::Visitor<'de> for List<T, LIMIT> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "at most {LIMIT} elements")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut values: A,
        ) -> std::result::Result<Vec<T>, A::Error> {
            let hint = values.size_hint().unwrap_or(0);
            if hint > LIMIT {
                return Err(serde::de::Error::custom(LARGE));
            }
            let mut out = Vec::with_capacity(hint.min(1024));
            while let Some(v) = values.next_element()? {
                if out.len() == LIMIT {
                    return Err(serde::de::Error::custom(LARGE));
                }
                out.push(v);
            }
            Ok(out)
        }
    }
    d.deserialize_seq(List::<T, MAX>(std::marker::PhantomData))
}
mod binary {
    use super::*;
    pub fn serialize<S: serde::Serializer>(
        b: &Arc<[u8]>,
        s: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_bytes(b)
    }
    pub fn deserialize<'de, D: serde::Deserializer<'de>>(
        d: D,
    ) -> std::result::Result<Arc<[u8]>, D::Error> {
        // The frame already owns a validated byte slice. Copy it directly
        // into the snapshot Arc without an intermediate Vec.
        let bytes = <&'de [u8]>::deserialize(d)?;
        Ok(Arc::from(bytes))
    }
}
impl Message {
    pub fn device(&self) -> Device {
        self.device
    }
    pub fn project(&self) -> u64 {
        self.project
    }
    pub fn is_snapshot(&self) -> bool {
        matches!(self.body, Body::Snapshot(..))
    }
    pub fn is_handshake(&self) -> bool {
        matches!(self.body, Body::Hello(_))
    }
    pub fn is_control(&self) -> bool {
        !matches!(
            self.body,
            Body::Offer(..) | Body::Snapshot(..) | Body::Repair(..) | Body::Updates(_)
        )
    }
    pub(crate) fn validate(&self) -> Result<()> {
        if self.device == 0
            || self.ticket == 0
            || (self.project == 0 && !matches!(self.body, Body::Hello(None)))
        {
            return Err(INVALID.into());
        }
        match &self.body {
            Body::Offer(_, batch) => {
                if batch.is_empty()
                    || batch.len() > MAX_BATCH
                    || batch.iter().any(|p| p.device != self.device || !p.valid())
                    || batch
                        .windows(2)
                        .any(|p| p[0].seq.checked_add(1) != Some(p[1].seq))
                {
                    return Err(INVALID.into());
                }
            }
            Body::Updates(batch) => {
                if batch.is_empty()
                    || batch.len() > MAX_BATCH
                    || batch.iter().any(|c| c.revision == 0 || !c.proposal.valid())
                    || batch
                        .windows(2)
                        .any(|c| c[0].revision.checked_add(1) != Some(c[1].revision))
                {
                    return Err(INVALID.into());
                }
            }
            Body::Rejected(_, why) | Body::Unavailable(why) if why.len() > 4096 => {
                return Err(INVALID.into());
            }
            Body::Audit(at, report) if at.hash != report.digest => return Err(INVALID.into()),
            Body::Repair(at, _, patch) if at.hash != patch.target => return Err(INVALID.into()),
            _ => {}
        }
        Ok(())
    }
    pub fn encode(&self, budget: usize) -> Result<Vec<u8>> {
        check_budget(budget)?;
        if matches!(&self.body,Body::Snapshot(_,_,data) if data.len()>budget) {
            return Err(LARGE.into());
        }
        self.validate()?;
        let data = postcard::to_allocvec(self).map_err(|_| INVALID)?;
        if data.len() > budget {
            return Err(LARGE.into());
        }
        Ok(data)
    }
    pub fn decode(data: &[u8], budget: usize) -> Result<Self> {
        if data.len() > check_budget(budget)? {
            return Err(LARGE.into());
        }
        let (message, extra) = postcard::take_from_bytes::<Self>(data).map_err(|_| INVALID)?;
        if !extra.is_empty() {
            return Err(INVALID.into());
        }
        message.validate()?;
        Ok(message)
    }
}
mod frames;
#[cfg(test)]
fn split(data: &[u8]) -> Vec<Vec<u8>> {
    let crc = crc32fast::hash(data);
    data.chunks(CHUNK)
        .enumerate()
        .map(|(i, chunk)| {
            // The application prepends a single multiplexing byte.
            let mut frame = Vec::with_capacity(HEADER + chunk.len() + 1);
            frame.extend_from_slice(&MAGIC);
            frame.extend_from_slice(&(data.len() as u32).to_le_bytes());
            frame.extend_from_slice(&((i * CHUNK) as u32).to_le_bytes());
            frame.extend_from_slice(&crc.to_le_bytes());
            frame.extend_from_slice(chunk);
            frame
        })
        .collect()
}

/// One decoder per authenticated, ordered physical connection. Never mix
/// frames from different peers or interleave two messages on the same lane.
pub struct Decoder {
    budget: usize,
    target: usize,
    crc: u32,
    buffer: Vec<u8>,
}
impl Decoder {
    pub fn new(budget: usize) -> Self {
        Self {
            budget: budget.min(MAX_BUDGET),
            target: 0,
            crc: 0,
            buffer: Vec::new(),
        }
    }
    pub fn push(&mut self, frame: &[u8]) -> Result<Option<Message>> {
        let result = self.accept(frame);
        if result.is_err() || matches!(result, Ok(Some(_))) {
            self.buffer = Vec::new();
            self.target = 0;
            self.crc = 0;
        }
        result
    }
    fn accept(&mut self, frame: &[u8]) -> Result<Option<Message>> {
        if frame.len() <= HEADER || frame.len() > MAX_FRAME {
            return Err(INVALID.into());
        }
        if frame[..4] != MAGIC {
            return Err(if frame.starts_with(b"MDC") {
                "协作协议版本不兼容，请两端更新为相同版本后重新连接".into()
            } else { INVALID.into() });
        }
        let word = |i: usize| u32::from_le_bytes(frame[i..i + 4].try_into().unwrap());
        let target = word(4) as usize;
        let at = word(8) as usize;
        let crc = word(12);
        if target > self.budget {
            return Err(LARGE.into());
        }
        let bytes = &frame[HEADER..];
        if target == 0
            || at != self.buffer.len()
            || at >= target
            || bytes.len() != CHUNK.min(target - at)
        {
            return Err(INVALID.into());
        }
        if at == 0 {
            self.target = target;
            self.crc = crc;
        } else if self.target != target || self.crc != crc {
            return Err(INVALID.into());
        }
        if target <= CHUNK {
            if crc32fast::hash(bytes) != crc {
                return Err(INVALID.into());
            }
            return Message::decode(bytes, self.budget).map(Some);
        }
        let growth = self.buffer.capacity().saturating_mul(2).min(target);
        let needed = growth.max(at + bytes.len()) - at;
        self.buffer.try_reserve_exact(needed).map_err(|_| LARGE)?;
        self.buffer.extend_from_slice(bytes);
        if self.buffer.len() != target {
            return Ok(None);
        }
        if crc32fast::hash(&self.buffer) != self.crc {
            return Err(INVALID.into());
        }
        Message::decode(&self.buffer, self.budget).map(Some)
    }
}
