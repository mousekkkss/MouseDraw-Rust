use crate::{catalog,graph::Graph,http::{Http,Issue},media,task,Catalog,Check,FLOWS,Flow,Job,MIB,Output,Result,STALE,Settings,stopped};
use serde_json::{Value,json};
use std::{
    collections::{HashMap,VecDeque},
    sync::{Arc,Mutex,MutexGuard,atomic::{AtomicBool,AtomicUsize,Ordering}},
    time::{Duration,Instant},
};

#[derive(Clone,Copy,PartialEq,Eq)]
pub struct Health{
    pub pid:u64,
    pub port:u16,
    pub healthy:bool,
}
#[derive(Clone)]
pub struct Client(Backend);
#[derive(Clone)]
enum Backend{
    Local(Local),
    Shared(crate::relay::Remote),
}
#[derive(Clone)]
pub(crate) struct Local(Arc<Shared>);
struct Shared{
    http:Http,
    loading:AtomicBool,
    running:AtomicBool,
    previewing:AtomicUsize,
    cache:Mutex<Cache>,
}
struct Snapshot{
    pid:u64,
    created:Instant,
    catalog:Arc<Catalog>,
    paths:catalog::Names,
    graphs:HashMap<String,Graph>,
}
#[derive(Default)]
pub(crate) struct Cache{
    data:Option<Arc<Snapshot>>,
    stale:bool,
    previews:VecDeque<((String,bool),Arc<[u8]>)>,
}
impl Cache{
    pub fn find(&mut self,key:&(String,bool))->Option<Arc<[u8]>>{
        let index=self.previews.iter().position(|(k,_)|k==key)?;
        let entry=self.previews.remove(index)?;
        let bytes=entry.1.clone();
        self.previews.push_front(entry);
        Some(bytes)
    }
    pub fn store(&mut self,key:(String,bool),data:Arc<[u8]>){
        self.previews.retain(|(k,_)|*k!=key);
        self.previews.push_front((key,data));
        let mut total:usize=self.previews.iter().map(|(_,v)|v.len()).sum();
        while total>24*MIB||self.previews.len()>128{
            if let Some((_,removed))=self.previews.pop_back(){total-=removed.len()}else{break}
        }
    }
}

struct Gate<'a>(&'a AtomicBool);
impl<'a> Gate<'a>{
    fn enter(flag:&'a AtomicBool,msg:&str)->Result<Self>{
        if flag.swap(true,Ordering::AcqRel){Err(msg.into())}else{Ok(Self(flag))}
    }
}
impl Drop for Gate<'_>{
    fn drop(&mut self){self.0.store(false,Ordering::Release)}
}
struct Permit<'a>(&'a AtomicUsize);
impl Drop for Permit<'_>{
    fn drop(&mut self){self.0.fetch_sub(1,Ordering::Release);}
}

pub(crate) fn identifier()->Result<String>{
    let mut bytes=[0u8;16];
    getrandom::fill(&mut bytes).map_err(|_|"无法创建本机任务编号")?;
    bytes[6]=(bytes[6]&15)|0x40;
    bytes[8]=(bytes[8]&63)|0x80;
    let n=u128::from_be_bytes(bytes);
    Ok(format!("{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",n>>96,n>>80&65535,n>>64&65535,n>>48&65535,n&0xffff_ffff_ffff))
}
impl Client{
    pub fn new(port:u16)->Result<Self>{Ok(Self(Backend::Local(Local::new(port)?)))}
    pub(crate) fn remote(v:crate::relay::Remote)->Self{Self(Backend::Shared(v))}
    pub fn is_remote(&self)->bool{matches!(&self.0,Backend::Shared(_))}
    pub fn local_port(&self)->Option<u16>{
        match &self.0{Backend::Local(c)=>Some(c.0.http.port),Backend::Shared(_)=>None}
    }
    pub fn same_instance(&self,other:&Self)->bool{
        match (&self.0,&other.0){
            (Backend::Local(a),Backend::Local(b))=>Arc::ptr_eq(&a.0,&b.0),
            (Backend::Shared(a),Backend::Shared(b))=>a.same(b),
            _=>false,
        }
    }
    pub(crate) fn local(&self)->Result<Local>{
        match &self.0{Backend::Local(c)=>Ok(c.clone()),Backend::Shared(_)=>Err("不能再次转发共享服务".into())}
    }
    pub fn health(&self,cancel:Check<'_>)->Result<Health>{
        match &self.0{Backend::Local(c)=>c.health(cancel),Backend::Shared(c)=>c.health(cancel)}
    }
    pub fn catalog(&self,refresh:bool,cancel:Check<'_>)->Result<Arc<Catalog>>{
        match &self.0{Backend::Local(c)=>c.catalog(refresh,cancel),Backend::Shared(c)=>c.catalog(refresh,cancel)}
    }
    pub fn preview(&self,token:&str,kind:&str,id:&str,large:bool,cancel:Check<'_>)->Result<Option<Arc<[u8]>>>{
        match &self.0{
            Backend::Local(c)=>c.preview(token,kind,id,large,cancel),
            Backend::Shared(c)=>c.preview(token,kind,id,large,cancel),
        }
    }
    pub fn run(&self,job:Job,confirmed:bool,cancel:Check<'_>,progress:&mut dyn FnMut(&str,f32))->Result<Output>{
        if !confirmed{return Err("请先核对任务、图片和计费提示，再确认生成".into())}
        match &self.0{
            Backend::Local(c)=>c.run(job,identifier()?,cancel,progress),
            Backend::Shared(c)=>c.run(job,cancel,progress),
        }
    }
}

impl Local{
    pub fn new(port:u16)->Result<Self>{
        Ok(Self(Arc::new(Shared{http:Http::new(port)?,running:AtomicBool::new(false),
            loading:AtomicBool::new(false),previewing:AtomicUsize::new(0),cache:Mutex::default()})))
    }
    fn cache(&self)->Result<MutexGuard<'_,Cache>>{
        self.0.cache.lock().map_err(|_|"本机目录缓存不可用".into())
    }
    fn active(&self,token:&str)->Result<Arc<Snapshot>>{
        let state=self.cache()?;
        if state.stale{return Err(STALE.into())}
        state.data.as_ref().filter(|s|s.catalog.token==token).cloned().ok_or_else(||STALE.into())
    }
    async fn probe(&self,cancel:Check<'_>)->Result<Health>{
        let h=self.0.http.health(cancel).await?;
        let pid=h["pid"].as_u64().filter(|n|*n>0).ok_or("本机 Rat 服务标识无效")?;
        if h["ok"]!=true||h["service"]!="rat-image-ai-local"{
            return Err("此端口没有匹配的 Rat Image AI 服务".into())
        }
        let mut state=self.cache()?;
        if state.data.as_ref().is_some_and(|s|s.pid!=pid){state.stale=true;}
        Ok(Health{pid,healthy:h["journal_healthy"]!=false,port:self.0.http.port})
    }
    pub fn health(&self,cancel:Check<'_>)->Result<Health>{
        crate::http::block(self.probe(cancel))
    }
    pub fn catalog(&self,refresh:bool,cancel:Check<'_>)->Result<Arc<Catalog>>{
        crate::http::block(self.load(refresh,cancel))
    }
    async fn graph(&self,f:&Flow,cancel:Check<'_>)->Option<Graph>{
        let name=format!("{}.runsync-body.json",f.file());
        let raw=self.0.http.workflow(&name,512*1024,cancel).await.ok()?;
        Graph::import(f,raw).ok()
    }
    async fn load(&self,refresh:bool,cancel:Check<'_>)->Result<Arc<Catalog>>{
        let _guard=Gate::enter(&self.0.loading,"正在同步本机目录，请稍候")?;
        let health=self.probe(cancel).await?;
        let previous={
            let mut cache=self.cache()?;
            if !refresh&&!cache.stale&&let Some(data)=&cache.data&&data.created.elapsed()<Duration::from_secs(180){
                return Ok(data.catalog.clone())
            }
            // Invalidate for submission if sync fails or if access was revoked.
            cache.stale=true;
            cache.data.clone()
        };
        let http=&self.0.http;
        let (cache,models,loras)=tokio::join!(
            http.router(json!({"action":"get_model_catalog_cache"}),25_000,cancel),
            http.workflow("model-catalog.json",4*MIB,cancel),
            http.workflow("lora-catalog.json",16*MIB,cancel)
        );
        stopped(cancel)?;
        let scan={
            let raw=match cache{
                Ok(v)=>v,
                Err(Issue::Missing)=>Value::Null,
                Err(other)=>return Err(other.into())
            };
            catalog::collect(&raw,&models.unwrap_or_default(),&loras.unwrap_or_default(),cancel)?
        };
        if !scan.current&&previous.as_ref().is_some_and(|s|s.catalog.current){
            return Err("本机扫描信息暂缺，已停止使用旧目录".into())
        }
        let mut graphs=HashMap::new();
        let mut flows=Vec::new();
        for pair in FLOWS.chunks_exact(2){
            let (a,b)=tokio::join!(self.graph(&pair[0],cancel),self.graph(&pair[1],cancel));
            stopped(cancel)?;
            for g in [a,b].into_iter().flatten(){
                let t=&g.template;
                if scan.allowed("model",&t.model)&&scan.allowed("clip",&t.clip)&&scan.allowed("vae",&t.vae){
                    flows.push(t.clone());
                    graphs.insert(t.id.clone(),g);
                }
            }
        }
        if flows.is_empty(){return Err("本机没有可用的静态图片工作流，请检查 Rat 版本".into())}
        let mut catalog=Catalog{port:health.port,current:scan.current,items:scan.items,flows,..Default::default()};
        let unchanged=previous.as_ref().filter(|s|s.pid==health.pid&&s.catalog.current==catalog.current
            &&s.catalog.items==catalog.items&&s.catalog.flows==catalog.flows&&s.graphs==graphs&&s.paths==scan.paths);
        let catalog=if let Some(old)=unchanged{old.catalog.clone()}else{
            catalog.token=identifier()?;
            Arc::new(catalog)
        };
        let mut state=self.cache()?;
        if unchanged.is_none(){state.previews.clear()}
        state.data=Some(Arc::new(Snapshot{pid:health.pid,created:Instant::now(),catalog:catalog.clone(),paths:scan.paths,graphs}));
        state.stale=false;
        Ok(catalog)
    }

    pub fn preview(&self,token:&str,kind:&str,id:&str,large:bool,cancel:Check<'_>)->Result<Option<Arc<[u8]>>>{
        stopped(cancel)?;
        if !matches!(kind,"model"|"clip"|"vae"|"lora"|"aux")||!crate::settings::valid_id(id){return Ok(None)}
        let snap=self.active(token)?;
        let Some(path)=snap.paths.get(&(kind.to_owned(),id.to_owned()))else{return Ok(None)};
        let key=(path.clone(),large);
        if let Some(data)=self.cache()?.find(&key){return Ok(Some(data))}
        self.0.previewing.fetch_update(Ordering::AcqRel,Ordering::Acquire,|n|(n<4).then_some(n+1))
            .map_err(|_|"预览加载队列已满")?;
        let _permit=Permit(&self.0.previewing);
        let bytes=crate::http::block(self.0.http.preview(path,large,cancel))?;
        if media::inspect(&bytes)?.1>if large{16_777_216}else{4_194_304}{return Err("模型预览尺寸过大".into())}
        stopped(cancel)?;
        let data=Arc::<[u8]>::from(bytes);
        let mut cache=self.cache()?;
        if cache.stale||cache.data.as_ref().is_none_or(|s|s.catalog.token!=token){return Err(STALE.into())}
        cache.store(key,data.clone());
        Ok(Some(data))
    }

    pub(crate) fn review(&self,job:&Job)->Result<Settings>{
        let snap=self.active(&job.token)?;
        let graph=snap.graphs.get(&job.settings.flow).ok_or(STALE)?;
        graph.validate(&snap.catalog,job)
    }
    /// The ID for a forwarded task is allocated before the user reviews
    /// its immutable contents, and consumed together with the job.
    pub fn run(&self,job:Job,attempt:String,cancel:Check<'_>,progress:&mut dyn FnMut(&str,f32))->Result<Output>{
        let _guard=Gate::enter(&self.0.running,"Rat 正在处理另一项生成任务")?;
        stopped(cancel)?;
        let active=self.active(&job.token)?;
        let graph=active.graphs.get(&job.settings.flow).ok_or(STALE)?;
        let (settings,input)=graph.prepare(&active.catalog,&job)?;
        drop(job);
        crate::http::block(async{
            let health=self.probe(cancel).await?;
            if health.pid!=active.pid{return Err("本机服务已重新启动，请重新同步模型目录".into())}
            if !health.healthy{return Err("服务的提交记录暂不可用，请检查本机控制台".into())}
            self.active(&active.catalog.token)?;
            task::generate(&self.0.http,settings,input,attempt,cancel,progress).await
        })
    }
}
