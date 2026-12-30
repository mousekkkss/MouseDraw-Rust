use super::*;
use super::jobs::Done;

#[derive(Clone,Copy,PartialEq,Eq)]
pub(super) enum Picker{Import,Library,Set,Atn,Inputs,Zip}
#[derive(Default)]
pub(super) struct Library{
    initialized:bool,pub(super) blocked:bool,reader:Option<Ticket<Option<Book>>>,writer:Option<Ticket<()>>,
    pub(super) then:Option<u16>,at:Option<f64>,
}
impl Library{
    pub(super) fn loading(&self)->bool{self.reader.is_some()}
    pub(super) fn idle(&self)->bool{self.initialized&&!self.loading()&&!self.saving()}
    pub(super) fn saving(&self)->bool{self.writer.is_some()||self.at.is_some()}
    pub(super) fn changed(&mut self,d:&Desk){
        if !self.blocked&&d.data.is_absolute(){
            self.at=Some(d.now+0.32);
            d.context.request_repaint_after(Duration::from_millis(330));
        }
    }
}
impl Actions{
    pub(super) fn restore(&mut self,d:&mut Desk){
        if !self.library.initialized{
            self.library.initialized=true;
            if !d.data.is_absolute(){return;}
            let path=d.data.join("actions.mdactions");
            let task=d.resources.queue().and_then(|pool|pool.submit(Priority::Background,32*MIB,move|ctx|{
                if !path.try_exists().map_err(|_|"无法访问本地动作库")?{return Ok(None);}
                act::load(&path,false,ctx).map(Some)
            }));
            match task{
                Ok(t)=>self.library.reader=Some(t),
                Err(e)=>{self.library.blocked=true;self.fail(d,e);}
            }
        }
        if let Some(done)=self.library.reader.as_mut().and_then(Ticket::try_take){
            self.library.reader=None;
            match done{
                Ok(Some(book))=>self.book=book,
                Ok(None)=>{}
                Err(e)=>{
                    self.library.blocked=true;
                    self.fail(d,format!("{e}。保留原库，本次修改请另行导出"));
                }
            }
            if let Some(code)=self.library.then.take()&&let Err(reason)=self.command(d,code){self.fail(d,reason);}
        }
    }
    pub(super) fn flush(&mut self,d:&mut Desk){
        if let Some(done)=self.library.writer.as_mut().and_then(Ticket::try_take){
            self.library.writer=None;
            if let Err(e)=done{self.fail(d,format!("动作库保存失败，{e}。可从面板另行导出"));}
        }
        let Some(at)=self.library.at else{return;};
        if self.library.writer.is_some()||self.library.loading(){return;}
        if at>d.now&&d.focus&&!d.close{
            d.context.request_repaint_after(Duration::from_secs_f64((at-d.now).min(0.33)));
            return;
        }
        self.library.at=None;
        let book=self.book.clone();
        let path=d.data.join("actions.mdactions");
        let task=d.resources.queue().and_then(|pool|pool.submit(Priority::Background,32*MIB,move|ctx|{
            ctx.checkpoint()?;
            let bytes=book.encode()?;
            ctx.checkpoint()?;
            crate::brushes::atomic_write(&path,&bytes)
        }));
        match task{
            Ok(ticket)=>self.library.writer=Some(ticket),
            Err(e)=>self.fail(d,format!("动作库保存失败，{e}")),
        }
    }
    pub(super) fn pick(&mut self,d:&mut Desk,picker:Picker){
        if self.waiting.is_some()||self.task.is_some()||self.recording(){return;}
        let request=match picker{
            Picker::Import=>Request::Open,
            Picker::Inputs=>Request::OpenBatch,
            Picker::Zip=>Request::SaveAs{name:"动作批处理.zip".into()},
            Picker::Library=>Request::SaveAs{name:"全部动作.mdactions".into()},
            Picker::Set|Picker::Atn=>{
                let ext=if picker==Picker::Atn{"atn"}else{"mdactions"};
                Request::SaveAs{name:format!("{}.{}",mousedraw_output::safe_name(&self.book.current().name),ext)}
            }
        };
        self.error.clear();
        self.waiting=Some(picker);
        d.requests.push(request);
    }
    fn receive(&mut self,d:&mut Desk,picker:Picker,path:PathBuf)->Result<()>{
        let pool=d.resources.queue()?;
        match picker{
            Picker::Import=>{
                let mut book=self.book.clone();
                let task=pool.submit(Priority::Background,64*MIB,move|ctx|{
                    let imported=act::load(&path,true,ctx)?;
                    let disabled=imported.unsupported();
                    let count=imported.count();
                    book.merge(imported)?;
                    book.encode()?;
                    Ok(Done::Imported(book,count,disabled))
                })?;
                self.task=Some(Task::new("正在读取动作集",task,false));
            }
            Picker::Zip=>self.launch_batch(d,path)?,
            Picker::Library|Picker::Set|Picker::Atn=>{
                let book=if picker==Picker::Library{self.book.clone()}else{Book::one(self.book.current().clone())};
                let task=pool.submit(Priority::Background,32*MIB,move|ctx|{
                    act::export(&path,&book,picker==Picker::Atn,ctx)?;
                    Ok(Done::Exported(path))
                })?;
                self.task=Some(Task::new("正在导出动作",task,true));
            }
            Picker::Inputs=>return Err("需要一组批处理文件".into())
        }
        Ok(())
    }
    pub(super) fn file(&mut self,d:&mut Desk,event:&Event)->bool{
        let Some(picker)=self.waiting else{return false;};
        let path=match (picker,event){
            (Picker::Inputs,Event::BatchFiles(files))=>{
                let mut over=false;
                for path in files{
                    if self.batch.paths.contains(path){continue;}
                    if self.batch.paths.len()+usize::from(self.batch.include_current)>=act::MAX_INPUTS{over=true;break;}
                    self.batch.paths.push(path.clone());
                }
                if over{self.fail(d,"最多选择 500 个输入，超出部分未添加");}
                None
            }
            (Picker::Import,Event::Open(path))=>Some(path.clone()),
            (Picker::Import|Picker::Inputs,Event::OpenCancelled)=>None,
            (Picker::Library|Picker::Set|Picker::Atn|Picker::Zip,Event::SavePath(path))=>path.clone(),
            _=>return false,
        };
        self.waiting=None;
        if let Some(path)=path&&let Err(reason)=self.receive(d,picker,path){self.fail(d,reason);}
        d.context.request_repaint();
        true
    }
    pub(super) fn launch_batch(&mut self,d:&mut Desk,path:PathBuf)->Result<()>{
        let recipe=self.book.selected().ok_or("请先选中动作")?.clone();
        let mut inputs:Vec<_>=self.batch.paths.iter().cloned().map(act::Item::File).collect();
        if self.batch.include_current{
            if d.gallery.open||d.paint.busy()||d.editor.drawing(){return Err("请先完成当前工程的笔画".into());}
            inputs.insert(0,act::Item::Current(d.projects.current.title.clone(),Box::new(d.editor.doc().clone())));
        }
        let images=d.catalogue.action_images(&recipe,&d.brushes);
        let batch=act::Batch{inputs,recipe,colors:colors(d),options:self.batch.options.clone()};
        let bytes=budget(d);
        let report=Arc::new(Mutex::new(None));
        let cell=report.clone();
        let wake=d.wake.clone();
        let task=d.resources.queue()?.submit(Priority::Background,bytes,move|ctx|{
            let result=batch.write_with_images(&path,bytes,ctx,images,|p|{
                if let Ok(mut progress)=cell.lock(){*progress=Some(p);}
                wake.notify();
            })?;
            Ok(Done::Batch(path,result))
        })?;
        self.dialog=None;self.batch.progress=Some(report);self.batch.report=None;
        self.task=Some(Task::new("批量执行动作",task,true));
        Ok(())
    }
}
