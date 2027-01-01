//! Measure only true acknowledgements. Neither a socket write nor an empty
//! send queue establishes which pixels a remote document has accepted.
use super::*;

const LIMIT:usize=256;
struct Waiting{
    probe:Probe,
    through:u64,
    // Stable device numbers are used only within this worker. Nothing
    // identifying a link or a document enters the diagnostic mailbox.
    peers:Vec<u64>,
}
#[derive(Default)]
pub(super) struct Waiters(VecDeque<Waiting>);
impl State{
    pub(super) fn issued(&self)->u64{
        match self{Self::Host(h)=>h.revision(),Self::Guest(r)=>r.diagnostic_sequences().0}
    }
}
impl Waiters{
    pub(super) fn edited(&mut self,probe:Probe,before:u64,state:&State,accepted:bool,devices:impl Iterator<Item=u64>){
        if !probe.current(){return;}
        if !accepted{probe.finish(Outcome::Rejected);return;}
        let through=state.issued();
        if through<=before{probe.finish(Outcome::NoOperation);return;}
        let peers:Vec<_>=devices.collect();
        if peers.is_empty(){probe.finish(Outcome::NoPeer);return;}
        self.0.retain(|p|p.probe.current());
        if self.0.len()>=LIMIT&&let Some(first)=self.0.pop_front(){
            first.probe.finish(Outcome::Overflow);
        }
        self.0.push_back(Waiting{probe,through,peers});
    }
    fn update(&mut self,mut complete:impl FnMut(&mut Waiting)->Option<Outcome>){
        for _ in 0..self.0.len(){
            let Some(mut item)=self.0.pop_front()else{break;};
            if !item.probe.current(){continue;}
            if let Some(outcome)=complete(&mut item){item.probe.finish(outcome);}
            else{self.0.push_back(item);}
        }
    }
    pub(super) fn received(&mut self,device:u64,state:&State){
        if self.0.is_empty(){return;}
        let through=match state{
            State::Host(h)=>h.verified_acknowledgement(device),
            State::Guest(r)=>Some(r.diagnostic_sequences().1),
        };
        let Some(through)=through else{return;};
        self.update(|item|{
            if item.through>through{return None;}
            let index=item.peers.iter().position(|&peer|peer==device)?;
            item.peers.swap_remove(index);
            if !item.peers.is_empty(){return None;}
            Some(if state.host(){Outcome::HostConfirmed}else{Outcome::GuestConfirmed})
        });
    }
    pub(super) fn detach(&mut self,device:u64){
        self.update(|item|item.peers.contains(&device).then_some(Outcome::Disconnected));
    }
    pub(super) fn retire(&mut self){
        self.update(|_|Some(Outcome::Retired));
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::paint::diagnostics::network::Inbox;
    use mousedraw_canvas::Depth;
    use mousedraw_coop::DEFAULT_BUDGET;
    fn host()->State{
        let d=Document::new(32,32,Depth::Sixteen).unwrap();
        State::Host(Box::new(Authority::new(11,1,d,DEFAULT_BUDGET).unwrap()))
    }
    fn attach(h:&mut State,id:u64)->Replica{
        let State::Host(h)=h else{unreachable!()};
        let mut r=Replica::new(id,DEFAULT_BUDGET).unwrap();
        h.receive(id,r.connect()).unwrap();
        settle(h,&mut r);
        assert!(r.ready());
        r
    }
    fn settle(h:&mut Authority,r:&mut Replica){
        for _ in 0..12{
            let mut any=false;
            for msg in h.drain(r.device()){r.receive(msg).unwrap();any=true;}
            for msg in r.drain(){h.receive(r.device(),msg).unwrap();any=true;}
            if !any{return;}
        }
        panic!("finite synthetic reconciliation expected");
    }
    fn mark(state:&mut State,point:u32)->u64{
        let prior=state.issued();
        let before=state.shared_doc().unwrap();
        let mut next=(*before).clone();
        next.active_mut().pixels.row_mut(point,2,32)[0]=[225,9999,333,65535];
        state.mark(&before,Arc::new(next),None).unwrap();
        assert!(state.issued()>prior);
        prior
    }
    #[test]
    fn two_peer_host_latency_requires_both_matching_confirmations(){
        let mut h=host();
        let mut a=attach(&mut h,2);
        let mut b=attach(&mut h,3);
        let mut source=Inbox::default();
        let mut observations=Waiters::default();
        let before=mark(&mut h,3);
        observations.edited(source.issue(Mode::Stroke).unwrap(),before,&h,true,[2,3].into_iter());
        observations.received(2,&h);
        observations.received(3,&h);
        assert_eq!(observations.0.len(),1);
        if let State::Host(host)=&mut h{settle(host,&mut a);}
        observations.received(2,&h);
        observations.received(2,&h);
        assert_eq!(observations.0.front().unwrap().peers,vec![3]);
        // A later revision also confirms the earlier one. Stale receipts
        // from the first peer must never satisfy the second operation.
        let prior=mark(&mut h,4);
        observations.edited(source.issue(Mode::Stroke).unwrap(),prior,&h,true,[2,3].into_iter());
        observations.received(2,&h);
        if let State::Host(host)=&mut h{settle(host,&mut b);}
        observations.received(3,&h);
        assert_eq!(observations.0.len(),1);
        observations.detach(2);
        assert!(observations.0.is_empty());
        observations.edited(source.issue(Mode::Live).unwrap(),h.issued(),&h,true,[2].into_iter());
        observations.edited(source.issue(Mode::Live).unwrap(),prior,&h,true,std::iter::empty());
        let totals=source.test_report();
        assert_eq!(totals["host_to_all_peers"][1]["n"],1);
        assert_eq!(totals["disconnected"],1);
        assert_eq!(totals["no_operation"],1);
        assert_eq!(totals["no_peer"],1);
        assert_eq!(totals["open_at_stop"],0);
    }
    #[test]
    fn guest_delivery_is_not_confirmation_and_retirement_is_not_a_commit(){
        let mut h=host();
        let mut guest=State::Guest(Box::new(attach(&mut h,9)));
        let mut source=Inbox::default();
        let mut observations=Waiters::default();
        let before=mark(&mut guest,1);
        observations.edited(source.issue(Mode::Live).unwrap(),before,&guest,true,[1].into_iter());
        let State::Host(host)=&mut h else{unreachable!()};
        if let State::Guest(g)=&mut guest{
            for msg in g.drain(){host.receive(g.device(),msg).unwrap();}
        }
        assert_eq!(host.revision(),1);
        observations.received(1,&guest);
        assert_eq!(observations.0.len(),1);
        if let State::Guest(g)=&mut guest{settle(host,g);}
        observations.received(1,&guest);
        observations.received(1,&guest);
        assert!(observations.0.is_empty());
        let second=mark(&mut guest,2);
        observations.edited(source.issue(Mode::Live).unwrap(),second,&guest,true,[1].into_iter());
        if let State::Guest(g)=&mut guest{
            g.accept_authority().unwrap();
            observations.retire();
            settle(host,g);
            assert_eq!(g.diagnostic_sequences(),(2,2));
        }
        observations.received(1,&guest);
        let totals=source.test_report();
        assert_eq!(totals["guest_to_authority"][0]["n"],1);
        assert_eq!(totals["retired"],1);
        assert_eq!(totals["open_at_stop"],0);
        assert_eq!(host.revision(),1);
    }
}
