//! Editor-owned undo entries and local snapshots have separate budgets.
//! Only the result of a local history brush is ever part of the document.
mod catalog;
mod panel;
mod compositions;
#[cfg(test)]mod tests;

use crate::{desk::Desk,edits::Target,widgets};
use catalog::{Kind,Book,Origin,Snapshot,Source};
use egui::{Context,Ui,RichText,vec2,Rect,Pos2,Color32 as C};
use lucide_icons::Icon;
use mousedraw_canvas::{self as canvas,Blend,Document,Coord,HistoryId,InkPoint,StrokeSpec,Tool,
    history::{self,HistoryInk,HistoryValue,ArtStyle}};
use mousedraw_interchange as io;
use mousedraw_mds as mds;
use mousedraw_workset::{Context as Work,FrozenDocument,Ticket,Priority};
use serde::{Serialize,Deserialize};
use std::{collections::BTreeMap,sync::Arc,time::Duration};

const MIB:usize=1<<20;
const STALE:&str="工程或选定状态已更改，操作未覆盖当前画面";
const SHARED:&str="协作中的工程请使用协作撤销，或由选中状态新建独立工程";
type Result<T>=std::result::Result<T,String>;

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub(crate) struct Preferences{
    initial:bool,manual:bool,ask:bool,nonlinear:bool,
    hot:u32,snapshots:u32,art:ArtStyle,area:u8,tolerance:u8,blend:Blend,
}
impl Default for Preferences{
    fn default()->Self{
        Self{initial:true,manual:false,ask:true,nonlinear:false,hot:0,snapshots:0,
            art:ArtStyle::Medium,area:34,tolerance:0,blend:Blend::Normal}
    }
}
impl Preferences{
    fn hot(&self,pad:bool)->u32{
        if self.hot==0{if pad{88}else{256}}else{self.hot.clamp(16,if pad{512}else{4096})}
    }
    fn snapshots(&self,pad:bool)->u32{
        if self.snapshots==0{if pad{64}else{224}}else{self.snapshots.clamp(16,if pad{192}else{768})}
    }
    fn budget(&self,pad:bool)->usize{self.snapshots(pad) as usize*MIB}
}
enum Dialog{
    Options(Preferences,u32),Capture(Origin,String,Kind),Duplicate(Origin,String),Rename(u64,String),
    Confirm(String,String,Action),
}
enum Action{
    Comp(compositions::Command),
    Choose(bool),Fill(bool),Options,Apply(Preferences,u32),
    New(Origin,bool),Rename(u64),Title(u64,String),NewProject(Origin),
    Delete(u64),Erase(u64),Purge(bool),Clear(bool),Remove(u64),Forget(u64),
    Use(Origin,Read),Jump(u64),Release,
}
enum Read{Select(bool),Capture(String,Kind),Restore,Duplicate(String)}
enum Done{
    Comps(Box<compositions::Response>),
    Exported(String,Option<std::path::PathBuf>),
    Jump(u64,HistoryId,Document,Option<u64>),
    Snapshot(Snapshot),
    Project(Document,String),
    Source(Source),
    Replace(Document,String),
}
struct Pending{target:Target,label:&'static str,task:Ticket<Done>}
struct Automatic{key:u64,first:bool,task:Ticket<Snapshot>}
#[derive(Default)]
pub(crate) struct HistoryTools{
    pub prefs:Preferences,
    comps:compositions::Workspace,
    current:u64,
    books:BTreeMap<u64,Book>,
    dialog:Option<Dialog>,problem:Option<String>,
    pending:Option<Pending>,automatic:Vec<Automatic>,
}
impl HistoryTools{
    pub fn hot_limit(&self,pad:bool)->usize{self.prefs.hot(pad) as usize*MIB}
    pub fn busy(&self)->bool{self.pending.is_some()}
    pub fn modal(&self)->bool{self.dialog.is_some()||self.problem.is_some()||self.busy()||self.comps.open()}
    pub fn reset_graphics(&mut self){
        self.comps.reset_graphics();
        for book in self.books.values_mut(){for item in &mut book.items{item.texture=None;}}
    }
    fn book(&mut self)->&mut Book{self.books.entry(self.current).or_default()}
    fn sync(&mut self,d:&mut Desk){
        let key=d.projects.current.key;
        d.editor.set_nonlinear_history(self.prefs.nonlinear);
        if self.current==key&&self.books.len()<=d.projects.tabs.len()+1&&self.books.contains_key(&key){return;}
        if self.current!=key{
            self.current=key;
            self.dialog=None;self.problem=None;
            self.comps.reset();
        }
        let live=|k:u64|k==key||d.projects.tabs.iter().any(|t|t.file.key==k);
        self.books.retain(|&k,_|live(k));
        self.automatic.retain(|a|live(a.key));
        if !d.gallery.open&&!self.books.contains_key(&key){
            self.books.insert(key,Book::default());
            if self.prefs.initial&&d.data.is_absolute()&&!d.gallery.open{
                if let Err(e)=self.automatic(d,true){d.message=e;}
            }
        }
    }
    fn automatic(&mut self,d:&Desk,first:bool)->Result<()>{
        let key=self.current;
        if self.automatic.len()>=8{return Err("快照队列已满，请稍后手动新建快照".into());}
        let limit=self.prefs.budget(d.android);
        let space=self.book().remaining(limit)?;
        let q=d.resources.queue()?;
        let cap=q.stats().memory_limit.min(limit.saturating_mul(3)).min(512*MIB);
        let (rev,doc)=d.editor.snapshot();
        let title=if first{"打开工程".into()}else{format!("保存工程 · {rev}")};
        let task=q.submit(Priority::Idle,cap,move|ctx|catalog::capture(doc,title,Kind::Full,space,cap,ctx))?;
        self.automatic.push(Automatic{key,first,task});
        Ok(())
    }
    fn launch(&mut self,d:&Desk,label:&'static str,
        f:impl FnOnce(usize,&Work)->Result<Done>+Send+'static)->Result<()>{
        if self.pending.is_some(){return Err("请先等待当前历史操作完成".into());}
        let pool=d.resources.queue()?;
        let cap=pool.stats().memory_limit.min(if d.android{512*MIB}else{1536*MIB});
        let task=pool.submit(Priority::Interactive,cap,move|ctx|{ctx.checkpoint()?;f(cap,ctx)})?;
        self.pending=Some(Pending{target:Target::new(d),label,task});
        d.context.request_repaint();Ok(())
    }
    fn poll(&mut self,d:&mut Desk)->Result<()>{
        self.sync(d);
        let max=self.prefs.budget(d.android);
        let mut i=0;
        while i<self.automatic.len(){
            if let Some(result)=self.automatic[i].task.try_take(){
                let a=self.automatic.remove(i);
                if let Some(b)=self.books.get_mut(&a.key)
                    &&let Err(e)=result.and_then(|s|b.add(s,max,a.first))
                    &&a.key==self.current{
                    d.message=format!("未建立自动快照 · {e}");
                }
            }else{i+=1;}
        }
        if !self.automatic.is_empty(){d.context.request_repaint_after(Duration::from_millis(140));}
        let Some(work)=&mut self.pending else{return Ok(());};
        let Some(result)=work.task.try_take()else{
            d.context.request_repaint_after(Duration::from_millis(24));return Ok(());
        };
        let task=self.pending.take().ok_or(STALE)?;
        self.comps.progress=None;
        if !task.target.matches(d){return Err(STALE.into());}
        match result?{
            Done::Comps(response)=>self.install_comps(d,*response)?,
            Done::Exported(message,share)=>{
                d.message=message;
                if let Some(path)=share{d.requests.push(crate::Request::Share(path));}
                self.comps.reset();
            }
            Done::Snapshot(s)=>{
                self.book().add(s,max,false)?;
                d.message="已建立本次会话的快照".into();
            }
            Done::Source(s)=>{d.message=format!("恢复来源 · {}",s.title);self.book().source=Some(s);}
            Done::Project(doc,title)=>d.open_generated(doc,title),
            Done::Replace(doc,title)=>{
                d.editor.edit(&title,|current|{*current=doc;Ok(())})?;
                d.after_history();d.message=title;
            }
            Done::Jump(rev,id,doc,remove)=>self.finish_jump(d,rev,Some((id,doc)),remove)?,
        }
        Ok(())
    }
    fn finish_jump(&mut self,d:&mut Desk,state:u64,data:Option<(HistoryId,Document)>,remove:Option<u64>)->Result<()>{
        if d.lan.sharing(self.current){return Err(SHARED.into());}
        if let Some(victim)=remove{
            let index=d.editor.history_index(state).ok_or(STALE)?;
            if d.editor.history_point(index+1).is_none_or(|p|p.revision!=victim){return Err(STALE.into());}
        }
        d.editor.jump_history(state,data)?;
        if let Some(victim)=remove{d.editor.remove_next_history(victim)?;}
        d.after_history();
        d.message=if remove.is_some(){"已删除选定状态".into()}else{String::new()};
        Ok(())
    }
    fn jump(&mut self,d:&mut Desk,state:u64,remove:Option<u64>)->Result<()>{
        if d.lan.sharing(self.current){return Err(SHARED.into());}
        let index=d.editor.history_index(state).ok_or(STALE)?;
        if !d.editor.history_point(index).ok_or(STALE)?.parked{return self.finish_jump(d,state,None,remove);}
        let Some(HistoryValue::Cold(id))=d.editor.history_value(state)else{return Err(STALE.into());};
        let archive=catalog::cold(d,id)?;
        self.launch(d,"读取历史状态",move|cap,ctx|{
            let doc=archive.thaw_with_limit(ctx,cap)?;
            Ok(Done::Jump(state,id,doc,remove))
        })
    }
    fn read(&mut self,d:&Desk,origin:Origin,action:Read)->Result<()>{
        let (source,title,kind)=self.book().resolve(d,origin)?;
        match action{
            Read::Capture(name,scope)=>{
                let max=self.prefs.budget(d.android);
                let space=self.book().remaining(max)?;
                self.launch(d,"建立快照",move|cap,ctx|{
                    let (data,remaining)=source.for_capture(cap,ctx)?;
                    Ok(Done::Snapshot(catalog::capture(data,name,scope,space,remaining,ctx)?))
                })
            }
            Read::Select(single)=>{
                let size=d.editor.doc().dimensions();
                self.launch(d,"读取恢复来源",move|cap,ctx|{
                    let (data,remaining)=source.for_capture(cap,ctx)?;
                    let layer=single||kind==Kind::Layer;
                    let available=if layer{cap/2}else{(cap/2).min(remaining)};
                    let value=catalog::source(&data,layer,title,origin,size,available,ctx)?;
                    Ok(Done::Source(value))
                })
            }
            Read::Restore=>{
                if d.lan.sharing(self.current){return Err(SHARED.into());}
                let (_,host)=d.editor.snapshot();
                self.launch(d,"还原快照",move|cap,ctx|{
                    let (point,remaining)=if kind==Kind::Layer{source.for_capture(cap,ctx)?}
                        else{(source.read(cap,ctx)?,cap)};
                    let restored=catalog::restore(point,host,kind,remaining,ctx)?;
                    Ok(Done::Replace(restored,format!("还原快照 · {title}")))
                })
            }
            Read::Duplicate(name)=>self.launch(d,"由历史状态新建工程",move|cap,ctx|{
                Ok(Done::Project(catalog::separate(source.read(cap,ctx)?),name))
            }),
        }
    }
    fn action(&mut self,d:&mut Desk,action:Action)->Result<()>{
        if d.gallery.open||d.selections.painting(){return Err("请先返回画布并结束临时蒙版或通道编辑".into());}
        if !d.selection_finish(){return Err("请先处理当前选区".into());}
        d.finish_ink();
        if d.paint.busy()||d.editor.drawing(){
            return Err("请先完成当前笔迹".into());
        }
        match action{
            Action::Comp(cmd)=>self.comp_command(d,cmd)?,
            Action::Choose(art)=>{
                d.select_tool(Tool::Brush);
                if d.tool!=Tool::Brush||!d.input.ink_tool(){return Err("请先结束当前工具操作".into());}
                d.input.extra=Some(if art{386}else{385});
                d.history_open=true;
                if self.book().source.is_none(){d.message="点击历史状态左侧的笔尖，指定要恢复的来源".into();}
            }
            Action::Fill(keep)=>{
                let ink=self.book().source.as_ref().ok_or("请先从历史记录面板指定恢复来源")?.ink.clone();
                let (_,mut doc)=d.editor.snapshot();
                self.launch(d,"从历史记录填充",move|cap,ctx|{
                    if !history::restore_area(&mut doc,&ink,keep,cap,||ctx.checkpoint())?{
                        return Err("选中区域已与来源一致".into());
                    }
                    Ok(Done::Replace(doc,"从历史记录填充".into()))
                })?;
            }
            Action::Options=>{
                let mut opt=self.prefs.clone();
                opt.hot=opt.hot(d.android);opt.snapshots=opt.snapshots(d.android);
                self.dialog=Some(Dialog::Options(opt,d.resources.limits.steps));
            }
            Action::Apply(prefs,steps)=>{
                self.prefs=prefs;
                d.resources.limits.steps=steps.clamp(1,2048);
                d.editor.set_nonlinear_history(self.prefs.nonlinear);
            }
            Action::New(origin,prompt)=>{
                let title=self.book().default_name();
                if prompt{self.dialog=Some(Dialog::Capture(origin,title,Kind::Full));}
                else{self.read(d,origin,Read::Capture(title,Kind::Full))?;}
            }
            Action::Rename(id)=>{
                let name=self.book().items.iter().find(|v|v.id==id).ok_or(STALE)?.title.clone();
                self.dialog=Some(Dialog::Rename(id,name));
            }
            Action::Title(id,name)=>{
                let b=self.book();
                b.items.iter_mut().find(|v|v.id==id).ok_or(STALE)?.title=name.clone();
                if let Some(s)=&mut b.source&&s.origin==Origin::Snapshot(id){s.title=name;}
            }
            Action::NewProject(origin)=>{
                let (_,title,_)=self.book().resolve(d,origin)?;
                self.dialog=Some(Dialog::Duplicate(origin,format!("{} · {title}",d.projects.current.title)));
            }
            Action::Delete(rev)=>{
                let n=d.editor.history_index(rev).filter(|&i|i>0).ok_or("无法删除最早的状态")?;
                let name=d.editor.history_point(n).ok_or(STALE)?.label;
                let what=if self.prefs.nonlinear{"，后面的状态仍会保留"}else{"及之后的所有状态"};
                self.dialog=Some(Dialog::Confirm("删除历史状态".into(),format!("回到上一步，删除「{name}」{what}。"),Action::Erase(rev)));
            }
            Action::Erase(rev)=>{
                let n=d.editor.history_index(rev).filter(|&i|i>0).ok_or(STALE)?;
                let prior=d.editor.history_point(n-1).ok_or(STALE)?.revision;
                self.jump(d,prior,Some(rev))?;
            }
            Action::Purge(all)=>{
                let what=if all{"清除本工程的历史记录、快照与恢复来源。"}else{"清除撤销和重做记录，保留快照与恢复来源。"};
                self.dialog=Some(Dialog::Confirm("清除历史记录".into(),format!("{what}当前画面保持不变。该操作无法撤销。"),Action::Clear(all)));
            }
            Action::Clear(all)=>{
                d.editor.clear_history()?;
                if all{
                    self.automatic.retain(|job|job.key!=self.current);
                    *self.book()=Book::default();
                }
            }
            Action::Remove(id)=>{
                let name=&self.book().items.iter().find(|s|s.id==id).ok_or(STALE)?.title;
                let text=format!("移除快照「{name}」。当前画面保持不变。");
                self.dialog=Some(Dialog::Confirm("移除快照".into(),text,Action::Forget(id)));
            }
            Action::Forget(id)=>self.book().discard(id),
            Action::Jump(state)=>self.jump(d,state,None)?,
            Action::Use(origin,read)=>self.read(d,origin,read)?,
            Action::Release=>self.book().source=None,
        }
        Ok(())
    }
}
impl Desk{
    pub fn tick_history_tools(&mut self){
        let mut h=std::mem::take(&mut self.history_tools);
        if let Err(e)=h.poll(self){h.problem=Some(e);}
        self.history_tools=h;
    }
    pub fn history_on_save(&mut self){
        if !self.history_tools.prefs.manual||self.gallery.open{return;}
        let mut h=std::mem::take(&mut self.history_tools);
        h.sync(self);
        if let Err(e)=h.automatic(self,false){self.message=e;}
        self.history_tools=h;
    }
    pub fn history_command(&mut self,code:u16){
        if self.history_tools.modal()||self.gallery.open{return;}
        let mut h=std::mem::take(&mut self.history_tools);
        h.sync(self);
        let action=match code{
            380=>Some(Action::New(Origin::current(self),h.prefs.ask)),
            382=>Some(Action::Options),
            383=>Some(Action::Delete(self.editor.revision())),
            384=>Some(Action::Purge(false)),
            385|386=>Some(Action::Choose(code==386)),
            387|388=>Some(Action::Fill(code==388)),
            406..=412=>Some(Action::Comp(compositions::Command::from_code(code))),
            _=>None,
        };
        if let Some(a)=action&&let Err(e)=h.action(self,a){h.problem=Some(e);}
        self.history_tools=h;
        self.context.request_repaint();
    }
    pub fn history_back(&mut self)->bool{
        let h=&mut self.history_tools;
        if h.problem.take().is_some()||h.dialog.take().is_some(){return true;}
        if let Some(job)=&h.pending{job.task.cancel();return true;}
        if h.comps.back(){return true;}
        false
    }
    pub fn start_history_ink(&mut self,spec:StrokeSpec,point:InkPoint)->bool{
        let Some(code @ (385|386))=self.input.extra.filter(|_|spec.tool==Tool::Brush)else{
            return self.paint.start(&mut self.editor,spec,point);
        };
        let h=&self.history_tools;
        let Some(s)=h.books.get(&self.projects.current.key).and_then(|b|b.source.as_ref())else{
            self.history_open=true;self.message="请先点击历史状态左侧的笔尖，选择恢复来源".into();
            return false;
        };
        let mut source=s.ink.clone();
        if let Err(e)=source.check(self.editor.doc()){self.message=e;return false;}
        source.blend=h.prefs.blend;
        source.art=(code==386).then_some(h.prefs.art);
        source.area=h.prefs.area;source.tolerance=h.prefs.tolerance;
        self.paint.start_history(&mut self.editor,spec,point,source)
    }
}
