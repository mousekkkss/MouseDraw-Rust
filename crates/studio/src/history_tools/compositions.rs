//! The dialog retains names and comments, never all projected canvases.
//! Disk writes and projections are performed from immutable revisions.
use super::*;
use canvas::history::comps::{self as model,Flags,Comp,Book as Library};
use mousedraw_output::{self as output,Format,Settings};
use mousedraw_smart::{self as smart,comps};
use std::{path::PathBuf,sync::atomic::{AtomicUsize,Ordering}};
mod panel;
#[cfg(test)]mod tests;

#[derive(Clone)]
pub(super) struct Draft{
    id:Option<i32>,name:String,comment:String,flags:Flags,
}
impl Draft{
    fn new(n:usize)->Self{
        Self{id:None,name:format!("图层复合 {}",n+1),comment:String::new(),flags:Flags::ALL}
    }
    fn from(c:&Comp)->Self{
        Self{id:Some(c.id),name:c.name.clone(),comment:c.comment.clone(),flags:c.capture}
    }
}
pub(super) enum Command{
    Open(bool),Smart,Apply(Option<i32>),Instance(Option<i32>),Cycle(bool),
    Save(Draft),Duplicate(i32),Remove(i32),Move(i32,usize),Update(Option<i32>,bool),Export,
}
impl Command{
    pub(super) fn from_code(code:u16)->Self{
        match code{
            407=>Self::Open(true),408|409=>Self::Cycle(code==409),
            410=>Self::Update(None,false),411=>Self::Apply(None),
            412=>Self::Smart,_=>Self::Open(false),
        }
    }
}
struct Entry{draft:Draft,missing:usize}
struct List{
    rows:Vec<Entry>,smart:Option<String>,active:Option<i32>,selected:Option<i32>,
    previous:bool,editing:bool,
}
impl List{
    fn load(doc:&Document,b:&Library,previous:bool,selected:Option<i32>,editing:bool)->Result<Self>{
        let keys=model::references(doc)?;
        let rows=b.items.iter().map(|v|Entry{draft:Draft::from(v),missing:v.missing(&keys)}).collect::<Vec<_>>();
        let selected=selected.or(b.active).or_else(||b.items.first().map(|v|v.id));
        Ok(Self{rows,smart:None,active:b.active,selected,previous,editing:editing||b.items.is_empty()})
    }
    fn smart(doc:&Document,cap:usize,ctx:&Work)->Result<Self>{
        let mut holder=doc.clone();
        smart::upgrade(&mut holder,doc.active,cap,ctx)?;
        let selected=smart::info(&holder,doc.active)?.variant;
        let s=smart::source(&holder,doc.active,cap,ctx)?;
        let mut list=Self::load(&s.doc,&Library::load(&s.doc)?,true,selected,false)?;
        list.smart=Some(doc.active_layer().name.clone());
        list.active=selected;
        list.selected=selected.filter(|key|list.rows.iter().any(|r|r.draft.id==Some(*key)));
        list.editing=false;
        Ok(list)
    }
}
pub(super) struct Response{
    previous:Option<Arc<Comp>>,
    list:Option<List>,
    changed:Option<(Document,String)>,
    note:Option<String>,
}
fn apply(doc:&mut Document,b:&mut Library,id:Option<i32>,prev:&mut Option<Arc<Comp>>,cap:usize,ctx:&Work)->Result<(String,usize)>{
    let label;
    let missing=if let Some(id)=id{
        let comp=b.find(id)?;
        if b.active.is_none()||prev.is_none(){
            *prev=Some(Arc::new(Comp::capture(doc,b,-1,"上次文档状态","",Flags::ALL)?));
        }
        label=format!("图层复合 · {}",comp.name);
        comps::project(doc,comp,cap,ctx)?
    }else{
        let state=prev.take().ok_or("还没有可返回的上次文档状态")?;
        label=state.name.clone();
        comps::project(doc,&state,cap,ctx)?
    };
    b.active=id;
    Ok((label,missing))
}
fn evaluate(mut doc:Document,selected:Vec<u64>,cmd:Command,mut previous:Option<Arc<Comp>>,cap:usize,ctx:&Work)->Result<Response>{
    ctx.checkpoint()?;
    if doc.layers.iter().any(canvas::effect::editing){return Err("请先结束图层原稿编辑".into());}
    let mut result=Response{changed:None,previous:None,list:None,note:None};
    let mut b=Library::load(&doc)?;
    let mut show=true;
    let mut focus=None;
    let mut edit=false;
    let mut title=None;
    let mut missing=0;
    match cmd{
        Command::Open(start)=>edit=start,
        Command::Smart=>{
            result.list=Some(List::smart(&doc,cap,ctx)?);
            result.previous=previous;
            return Ok(result);
        }
        Command::Instance(id)=>{
            let key=doc.active;
            comps::set_variant(&mut doc,key,id,cap,ctx)?;
            result.changed=Some((doc,"选择智能对象图层复合".into()));
            result.previous=previous;
            return Ok(result);
        }
        Command::Save(draft)=>{
            let Draft{id,name,comment,flags}=draft;
            if name.trim().is_empty(){return Err("请输入复合名称".into());}
            if let Some(id)=id{
                b.update(&mut doc,id,&name,&comment,flags,Some(&[]))?;
                title=Some("图层复合选项".into());focus=Some(id);
            }else{
                focus=Some(b.add(&mut doc,&name,&comment,flags)?);
                title=Some("新建图层复合".into());
            }
        }
        Command::Update(id,only_selected)=>{
            show=id.is_some();
            let id=id.or(b.active).ok_or("请先应用一个图层复合")?;
            let draft=Draft::from(b.find(id)?);
            if only_selected&&selected.is_empty(){return Err("请先选择要更新的图层".into());}
            b.update(&mut doc,id,&draft.name,&draft.comment,draft.flags,only_selected.then_some(selected.as_slice()))?;
            focus=Some(id);title=Some("更新图层复合".into());
        }
        Command::Duplicate(id)=>{focus=Some(b.duplicate(id)?);title=Some("复制图层复合".into());}
        Command::Remove(id)=>{
            focus=b.remove(id)?;
            if b.items.is_empty(){previous=None;}
            title=Some("删除图层复合".into());
        }
        Command::Move(id,to)=>{b.reorder(id,to)?;focus=Some(id);title=Some("移动图层复合".into());}
        Command::Cycle(_)|Command::Apply(_)=>{
            let id=match cmd{Command::Cycle(next)=>Some(b.cycle(next)?),Command::Apply(key)=>key,_=>unreachable!()};
            let (label,n)=apply(&mut doc,&mut b,id,&mut previous,cap,ctx)?;
            title=Some(label);missing=n;show=false;
        }
        Command::Export=>return Err(STALE.into()),
    }
    if let Some(label)=&title{
        b.save(&mut doc)?;
        result.note=Some(if missing==0{label.clone()}else{format!("{label} · 已跳过 {missing} 个缺失图层")});
    }
    if show{result.list=Some(List::load(&doc,&b,previous.is_some(),focus,edit)?);}
    result.previous=previous;
    result.changed=title.map(|t|(doc,t));
    ctx.checkpoint()?;
    Ok(result)
}
struct Browser{
    target:Target,list:List,edit:Option<Draft>,task:Option<Ticket<egui::ColorImage>>,
    texture:Option<egui::TextureHandle>,error:Option<String>,scroll:bool,
}
impl Browser{
    fn new(d:&Desk,list:List)->Self{
        let edit=list.editing.then(||Draft::new(list.rows.len()));
        Self{target:Target::new(d),list,edit,task:None,texture:None,error:None,scroll:true}
    }
    fn invalidate(&mut self){self.task=None;self.texture=None;self.error=None;}
    fn preview(&mut self,d:&Desk,prev:Option<Arc<Comp>>)->Result<()>{
        if self.texture.is_some()||self.error.is_some(){return Ok(());}
        if let Some(task)=&mut self.task{
            if let Some(answer)=task.try_take(){
                self.task=None;
                let image=answer?;
                self.texture=Some(d.context.load_texture("layer-comp",image,egui::TextureOptions::LINEAR));
            }else{d.context.request_repaint_after(Duration::from_millis(25));}
            return Ok(());
        }
        let (_,mut doc)=d.editor.snapshot();
        let smart=self.list.smart.is_some();
        let editing=self.edit.as_ref().is_some_and(|v|v.id.is_none());
        let id=self.list.selected;
        let pool=d.resources.queue()?;
        let cap=pool.stats().memory_limit.min(if d.android{384*MIB}else{768*MIB});
        self.task=Some(pool.submit(Priority::Interactive,cap,move|ctx|{
            if smart{
                let active=doc.active;
                smart::upgrade(&mut doc,active,cap,ctx)?;
                doc=smart::source(&doc,active,cap,ctx)?.into_document();
            }
            if !editing{
                if let Some(key)=id{
                    let b=Library::load(&doc)?;
                    comps::project(&mut doc,b.find(key)?,cap*3/4,ctx)?;
                }else if !smart&&let Some(prev)=prev{
                    comps::project(&mut doc,&prev,cap*3/4,ctx)?;
                }
            }
            let settings=Settings{sampler:output::Sampler::Linear,..Default::default()};
            let p=output::preview(&doc,&settings,640,cap/4,ctx)?;
            Ok(egui::ColorImage::from_rgba_unmultiplied([p.width as usize,p.height as usize],&p.rgba))
        })?);
        d.context.request_repaint_after(Duration::from_millis(20));
        Ok(())
    }
}
#[derive(Default)]
pub(super) struct Workspace{
    browser:Option<Browser>,picking:Option<Target>,format:Format,
    pub(super) progress:Option<(Arc<AtomicUsize>,usize)>,
}
impl Workspace{
    pub(super) fn open(&self)->bool{self.browser.is_some()||self.picking.is_some()}
    pub(super) fn reset_graphics(&mut self){if let Some(v)=&mut self.browser{v.invalidate();}}
    pub(super) fn reset(&mut self){self.browser=None;self.progress=None;}
    pub(super) fn back(&mut self)->bool{
        if self.picking.is_some(){return true;}
        if let Some(view)=&mut self.browser{
            if !view.list.rows.is_empty()&&view.edit.take().is_some(){view.invalidate();}
            else{self.browser=None;}
            return true;
        }
        false
    }
}
impl HistoryTools{
    #[cfg(test)]
    pub(crate) fn comp_ready(&self)->Result<bool>{
        if self.busy(){return Ok(false);}
        if let Some(e)=&self.problem{return Err(e.clone());}
        let Some(v)=&self.comps.browser else{return Ok(false);};
        if let Some(e)=&v.error{return Err(e.clone());}
        Ok(v.texture.is_some())
    }
    pub(crate) fn picking_comps(&self)->bool{self.comps.picking.is_some()}
    pub(super) fn comp_command(&mut self,d:&mut Desk,cmd:Command)->Result<()>{
        if let Some(view)=&mut self.comps.browser{
            if !view.target.matches(d){self.comps.reset();return Err(STALE.into());}
            view.task=None;
        }
        if matches!(cmd,Command::Export){
            self.comps.picking=Some(Target::new(d));
            d.requests.push(crate::Request::SaveAs{name:format!("{} · 图层复合.zip",output::safe_name(&d.projects.current.title))});
            return Ok(());
        }
        let (_,doc)=d.editor.snapshot();
        let previous=self.book().previous.clone();
        let selected=d.selected_layers();
        self.launch(d,"图层复合",move|cap,ctx|{
            Ok(Done::Comps(Box::new(evaluate(doc,selected,cmd,previous,cap,ctx)?)))
        })
    }
    pub(super) fn install_comps(&mut self,d:&mut Desk,reply:Response)->Result<()>{
        if let Some((doc,title))=reply.changed{
            d.editor.edit(&title,|current|{*current=doc;Ok(())})?;
            d.after_history();
            d.message=reply.note.unwrap_or(title);
        }
        self.book().previous=reply.previous;
        self.comps.browser=reply.list.map(|list|Browser::new(d,list));
        Ok(())
    }
    pub(super) fn comp_ui(&mut self,d:&mut Desk,ctx:&Context)->Result<()>{
        if self.comps.picking.is_some(){return Ok(());}
        let prev=self.book().previous.clone();
        let Some(view)=&mut self.comps.browser else{return Ok(());};
        if !view.target.matches(d){self.comps.reset();return Err(STALE.into());}
        if let Err(e)=view.preview(d,prev){view.error=Some(e);}
        let (close,command)=panel::show(ctx,view,&mut self.comps.format);
        if close{self.comps.reset();}
        else if let Some(command)=command{self.action(d,Action::Comp(command))?;}
        Ok(())
    }
}
impl Desk{
    pub(crate) fn resolve_comp_export(&mut self,path:Option<PathBuf>){
        let mut h=std::mem::take(&mut self.history_tools);
        let target=h.comps.picking.take();
        if let (Some(t),Some(path))=(target,path){
            if !t.matches(self){h.problem=Some(STALE.into());}
            else if let Err(e)=h.send_comps(self,path){h.problem=Some(e);}
        }
        self.history_tools=h;
        self.context.request_repaint();
    }
}

impl HistoryTools{
    fn send_comps(&mut self,d:&Desk,path:PathBuf)->Result<()>{
        if self.pending.is_some(){return Err(STALE.into());}
        if !d.android&&!path.extension().and_then(|ext|ext.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("zip")){
            return Err("请使用 .zip 后缀保存图层复合".into());
        }
        let total=self.comps.browser.as_ref().map(|v|v.list.rows.len()).ok_or(STALE)?;
        let format=self.comps.format;
        let progress=Arc::new(AtomicUsize::new(0));
        let count=progress.clone();
        let pool=d.resources.queue()?;
        let android=d.android;
        let budget=pool.stats().memory_limit.min(if android{512*MIB}else{1536*MIB});
        let (_,doc)=d.editor.snapshot();
        let task=pool.submit(Priority::Background,budget,move|ctx|{
            let mut book=Library::load(&doc)?;
            if total!=book.items.len(){return Err(STALE.into());}
            let target=output::Destination::Archive(path.clone(),if android{144<<20}else{512<<20});
            let report=output::deliver_with(&target,total,budget,ctx,|i,cap,ctx|{
                let c=&book.items[i];
                let mut projected=doc.clone();
                let missing=comps::project(&mut projected,c,cap/2,ctx)?;
                let entry=serde_json::json!({"id":c.id,"comment":c.comment,"capture":c.capture,"missing":missing});
                let variant=c.name.clone();
                book.active=Some(c.id);
                if format.layered(){book.save(&mut projected)?;}
                let name=format!("{:03}_{}.{}",i+1,output::safe_name(&variant),format.extension());
                let settings=Settings{format,..Default::default()};
                let size=projected.dimensions();
                Ok((Some(output::Item{doc:projected,size,name,variant,settings}),entry))
            },|done,_,_|count.store(done,Ordering::Relaxed))?;
            let mut message=format!("已导出 {} 个图层复合",report.count);
            if let Some(warning)=report.warnings.first(){message.push_str(&format!(" · {warning}"));}
            Ok(Done::Exported(message,android.then_some(path)))
        })?;
        self.comps.progress=Some((progress,total));
        self.pending=Some(Pending{target:Target::new(d),label:"正在导出图层复合",task});
        Ok(())
    }
}
