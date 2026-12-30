//! Local-only, single-use observations. These never form part of a wire
//! command. A fresh bounded mailbox per recording precludes late packets
//! from contaminating a subsequent run.
use super::{Monitor,matrix::Series};
use mousedraw_coop::Mode;
use serde::Serialize;
use std::{
    sync::{Arc,Weak,atomic::{AtomicUsize,Ordering},mpsc::{self,Receiver,SyncSender}},
    time::{Duration,Instant},
};

pub(crate) enum Outcome{
    HostConfirmed,GuestConfirmed,NoPeer,NoOperation,Rejected,Superseded,Disconnected,Retired,Overflow,
}
const CAP:usize=256;
struct Record{outcome:Outcome,mode:Mode,elapsed:Duration}
struct Pipe{
    tx:SyncSender<Record>,
    dropped:AtomicUsize,
}
pub(crate) struct Probe{
    pipe:Weak<Pipe>,
    mode:Mode,
    at:Instant,
}
impl Probe{
    pub(crate) fn current(&self)->bool{self.pipe.strong_count()>0}
    pub(crate) fn finish(self,outcome:Outcome){
        let Some(pipe)=self.pipe.upgrade()else{return;};
        let elapsed=self.at.elapsed();
        if pipe.tx.try_send(Record{outcome,elapsed,mode:self.mode}).is_err(){
            pipe.dropped.fetch_add(1,Ordering::Relaxed);
        }
    }
}
#[derive(Default,Serialize)]
pub(super) struct Totals{
    pub requested:u64,
    pub resolved:u64,
    pub no_peer:u64,
    pub no_operation:u64,
    pub rejected:u64,
    pub superseded:u64,
    pub disconnected:u64,
    pub retired:u64,
    pub overflow:u64,
    pub mailbox_dropped:u64,
    pub open_at_stop:u64,
    pub host_to_all_peers:[Series;5],
    pub guest_to_authority:[Series;5],
}
impl Totals{
    fn add(&mut self,sample:Record){
        self.resolved+=1;
        let i=match sample.mode{Mode::Live=>0,Mode::Stroke=>1,Mode::Interval=>2,Mode::Manual=>3,Mode::Once=>4};
        match sample.outcome{
            Outcome::HostConfirmed=>self.host_to_all_peers[i].record(sample.elapsed),
            Outcome::GuestConfirmed=>self.guest_to_authority[i].record(sample.elapsed),
            Outcome::NoPeer=>self.no_peer+=1,
            Outcome::NoOperation=>self.no_operation+=1,
            Outcome::Rejected=>self.rejected+=1,
            Outcome::Superseded=>self.superseded+=1,
            Outcome::Disconnected=>self.disconnected+=1,
            Outcome::Retired=>self.retired+=1,
            Outcome::Overflow=>self.overflow+=1,
        }
    }
}
pub(crate) struct Inbox{
    live:Option<(Arc<Pipe>,Receiver<Record>)>,
    pub(super) totals:Totals,
}
impl Default for Inbox{
    fn default()->Self{
        let (tx,rx)=mpsc::sync_channel(CAP);
        Self{live:Some((Arc::new(Pipe{tx,dropped:AtomicUsize::new(0)}),rx)),totals:Totals::default()}
    }
}
impl Inbox{
    pub(crate) fn issue(&mut self,mode:Mode)->Option<Probe>{
        let (pipe,_)=self.live.as_ref()?;
        self.totals.requested+=1;
        Some(Probe{pipe:Arc::downgrade(pipe),mode,at:Instant::now()})
    }
    pub(super) fn drain(&mut self){
        if let Some((pipe,rx))=self.live.as_ref(){
            for sample in rx.try_iter().take(CAP){self.totals.add(sample);}
            self.totals.mailbox_dropped=pipe.dropped.load(Ordering::Relaxed) as u64;
        }
    }
    pub(super) fn stop(&mut self){
        self.drain();
        self.live=None;
        let q=&mut self.totals;
        q.open_at_stop=q.requested.saturating_sub(q.resolved+q.mailbox_dropped);
    }
    #[cfg(test)]
    pub(crate) fn test_report(mut self)->serde_json::Value{
        self.stop();
        serde_json::to_value(self.totals).unwrap()
    }
}
impl Monitor{
    pub(crate) fn lan(&mut self,mode:Mode)->Option<Probe>{
        self.session()?.network.issue(mode)
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn mailbox_overflow_and_late_acknowledgements_do_not_fabricate_timings(){
        let mut inbox=Inbox::default();
        let late=inbox.issue(Mode::Manual).unwrap();
        for _ in 0..CAP+10{
            inbox.issue(Mode::Live).unwrap().finish(Outcome::GuestConfirmed);
        }
        inbox.drain();
        inbox.issue(Mode::Stroke).unwrap().finish(Outcome::HostConfirmed);
        inbox.issue(Mode::Manual).unwrap().finish(Outcome::Retired);
        inbox.stop();
        assert!(!late.current());
        late.finish(Outcome::GuestConfirmed);
        let q=&inbox.totals;
        assert_eq!(q.mailbox_dropped,10);
        assert_eq!(q.open_at_stop,1);
        assert_eq!(q.retired,1);
        assert_eq!(q.host_to_all_peers[1].n,1);
        assert_eq!(q.guest_to_authority[0].n,CAP as u64);
        assert_eq!(q.guest_to_authority[3].n,0);
    }
}
