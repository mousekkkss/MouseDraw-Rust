use super::{codec::{self,Answer,Query},*};
use crate::{Job,client::{Local,identifier},flow,stopped};
use std::{collections::BTreeMap,thread};

const DECLINE:&str="电脑未确认本次生成，未发送付费请求";
const EXPIRE:Duration=Duration::from_secs(90);

/// Identity of the exact immutable request held by the computer. The approval
/// nonce never goes onto the network and is consumed by a local decision.
#[derive(Clone,PartialEq,Eq)]
pub struct Review{
    pub nonce:u64,
    pub reference:String,
    pub workflow:String,
    pub model:String,
    pub mode:String,
    pub width:u32,
    pub height:u32,
    pub samples:u32,
    pub steps:u32,
    pub seed:u32,
    pub refs:usize,
    pub loras:usize,
    pub prompt:String,
}
#[derive(Clone,Copy,PartialEq,Eq)]
pub enum Stage{
    Review,
    Approved,
    Submitting,
    Accepted,
    Returned,
    Declined,
    CheckService,
}
#[derive(Clone,PartialEq,Eq)]
pub struct Receipt{
    pub reference:String,
    pub stage:Stage,
}
struct Pending{
    when:Instant,
    seq:u64,
    decision:SyncSender<bool>,
    review:Review,
}
enum Update{
    Ask(Box<Pending>),
    Progress(u8),
    Finished(Result<Vec<u8>>),
}
struct Worker{
    paid:bool,
    stop:Arc<AtomicBool>,
    events:Receiver<Update>,
}
impl Drop for Worker{
    fn drop(&mut self){self.stop.store(true,Ordering::Release)}
}
pub(super) struct Host{
    client:Local,
    high:u64,
    running:BTreeMap<u64,Worker>,
    pending:Option<Pending>,
    pub receipt:Option<Receipt>,
}
impl Host{
    pub fn new(client:Local)->Self{
        Self{client,high:0,running:BTreeMap::new(),pending:None,receipt:None}
    }
    pub fn reserve(&mut self,seq:u64)->Result<()>{
        // Consume the sequence before even buffering the job. Duplicated,
        // delayed and reordered requests are never eligible for another run.
        if seq<=self.high{return Err(INVALID.into())}
        self.high=seq;
        Ok(())
    }
    pub fn start(&mut self,seq:u64,paid:bool,body:Vec<u8>,cap:usize,out:&mut Outbox)->Result<()>{
        if self.running.values().any(|v|v.paid==paid){
            return reject(out,seq,BUSY,cap)
        }
        let client=self.client.clone();
        let (tx,events)=mpsc::sync_channel(16);
        let stop=Arc::new(AtomicBool::new(false));
        let cancelled=stop.clone();
        thread::Builder::new().name("rat-authorized".into()).spawn(move||{
            let job=Work{client,seq,cap,tx,cancelled};
            let result=job.handle(body,paid);
            let _=job.tx.try_send(Update::Finished(result));
        }).map_err(|_|BUSY)?;
        self.running.insert(seq,Worker{paid,stop,events});
        Ok(())
    }
    pub fn review(&self)->Option<&Review>{
        self.pending.as_ref().map(|v|&v.review)
    }
    pub fn decide(&mut self,nonce:u64,approved:bool)->Result<()>{
        let Some(p)=&self.pending else{return Err(DECLINE.into())};
        if p.review.nonce!=nonce{return Err(DECLINE.into())}
        let p=self.pending.take().ok_or(DECLINE)?;
        let accept=approved&&p.when.elapsed()<EXPIRE&&self.running.get(&p.seq).is_some_and(|w|!w.stop.load(Ordering::Acquire));
        p.decision.try_send(accept).map_err(|_|DECLINE)?;
        self.mark(if accept{Stage::Approved}else{Stage::Declined});
        if approved&&!accept{return Err(DECLINE.into())}
        Ok(())
    }
    fn mark(&mut self,next:Stage){
        if let Some(receipt)=self.receipt.as_mut(){receipt.stage=next}
    }
    pub fn cancel(&mut self,seq:u64){
        if let Some(w)=self.running.get(&seq){
            w.stop.store(true,Ordering::Release);
            if self.pending.as_ref().is_some_and(|p|p.seq==seq){
                self.pending=None;
                self.mark(Stage::Declined);
            }
        }
    }
    pub fn poll(&mut self,out:&mut Outbox,grant:u64,cap:usize)->Result<()>{
        if let Some(p)=&self.pending&&p.when.elapsed()>=EXPIRE{
            let nonce=p.review.nonce;
            let _=self.decide(nonce,false);
        }
        if self.running.is_empty(){return Ok(())}
        let mut updates=Vec::new();
        for (&seq,w) in &self.running{
            for _ in 0..16{
                let event=match w.events.try_recv(){
                    Ok(u)=>u,
                    Err(mpsc::TryRecvError::Empty)=>break,
                    Err(mpsc::TryRecvError::Disconnected)=>Update::Finished(Err(CLOSED.into())),
                };
                let done=matches!(event,Update::Finished(_));
                updates.push((seq,w.paid,w.stop.load(Ordering::Acquire),event));
                if done{break}
            }
        }
        for (seq,paid,cancelled,update) in updates{
            match update{
                Update::Ask(p)=>{
                    if cancelled||!paid||self.pending.is_some(){continue}
                    self.receipt=Some(Receipt{reference:p.review.reference.clone(),stage:Stage::Review});
                    self.pending=Some(*p);
                    out.control(grant,PROGRESS,seq,&[7])?;
                }
                Update::Progress(stage)=>{
                    if !paid||cancelled{continue}
                    if stage>=28{self.mark(Stage::Accepted)}else{self.mark(Stage::Submitting)}
                    out.control(grant,PROGRESS,seq,&[stage])?;
                }
                Update::Finished(result)=>{
                    self.running.remove(&seq);
                    if paid{
                        self.pending=None;
                        if self.receipt.as_ref().is_some_and(|v|matches!(v.stage,Stage::Approved|Stage::Submitting|Stage::Accepted|Stage::Review)){
                            self.mark(if result.is_ok(){Stage::Returned}else{Stage::CheckService})
                        }
                    }
                    if cancelled{continue}
                    match result{
                        Ok(data)=>out.queue(seq,RESULT,data,cap)?,
                        Err(e)=>reject(out,seq,&e,cap)?,
                    }
                }
            }
        }
        Ok(())
    }
}
fn reject(out:&mut Outbox,seq:u64,msg:&str,cap:usize)->Result<()>{
    let reason=if msg.len()<=640{msg}else{INVALID};
    out.queue(seq,RESULT,codec::pack(&Answer::Declined(reason.into()),[],cap)?,cap)
}

struct Work{
    client:Local,
    seq:u64,
    cap:usize,
    tx:SyncSender<Update>,
    cancelled:Arc<AtomicBool>,
}
impl Work{
    fn stopped(&self)->bool{self.cancelled.load(Ordering::Acquire)}
    fn handle(&self,body:Vec<u8>,paid:bool)->Result<Vec<u8>>{
        let cancel=||self.stopped();
        stopped(&cancel)?;
        let (query,images)=codec::unpack::<Query>(&body)?;
        if let Query::Generate(plan)=query{
            if !paid{return Err(INVALID.into())}
            let job=plan.job(images)?;
            drop(body);
            return self.review_then_run(job)
        }
        if paid||!images.is_empty(){return Err(INVALID.into())}
        match query{
            Query::Health=>{
                let h=self.client.health(&cancel)?;
                codec::pack(&Answer::Health{pid:h.pid,port:h.port,healthy:h.healthy},[],self.cap)
            }
            Query::Catalog{refresh,last}=>{
                if !last.is_empty()&&!codec::token_ok(&last){return Err(INVALID.into())}
                let catalog=self.client.catalog(refresh,&cancel)?;
                if !last.is_empty()&&last==catalog.token{
                    return codec::pack(&Answer::Unchanged,[],self.cap)
                }
                let index=codec::encode(catalog.as_ref(),INDEX.min(self.cap))?;
                codec::pack(&Answer::Catalog,[index.as_slice()],self.cap)
            }
            Query::Preview{token,kind,id,large}=>{
                codec::check_slot(&token,&kind,&id)?;
                let picture=self.client.preview(&token,&kind,&id,large,&cancel)?;
                codec::pack(&Answer::Preview,picture.as_deref(),self.cap)
            }
            Query::Generate(_)=>Err(INVALID.into()),
        }
    }

    fn review_then_run(&self,job:Job)->Result<Vec<u8>>{
        let settings=self.client.review(&job)?;
        let estimate=settings.estimate();
        let workflow=flow(&settings.flow).ok_or(INVALID)?.name.to_owned();
        let attempt=identifier()?;
        let review=Review{
            nonce:number()?,reference:attempt[..8].to_owned(),workflow,model:settings.model,
            width:job.width,height:job.height,seed:job.seed,mode:job.mode.clone(),
            samples:estimate.samples,steps:estimate.steps,refs:job.refs.len(),loras:settings.loras.len(),
            prompt:job.prompt.chars().filter(|c|!c.is_control()).take(240).collect(),
        };
        let (decision,rx)=mpsc::sync_channel(1);
        let when=Instant::now();
        self.tx.try_send(Update::Ask(Box::new(Pending{seq:self.seq,review,decision,when}))).map_err(|_|CLOSED)?;
        loop{
            if self.stopped()||when.elapsed()>=EXPIRE{return Err(DECLINE.into())}
            match rx.recv_timeout(Duration::from_millis(50)){
                Ok(true) if !self.stopped()&&when.elapsed()<EXPIRE=>break,
                Err(mpsc::RecvTimeoutError::Timeout)=>continue,
                _=>return Err(DECLINE.into()),
            }
        }
        // The job has never left this worker. No later peer message can alter
        // the reviewed payload, submission ID, destination or client.
        let mut previous=0;
        let output=self.client.run(job,attempt,&||self.stopped(),&mut |_,v|{
            let step=(v*100.).round()as u8;
            if step>previous{
                let _=self.tx.try_send(Update::Progress(step));
                previous=step;
            }
        })?;
        stopped(&||self.stopped())?;
        codec::pack(&Answer::Pictures(Box::new(output.settings)),output.pictures.iter().map(Vec::as_slice),self.cap)
    }
}
