//! Compact tablet fill. A single draft owns the live line, ramp, pattern
//! and local history. The ordinary MouseDraw gradient tool keeps its native
//! press-to-release transaction and never borrows these controls.
use super::*;
use std::collections::VecDeque;
mod model;
mod cloud;
mod handles;
mod panel;
#[cfg(test)]mod tests;
use model::{Model,Style};
use handles::{Drag as Contact,Action};
use panel::Textures;

#[derive(Clone,Copy,Default,PartialEq,Eq)]
enum Popup{
    #[default]None,
    Styles,
    Colors(Option<usize>),
    Patterns,
}
#[derive(Clone,Copy)]
struct Return{
    extra:Option<u16>,tool:Option<u16>,picker:bool,background:bool,pan:bool,zoom:bool,turn:bool,
}
impl Return{
    fn capture(d:&Desk)->Self{
        let i=&d.input;
        Self{extra:i.extra,tool:d.selection_tool_id(),picker:i.picker,background:i.pick_background,
            pan:i.pan_tool,zoom:i.zoom_tool,turn:i.turn_tool}
    }
    fn restore(self,d:&mut Desk){
        if d.input.extra!=Some(270){return;}
        d.input.clear_tools();
        d.input.extra=self.extra;
        d.input.picker=self.picker;
        d.input.pick_background=self.background;
        d.input.pan_tool=self.pan;
        d.input.zoom_tool=self.zoom;
        d.input.turn_tool=self.turn;
        d.selection_restore_tool(self.tool);
    }
}

pub(super) struct Sheet{
    target:Target,
    back:Return,
    model:Model,
    past:VecDeque<Model>,
    future:Vec<Model>,
    grab:Option<Contact>,
    popup:Popup,
    textures:Textures,
    queued:bool,
    editing:Option<Model>,
    committing:bool,
    warning:String,
}
impl Sheet{
    fn new(d:&Desk,style:Style,back:Return)->Self{
        let model=Model::new(d,style);
        Self{target:Target::new(d),back,model,past:VecDeque::new(),future:Vec::new(),
            grab:None,popup:Popup::None,textures:Default::default(),queued:true,
            committing:false,editing:None,warning:String::new()}
    }
    pub(super) fn captured(&self)->bool{self.grab.is_some()}
    pub(super) fn reset(&mut self){
        self.interrupt();self.textures=Default::default();self.queued=true;
    }
    pub(super) fn interrupt(&mut self){
        if let Some(g)=self.grab.take(){self.model=g.before;}
        self.queued=true;
    }
    fn changed(&mut self,before:Model){
        if before==self.model{return;}
        if self.past.len()==40{self.past.pop_front();}
        self.past.push_back(before);
        self.future.clear();
        self.queued=true;
        self.warning.clear();
    }
    fn select(&mut self,style:Style){
        let before=self.model.clone();
        self.model.select(style);
        self.popup=Popup::None;
        self.changed(before);
    }
    pub(super) fn history(&mut self,redo:bool){
        if self.committing{return;}
        if let Some(old)=self.editing.take(){self.changed(old);}
        if self.grab.is_some(){self.interrupt();return;}
        self.popup=Popup::None;
        if redo{
            if let Some(model)=self.future.pop(){
                self.past.push_back(std::mem::replace(&mut self.model,model));
                self.warning.clear();
                self.queued=true;
            }
        }else if let Some(model)=self.past.pop_back(){
            self.future.push(std::mem::replace(&mut self.model,model));
            self.warning.clear();
            self.queued=true;
        }
    }
    fn tick(&mut self,d:&mut Desk,overlay:&mut preview::Overlay)->bool{
        if self.committing&&d.edits.busy(){return true;}
        if !self.target.matches(d)||d.input.extra!=Some(270)||!d.creative_active(){
            if !self.committing&&self.model.placed{d.message="操作目标已变化，未提交填充预览".into();}
            self.back.restore(d);
            overlay.clear();
            return false;
        }
        if self.committing{
            // A failed or cancelled edit leaves the original document token
            // untouched. Keep all local controls available for retry.
            self.committing=false;
            self.warning=d.message.clone();
            self.queued=true;
        }
        if std::mem::take(&mut self.queued){
            if self.model.placed{
                match self.model.recipe().and_then(|(q,source)|{q.check(d.editor.doc())?;Ok((q,source))}){
                    Ok((q,source))=>overlay.request(d,q,source),
                    Err(e)=>{self.warning=e;overlay.clear();}
                }
            }else{overlay.clear();}
        }
        overlay.update(d,self.grab.is_none());
        true
    }
}
impl Gradient{
    pub(super) fn creative_tick(&mut self,d:&mut Desk)->bool{
        let Some(mut sheet)=self.creative.take()else{return false;};
        if sheet.tick(d,&mut self.overlay){self.creative=Some(sheet);}
        true
    }
}

impl Desk{
    pub(crate) fn creative_filling(&self)->bool{self.gradient.creative.is_some()}
    pub(crate) fn creative_fill_dirty(&self)->bool{
        self.gradient.creative.as_ref().is_some_and(|s|s.model.placed||s.captured())
    }
    pub(crate) fn creative_fill_open(&mut self,code:u16)->bool{
        let style=match code{269|100=>Style::Solid,270|104=>Style::Linear,101=>Style::Pattern,_=>return false};
        if !self.creative_active()||self.gallery.open||self.input.contact.is_some(){return false;}
        if let Some(sheet)=self.gradient.creative.as_mut(){
            if !sheet.committing&&!sheet.captured(){sheet.select(style);self.context.request_repaint();}
            return true;
        }
        if self.gradient.modal()||self.gradient.captured()||self.edits.modal(){return false;}
        if self.selected_layers().len()!=1{self.message="请只选择一个图层".into();return false;}
        if !self.selection_finish(){return false;}
        self.finish_ink();
        if self.drafting.shape().is_some(){self.drafting_select(None);}
        let original=Return::capture(self);
        if !self.gradient_command(270)||self.input.extra!=Some(270){return false;}
        self.gradient.overlay.clear();
        self.gradient.adjustment=None;
        self.gradient.handles=None;
        self.gradient.bypass=None;
        let sheet=Sheet::new(self,style,original);
        self.gradient.creative=Some(Box::new(sheet));
        self.context.request_repaint();
        true
    }

    pub(crate) fn creative_fill_close(&mut self,apply:bool)->bool{
        let Some(mut sheet)=self.gradient.creative.take()else{return false;};
        self.context.request_repaint();
        if sheet.committing{self.gradient.creative=Some(sheet);return false;}
        if !apply{
            sheet.back.restore(self);
            self.gradient.overlay.clear();
            return true;
        }
        if !sheet.target.matches(self){
            self.gradient.overlay.clear();
            sheet.back.restore(self);
            self.message="图层或选区已变化，未提交旧填充".into();
            return false;
        }
        if self.edits.modal()||sheet.captured(){self.gradient.creative=Some(sheet);return false;}
        let input=sheet.model.recipe().and_then(|(q,t)|{q.check(self.editor.doc())?;Ok((q,t))});
        match input{
            Ok((recipe,source))=>{
                self.commit_gradient(recipe,source);
                sheet.committing=self.edits.busy();
                if !sheet.committing{sheet.warning=self.message.clone();}
            }
            Err(e)=>sheet.warning=e,
        }
        let queued=sheet.committing;
        self.gradient.creative=Some(sheet);
        queued
    }
    pub(super) fn creative_fill_cancel(&mut self)->bool{
        let Some(s)=self.gradient.creative.as_mut()else{return false;};
        if s.captured(){s.interrupt();}
        else if s.popup!=Popup::None{s.popup=Popup::None;}
        else{return self.creative_fill_close(false);}
        self.context.request_repaint();
        true
    }
    fn creative_fill_action(&mut self,action:Action){
        match action{
            Action::None=>{}
            Action::Apply=>{self.creative_fill_close(true);}
            Action::Cancel=>{self.creative_fill_close(false);}
        }
        self.context.request_repaint();
    }
    pub(super) fn creative_fill_window(&mut self,ctx:&Context){
        if self.gallery.open||self.patterns.modal()||self.materials.modal()||self.edits.modal()||self.shell.settings{return;}
        let Some(mut sheet)=self.gradient.creative.take()else{return;};
        let action=sheet.panel(self,ctx);
        self.gradient.creative=Some(sheet);
        if action!=Action::None{self.creative_fill_action(action);}
    }
    pub(super) fn creative_fill_pointer(&mut self,p:Pointer,at:Pos2)->bool{
        let Some(mut s)=self.gradient.creative.take()else{return false;};
        let action=s.pointer(self,p,at);
        self.gradient.creative=Some(s);
        if let Some(action)=action{
            self.creative_fill_action(action);true
        }else{false}
    }
}
