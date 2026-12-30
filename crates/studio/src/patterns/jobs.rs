use super::*;
pub(super) enum Intent{Open,Export(Format,Vec<Pattern>)}
pub(super) enum After{Update,Focus(u64,Option<String>),Import(u64),Accept(u64,Use)}
pub(super) enum Task{
    Capture(Definition,String,String),Import(Vec<PathBuf>),Export(PathBuf,Format,Vec<Pattern>),
    Save(Box<Store>,After,bool),
}
pub(super) enum Reply{
    Captured(Pattern,String),Imported(files::Pack),Written(PathBuf),Saved(Store,After,String),
}
pub(super) fn budget(d:&Desk)->usize{
    let cap=if d.low_memory(){80}else if d.android{174}else{456};
    (d.resources.limits.bytes()/2).min(cap<<20)
}
impl Patterns{
    pub(crate) fn save_repeat(&mut self,d:&Desk,p:Pattern)->Result<(),String>{
        if !self.loaded||self.busy(){return Err("请等待图案库载入或完成当前操作".into());}
        if self.read_only{return Err("本机图案库当前只读，请先检查存储空间".into());}
        store::valid([p.width,p.height])?;
        let mut next=self.store.clone();
        let id=next.add(vec![p],store::HOME)?;
        next.index.selected=id;
        self.submit(d,Task::Save(Box::new(next),After::Accept(id,Use::Select),false))
    }
    fn submit(&mut self,d:&Desk,task:Task)->Result<(),String>{
        if self.blocked(){return Err("请等待当前任务完成".into())}
        if self.read_only&&matches!(task,Task::Save(..)|Task::Capture(..)){return Err("本机图案库当前只读，仍可试用和导出图案".into())}
        let path=d.data.clone();let budget=budget(d);let used=self.store.bytes();
        let doc=if matches!(task,Task::Capture(..)){
            let Some(Panel::Define(panel))=&mut self.panel else{return Err("没有定义图案的草稿".into())};
            if !panel.stamp.valid(d){return Err("画布已改变，请重新定义图案".into())}
            Some(d.editor.doc().clone())
        }else{None};
        let saving=matches!(task,Task::Save(..)|Task::Export(..));
        let message=match task{
            Task::Capture(..)=>"正在获取所选区域…",Task::Save(..)=>"正在保存图案…",
            Task::Import(..)=>"正在载入图案…",Task::Export(..)=>"正在导出图案…",
        };
        let priority=if saving{Priority::Save}else{Priority::Interactive};
        let ticket=d.resources.queue()?.submit(priority,budget,move|ctx|{
            ctx.checkpoint()?;
            let available=budget.saturating_sub(used);
            Ok(match task{
                Task::Capture(def,name,group)=>{
                    let doc=doc.as_ref().ok_or("画布已关闭")?;
                    let p=capture::extract(doc,def,name,u32::MAX,available,ctx)?;
                    Reply::Captured(p,group)
                }
                Task::Import(list)=>Reply::Imported(files::load(list,available,ctx)?),
                Task::Export(path,format,list)=>Reply::Written(files::save(path,format,&list,budget,ctx)?),
                Task::Save(store,after,clean)=>{
                    let (saved,note)=(*store).save(&path,budget,clean,ctx)?;
                    Reply::Saved(saved,after,note)
                }
            })
        })?;
        self.task=Some(ticket);self.writing=saving;self.warning.clear();self.notice=message.into();
        Ok(())
    }
    pub(super) fn file(&mut self,d:&Desk,event:&Event)->bool{
        let Some(intent)=self.intent.take()else{return false};
        let task=match (intent,event){
            (Intent::Open,Event::BatchFiles(list))if !list.is_empty()=>Task::Import(list.clone()),
            (Intent::Open,Event::Open(path))=>Task::Import(vec![path.clone()]),
            (Intent::Export(format,rows),Event::SavePath(Some(path)))=>Task::Export(path.clone(),format,rows),
            (_,Event::OpenCancelled)|(Intent::Open,Event::BatchFiles(_))|(Intent::Export(..),Event::SavePath(None))=>return true,
            (intent,_)=>{self.intent=Some(intent);return false}
        };
        if let Err(e)=self.submit(d,task){self.set_error(e)}
        true
    }
    pub(super) fn accept(&mut self,d:&mut Desk,action:Act)->Option<(Pattern,Use)>{
        let task=match action{
            Act::None=>return None,
            Act::Close=>{self.back();return None}
            Act::Open=>{
                if !self.blocked(){self.intent=Some(Intent::Open);d.requests.push(Request::OpenBatch)}
                return None
            }
            Act::Export(format,rows)=>{
                if !self.blocked()&&!rows.is_empty(){
                    let name=format.filename(&rows);
                    self.intent=Some(Intent::Export(format,rows));d.requests.push(Request::SaveAs{name});
                }
                return None
            }
            Act::Choose(id,p,mode)=>{
                let list=match &self.panel{Some(Panel::Browser(b))=>b.list,_=>self.store.index.list};
                if self.read_only||id==0||id==self.store.index.selected&&list==self.store.index.list{
                    self.stop();return Some((p,mode))
                }
                let mut next=self.store.clone();
                next.index.selected=id;next.index.list=list;
                Task::Save(Box::new(next),After::Accept(id,mode),false)
            }
            Act::Task(task)=>task,
        };
        if let Err(e)=self.submit(d,task){self.set_error(e)}
        None
    }
    fn complete(&mut self,d:&mut Desk,result:Reply)->Result<Option<(Pattern,Use)>,String>{
        match result{
            Reply::Captured(p,group)=>{
                if !matches!(&self.panel,Some(Panel::Define(v))if v.stamp.valid(d)){
                    return Err("画布或选区已变化，图案未写入本机库".into())
                }
                let mut next=self.store.clone();
                let id=next.add(vec![p],&group)?;next.index.selected=id;
                self.submit(d,Task::Save(Box::new(next),After::Accept(id,Use::Select),false))?;
            }
            Reply::Imported(pack)=>{
                if let Some(Panel::Browser(b))=&mut self.panel{b.import(pack);}
            }
            Reply::Written(path)=>{
                if d.android{d.requests.push(Request::Share(path));}
                self.notice="已导出图案".into();
            }
            Reply::Saved(store,after,note)=>{
                self.store=store;self.notice=note;
                match after{
                    After::Accept(id,mode)=>{
                        let p=self.store.get(id).ok_or(store::BAD)?;
                        self.stop();return Ok(Some((p,mode)))
                    }
                    After::Import(id)=>{
                        if let Some(Panel::Browser(b))=&mut self.panel{b.imported(id,&self.store);}
                    }
                    After::Focus(id,folder)=>{
                        if let Some(Panel::Browser(b))=&mut self.panel{b.focus(id,folder);}
                    }
                    After::Update=>{}
                }
                if let Some(Panel::Browser(b))=&mut self.panel{b.saved();}
            }
        }
        Ok(None)
    }
    pub(super) fn tick(&mut self,d:&mut Desk)->Option<(Pattern,Use)>{
        if let Some(result)=self.loading.as_mut().and_then(Ticket::try_take){
            self.loading=None;self.loaded=true;
            match result{
                Ok(store)=>{
                    self.store=store;self.read_only=false;
                    if let Some(Panel::Browser(b))=&mut self.panel{b.loaded(&self.store,d.current_pattern());}
                }
                Err(e)=>{self.read_only=true;self.set_error(format!("图案库暂时只读，{e}"));}
            }
            d.context.request_repaint();
        }
        if let Some(result)=self.task.as_mut().and_then(Ticket::try_take){
            self.task=None;self.writing=false;self.notice.clear();
            d.context.request_repaint();
            match result.and_then(|v|self.complete(d,v)){
                Ok(Some(choice))=>return Some(choice),
                Err(e)=>{
                    if self.panel.is_none(){d.message=e.clone();}
                    self.set_error(e);
                }
                _=>{}
            }
        }
        match &mut self.panel{
            Some(Panel::Define(p))=>p.tick(d),
            Some(Panel::Browser(b))=>b.tick(d),
            None=>{}
        }
        None
    }
}
