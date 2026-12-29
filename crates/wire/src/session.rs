//! Standard Noise over ordered TCP. Snow owns all handshake, key schedule,
//! AEAD and transport counters. No application data enters the handshake.

use crate::{WireResult, address::Access, lock};
use snow::{Builder, TransportState};
use std::sync::{Arc, Mutex};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
    sync::{OwnedSemaphorePermit, Semaphore},
};

const PATTERN: &str = "Noise_NNpsk0_25519_ChaChaPoly_BLAKE2s";
const PROLOGUE: &[u8] = b"MouseDraw-Rust/LAN/v1";
const HELLO: &[u8] = b"client-ready/v1";
const WELCOME: &[u8] = b"host-ready/v1";
const AUTH: &str = "连接校验失败，请确认两端使用本次分享的连接信息";
const CLOSED: &str = "连接已断开";
const INVALID: &str = "加密帧无效或连接已失步";
pub const BODY: usize = 60 * 1024;
pub const HEADER: usize = 9;
pub const PLAINTEXT: usize = BODY + HEADER;
const TAG: usize = 16;
pub const CIPHER: usize = PLAINTEXT + TAG;
const _: () = assert!(CIPHER <= u16::MAX as usize);

pub struct Session {
    state: Mutex<TransportState>,
    _seat: OwnedSemaphorePermit,
}

async fn input(reader: &mut (impl AsyncRead + Unpin), bytes: &mut [u8]) -> WireResult<usize> {
    let len = reader.read_u16().await.map_err(|_| CLOSED)? as usize;
    if !(TAG..=bytes.len()).contains(&len) {
        return Err(INVALID);
    }
    reader
        .read_exact(&mut bytes[..len])
        .await
        .map_err(|_| CLOSED)?;
    Ok(len)
}

async fn output(
    writer: &mut (impl AsyncWrite + Unpin),
    buffer: &mut [u8],
    n: usize,
) -> WireResult<()> {
    let prefix = u16::try_from(n).map_err(|_| INVALID)?.to_be_bytes();
    buffer[..2].copy_from_slice(&prefix);
    writer.write_all(&buffer[..2 + n]).await.map_err(|_| CLOSED)
}

pub async fn authenticate(
    stream: &mut TcpStream,
    access: &Access,
    client: bool,
    seats: Arc<Semaphore>,
) -> WireResult<Session> {
    stream.set_nodelay(true).map_err(|_| CLOSED)?;
    let builder = Builder::new(PATTERN.parse().map_err(|_| AUTH)?)
        .prologue(PROLOGUE)
        .map_err(|_| AUTH)?
        .psk(0, &access.key)
        .map_err(|_| AUTH)?;
    let mut state = if client {
        builder.build_initiator()
    } else {
        builder.build_responder()
    }
    .map_err(|_| AUTH)?;
    let mut wire = [0u8; 258];
    let mut plain = [0u8; 256];
    for writing in [client, !client] {
        if writing {
            let n = state.write_message(&[], &mut wire[2..]).map_err(|_| AUTH)?;
            output(stream, &mut wire, n).await.map_err(|_| AUTH)?;
        } else {
            let n = input(stream, &mut wire[..256]).await.map_err(|_| AUTH)?;
            let size = state
                .read_message(&wire[..n], &mut plain)
                .map_err(|_| AUTH)?;
            if size != 0 {
                return Err(AUTH);
            }
        }
    }
    let mut transport = state.into_transport_mode().map_err(|_| AUTH)?;
    // Confirm both parties hold the current transport keys before reporting
    // a live connection. An incomplete handshake consumes no online seat.
    if client {
        let n = transport
            .write_message(HELLO, &mut wire[2..])
            .map_err(|_| AUTH)?;
        output(stream, &mut wire, n).await.map_err(|_| AUTH)?;
    }
    let n = input(stream, &mut wire[..256]).await.map_err(|_| AUTH)?;
    let n = transport
        .read_message(&wire[..n], &mut plain)
        .map_err(|_| AUTH)?;
    let expected = if client { WELCOME } else { HELLO };
    if &plain[..n] != expected {
        return Err(AUTH);
    }
    let seat = seats
        .try_acquire_owned()
        .map_err(|_| "当前分享的连接数已达上限")?;
    if !client {
        let n = transport
            .write_message(WELCOME, &mut wire[2..])
            .map_err(|_| AUTH)?;
        output(stream, &mut wire, n).await.map_err(|_| AUTH)?;
    }
    Ok(Session {
        state: Mutex::new(transport),
        _seat: seat,
    })
}

/// Each direction reuses one ciphertext buffer. The short lock is always
/// released before awaiting a socket, so a slow write cannot block reads.
pub struct Records(Vec<u8>);

impl Records {
    pub fn new() -> Self {
        Self(vec![0; CIPHER + 2])
    }

    pub async fn send(
        &mut self,
        session: &Session,
        sink: &mut (impl AsyncWrite + Unpin),
        data: &[u8],
    ) -> WireResult<()> {
        let n = lock(&session.state)
            .write_message(data, &mut self.0[2..])
            .map_err(|_| INVALID)?;
        output(sink, &mut self.0, n).await
    }

    pub async fn receive(
        &mut self,
        session: &Session,
        source: &mut (impl AsyncRead + Unpin),
        data: &mut [u8],
    ) -> WireResult<usize> {
        let n = input(source, &mut self.0[..CIPHER]).await?;
        lock(&session.state)
            .read_message(&self.0[..n], data)
            .map_err(|_| INVALID)
    }
}
