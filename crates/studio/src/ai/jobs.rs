//! One UI confirmation per submitted job. Keep drafts, network traffic,
//! decoding and final placement on separate paths from the drawing stream.
use super::*;
use super::service::{Auth,Services};
use generation::{Progress,Step,history::{Entry,Library},novel::{self,Reference}};
use mousedraw_canvas::Selection;
use std::time::Instant;

#[derive(Clone,Copy,PartialEq,Eq,Default)]
pub(super) enum Base{#[default]Original,Blended,Previous}

#[derive(Clone)]
pub(super) struct Target{
    pub key:u64,
    pub revision:u64,
    pub serial:u64,
    pub full:bool,
    pub depth:Depth,
    pub title:String,
}
impl Target{
    pub fn new(d:&Desk,b:&Book,full:bool)->Self{
        Self{key:b.key,revision:d.editor.revision(),serial:b.serial,full,
            depth:d.editor.doc().depth,title:d.projects.current.title.clone()}
    }
    pub fn late(&self,d:&Desk,b:&Book)->bool{
        self.key!=d.projects.current.key||d.editor.revision()!=self.revision||b.serial!=self.serial
            ||d.editor.drawing()||d.paint.busy()
    }
}

#[derive(Clone)]
enum SourceImage{
    Drawing(Document),
    Board(Board,Base),
    Upscale(Bytes),
}
/// A row carries no access token. It cannot start by itself on queue
/// advancement, launch, undo, import or reconnection.
#[derive(Clone)]
pub(super) struct Row{
    pub target:Target,
    pub plan:Plan,
    pub refs:Vec<Reference>,
    source:Arc<SourceImage>,
    pub label:String,
    service:u64,
}
impl Row{
    pub fn upscale(&self)->bool{matches!(self.source.as_ref(),SourceImage::Upscale(_))}
    pub fn label(&self)->String{
        format!("{} · {} × {} · {}",self.label,self.plan.params.width,self.plan.params.height,self.target.title)
    }
    fn source(&self,budget:usize,ctx:&Work)->Result<generation::Input>{
        if !self.plan.uploads_source(){return Ok(generation::Input::default());}
        match self.source.as_ref(){
            SourceImage::Drawing(d)=>generation::prepare(&self.plan,d,budget,ctx),
            SourceImage::Board(board,base)=>{
                let frame=self.plan.region.as_ref().and_then(|k|board.boxes.iter().find(|f|&f.id==k));
                let area=self.plan.target();
                let raw=match base{
                    Base::Original=>{
                        let bytes=board.source.as_deref().ok_or("请指定工作台底图")?;
                        if board.matte.is_some()&&board.settings["removeBackground"]==true{
                            fusion::base_plane(board,budget,ctx)?
                        }else{Plane::decode(bytes,generation::whole(board.size),budget,ctx)?}
                    }
                    Base::Blended=>{
                        let scene=fusion::Scene::prepare(board,None,self.target.depth,budget,ctx)?;
                        let view=fusion::View{area,size:generation::area_size(area),compare:None};
                        let mut plane=scene.render(view,budget.saturating_sub(scene.bytes()),ctx)?;
                        plane.area=area;
                        plane
                    }
                    Base::Previous=>{
                        let c=frame.and_then(Frame::remembered).ok_or("请先选择一份框内候选")?;
                        if c.area!=area{return Err("候选范围已变动，请选择合成图或原底图作为来源".into());}
                        Plane::decode(&c.data,c.area,budget,ctx)?
                    }
                };
                generation::prepare_plane(&self.plan,&raw,frame.and_then(|f|f.mask.as_ref()),budget.saturating_sub(raw.bytes()),ctx)
            }
            SourceImage::Upscale(_)=>Ok(generation::Input::default()),
        }
    }
}
pub(super) struct Review{
    pub row:Row,pub input:generation::Input,pub estimate:String,pub enough:bool,pub endpoint:String,
    pub source_preview:Option<Bytes>,
    pub price:Option<u32>,
    gateway:Gateway,
}
#[derive(Clone)]
enum Gateway{Novel(Auth),Rat(rat::Client,Arc<rat::Catalog>)}

pub(super) struct Product{
    pub target:Target,pub plan:Plan,pub images:Vec<Bytes>,pub coverage:Option<Selection>,
    pub elapsed:u64,pub entries:Vec<Entry>,pub issue:String,
}
impl Product{
    pub fn place(&mut self,d:&Desk)->Result<()>{
        if d.editor.doc().dimensions()!=self.plan.canvas{
            if self.plan.area.is_some(){return Err("目标画布尺寸不符，需先适配或从历史打开".into());}
            self.plan.canvas=d.editor.doc().dimensions();
        }
        Ok(())
    }
    fn record(&mut self,store:&Library,ctx:&Work){
        for img in &self.images{
            match store.save(&self.plan,img,self.coverage.as_ref(),self.elapsed,ctx){
                Ok(entry)=>self.entries.push(entry),
                Err(e)=>self.issue=e,
            }
        }
    }
}
struct Response{product:Result<Product>,cache:novel::Encodings,version:u64}
struct Running{
    task:Ticket<Response>,label:String,progress:Progress,
    fraction:Arc<std::sync::atomic::AtomicU32>,start:Instant,
}
pub(super) struct Placed{
    pub key:u64,pub revision:u64,pub document:Document,pub late:bool,
}

#[derive(Default)]
pub(super) struct Jobs{
    pub rows:VecDeque<Row>,
    holding:Option<Row>,
    pub review:Option<Review>,
    prepare:Option<Ticket<Review>>,
    running:Option<Running>,
    pool:Option<Scheduler>,
    pub product:Option<Product>,
    pub placing:Option<Ticket<Placed>>,
    pub base:Base,
    pub messages:VecDeque<String>,
    pub last_seed:Option<u32>,
    pub records:Vec<Entry>,
    pub recently_done:bool,
    pub stop_prompt:bool,
}
impl Jobs{
    pub fn note(&mut self,text:String){
        if self.messages.len()>=40{self.messages.pop_back();}
        self.messages.push_front(text);
    }
    pub fn busy(&self)->bool{self.preparing()||self.review.is_some()||self.running()||self.placing.is_some()}
    pub fn preparing(&self)->bool{self.prepare.is_some()}
    pub fn running(&self)->bool{self.running.is_some()}
    pub fn status(&self)->Option<(String,Option<f32>)>{
        let v=self.running.as_ref()?;
        let n=v.fraction.load(std::sync::atomic::Ordering::Relaxed);
        let seconds=v.start.elapsed().as_secs();
        Some((format!("{} · {} · {} 秒",v.label,v.progress.step().name(),seconds),(n>0).then_some(n as f32/1000.)))
    }
    pub fn dismiss(&mut self){
        self.review=None;self.prepare=None;self.stop_prompt=false;
        if let Some(row)=self.holding.take(){self.rows.push_front(row);}
    }
    pub fn stop(&mut self){
        self.stop_prompt=false;
        if let Some(v)=self.running.take(){
            v.task.cancel();
            self.note("已停止等待。已发送的任务可能计费，请先在服务端核对".into());
        }
    }
    fn pool(&mut self,d:&Desk)->Result<Scheduler>{
        if self.pool.is_none(){
            let worker=Scheduler::new(1,4,work_limit(d))?;
            let wake=d.wake.clone();
            worker.on_completion(Arc::new(move||wake.notify()));
            self.pool=Some(worker);
        }
        let pool=self.pool.as_ref().unwrap();
        pool.set_memory_limit(work_limit(d));
        Ok(pool.clone())
    }
    pub fn enqueue(&mut self,d:&Desk,b:&Book,svc:&Services,full:bool,all:bool,refs:&[Reference],upscale:Option<Bytes>)->Result<()>{
        if !b.matches(d)||d.editor.drawing()||d.paint.busy(){return Err("请在当前编辑结束后再创建任务".into());}
        let mut p=b.local(full).clone();
        let frames=b.frames(full);
        let region=full||p.mode==Mode::Refine||p.mode==Mode::Text&&p.text_target=="box";
        if full&&p.mode!=Mode::Text{p.mode=Mode::Refine;}
        if region&&p.mode==Mode::Text{p.text_target="box".into();p.text_box_id.clear();}
        let group:Vec<Option<&Frame>>=if region{
            if all{frames.iter().filter(|f|f.enabled).map(Some).collect()}else{vec![Some(b.frame(full).ok_or("请先添加精修框")?)]}
        }else{vec![None]};
        if group.is_empty(){return Err("尚没有启用的精修框".into());}
        if self.rows.len().saturating_add(usize::from(self.holding.is_some())).saturating_add(group.len())>128{return Err("队列最多可暂存 128 份待确认任务".into());}
        let size=b.size(d,full);
        let source=if let Some(data)=upscale{
            if p.rat.is_some(){return Err("请切换到 NovelAI 后使用远端放大".into());}
            SourceImage::Upscale(data)
        }else if full{SourceImage::Board(b.board()?.clone(),self.base)}
        else{SourceImage::Drawing(d.editor.doc().clone())};
        let source=Arc::new(source);
        let target=Target::new(d,b,full);
        let selection=if !full&&p.needs_selection(){generation::selection_bounds(d.editor.doc())}else{None};
        let mut drafts=vec![];
        for (i,frame)in group.into_iter().enumerate(){
            let mut plan=if matches!(source.as_ref(),SourceImage::Upscale(_)){
                let target=frame.and_then(Frame::current).ok_or("请选择要放大的候选")?;
                let mut params=p.clone();
                params.mode=Mode::Image;params.set_size(generation::area_size(target.area));
                params.prompt.clear();params.negative.clear();params.characters.clear();
                Plan{params,seed:0,noise_seed:0,area:Some(target.area),canvas:size,region:frame.map(|f|f.id.clone()),selection:false,frame_mask:false,frame_fade:0}
            }else{Plan::build(&p,size,selection,frame,i as u32)?};
            let label=frame.map_or_else(||p.mode.name().into(),|f|f.name.clone());
            let inputs=if matches!(source.as_ref(),SourceImage::Upscale(_))||p.mode==Mode::Text&&region&&!p.text_references{
                vec![]
            }else{refs.to_vec()};
            if matches!(source.as_ref(),SourceImage::Upscale(_)){plan.selection=false;plan.frame_mask=false;}
            drafts.push(Row{target:target.clone(),plan,source:source.clone(),refs:inputs,label,service:svc.version});
        }
        self.rows.extend(drafts);
        Ok(())
    }

    pub fn inspect(&mut self,d:&Desk,s:&Services,i:usize)->Result<()>{
        if self.busy()||self.product.is_some(){return Err("请先完成上一个请求或处理返回的图片".into());}
        if s.busy(){return Err("请等待服务信息加载完成".into());}
        let row=self.rows.get(i).ok_or("当前任务已变化")?;
        let gateway=if let Some(cfg)=&row.plan.params.rat{
            let client=s.rat.clone().ok_or("请先连接 Rat Image 服务")?;
            let catalog=s.catalog.clone().ok_or("请先读取 Rat Image 目录")?;
            catalog.check(cfg)?;
            Gateway::Rat(client,catalog)
        }else{Gateway::Novel(s.auth(d)?)};
        let pool=self.pool(d)?;
        let mut row=self.rows.get(i).cloned().ok_or("队列已变化")?;
        row.service=s.version;
        let budget=work_limit(d);
        let account=s.account;
        let cache=s.encodings.clone();
        self.prepare=Some(pool.submit(Priority::Interactive,budget,move|ctx|{
            let (estimate,price,endpoint)=match &gateway{
                Gateway::Novel(_)=>{
                    let price=if let SourceImage::Upscale(raw)=row.source.as_ref(){
                        let info=mousedraw_refine::image_info_with_context(raw,ctx)?;
                        let n=novel::estimate_upscale(info.size).ok_or("原图过大，请改用本机高清")?;
                        (format!("放大预估 {n} Anlas"),Some(n))
                    }else{
                        novel::check_references(&row.plan.params,&row.refs)?;
                        let est=novel::estimate([(&row.plan,row.refs.as_slice())],account,&cache);
                        (est.map_or_else(||"此组合无法可靠估算，请先核实价格".into(),|e|e.label()),est.map(|e|e.total()))
                    };
                    (price.0,price.1,"NovelAI · image.novelai.net".to_owned())
                }
                Gateway::Rat(client,_)=>{
                    let e=generation::rat_validate(&row.plan.params,&row.refs)?;
                    let label=if client.is_remote(){"已授权的配对电脑".into()}else{format!("本机端口 {}",client.local_port().unwrap_or_default())};
                    (format!("{} 次采样 · 共 {} 步 · {}",e.samples,e.steps,e.warning),None,format!("Rat Image · {label}"))
                }
            };
            let enough=!price.zip(account).is_some_and(|(price,a)|u64::from(price)>a.balance);
            let input=row.source(budget,ctx)?;
            let source_preview=match row.source.as_ref(){SourceImage::Upscale(b)=>Some(b.clone()),_=>input.image.clone()};
            Ok(Review{row,input,estimate,enough,endpoint,source_preview,price,gateway})
        })?);
        self.holding=self.rows.remove(i);
        Ok(())
    }
    pub fn confirm(&mut self,d:&Desk,s:&Services)->Result<()>{
        if self.running.is_some()||self.placing.is_some()||self.product.is_some(){return Err("已有任务正在处理".into());}
        let r=self.review.take().ok_or("本次确认已失效")?;
        if !r.enough{return Err("预估用量超过余额，请先刷新额度".into());}
        if s.busy()||s.version!=r.row.service{return Err("账户或服务已变更，请重新核对任务".into());}
        if let Gateway::Rat(c,cat)=&r.gateway
            &&(s.rat.as_ref().is_none_or(|v|!c.same_instance(v))||s.catalog.as_ref().is_none_or(|v|v.token!=cat.token)){
            return Err("服务目录已变化，请重新确认".into());
        }
        let pool=self.pool(d)?;
        let budget=work_limit(d);
        let store=Library::new(&d.data);
        let progress=Progress::default();
        let fraction=Arc::new(std::sync::atomic::AtomicU32::new(0));
        let pct=fraction.clone();
        let report=progress.clone();
        let mut cache=s.encodings.clone();
        let label=r.row.label.clone();
        let version=s.version;
        let task=pool.submit(Priority::Background,budget,move|ctx|{
            let product=submit(r,&store,&mut cache,report,pct,budget,ctx);
            Ok(Response{product,cache,version})
        })?;
        self.holding=None;
        self.running=Some(Running{task,label,progress,fraction,start:Instant::now()});
        Ok(())
    }
    pub fn tick(&mut self,d:&mut Desk,svc:&mut Services)->Result<()>{
        if let Some(pool)=&self.pool{
            pool.set_drawing(d.editor.drawing()||d.paint.busy()||d.input.contact.is_some());
            pool.adapt(mousedraw_workset::Load{
                thermal:d.thermal.unwrap_or(0),available_mib:d.memory.map_or(0,|m|m.0),
                low_memory:d.low_memory(),frame_ms:d.resources.frame_ms,target_ms:1000./d.refresh.max(1.),
                gpu_busy:d.timing.interacting(),
            });
        }
        if let Some(r)=self.prepare.as_mut().and_then(Ticket::try_take){
            self.prepare=None;
            match r{Ok(v)=>self.review=Some(v),Err(e)=>{self.dismiss();return Err(e);}}
        }
        if let Some(task)=&mut self.running{
            d.context.request_repaint_after(Duration::from_millis(250));
            if let Some(r)=task.task.try_take(){
                self.running=None;
                self.stop_prompt=false;
                let response=r?;
                if response.version==svc.version{svc.encodings=response.cache;}
                let product=response.product?;
                if product.plan.params.rat.is_none(){svc.account=None;}
                self.last_seed=Some(product.plan.seed);
                self.note(format!("{} · 收到 {} 张 · {:.1} 秒",product.target.title,product.images.len(),product.elapsed as f32*0.001));
                if !product.issue.is_empty(){self.note(product.issue.clone());}
                self.records.extend(product.entries.iter().cloned());
                self.product=Some(product);
                self.recently_done=true;
            }
        }
        Ok(())
    }
    pub fn begin_layer(&mut self,d:&Desk,force_visible:bool,detach:bool)->Result<()>{
        if self.placing.is_some()||d.editor.drawing()||d.paint.busy(){return Err("请先结束当前笔画".into());}
        let product=self.product.as_mut().ok_or("生成结果未就绪")?;
        if !force_visible&&product.target.key!=d.projects.current.key{return Err("原工程未激活，结果已保留".into());}
        let mut plan=product.plan.clone();
        let same=plan.canvas==d.editor.doc().dimensions();
        if !detach&&!same{return Err("画布尺寸已改变，请使用「作为整图置入」".into());}
        if detach{
            plan.canvas=d.editor.doc().dimensions();
            plan.area=None;plan.region=None;plan.frame_fade=0;
        }
        let image=product.images.first().ok_or("没有有效图片")?.clone();
        let coverage=if detach{None}else{product.coverage.clone()};
        let key=d.projects.current.key;
        let (revision,mut document)=d.editor.snapshot();
        let late=!force_visible&&product.target.revision!=revision;
        let budget=work_limit(d);
        if plan.params.ordinary_layer{plan.region=None;}
        self.placing=Some(d.resources.queue()?.submit(Priority::Background,budget,move|ctx|{
            let pixels=generation::layer_pixels(&plan,&image,coverage.as_ref(),document.depth,budget,ctx)?;
            generation::insert(&mut document,&plan,pixels,late,budget,ctx)?;
            Ok(Placed{key,revision,document,late})
        })?);
        self.recently_done=false;
        Ok(())
    }
    pub fn finish_layer(&mut self,d:&mut Desk)->Result<bool>{
        if d.editor.drawing()||d.paint.busy()||d.input.contact.is_some()||d.gallery.open{return Ok(false);}
        let Some(result)=self.placing.as_mut().and_then(Ticket::try_take)else{return Ok(false);};
        self.placing=None;
        let done=result?;
        if done.key!=d.projects.current.key{return Err("工程已切换，候选仍可从历史置入".into());}
        if done.revision!=d.editor.revision(){
            // Retry *only* the local placement against fresh pixels. Never
            // touch the transport again after a completed submission.
            if self.product.as_ref().is_some_and(|v|v.target.key==done.key&&!v.target.full){
                self.begin_layer(d,false,false)?;
                return Ok(false);
            }
            return Err("画稿已更新，请重新选择置入方式".into());
        }
        d.editor.edit("置入生成图层",|doc|{*doc=done.document;Ok(())})?;
        d.message=if done.late{"画稿已有新内容，结果已作为隐藏图层保留"}else{"生成结果已置入新图层"}.into();
        self.note(d.message.clone());self.product=None;
        Ok(true)
    }
    pub fn attach(&mut self,b:&mut Book,late:bool,now:f64)->Result<()>{
        let product=self.product.as_ref().ok_or("请先从历史选择结果")?;
        let mut updated=b.board()?.clone();
        for (i,data) in product.images.iter().enumerate(){
            generation::keep_candidate(&mut updated,&product.plan,data.clone(),late||i!=0,product.elapsed)?;
        }
        b.remember();
        b.project.board=Some(updated);
        b.touch(now);b.invalidate();
        self.product=None;self.recently_done=false;
        self.note(if late{"原候选有更新，已将结果加入候选栏，保留当前显示"}else{"已加入候选栏"}.into());
        Ok(())
    }
}

fn submit(r:Review,store:&Library,cache:&mut novel::Encodings,progress:Progress,
    pct:Arc<std::sync::atomic::AtomicU32>,budget:usize,ctx:&Work)->Result<Product>{
    let Review{row,input,gateway,..}=r;
    let Row{mut plan,target,source,refs,..}=row;
    let start=Instant::now();
    let room=budget.saturating_sub(input.bytes());
    let images=match gateway{
        Gateway::Novel(auth)=>{
            let key=auth.load()?;
            ctx.checkpoint()?;
            if let SourceImage::Upscale(data)=source.as_ref(){
                progress.update(Step::Submitting);
                vec![novel::upscale(&key,data,&plan.params.model,room,ctx)?]
            }else{
                vec![novel::generate(&key,&plan,&input,&refs,cache,&progress,room,ctx)?]
            }
        }
        Gateway::Rat(client,catalog)=>{
            let job=generation::rat_job(&plan,&input,&refs,&catalog.token,room,ctx)?;
            progress.update(Step::Submitting);ctx.checkpoint()?;
            let result=client.run(job,true,&||ctx.cancelled(),&mut |_,n|{
                pct.store((n.clamp(0.,1.)*1000.)as u32,std::sync::atomic::Ordering::Relaxed);
            })?;
            progress.update(Step::Reading);
            generation::rat_pictures(&mut plan,result,room,ctx)?
        }
    };
    drop(source);
    progress.update(Step::Saving);
    if let Some(image)=images.first(){let info=mousedraw_refine::image_info_with_context(image,ctx)?;plan.params.set_size(info.size);}
    let mut product=Product{target,plan,images,coverage:input.coverage,elapsed:start.elapsed().as_millis()as u64,entries:vec![],issue:String::new()};
    product.record(store,ctx);
    progress.update(Step::Ready);
    Ok(product)
}
