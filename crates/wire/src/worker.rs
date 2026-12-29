//! Every accepted socket gets an independently timed handshake. The sole
//! accept loop never waits for a client's first packet or UI queue space.

use crate::{
    Access, Event, MAX_PEERS, Mode, Quota, Route, Shared, WireResult, address, framing, lock,
    quota,
    session::{self, Session},
};
use std::{
    io::ErrorKind,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Semaphore, mpsc, oneshot},
    task::JoinSet,
    time::timeout,
};

const CONNECT: Duration = Duration::from_secs(5);
const HANDSHAKE: Duration = Duration::from_secs(5);
const BUSY: &str = "本机接收队列已满，请稍后重试";
const LOST: &str = "当前分享连接已中断";

pub async fn run(mode: Mode, access: Access, state: Arc<Shared>) -> WireResult<()> {
    match mode {
        Mode::Listen(socket) => {
            let listener = TcpListener::from_std(socket).map_err(|_| "无法启动局域网监听")?;
            listen(listener, Arc::new(access), state).await
        }
        Mode::Dial(mut retry) => loop {
            if let Err(e) = dial(&access, &state).await {
                state.busy.store(false, Ordering::Release);
                state
                    .events
                    .send(Event::Failed(e.into()).into())
                    .await
                    .map_err(|_| LOST)?;
            }
            if retry.recv().await.is_none() {
                return Ok(());
            }
        },
    }
}

async fn dial(access: &Access, state: &Shared) -> WireResult<()> {
    let mut socket = timeout(CONNECT, TcpStream::connect(access.target))
        .await
        .map_err(|_| "连接超时，请检查两端所在的局域网")?
        .map_err(|_| "无法连接分享端，请确认分享仍在开启且网络可达")?;
    if !address::allowed(socket.local_addr().map_err(|_| LOST)?.ip())
        || socket.peer_addr().map_err(|_| LOST)?.ip() != access.target.ip()
    {
        return Err("连接未使用允许的局域网地址");
    }
    let session = timeout(
        HANDSHAKE,
        session::authenticate(&mut socket, access, true, state.seats.clone()),
    )
    .await
    .map_err(|_| "连接校验超时")??;
    serve(socket, session, state, true).await
}

async fn listen(listener: TcpListener, access: Arc<Access>, state: Arc<Shared>) -> WireResult<()> {
    let handshakes = Arc::new(Semaphore::new(MAX_PEERS));
    let mut tasks = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            outcome = tasks.join_next(), if !tasks.is_empty() => {
                if outcome.is_some_and(|result| result.is_err()) {
                    return Err("局域网任务异常，已停止分享");
                }
            }
            incoming = listener.accept() => {
                // Even a continuous stream of immediately ready accepts must
                // relinquish the runtime to online writers and shutdown.
                tokio::task::yield_now().await;
                let (mut socket,remote) = match incoming {
                    Ok(value) => value,
                    Err(e) if matches!(e.kind(), ErrorKind::ConnectionAborted | ErrorKind::ConnectionReset |
                        ErrorKind::Interrupted | ErrorKind::WouldBlock) => continue,
                    Err(_) => return Err("监听连接失败，已停止分享"),
                };
                if !address::allowed(remote.ip()) || state.seats.available_permits() == 0 ||
                    state.events.capacity() < 2 * MAX_PEERS
                {
                    continue;
                }
                let Ok(slot) = handshakes.clone().try_acquire_owned() else { continue; };
                let credentials = access.clone();
                let shared = state.clone();
                tasks.spawn(async move {
                    let auth = session::authenticate(&mut socket, &credentials, false, shared.seats.clone());
                    let Ok(Ok(session)) = timeout(HANDSHAKE, auth).await else {
                        // No incoming authentication error is forwarded into
                        // the user's event stream or persisted anywhere.
                        return;
                    };
                    drop(slot);
                    drop(credentials);
                    let _ = serve(socket, session, &shared, false).await;
                });
            }
        }
    }
}

async fn serve(
    mut stream: TcpStream,
    session: Session,
    state: &Shared,
    client: bool,
) -> WireResult<()> {
    // Reserve both lifecycle slots before exposing the peer. A slow
    // application can fill its data budget without hiding disconnection.
    let online = state.events.clone().try_reserve_owned().map_err(|_| BUSY)?;
    let offline = state.events.clone().try_reserve_owned().map_err(|_| BUSY)?;
    let peer = state
        .next
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .map_err(|_| "连接编号已用尽，请重新开启分享")?;
    let (queue, outgoing) = mpsc::channel(quota::SLOTS);
    let (cancel, closing) = oneshot::channel();
    let route = Route {
        queue,
        cancel,
        quota: Quota::new(&state.sending),
    };
    lock(&state.routes).insert(peer, route);
    let _ = online.send(Event::Connected { peer }.into());

    let (reader, writer) = stream.split();
    let reason = tokio::select! {
        biased;
        _ = closing => "已主动断开",
        result = framing::read(peer, &session, reader, &state.events, Quota::new(&state.receiving)) =>
            result.err().unwrap_or(LOST),
        result = framing::write(&session, writer, outgoing) => result.err().unwrap_or(LOST),
    };
    lock(&state.routes).remove(&peer);
    if client {
        state.busy.store(false, Ordering::Release);
    }
    let _ = offline.send(
        Event::Disconnected {
            peer,
            reason: reason.into(),
        }
        .into(),
    );
    Ok(())
}
