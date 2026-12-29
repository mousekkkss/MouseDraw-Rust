//! The sole unencrypted field is the Noise record length. Application
//! messages are delivered only after every authenticated chunk is present.
//! One incomplete inbound message per connection, strictly in TCP order.

use crate::{
    Event, MAX_MESSAGE, Peer, WireResult,
    quota::{Hold, Outgoing, Queued, Quota},
    session::{BODY, CIPHER, HEADER, PLAINTEXT, Records, Session},
};
use std::time::Duration;
use tokio::{
    net::tcp::{ReadHalf, WriteHalf},
    sync::mpsc,
    task::yield_now,
    time::{Instant, timeout, timeout_at},
};

const DATA: u8 = 1;
const KEEPALIVE: u8 = 2;
const BAD: &str = "协作消息分片或长度无效";
const SLOW: &str = "协作连接超时，请检查网络后重连";
const BUSY: &str = "接收队列持续拥塞，请稍后重连";
const HEARTBEAT: Duration = Duration::from_secs(8);
const FRAME: Duration = Duration::from_secs(30);
const MESSAGE: Duration = Duration::from_secs(120);

fn fill(plain: &mut [u8], data: &[u8], offset: usize) -> usize {
    let len = (data.len() - offset).min(BODY);
    plain[0] = DATA;
    plain[1..5].copy_from_slice(&(data.len() as u32).to_be_bytes());
    plain[5..HEADER].copy_from_slice(&(offset as u32).to_be_bytes());
    plain[HEADER..HEADER + len].copy_from_slice(&data[offset..offset + len]);
    len
}

pub async fn write(
    session: &Session,
    mut stream: WriteHalf<'_>,
    mut queue: mpsc::Receiver<Outgoing>,
) -> WireResult<()> {
    let mut records = Records::new();
    let mut plain = vec![0; PLAINTEXT];
    loop {
        let item = match timeout(HEARTBEAT, queue.recv()).await {
            Ok(None) => return Err("连接已关闭"),
            Ok(Some(item)) => item,
            Err(_) => {
                timeout(FRAME, records.send(session, &mut stream, &[KEEPALIVE]))
                    .await
                    .map_err(|_| SLOW)??;
                continue;
            }
        };
        let mut offset = 0usize;
        let deadline = Instant::now() + MESSAGE;
        loop {
            let length = fill(&mut plain, &item.bytes, offset);
            let end = deadline.min(Instant::now() + FRAME);
            timeout_at(
                end,
                records.send(session, &mut stream, &plain[..HEADER + length]),
            )
            .await
            .map_err(|_| SLOW)??;
            offset += length;
            yield_now().await;
            if offset == item.bytes.len() {
                break;
            }
        }
        // Dropping the queue item returns its byte and count permits.
    }
}

struct Part<'a> {
    total: usize,
    body: &'a [u8],
}

fn part(frame: &[u8], pending: Option<(usize, usize)>) -> WireResult<Option<Part<'_>>> {
    if frame == [KEEPALIVE] && pending.is_none() {
        return Ok(None);
    }
    if frame.len() < HEADER || frame[0] != DATA {
        return Err(BAD);
    }
    let total = u32::from_be_bytes(frame[1..5].try_into().unwrap()) as usize;
    let offset = u32::from_be_bytes(frame[5..HEADER].try_into().unwrap()) as usize;
    let body = &frame[HEADER..];
    if total > MAX_MESSAGE
        || offset > total
        || (total > 0 && offset == total)
        || (total, offset) != pending.unwrap_or((total, 0))
        || body.len() != (total - offset).min(BODY)
    {
        return Err(BAD);
    }
    Ok(Some(Part { total, body }))
}

struct Assembly {
    data: Vec<u8>,
    total: usize,
    hold: Hold,
    deadline: Instant,
}

pub async fn read(
    peer: Peer,
    session: &Session,
    mut stream: ReadHalf<'_>,
    queue: &mpsc::Sender<Queued>,
    quota: Quota,
) -> WireResult<()> {
    let mut records = Records::new();
    let mut plain = vec![0; CIPHER];
    let mut pending: Option<Assembly> = None;
    loop {
        let deadline = Instant::now() + FRAME;
        let limit = pending
            .as_ref()
            .map_or(deadline, |a| a.deadline.min(deadline));
        let n = timeout_at(limit, records.receive(session, &mut stream, &mut plain))
            .await
            .map_err(|_| SLOW)??;
        let expected = pending.as_ref().map(|a| (a.total, a.data.len()));
        let Some(fragment) = part(&plain[..n], expected)? else {
            yield_now().await;
            continue;
        };
        if pending.is_none() {
            let hold = timeout(FRAME, quota.acquire(fragment.total))
                .await
                .map_err(|_| BUSY)??;
            let mut data = Vec::new();
            data.try_reserve_exact(fragment.total).map_err(|_| BUSY)?;
            pending = Some(Assembly {
                data,
                hold,
                total: fragment.total,
                deadline: Instant::now() + MESSAGE,
            });
        }
        let assembly = pending.as_mut().ok_or(BAD)?;
        assembly.data.extend_from_slice(fragment.body);
        if assembly.data.len() == assembly.total {
            let ready = pending.take().ok_or(BAD)?;
            let delivery = Queued {
                event: Event::Message {
                    peer,
                    bytes: ready.data,
                },
                _hold: Some(ready.hold),
            };
            timeout(FRAME, queue.send(delivery))
                .await
                .map_err(|_| BUSY)?
                .map_err(|_| "接收已停止")?;
        }
        yield_now().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_or_partial_last_chunk_and_empty_messages() {
        let mut buffer = vec![0; PLAINTEXT];
        for len in [0, 1, BODY - 1, BODY, BODY + 1, 2 * BODY, 2 * BODY + 17] {
            let original: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
            let mut rebuilt = Vec::new();
            loop {
                let offset = rebuilt.len();
                let n = fill(&mut buffer, &original, offset);
                let pending = (offset > 0).then_some((len, offset));
                let chunk = part(&buffer[..HEADER + n], pending).unwrap().unwrap();
                assert_eq!(chunk.total, len);
                rebuilt.extend_from_slice(chunk.body);
                if rebuilt.len() == len {
                    break;
                }
            }
            assert!(rebuilt == original);
        }
    }

    #[test]
    fn reject_missing_duplicated_and_out_of_order_fragments_before_allocating() {
        let mut frame = vec![0; PLAINTEXT];
        let original = vec![1; BODY + 5];
        fill(&mut frame, &original, 0);
        assert!(part(&frame, Some((original.len(), BODY))).is_err());
        assert!(part(&frame[..HEADER + 1], None).is_err());
        let tail = fill(&mut frame, &original, BODY);
        assert!(part(&frame[..HEADER + tail], None).is_err());
        assert!(part(&frame[..HEADER + tail], Some((original.len() + 1, BODY))).is_err());
        frame[1..5].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(part(&frame, None).is_err());
        assert!(part(&[KEEPALIVE], Some((1, 0))).is_err());
        assert!(part(&[KEEPALIVE], None).unwrap().is_none());
        assert!(part(&[], None).is_err());
    }
}
