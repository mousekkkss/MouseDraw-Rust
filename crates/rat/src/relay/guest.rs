use super::{codec::{self,Answer,Plan,Query},*};
use crate::{Catalog,Check,Health,Job,Output,STALE,client::Cache,media,stopped};
use std::collections::{BTreeMap,VecDeque};

enum Reply{
    Progress(u8),
    Data(Vec<u8>),
}
struct Call{
    paid:bool,
    data:Vec<u8>,
    cancelled:Arc<AtomicBool>,
    sender:SyncSender<Reply>,
}
struct Abort(Arc<AtomicBool>);
impl Drop for Abort{
    fn drop(&mut self){self.0.store(true,Ordering::Release);}
}
struct Running<'a>(&'a AtomicBool);
impl Drop for Running<'_>{
    fn drop(&mut self){self.0.store(false,Ordering::Release);}
}
#[derive(Default)]
struct Memory{
    catalog:Option<Arc<Catalog>>,
    images:Cache,
}
struct State{
    channel:SyncSender<Call>,
    open:AtomicBool,
    running:AtomicBool,
    memory:Mutex<Memory>,
    cap:usize,
}
#[derive(Clone)]
pub(crate) struct Remote(Arc<State>);
impl Remote{
    pub fn same(&self,v:&Self)->bool{Arc::ptr_eq(&self.0,&v.0)}
    fn check(&self,cancel:Check<'_>)->Result<()>{
        stopped(cancel)?;
        if self.0.open.load(Ordering::Acquire){Ok(())}else{Err(CLOSED.into())}
    }
    fn exchange(&self,data:Vec<u8>,cancel:Check<'_>,mut progress:Option<&mut dyn FnMut(&str,f32)>)->Result<Vec<u8>>{
        self.check(cancel)?;
        let paid=progress.is_some();
        let (sender,receiver)=mpsc::sync_channel(16);
        let guard=Abort(Arc::new(AtomicBool::new(false)));
        self.0.channel.try_send(Call{paid,data,sender,cancelled:guard.0.clone()}).map_err(|_|BUSY)?;
        let timeout=Duration::from_secs(if paid{29*60}else{150});
        let start=Instant::now();
        if let Some(p)=&mut progress{p("正在向电脑发送待确认任务",0.03);}
        loop{
            self.check(cancel)?;
            if start.elapsed()>timeout{return Err("等待电脑响应超时。请先核对原任务，未自动重发".into())}
            match receiver.recv_timeout(Duration::from_millis(35)){
                Ok(Reply::Data(bytes))=>{
                    self.check(cancel)?;
                    return Ok(bytes)
                }
                Ok(Reply::Progress(step))=>if let Some(p)=&mut progress{
                    let msg=match step{
                        7=>"等待电脑确认图片用途与费用",
                        12=>"电脑正在提交",
                        20=>"等待服务受理",
                        28=>"正在排队",
                        60=>"正在生成",
                        88=>"电脑正在读取原图",
                        _=>continue,
                    };
                    p(msg,f32::from(step)/100.);
                },
                Err(mpsc::RecvTimeoutError::Timeout)=>{}
                Err(mpsc::RecvTimeoutError::Disconnected)=>return Err(CLOSED.into()),
            }
        }
    }
    fn fetch(&self,query:Query,cancel:Check<'_>)->Result<Vec<u8>>{
        self.exchange(codec::pack(&query,[],4096)?,cancel,None)
    }
    fn response(data:&[u8])->Result<(Answer,Vec<&[u8]>)>{
        let (reply,parts)=codec::unpack::<Answer>(data)?;
        if let Answer::Declined(reason)=reply{
            if reason.len()>640||reason.chars().any(char::is_control)||reason.contains("://"){return Err(INVALID.into())}
            return Err(reason)
        }
        Ok((reply,parts))
    }
    pub fn health(&self,cancel:Check<'_>)->Result<Health>{
        let data=self.fetch(Query::Health,cancel)?;
        match Self::response(&data)?{
            (Answer::Health{pid,port,healthy},parts) if parts.is_empty()&&pid!=0&&port>=1024=>Ok(Health{pid,port,healthy}),
            _=>Err(INVALID.into()),
        }
    }
    fn memory(&self)->Result<std::sync::MutexGuard<'_,Memory>>{
        self.0.memory.lock().map_err(|_|CLOSED.into())
    }
    pub fn catalog(&self,refresh:bool,cancel:Check<'_>)->Result<Arc<Catalog>>{
        let known=self.memory()?.catalog.clone();
        let last=known.as_ref().map(|s|s.token.clone()).unwrap_or_default();
        let data=self.fetch(Query::Catalog{refresh,last},cancel)?;
        let (status,parts)=Self::response(&data)?;
        match status{
            Answer::Unchanged if parts.is_empty()=>known.ok_or_else(||INVALID.into()),
            Answer::Catalog if parts.len()==1&&parts[0].len()<=INDEX=>{
                let index:Catalog=serde_json::from_slice(parts[0]).map_err(|_|INVALID)?;
                if !codec::token_ok(&index.token)||index.port<1024||index.flows.is_empty()||index.flows.len()>8
                    ||index.items.len()>32_768||index.flows.iter().any(|f|crate::flow(&f.id).is_none()
                        ||!crate::settings::valid_id(&f.model)||[&f.clip,&f.vae].into_iter().any(|v|!v.is_empty()&&!crate::settings::valid_id(v)))
                    ||index.items.iter().any(|e|codec::check_slot(&index.token,&e.kind,&e.id).is_err()||e.name.len()>600
                        ||e.words.len()>32||e.supported.len()>10||e.words.iter().any(|s|s.len()>480)){
                    return Err(INVALID.into())
                }
                self.check(cancel)?;
                let catalog=Arc::new(index);
                let mut memory=self.memory()?;
                memory.images=Cache::default();
                memory.catalog=Some(catalog.clone());
                Ok(catalog)
            }
            _=>Err(INVALID.into()),
        }
    }
    pub fn preview(&self,token:&str,kind:&str,id:&str,large:bool,cancel:Check<'_>)->Result<Option<Arc<[u8]>>>{
        self.check(cancel)?;
        codec::check_slot(token,kind,id)?;
        let key=(format!("{kind}:{id}"),large);
        {
            let mut memory=self.memory()?;
            let catalog=memory.catalog.as_ref().filter(|c|c.token==token).ok_or(STALE)?;
            if !catalog.items.iter().any(|e|e.preview&&e.id==id&&e.kind==kind){return Ok(None)}
            if let Some(data)=memory.images.find(&key){return Ok(Some(data))}
        }
        let data=self.fetch(Query::Preview{token:token.into(),kind:kind.into(),id:id.into(),large},cancel)?;
        let (answer,parts)=Self::response(&data)?;
        if !matches!(answer,Answer::Preview)||parts.len()>1{return Err(INVALID.into())}
        let Some(&bytes)=parts.first()else{return Ok(None)};
        if bytes.len()>if large{6*MIB}else{2*MIB}||media::inspect(bytes)?.1>if large{16_777_216}else{4_194_304}{
            return Err(LARGE.into())
        }
        let mut mem=self.memory()?;
        if mem.catalog.as_ref().is_none_or(|c|c.token!=token){return Err(STALE.into())}
        let image=Arc::<[u8]>::from(bytes);
        mem.images.store(key,image.clone());
        Ok(Some(image))
    }
    pub fn run(&self,job:Job,cancel:Check<'_>,progress:&mut dyn FnMut(&str,f32))->Result<Output>{
        self.check(cancel)?;
        if self.0.running.swap(true,Ordering::AcqRel){return Err(BUSY.into())}
        let _guard=Running(&self.0.running);
        let c=self.memory()?.catalog.clone().filter(|c|c.token==job.token).ok_or(STALE)?;
        c.check(&job.settings)?;
        let flow=job.settings.flow.clone();
        let wire=Plan::serialize(job,self.0.cap)?;
        let data=self.exchange(wire,cancel,Some(progress))?;
        let (Answer::Pictures(settings),parts)=Self::response(&data)? else{return Err(INVALID.into())};
        codec::output(*settings,parts,&flow)
    }
}

pub(super) struct Guest{
    remote:Remote,
    receiver:Receiver<Call>,
    waiting:BTreeMap<u64,Call>,
    queue:VecDeque<Call>,
    serial:u64,
}
impl Guest{
    pub fn new(cap:usize)->Self{
        let (channel,receiver)=mpsc::sync_channel(8);
        Self{remote:Remote(Arc::new(State{channel,open:AtomicBool::new(true),running:AtomicBool::new(false),
            memory:Mutex::default(),cap})),receiver,waiting:BTreeMap::new(),queue:VecDeque::new(),serial:0}
    }
    pub fn client(&self)->Client{Client::remote(self.remote.clone())}
    pub fn waiting(&self,id:u64)->bool{self.waiting.contains_key(&id)}
    pub fn complete(&mut self,id:u64,body:Vec<u8>){
        if let Some(call)=self.waiting.remove(&id){
            let _=call.sender.try_send(Reply::Data(body));
        }
    }
    pub fn progress(&self,id:u64,value:u8){
        if let Some(call)=self.waiting.get(&id)&&call.paid{
            let _=call.sender.try_send(Reply::Progress(value));
        }
    }
    pub fn poll(&mut self,out:&mut Outbox,grant:u64,cap:usize)->Result<()>{
        let mut cancelled=Vec::new();
        self.waiting.retain(|&id,c|{
            if c.cancelled.load(Ordering::Acquire){cancelled.push(id);false}else{true}
        });
        for id in cancelled{out.control(grant,CANCEL,id,&[])?;}
        while self.queue.len()<8&&let Ok(call)=self.receiver.try_recv(){self.queue.push_back(call);}
        self.queue.retain(|c|!c.cancelled.load(Ordering::Acquire));
        // Keep model browsing responsive during the independent generation.
        for paid in [true,false]{
            if self.waiting.values().any(|c|c.paid==paid){continue}
            let Some(pos)=self.queue.iter().position(|c|c.paid==paid)else{continue};
            let mut call=self.queue.remove(pos).ok_or(INVALID)?;
            self.serial=self.serial.checked_add(1).ok_or(INVALID)?;
            out.queue(self.serial,if paid{GENERATE}else{READ},std::mem::take(&mut call.data),cap)?;
            self.waiting.insert(self.serial,call);
        }
        Ok(())
    }
}
impl Drop for Guest{
    fn drop(&mut self){self.remote.0.open.store(false,Ordering::Release)}
}
