//! The bucket snapshots its active layer, selection, options, reference IDs
//! and pressure path at contact time. Only a completed gesture starts a job.
use crate::{Desk,Phase,Pointer,Source,edits::Target as Stamp,gesture::Barrel,widgets};
use egui::{Color32 as C,Context,Pos2,Rect,RichText,Stroke,TextureHandle,Ui,Vec2,pos2,vec2};
use lucide_icons::Icon;
use mousedraw_canvas::{Blend,Color,Document,rgba16,rgba8};
use mousedraw_edits::{self as edit,bucket::{self as core,Dot,Expand,Ink,Mix,Mode,Options,Reference,Request,Target}};
use mousedraw_workset::{Priority,Ticket};
use serde::{Deserialize,Serialize};
use std::{collections::BTreeSet,time::Duration};
mod interaction;
mod panel;
mod preview;
#[cfg(test)]
mod tests;
const MIB:usize=1<<20;
type Result<T>=std::result::Result<T,String>;

#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
struct Preset{name:String,options:Options}
#[derive(Clone,Debug,Default,PartialEq,Eq,Serialize,Deserialize)]
#[serde(default)]
pub(crate) struct Settings{
    pub options:Options,presets:Vec<Preset>,
}
impl Settings{
    fn normalize(&mut self){
        if !self.options.valid(){self.options=Options::default();}
        self.presets.truncate(48);
        self.presets.retain(|p|p.options.valid()&&p.name.chars().count()<=64&&!p.name.trim().is_empty());
    }
}
struct Drag{
    first:Pointer,origin:Pos2,stamp:Stamp,selected:Vec<u64>,request:Request,
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Tab{Region,Source,Paint}
struct Dialog{
    stamp:Stamp,refs:BTreeSet<u64>,selected:Vec<u64>,settings:Settings,tab:Tab,
    preview:preview::State,preset:Option<usize>,name:Option<String>,remove:bool,error:String,
    #[cfg(test)] bounds:[Rect;7],
}
#[derive(Default)]
pub(crate) struct Bucket{
    pub settings:Settings,drag:Option<Drag>,panel:Option<Box<Dialog>>,
}
impl Bucket{
    pub fn captured(&self)->bool{self.drag.is_some()}
    pub fn modal(&self)->bool{self.panel.is_some()}
    pub fn busy(&self)->bool{self.panel.as_ref().is_some_and(|p|p.preview.busy())}
    pub fn reset_graphics(&mut self){
        if let Some(d)=&mut self.panel{d.preview.invalidate(0.);}
    }
}
fn pigment(d:&Desk,o:&Options)->Color{
    let [r,g,b]=d.background;
    o.pigment(d.color16(),rgba16([r,g,b,255]))
}

impl Desk{
    pub fn bucket_command(&mut self)->bool{
        if self.bucket.modal()||self.bucket.captured(){return true;}
        if !self.selection_finish(){return true;}
        if self.input.extra==Some(269){self.open_bucket_settings();return true;}
        self.finish_ink();
        self.selection_tool_reset();self.input.clear_tools();self.input.extra=Some(269);
        self.bucket.settings.normalize();self.message.clear();
        self.context.request_repaint();
        true
    }
    fn open_bucket_settings(&mut self){
        if self.gallery.open||self.editor.drawing()||self.paint.busy()||self.edits.modal(){return;}
        self.bucket.settings.normalize();
        let mode=self.bucket.settings.options.mode;
        self.bucket.panel=Some(Box::new(Dialog{
            stamp:Stamp::new(self),settings:self.bucket.settings.clone(),
            refs:core::references(self.editor.doc()),selected:self.selected_layers(),tab:Tab::Region,
            preview:preview::State::new(mode),preset:None,name:None,remove:false,error:String::new(),
            #[cfg(test)] bounds:[Rect::NOTHING;7],
        }));
        self.context.request_repaint();
    }
    pub fn bucket_interrupt(&mut self){
        if self.bucket.drag.take().is_some(){self.input.last=None;self.context.request_repaint();}
        if let Some(panel)=&mut self.bucket.panel{panel.preview.interrupt();}
    }
    pub fn bucket_cancel(&mut self)->bool{
        if let Some(panel)=&mut self.bucket.panel{
            if panel.name.take().is_none()&&!std::mem::take(&mut panel.remove)&&!panel.preview.interrupt(){
                self.bucket.panel=None;
            }
        }else if self.bucket.captured(){self.bucket_interrupt();}
        else{return false;}
        self.context.request_repaint();true
    }
    pub fn tick_bucket(&mut self){
        if self.bucket.captured()&&self.input.extra!=Some(269){self.bucket_interrupt();}
        let Some(mut p)=self.bucket.panel.take()else{return;};
        if !p.stamp.matches(self){
            self.message="工程或图层已变化，本次填充设置未应用".into();return;
        }
        p.tick(self);
        self.bucket.panel=Some(p);
    }
    pub fn bucket_windows(&mut self,ctx:&Context){
        let Some(mut panel)=self.bucket.panel.take()else{return;};
        match panel.show(self,ctx){
            Some(false)=>{}
            Some(true)=>{
                if !panel.stamp.matches(self){
                    self.message="工程或图层已变化，本次设置未应用".into();
                }else{
                    let result=if core::references(self.editor.doc())==panel.refs{Ok(())}else{
                        self.editor.edit("设置填充参照层",|d|core::assign_references(d,&panel.refs))
                    };
                    if let Err(err)=result{panel.error=err;self.bucket.panel=Some(panel);return;}
                    self.bucket.settings=panel.settings;
                    self.message.clear();self.context.request_repaint();
                }
            }
            None=>self.bucket.panel=Some(panel),
        }
    }
    fn publish_bucket(&mut self,drag:Drag){
        if !drag.stamp.matches(self)||drag.selected!=self.selected_layers(){
            self.message="图层或选区已变化，未填充".into();return;
        }
        let req=drag.request;
        if let Err(e)=req.check(){self.message=e;return;}
        let action=self.action_bucket(&req);
        self.edit_recorded(req.options.mode.name(),action,move|doc,w|core::fill(doc,&req,&drag.selected,w));
    }
    #[cfg(test)]
    pub fn bucket_example(&mut self){
        self.bucket.settings.options=Options{gap:3,scale:2,..Default::default()};
        self.bucket_command();
        if !self.bucket.modal(){self.open_bucket_settings();}
    }
}
#[cfg(test)]
impl Bucket{
    pub fn preview_ready(&self)->Result<bool>{
        self.panel.as_ref().ok_or("填充设置未打开")?.preview.ready()
    }
}
