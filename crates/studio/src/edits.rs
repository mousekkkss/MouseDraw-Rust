//! Pixel operations run on immutable snapshots. Publish history and the internal
//! clipboard together, after checking the project and precisely targeted plane.
use crate::desk::Desk;
use mousedraw_canvas::{Blend,Document,Layer,SelectionToken,rgba16};
use mousedraw_workset::{Context,Priority,Ticket};
use mousedraw_edits::{self as edit,Clipboard,Merge,Pass,Paste,Work};
use egui::Ui;
mod fill;
mod paper;
mod clear;
pub(crate) mod system;

#[derive(Clone, Copy)]
pub(crate) enum SystemImage { Paste, Copy, Merged }
#[cfg(test)]mod tests;
type Result<T>=std::result::Result<T,String>;

pub(crate) struct Target{
    key:u64,
    revision:u64,
    layer:u64,
    mask:bool,
    selection:Option<SelectionToken>,
}
impl Target{
    pub fn new(d:&Desk)->Self{
        let doc=d.editor.doc();
        Self{key:d.projects.current.key,revision:d.editor.revision(),layer:doc.active,mask:doc.edit_mask,
            selection:doc.selection.as_ref().map(|s|s.token())}
    }
    pub fn matches(&self,d:&Desk)->bool{
        let doc=d.editor.doc();
        d.projects.current.key==self.key && !d.editor.drawing() && !d.paint.busy() && !d.gallery.open
            && d.editor.revision()==self.revision && doc.active==self.layer && doc.edit_mask==self.mask
            && match (&self.selection,&doc.selection){
                (Some(a),Some(b))=>a.matches(b),
                (None,None)=>true,_=>false,
            }
    }
}
#[derive(Default)]
pub(crate) struct Outcome{
    pub(crate) publish:Option<system::Prepared>,
    pub transform:bool,
    pub doc:Option<Document>,
    pub clipboard:Option<Clipboard>,
    pub message:String,
}
impl Outcome{
    pub fn update(doc:Document)->Self{Self{doc:Some(doc),..Default::default()}}
}
struct Pending{label:String,target:Target,task:Ticket<Outcome>,start:f64,action:Option<crate::actions::ActionParam>}
#[derive(Default)]
pub(crate) struct Edits{
    pending:Option<Pending>,
    clip:Option<Clipboard>,
    system: Option<std::sync::Arc<dyn system::ImageClipboard>>,
    dialog:Option<(Target,fill::Dialog)>,
    paper:Option<paper::Dialog>,
    clear:Option<Target>,
    recipe:fill::Options,
}
impl Edits{
    pub fn busy(&self)->bool{self.pending.is_some()}
    pub(crate) fn clipboard(&self)->Option<&Clipboard>{self.clip.as_ref()}
    pub fn modal(&self)->bool{self.busy()||self.dialog.is_some()||self.paper.is_some()||self.clear.is_some()}
}

impl Desk{
    pub(crate) fn submit_edit<F>(&mut self,label:impl Into<String>,op:F)
    where F:FnOnce(Document,usize,&Context)->Result<Outcome>+Send+'static{
        self.submit_recorded(label,None,op);
    }
    pub(crate) fn submit_recorded<F>(&mut self,label:impl Into<String>,action:Option<crate::actions::ActionParam>,op:F)
    where F:FnOnce(Document,usize,&Context)->Result<Outcome>+Send+'static{
        if self.edits.modal()||self.gallery.open{return;}
        self.finish_ink();
        let label=label.into();
        let budget=self.resources.limits.bytes() / if self.low_memory(){4}else{2};
        let target=Target::new(self);
        let (_,doc)=self.editor.snapshot();
        match self.resources.queue().and_then(|pool|pool.submit(Priority::Interactive,budget,move|ctx|{
            ctx.checkpoint()?;
            let result=op(doc,budget,ctx)?;
            ctx.checkpoint()?;
            Ok(result)
        })){
            Err(e)=>self.message=e,
            Ok(task)=>{
                self.message.clear();
                self.edits.pending=Some(Pending{label,target,task,start:self.now,action});
            }
        }
        self.context.request_repaint();
    }
    pub(crate) fn edit_pixels<F>(&mut self,label:impl Into<String>,f:F)
    where F:FnOnce(&mut Document,&mut Work<'_>)->Result<()>+Send+'static{
        self.edit_recorded(label,None,f);
    }
    pub(crate) fn edit_recorded<F>(&mut self,label:impl Into<String>,action:Option<crate::actions::ActionParam>,f:F)
    where F:FnOnce(&mut Document,&mut Work<'_>)->Result<()>+Send+'static{
        self.submit_recorded(label,action,move|mut doc,budget,ctx|{
            f(&mut doc,&mut Work::new(ctx,budget))?;
            Ok(Outcome::update(doc))
        });
    }
    pub(crate) fn cancel_edit(&mut self)->bool{
        if let Some(job)=self.edits.pending.take(){
            job.task.cancel();
            self.message="已取消操作".into();
        }else if self.edits.dialog.take().is_none()&&self.edits.paper.take().is_none()&&self.edits.clear.take().is_none(){
            return false;
        }
        self.context.request_repaint();
        true
    }
    pub(crate) fn tick_edits(&mut self){
        if self.edits.dialog.as_ref().is_some_and(|(target,_)|!target.matches(self)){
            self.edits.dialog=None;
            self.message="图层或选区已变化，请重新打开".into();
        }
        let Some(job)=&mut self.edits.pending else{return;};
        let Some(res)=job.task.try_take()else{return;};
        let Some(job)=self.edits.pending.take()else{return;};
        self.message=match res{
            Err(e)=>e,
            Ok(_) if !job.target.matches(self)=>"图层或选区已变化，保留当前内容".into(),
            Ok(out)=>{
                if let Some(publish) = out.publish {
                    self.message = match publish() { Ok(())=>out.message,Err(e)=>e };
                    self.context.request_repaint();
                    return;
                }
                if let Some(doc)=out.doc{
                    let old=if doc.selection.is_none(){self.editor.doc().selection.clone()}else{None};
                    if let Err(e)=self.editor.edit(&job.label,move|d|{*d=doc;Ok(())}){
                        self.message=e;
                        return;
                    }
                    if old.is_some(){self.shell.last_selection=old;}
                    self.action_committed(job.action);
                    self.after_history();
                }
                if let Some(clip)=out.clipboard{self.edits.clip=Some(clip);self.action_clipboard();}
                if out.transform{self.geometry.after_paste();}
                out.message
            }
        };
        self.context.request_repaint();
    }
    pub(crate) fn edit_ui(&mut self,ctx:&egui::Context){
        if self.edits.clear.is_some(){self.clear_layer_ui(ctx);return;}
        if self.edits.paper.is_some(){self.paper_ui(ctx);return;}
        if let Some(pending)=&self.edits.pending{
            let wait=0.16-(self.now-pending.start);
            if wait>0.{
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait.min(0.16)));
                return;
            }
            let cancel=egui::Modal::new("pixels-busy".into()).show(ctx,|ui|{
                ui.horizontal(|ui|{
                    ui.spinner();
                    ui.label(&pending.label);
                    ui.button("取消").clicked()
                }).inner
            }).inner;
            if cancel{self.cancel_edit();}
        }else if let Some((target,mut dialog))=self.edits.dialog.take(){
            match dialog.show(ctx){
                Some(false)=>{}
                None=>self.edits.dialog=Some((target,dialog)),
                Some(true)=>{
                    self.edits.recipe=dialog.opts.clone();
                    dialog.apply(self);
                }
            }
        }
    }
    pub(crate) fn edit_command(&mut self,code:u16,selected:Vec<u64>)->bool{
        if self.edits.modal()||self.gallery.open{return false;}
        self.finish_ink();
        let title=self.shortcuts.title(code);
        match code{
            29..=31=>{
                self.submit_edit(title,move|mut doc,budget,ctx|{
                    let mut work=Work::new(ctx,budget);
                    let clip=edit::copy(&doc,code==31,&mut work)?;
                    if code==29{edit::fill(&mut doc,Pass::clear(false),&mut work)?;}
                    Ok(Outcome{publish:None,transform:false,doc:(code==29).then_some(doc),clipboard:Some(clip),
                        message:if code==29{"已剪切"}else{"已复制"}.into()})
                });
            }
            32..=35=>{
                let Some(clip)=self.edits.clip.clone()else{
                    if code == 32 && self.edits.system.is_some() {
                        return self.paste_system_image();
                    }
                    self.message="请先复制图像或选区".into();
                    return true;
                };
                let mode=match code{34=>Paste::Inside,35=>Paste::Outside,_=>Paste::Place};
                self.submit_edit(title,move|mut doc,budget,ctx|{
                    edit::paste(&mut doc,&clip,mode,&mut Work::new(ctx,budget))?;
                    Ok(Outcome{transform:code==32,..Outcome::update(doc)})
                });
            }
            36..=41=>{
                let pass=if code<=37{Pass::clear(code==37)}else{
                    let color=if code%2==1{
                        let [r,g,b]=self.background;rgba16([r,g,b,255])
                    }else{self.color16()};
                    Pass{preserve_alpha:code>=40,..Pass::solid(color)}
                };
                self.edit_pixels(title,move|d,w|edit::fill(d,pass,w));
            }
            42|43=>{
                if code==43&&self.editor.doc().selection.is_none(){
                    self.message="请先建立选区".into();
                }else{
                    self.edits.dialog=Some((Target::new(self),fill::Dialog::new(self,code)));
                }
            }
            113|114=>self.edit_pixels(title,move|d,w|edit::extract(d,code==114,w).map(drop)),
            119|164..=167=>{
                let how=match code{
                    119=>Merge::Clipping,164=>Merge::Visible,165=>Merge::StampVisible,
                    166=>Merge::StampSelection,_=>Merge::Flatten,
                };
                self.edit_pixels(title,move|d,w|edit::combine(d,how,&selected,w).map(drop));
            }
            _=>return false,
        }
        self.context.request_repaint();
        true
    }
}
