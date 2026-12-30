//! Per-connection relay for an existing authenticated drive. The caller owns
//! the transport. This module never opens a listener, dials a peer, or restores
//! a permission after reconnect. No network message can approve a paid task.
mod codec;
mod frame;
mod guest;
mod server;
#[cfg(test)]
mod tests;

pub(crate) use guest::Remote;
pub use server::{Review,Stage,Receipt};
use crate::{Client,MIB,Result};
use frame::{Frame,Inbox,Outbox,OFFER,REVOKE,READ,GENERATE,RESULT,PROGRESS,CANCEL};
use std::{
    sync::{Arc,Mutex,atomic::{AtomicBool,Ordering},mpsc::{self,Receiver,SyncSender}},
    time::{Duration,Instant},
};

const INVALID:&str="Rat 共享消息不完整或版本不兼容";
const CLOSED:&str="电脑的 Rat 共享已关闭。若已确认生成，请先核对原任务，避免重复计费";
const LARGE:&str="共享任务超出本次连接可用的内存或传输预算";
const BUSY:&str="Rat 共享正在处理其他请求，请稍候";
const LIMIT:usize=49*MIB;
const INDEX:usize=16*MIB;

fn number()->Result<u64>{
    let mut n=[0;8];
    getrandom::fill(&mut n).map_err(|_|"无法创建本次授权标识")?;
    Ok(u64::from_le_bytes(n).max(1))
}
fn budget(v:usize)->Result<usize>{
    if v<MIB{return Err(LARGE.into())}
    Ok(v.min(LIMIT))
}
enum Role{
    Host(Box<server::Host>),
    Guest(Box<guest::Guest>),
    Closed,
}
/// Bind to a single authenticated peer. Drop on detach, revocation or protocol
/// error. Fresh grants use a new namespace even on the very same connection.
pub struct Bridge{
    grant:u64,
    cap:usize,
    out:Outbox,
    inbox:Inbox,
    role:Role,
}

impl Bridge{
    /// Called exclusively by the local permission UI.
    pub fn host(service:&Client,limit:usize)->Result<Self>{
        let grant=number()?;
        let cap=budget(limit)?;
        let host=server::Host::new(service.local()?);
        let mut out=Outbox::default();
        out.control(grant,OFFER,0,&(cap as u32).to_le_bytes())?;
        Ok(Self{grant,cap,out,inbox:Inbox::default(),role:Role::Host(Box::new(host))})
    }
    pub fn is_offer(packet:&[u8])->bool{
        Frame::decode(packet).is_ok_and(|p|p.kind==OFFER)
    }
    /// Called only for an offer coming from the paired computer.
    pub fn guest(offer:&[u8],limit:usize)->Result<Self>{
        let f=Frame::decode(offer)?;
        if f.kind!=OFFER{return Err(INVALID.into())}
        let peer_cap=u32::from_le_bytes(f.bytes.try_into().map_err(|_|INVALID)?)as usize;
        let cap=budget(limit.min(peer_cap))?;
        Ok(Self{grant:f.grant,cap,out:Outbox::default(),inbox:Inbox::default(),
            role:Role::Guest(Box::new(guest::Guest::new(cap)))})
    }
    pub fn client(&self)->Option<Client>{
        match &self.role{Role::Guest(g)=>Some(g.client()),_=>None}
    }
    pub fn review(&self)->Option<&Review>{
        match &self.role{Role::Host(h)=>h.review(),_=>None}
    }
    pub fn receipt(&self)->Option<&Receipt>{
        match &self.role{Role::Host(h)=>h.receipt.as_ref(),_=>None}
    }
    pub fn decide(&mut self,nonce:u64,approved:bool)->Result<()>{
        match &mut self.role{Role::Host(h)=>h.decide(nonce,approved),_=>Err(CLOSED.into())}
    }
    pub fn is_closed(&self)->bool{matches!(&self.role,Role::Closed)}
    fn stop(&mut self){
        self.role=Role::Closed;
        self.out=Outbox::default();
        self.inbox=Inbox::default();
    }
    /// Cancels background work before returning the sole revocation frame.
    pub fn revoke(&mut self)->Vec<u8>{
        self.stop();
        frame::control(self.grant,REVOKE,0,&[])
    }
    pub fn receive(&mut self,packet:&[u8])->Result<()>{
        let r=self.receive_one(packet);
        if r.is_err(){self.stop()}
        r
    }
    fn receive_one(&mut self,packet:&[u8])->Result<()>{
        let f=Frame::decode(packet)?;
        if f.grant!=self.grant{return Ok(())}
        if f.kind==REVOKE{self.stop();return Ok(())}
        if f.total>self.cap{return Err(LARGE.into())}
        match (&mut self.role,f.kind){
            (Role::Host(host),CANCEL)=>{
                self.inbox.aborted(f.seq);
                host.cancel(f.seq);
            }
            (Role::Host(host),READ|GENERATE)=>{
                if f.offset==0{host.reserve(f.seq)?;}
                if let Some(body)=self.inbox.push(&f,self.cap)?{
                    host.start(f.seq,f.kind==GENERATE,body,self.cap,&mut self.out)?;
                }
            }
            (Role::Guest(guest),PROGRESS)=>guest.progress(f.seq,f.bytes[0]),
            (Role::Guest(guest),RESULT)=>{
                if guest.waiting(f.seq){
                    if let Some(body)=self.inbox.push(&f,self.cap)?{guest.complete(f.seq,body);}
                }else{self.inbox.aborted(f.seq);}
            }
            _=>return Err(INVALID.into()),
        }
        Ok(())
    }
    /// Nonblocking. Call from the collaboration worker, independent of vsync.
    pub fn tick(&mut self)->Result<()>{
        if self.inbox.stale(){self.stop();return Err("共享图片传输已超时".into())}
        let r=match &mut self.role{
            Role::Host(h)=>h.poll(&mut self.out,self.grant,self.cap),
            Role::Guest(g)=>g.poll(&mut self.out,self.grant,self.cap),
            Role::Closed=>Ok(()),
        };
        if r.is_err(){self.stop();}
        r
    }
    /// Retrieve only as many frames as the transport can accept. The caller
    /// must keep FIFO order and drop the bridge on failed delivery.
    pub fn take_frame(&mut self)->Option<Vec<u8>>{self.out.take(self.grant)}
}
