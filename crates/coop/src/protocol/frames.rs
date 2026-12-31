//! Write postcard directly into ordered transport frames. The checksum and
//! lengths are filled only after the entire bounded message has succeeded.
//! No contiguous second copy, and no partial sends on a budget failure.
use super::*;
use postcard::{Error, ser_flavors::Flavor};

struct Frames {
    budget: usize,
    tag: Option<u8>,
    total: usize,
    out: Vec<Vec<u8>>,
}

impl Flavor for Frames {
    type Output = Vec<Vec<u8>>;

    #[inline]
    fn try_push(&mut self, byte: u8) -> postcard::Result<()> {
        self.try_extend(std::slice::from_ref(&byte))
    }

    fn try_extend(&mut self, mut input: &[u8]) -> postcard::Result<()> {
        if input.len() > self.budget - self.total {
            return Err(Error::SerializeBufferFull);
        }
        let prefix = usize::from(self.tag.is_some());
        while !input.is_empty() {
            let at = self.total % CHUNK;
            let count = input.len().min(CHUNK - at);
            if at == 0 {
                let mut frame = Vec::new();
                frame.try_reserve_exact(HEADER + 1 + count.max(64))
                    .map_err(|_| Error::SerializeBufferFull)?;
                frame.extend(self.tag);
                frame.resize(prefix + HEADER, 0);
                self.out.push(frame);
            }
            let frame = self.out.last_mut().unwrap();
            // Leave the same one-byte allowance for untagged API callers.
            let need = frame.len() + count + 1 - prefix;
            if frame.capacity() < need {
                let cap = (frame.capacity() * 2).clamp(need, MAX_FRAME + 1);
                frame.try_reserve_exact(cap - frame.len()).map_err(|_| Error::SerializeBufferFull)?;
            }
            frame.extend_from_slice(&input[..count]);
            input = &input[count..];
            self.total += count;
        }
        Ok(())
    }

    fn finalize(mut self) -> postcard::Result<Self::Output> {
        let prefix = usize::from(self.tag.is_some());
        let mut hash = crc32fast::Hasher::new();
        for frame in &self.out {
            hash.update(&frame[prefix + HEADER..]);
        }
        let crc = hash.finalize().to_le_bytes();
        for (i, frame) in self.out.iter_mut().enumerate() {
            let head = &mut frame[prefix..prefix + HEADER];
            head[0..4].copy_from_slice(&MAGIC);
            head[4..8].copy_from_slice(&(self.total as u32).to_le_bytes());
            head[8..12].copy_from_slice(&((i * CHUNK) as u32).to_le_bytes());
            head[12..16].copy_from_slice(&crc);
        }
        Ok(self.out)
    }
}

impl Message {
    fn build_frames(&self, budget: usize, tag: Option<u8>) -> Result<Vec<Vec<u8>>> {
        check_budget(budget)?;
        self.validate()?;
        let sink = Frames { budget, tag, total: 0, out: Vec::new() };
        postcard::serialize_with_flavor(self, sink).map_err(|error| match error {
            Error::SerializeBufferFull => LARGE.to_owned(),
            _ => INVALID.to_owned(),
        })
    }

    pub fn frames(&self, budget: usize) -> Result<Vec<Vec<u8>>> {
        self.build_frames(budget, None)
    }

    /// Construct the multiplexed bytes in place, preserving the existing wire
    /// format. Reject obviously congested snapshots before copying the bytes.
    pub fn tagged_frames(&self, budget: usize, tag: u8, room: usize)
        -> Result<Option<Vec<Vec<u8>>>>
    {
        if let Body::Snapshot(_, _, data) = &self.body
            && data.len().saturating_add(1 + HEADER) > room
        {
            return Ok(None);
        }
        let frames = self.build_frames(budget, Some(tag))?;
        Ok((frames.iter().map(Vec::len).sum::<usize>() <= room).then_some(frames))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(size: usize) -> Message {
        let data = (0..size).map(|i| (i as u8).wrapping_mul(13)).collect::<Vec<_>>();
        Message {
            device: 1, project: 3, ticket: 27,
            body: Body::Snapshot(Checkpoint { revision: 9, hash: Default::default() }, 6, data.into()),
        }
    }

    #[test]
    fn stream_matches_old_serialization_across_chunk_edges_and_budget_failures() {
        for size in [41, 497, CHUNK - 88, CHUNK - 1, CHUNK, 2 * CHUNK + 17] {
            let msg = sample(size);
            let flat = msg.encode(DEFAULT_BUDGET).unwrap();
            let expected = split(&flat);
            assert_eq!(msg.frames(DEFAULT_BUDGET).unwrap(), expected);
            let room = expected.iter().map(|v| v.len() + 1).sum::<usize>();
            let mut decoder = Decoder::new(DEFAULT_BUDGET);
            let tagged = msg.tagged_frames(DEFAULT_BUDGET, 6, room).unwrap().unwrap();
            assert_eq!(tagged.len(), expected.len());
            for (i, frame) in tagged.iter().enumerate() {
                assert_eq!(frame[0], 6);
                assert_eq!(&frame[1..], expected[i]);
                let decoded = decoder.push(&frame[1..]).unwrap();
                assert_eq!(decoded.is_some(), i + 1 == tagged.len());
                if let Some(restored) = decoded {
                    assert_eq!(restored.encode(DEFAULT_BUDGET).unwrap(), flat);
                }
            }
            assert!(msg.tagged_frames(DEFAULT_BUDGET, 6, room - 1).unwrap().is_none());
            if size >= CHUNK {
                assert!(msg.frames(flat.len() - 1).is_err());
                assert_eq!(msg.frames(flat.len()).unwrap(), expected);
            }
        }
    }

    #[test]
    #[ignore = "paired allocation and serialization on a hosted runner"]
    fn paired_framing() {
        use std::time::Instant;
        for size in [4096, 1 << 20, 5 << 20, 24 << 20] {
            let msg = sample(size);
            let mut ns = [Vec::new(), Vec::new()];
            let mut heap = [0usize; 2];
            for run in 0..9 {
                let mut first = Vec::new();
                for k in [run % 2, 1 - run % 2] {
                    let start = Instant::now();
                    let frames = if k == 0 {
                        let bytes = msg.encode(DEFAULT_BUDGET).unwrap();
                        let mut frames = split(&bytes);
                        heap[k] = bytes.capacity() + frames.iter().map(Vec::capacity).sum::<usize>();
                        for frame in &mut frames { frame.insert(0, 1); }
                        frames
                    } else {
                        let frames = msg.tagged_frames(DEFAULT_BUDGET, 1, DEFAULT_BUDGET).unwrap().unwrap();
                        heap[k] = frames.iter().map(Vec::capacity).sum::<usize>();
                        frames
                    };
                    let elapsed = start.elapsed().as_nanos();
                    if run > 1 { ns[k].push(elapsed); }
                    let checks = frames.iter().map(|f| crc32fast::hash(f)).collect::<Vec<_>>();
                    if first.is_empty() { first = checks; } else { assert_eq!(checks, first); }
                }
            }
            for row in &mut ns { row.sort_unstable(); }
            assert!(heap[1] < heap[0]);
            println!("framing payload={size} prior_buffers={} current_buffers={} prior_p50_ns={} current_p50_ns={}",
                heap[0], heap[1], ns[0][3], ns[1][3]);
        }
    }
}
