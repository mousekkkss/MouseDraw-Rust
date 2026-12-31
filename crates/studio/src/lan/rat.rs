//! Optional service on the already paired transport. Permissions last for one
//! physical link only. Drawing, file exchange and compute grants are separate.
use super::{Cmd,Lan,Result,packet::{Link,RAT}};
use mousedraw_generation::rat::{Client,relay::{Bridge,Review,Receipt,Stage}};
use mousedraw_wire::Peer;
use std::{collections::BTreeMap,sync::{Arc,atomic::{AtomicBool,Ordering}}};

const LOST:&str="目标设备已离线或未声明 Rat 支持";
const CLOSED:&str="此 Rat 授权已失效，请重新选择设备";
type Links=BTreeMap<Peer,Link>;

#[derive(Clone)]
pub(super) struct Service{
    client:Client,
    valid:Arc<AtomicBool>,
}
impl Service{
    fn valid(&self)->bool{self.valid.load(Ordering::Acquire)}
}
pub(super) enum Action{
    Offer(Peer,Service),
    Revoke(Peer),
    Decide(Peer,u64,bool),
}
#[derive(Clone)]
struct Remote(Client);
impl PartialEq for Remote{
    fn eq(&self,other:&Self)->bool{self.0.same_instance(&other.0)}
}
#[derive(Clone,Default,PartialEq)]
pub(super) struct Snapshot{
    pub eligible:Vec<Peer>,
    pub peer:Option<Peer>,
    pub review:Option<Arc<Review>>,
    pub receipt:Option<Receipt>,
    remote:Option<Remote>,
}
impl Snapshot{
    pub fn may_have_submitted(&self)->bool{
        self.receipt.as_ref().is_some_and(|r|matches!(r.stage,Stage::Approved|Stage::Submitting|Stage::Accepted|Stage::CheckService))
    }
}
impl Lan{
    /// Set or clear the service verified by the Windows workbench. A port
    /// change invalidates outstanding authorizations even with a full queue.
    pub fn set_rat_service(&mut self,service:Option<Client>){
        let service=service.filter(|s|!s.is_remote());
        if let (Some(old),Some(next))=(&self.rat_local,&service)&&old.client.same_instance(next){return}
        if let Some(old)=self.rat_local.take(){old.valid.store(false,Ordering::Release)}
        self.rat_local=service.map(|client|Service{client,valid:Arc::new(AtomicBool::new(true))});
    }
    /// Clone freely for background jobs. A clone never transfers to another
    /// connection and cannot submit after the underlying bridge is gone.
    pub fn rat_client(&self)->Option<Client>{
        let s=self.session.as_ref().filter(|s|!s.host&&s.status.online)?;
        s.status.rat.remote.as_ref().map(|c|c.0.clone())
    }
    pub(super) fn rat_port(&self)->Option<u16>{self.rat_local.as_ref()?.client.local_port()}
    pub(super) fn rat_offer(&mut self,peer:Peer)->bool{
        let Some(local)=self.rat_local.clone()else{return false};
        self.command(Cmd::Rat(Action::Offer(peer,local)))
    }
    pub(super) fn rat_revoke(&mut self,peer:Peer)->bool{
        self.command(Cmd::Rat(Action::Revoke(peer)))
    }
    pub(super) fn rat_decide(&mut self,peer:Peer,nonce:u64,allow:bool)->bool{
        self.command(Cmd::Rat(Action::Decide(peer,nonce,allow)))
    }
}

struct Lease{
    peer:Peer,
    device:u64,
    bridge:Bridge,
    service:Option<Service>,
}
impl Lease{
    fn valid(&self,l:&Link)->bool{
        l.device==Some(self.device)&&l.id==self.peer
            &&self.service.as_ref().is_none_or(|s|s.valid()&&l.rat_capable)
    }
    fn stop(&mut self,l:&mut Link){
        l.revoke_rat(self.bridge.revoke());
    }
}

#[derive(Default)]
pub(super) struct Hub{
    active:Option<Lease>,
}
impl Hub{
    pub fn polling(&self)->bool{self.active.is_some()}
    pub fn detach(&mut self,id:Peer){
        if self.active.as_ref().is_some_and(|v|v.peer==id){self.active=None;}
    }
    fn stop(&mut self,links:&mut Links){
        if let Some(mut old)=self.active.take()&&let Some(l)=links.get_mut(&old.peer){old.stop(l)}
    }
    pub fn command(&mut self,cmd:Action,links:&mut Links,budget:usize)->Result<()>{
        match cmd{
            Action::Offer(peer,service)=>{
                if !service.valid(){return Err(CLOSED.into())}
                let device=links.get(&peer).filter(|v|v.rat_capable).and_then(|v|v.device).ok_or(LOST)?;
                if self.active.as_ref().is_some_and(|old|old.peer==peer&&old.device==device&&old.service.as_ref().is_some_and(Service::valid)){
                    return Ok(())
                }
                let bridge=Bridge::host(&service.client,budget)?;
                self.stop(links);
                self.active=Some(Lease{peer,device,service:Some(service),bridge});
            }
            Action::Revoke(id)=>{
                if self.active.as_ref().is_some_and(|v|v.peer==id){self.stop(links);}
            }
            Action::Decide(peer,nonce,approved)=>{
                let l=links.get(&peer).ok_or(LOST)?;
                let Some(active)=self.active.as_mut().filter(|a|a.valid(l))else{return Err(CLOSED.into())};
                active.bridge.decide(nonce,approved)?;
            }
        }
        Ok(())
    }
    pub fn snapshot(&self,links:&Links)->Snapshot{
        let mut status=Snapshot{
            eligible:links.values().filter(|l|l.device.is_some()&&l.rat_capable).map(|l|l.id).collect(),
            ..Default::default()
        };
        if let Some(a)=&self.active{
            status.peer=Some(a.peer);
            status.review=a.bridge.review().cloned().map(Arc::new);
            status.receipt=a.bridge.receipt().cloned();
            status.remote=a.bridge.client().map(Remote);
        }
        status
    }
    pub fn receive(&mut self,l:&mut Link,device:u64,host:bool,limit:usize,bytes:&[u8])->Result<()>{
        if !host&&Bridge::is_offer(bytes){
            let bridge=Bridge::guest(bytes,limit)?;
            l.clear_rat();
            self.active=Some(Lease{peer:l.id,device,bridge,service:None});
            return Ok(())
        }
        let Some(a)=self.active.as_mut().filter(|a|a.valid(l))else{
            // Ignore optional packets sent before a grant or by another peer.
            return Ok(())
        };
        let result=a.bridge.receive(bytes);
        if result.is_err(){
            a.stop(l);
            self.active=None;
        }else if a.bridge.is_closed(){
            l.clear_rat();
            self.active=None;
        }
        result
    }
    pub fn poll(&mut self,links:&mut Links)->Result<()>{
        let Some(a)=self.active.as_mut()else{return Ok(())};
        let Some(l)=links.get_mut(&a.peer)else{
            self.active=None;
            return Ok(())
        };
        if !a.valid(l){
            a.stop(l);
            self.active=None;
            return Ok(())
        }
        let result=(||->Result<()>{
            a.bridge.tick()?;
            // Canvas updates and control traffic always have first use of the
            // link. At most two image pieces wait behind them in this outbox.
            if !l.congested&&l.bytes==0&&(a.service.is_none()||l.announced){
                for _ in 0..2{
                    let Some(frame)=a.bridge.take_frame()else{break};
                    l.enqueue(RAT,frame)?;
                }
            }
            Ok(())
        })();
        if result.is_err(){a.stop(l);self.active=None;}
        result
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use super::super::{Policy,tests::{connected_at,poll}};
    use std::net::TcpListener;

    #[test]
    fn selected_peer_only_and_no_regrant_across_reconnect(){
        // Reserve an empty loopback port. Granting and revoking must not
        // contact any service or initiate a generation.
        let listener=TcpListener::bind(("127.0.0.1",0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let service=Client::new(listener.local_addr().unwrap().port()).unwrap();
        let mut desks=connected_at(2,Policy::default(),None);
        poll(&mut desks,|d|d[0].lan.session.as_ref().unwrap().status.rat.eligible.len()==2);
        assert!(desks.iter().all(|d|d.lan.rat_client().is_none()));
        let peer=desks[0].lan.session.as_ref().unwrap().status.rat.eligible[0];
        assert!(!desks[0].lan.rat_offer(peer));
        desks[0].lan.set_rat_service(Some(service.clone()));
        assert!(desks[0].lan.rat_offer(peer));
        poll(&mut desks,|d|d.iter().filter(|d|d.lan.rat_client().is_some()).count()==1);
        assert!(desks[0].lan.rat_client().is_none());
        let tablet=desks.iter().position(|d|d.lan.rat_client().is_some()).unwrap();
        let remote=desks[tablet].lan.rat_client().unwrap();
        assert!(remote.is_remote());
        assert!(desks.iter().all(|d|!d.lan.session.as_ref().unwrap().status.allowed));
        desks[0].lan.set_rat_service(None);
        poll(&mut desks,|d|d.iter().all(|d|d.lan.rat_client().is_none()));
        assert!(remote.health(&||false).is_err());
        desks[0].lan.set_rat_service(Some(service));
        assert!(desks[0].lan.rat_offer(peer));
        poll(&mut desks,|d|d[tablet].lan.rat_client().is_some());
        assert!(desks[tablet].lan.command(Cmd::Break));
        poll(&mut desks,|d|d[0].lan.session.as_ref().unwrap().status.connected==1);
        poll(&mut desks,|d|d[0].lan.session.as_ref().unwrap().status.rat.eligible.len()==2);
        assert!(desks.iter().all(|d|d.lan.rat_client().is_none()));
        assert!(listener.accept().is_err_and(|e|e.kind()==std::io::ErrorKind::WouldBlock));
    }
}
