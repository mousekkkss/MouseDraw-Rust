use super::*;
use mousedraw_workset::Context as Worker;
pub(super) enum Intent{Open,Export(Format,Vec<Preset>),Asset(bool)}
pub(super) enum Task{
    Load,Save(Book,String),Import(Vec<PathBuf>),Export(PathBuf,Format,Vec<Preset>),Apply,
    Asset(PathBuf,bool),Layer,Pattern(crate::fills::Pattern),
}
pub(super) enum Reply{
    Library(Book,files::Signature,String),Imported(files::Import),Written(PathBuf),
    Applied(Document),Assets(Vec<Asset>),
}
#[derive(Clone)]
pub(super) enum Asset{
    Pattern(String,u32,Arc<fx::Swatch>),Ramp(String,Arc<serde_json::Value>),
}
impl Asset{
    pub fn name(&self)->&str{match self{Self::Pattern(n,..)|Self::Ramp(n,_)=>n}}
    pub fn install(&self,p:&mut Step){
        match self{
            Self::Pattern(_,width,swatch)=>{
                p.swatch=Some(swatch.clone());p.pattern_size=Some((*width).min(512)as f64);
                p.pattern=fx::Pattern::Custom;if p.kind==Kind::Bevel{p.relief=true}
            }
            Self::Ramp(_,ramp)=>{p.ramp=Some(ramp.clone());p.stops=None;}
        }
    }
    pub fn is_ramp(&self)->bool{matches!(self,Self::Ramp(..))}
}
fn sample(name:String,plane:&Tiles,bounds:[u32;4],selection:Option<&canvas::Selection>,ctx:&Worker)->Result<Asset,String>{
    let [x0,y0,x1,y1]=bounds;
    let w=x1.saturating_sub(x0);let h=y1.saturating_sub(y0);
    if w==0||h==0{return Err("选中的图案为空".into())}
    let scale=(192./w.max(h)as f64).min(1.);
    let width=(w as f64*scale).round().max(1.)as u32;let height=(h as f64*scale).round().max(1.)as u32;
    let mut out=Vec::with_capacity((width*height)as usize);
    for y in 0..height{
        ctx.checkpoint()?;
        for x in 0..width{
            let u=x0+((x*2+1)*w/(2*width)).min(w-1);let v=y0+((y*2+1)*h/(2*height)).min(h-1);
            let mut p=plane.pixel(u,v);if let Some(mask)=selection{p[3]=mul(p[3],mask.value(u,v))}
            out.push(p)
        }
    }
    if out.iter().all(|v|v[3]==0){return Err("图案采样区域完全透明".into())}
    Ok(Asset::Pattern(name,w,Arc::new(fx::Swatch::new(width,height,&out)?)))
}
fn import_asset(path:PathBuf,ramp:bool,budget:usize,ctx:&Worker)->Result<Vec<Asset>,String>{
    if ramp{
        let data=files::bounded(&path,(16<<20).min(budget/3))?;
        let mut assets=vec![];
        for (i,r)in mousedraw_psd::grd::decode(&data)?.into_iter().enumerate(){
            ctx.checkpoint()?;
            r.sampler()?;
            let name=if r.name.is_empty(){format!("渐变 {}",i+1)}else{text(&r.name,64)};
            assets.push(Asset::Ramp(name,Arc::new(serde_json::to_value(r).map_err(|e|e.to_string())?)))
        }
        return Ok(assets)
    }
    if path.extension().is_some_and(|e|e.eq_ignore_ascii_case("pat")){
        let bytes=files::bounded(&path,(96<<20).min(budget/3))?;
        let mut work=mousedraw_fill::Work::new(ctx,budget.saturating_sub(bytes.len()));
        let mut result=vec![];let mut left=budget/3;
        for (block,plane)in mousedraw_psd::pat::decode(&bytes,&mut work)?{
            let entry=sample(block.name,&plane,[0,0,block.width,block.height],None,ctx)?;
            if let Asset::Pattern(_,_,tile)=&entry{
                left=left.checked_sub(tile.rgba.len()+tile.rgba16.as_ref().map_or(0,String::len)).ok_or("图案集超过内存预算")?;
            }
            result.push(entry)
        }
        return Ok(result)
    }
    let input=mousedraw_interchange::open_merged(&path,budget/2,ctx)?.doc;
    let plane=mousedraw_interchange::flatten(&input,false,budget/2,ctx)?;
    Ok(vec![sample("文件图案".into(),&plane,[0,0,input.width,input.height],None,ctx)?])
}
pub(super) fn budget(d:&Desk)->usize{
    let limit=if d.low_memory(){64}else if d.android{156}else{384};
    (d.resources.limits.bytes()/2).min(limit<<20)
}
impl Panel{
    pub(super) fn choose(&mut self,d:&mut Desk,intent:Intent){
        if self.blocked(){return}
        let req=match &intent{
            Intent::Open=>Request::OpenBatch,Intent::Asset(_)=>Request::Open,
            Intent::Export(format,list)=>Request::SaveAs{name:format.name(list)},
        };
        self.intent=Some(intent);d.requests.push(req);
    }
    pub(super) fn file(&mut self,d:&Desk,event:&Event)->bool{
        let Some(intent)=self.intent.take()else{return false};
        let task=match (intent,event){
            (Intent::Open,Event::BatchFiles(v))if !v.is_empty()=>Task::Import(v.clone()),
            (Intent::Open,Event::Open(path))=>Task::Import(vec![path.clone()]),
            (Intent::Asset(ramp),Event::Open(path))=>Task::Asset(path.clone(),ramp),
            (Intent::Export(format,list),Event::SavePath(Some(path)))=>Task::Export(path.clone(),format,list),
            (_,Event::OpenCancelled)|(Intent::Open,Event::BatchFiles(_))|(Intent::Export(..),Event::SavePath(None))=>return true,
            (intent,_)=>{self.intent=Some(intent);return false}
        };
        self.run(d,task);true
    }
    pub(super) fn run(&mut self,d:&Desk,task:Task){
        if let Err(e)=self.submit(d,task){self.warning=e;}
    }
    pub(super) fn submit(&mut self,d:&Desk,task:Task)->Result<(),String>{
        if self.blocked(){return Err("请等待当前操作完成".into())}
        let signature=self.catalog.signature;
        let folder=d.data.clone();let budget=budget(d);
        let apply=matches!(task,Task::Apply);
        let loading=matches!(task,Task::Load);
        let write=matches!(task,Task::Save(..)|Task::Export(..));
        let mut document=matches!(task,Task::Apply|Task::Layer).then(||d.editor.doc().clone());
        if apply{
            if !self.stamp.as_ref().is_some_and(|s|s.valid(d)){return Err("目标图层已变化，请重新打开样式面板".into())}
            if self.history.current.draft==self.history.start.draft&&self.history.current.link==self.history.start.link{
                self.close();return Ok(())
            }
            self.preview.stop();
        }
        let edit=self.history.current.clone();
        let priority=if write{Priority::Save}else if loading{Priority::Background}else{Priority::Interactive};
        let cost=if apply{budget.min(96<<20)}else{budget};
        let ticket=d.resources.queue()?.submit(priority,cost,move|ctx|{
            ctx.checkpoint()?;
            Ok(match task{
                Task::Load=>{let (book,token)=files::load(&folder,budget,ctx)?;Reply::Library(book,token,String::new())}
                Task::Save(book,note)=>{let (book,token)=files::save(&folder,book,signature,budget,ctx)?;Reply::Library(book,token,note)}
                Task::Import(list)=>Reply::Imported(files::import(list,budget,ctx)?),
                Task::Export(path,format,list)=>Reply::Written(files::export(path,format,&list,budget,ctx)?),
                Task::Apply=>{
                    let mut doc=document.take().ok_or("找不到工程")?;let active=doc.active;
                    edit.draft.install(&mut doc,active,edit.link)?;doc.validate()?;ctx.checkpoint()?;Reply::Applied(doc)
                }
                Task::Asset(path,ramp)=>Reply::Assets(import_asset(path,ramp,budget,ctx)?),
                Task::Layer=>{
                    let doc=document.take().ok_or("找不到工程")?;let l=doc.active_layer();
                    if l.group{return Err("请使用普通图层或图案文件".into())}
                    let bounds=if let Some(mask)=&doc.selection{mask.bounds().ok_or("选区为空")?}
                        else{[0,0,doc.width,doc.height]};
                    Reply::Assets(vec![sample("本层取样".into(),&l.pixels,bounds,doc.selection.as_ref(),ctx)?])
                }
                Task::Pattern(p)=>Reply::Assets(vec![sample(p.name,&p.pixels,[0,0,p.width,p.height],None,ctx)?]),
            })
        })?;
        self.notice=if write{"正在保存样式…"}else if apply{"正在应用样式…"}else{"正在读取样式…"}.into();
        self.warning.clear();self.task=Some(ticket);self.writing=write;Ok(())
    }
    fn receive(&mut self,d:&mut Desk,reply:Reply)->Result<(),String>{
        match reply{
            Reply::Library(book,key,note)=>{
                self.catalog.commit(book,key,!note.is_empty());self.notice=note;
            }
            Reply::Imported(pack)=>{
                self.notice=format!("已载入 {} 项，确认导入后才保存",pack.rows.len());
                if !pack.warnings.is_empty(){self.warning=pack.warnings.iter().take(3).cloned().collect::<Vec<_>>().join("。")}
                self.catalog.open(pack);self.library=true;
            }
            Reply::Written(path)=>{
                if d.android{d.requests.push(Request::Share(path));}
                self.notice="已导出所选样式".into();
            }
            Reply::Applied(next)=>{
                if !self.stamp.as_ref().is_some_and(|s|s.valid(d)){return Err("图层已变化，样式草稿未写回".into())}
                d.editor.edit(if self.group{"图层组样式"}else{"图层样式"},move|doc|{*doc=next;Ok(())})?;
                d.after_history();self.close();
            }
            Reply::Assets(items)=>{
                let mut next=self.history.current.clone();
                let index=next.selected().ok_or("请先选择一个图层效果")?;
                let first=items.first().ok_or("未找到可用的图案或渐变")?;
                first.install(&mut next.draft.style.items[index]);
                ramp::freeze(&mut next.draft.style.items[index],d)?;
                self.controls.assets=items;self.changed(d,next,None);
            }
        }
        Ok(())
    }
    pub(super) fn tick(&mut self,d:&mut Desk){
        if let Some(reply)=self.task.as_mut().and_then(Ticket::try_take){
            self.task=None;self.writing=false;self.notice.clear();
            if let Err(e)=reply.and_then(|v|self.receive(d,v)){
                if !self.catalog.loaded{self.catalog.read_only=true;self.catalog.loaded=true;}
                self.warning=e;
            }
            d.context.request_repaint();
        }
        if self.closed{return}
        if self.stamp.as_ref().is_some_and(|s|!s.valid(d)){
            self.stamp=None;self.preview.stop();
            self.warning="画布已更改，本次样式不能写回。仍可将草稿存为预设".into();
        }
        self.catalog.tick(d);
        if !self.library&&!self.writing&&self.stamp.is_some(){
            self.preview.tick(d,&self.history.current);
        }
    }
}
