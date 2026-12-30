//! Native generation dock and independent candidate workbench. Allocated on
//! first use, with service state deliberately separate from project data.
use crate::{Event,Request,Pointer,Phase,Source,View,desk::Desk};
use egui::{self,Color32,Context,Pos2,Rect,Response,RichText,Stroke,Ui,Vec2,pos2,vec2};
use lucide_icons::Icon;
use mousedraw_canvas::{Depth,Document};
use mousedraw_fusion::{self as fusion,Plane};
use mousedraw_generation::{self as generation,Mode,Params,Plan,rat,novel::Reference};
use mousedraw_refine::{Area,Board,Bytes,Candidate,Frame,Project};
use mousedraw_workset::{Context as Work,Priority,Scheduler,Ticket};
use serde_json::{Value,json};
use std::{collections::{BTreeMap,VecDeque},path::PathBuf,sync::Arc,time::Duration};

mod book;
mod service;
mod jobs;
mod files;
mod previews;
pub(crate) mod stage;
mod regions;
mod mix;
mod shelf;
mod panel;
mod controls;
mod board;
mod boxes;
mod review;
mod catalog;
mod quality;
#[cfg(test)] mod tests;
use book::Book;
use panel::*;
const MIB:usize=1<<20;
const CHANGED:&str="精修数据已由其他操作改动，请先另存当前工作台或重新载入";
type Result<T>=std::result::Result<T,String>;
fn work_limit(d:&Desk)->usize{
    let high=if d.android{384}else{1024}*MIB;
    let limit=(d.resources.limits.bytes()/4*3).min(high);
    if d.low_memory(){limit.min(96*MIB)}else{limit}
}

#[derive(Default,Clone,Copy,PartialEq,Eq)]
enum Page{#[default] Generate,Boxes,Queue,History,Quality,Export}
#[derive(Default)]
pub(crate) struct Workspace{room:Option<Box<Room>>}
#[derive(Default)]
struct Room{
    open:bool,full:bool,opening:Option<(u64,Ticket<Book>)>,book:Option<Box<Book>>,
    parked:BTreeMap<u64,Box<Book>>,
    page:Page,dock_page:Page,subpage:u8,collapse:bool,drawer:bool,show_strip:bool,
    error:String,info:String,
    refs:Vec<Reference>,services:service::Services,jobs:jobs::Jobs,
    gallery:shelf::Shelf,images:previews::Cache,
    scene:stage::SceneView,
    files:files::Files,
    regions:regions::Tools,
    mixer:mix::Mix,
    catalog:catalog::Picker,
    quality:quality::Panel,
    last_key:u64,
    restore:bool,close_after_save:bool,
    check_quit:bool,wait_quit:bool,save_after:bool,closing:Option<bool>,
    result_index:usize,
    bounds:Option<Rect>,
    columns:u32,rows:u32,
    export_format:usize,
    all_versions:bool,
    show_guides:bool,
    all_candidates:bool,
    drop_frame:Option<String>,
    pending_reload:bool,
    last_action:Option<Params>,
    ref_index:usize,
    preview:Option<(String,Bytes)>,
    rat_previous:Option<rat::Settings>,
    confirm_remove:Option<String>,
}
impl Workspace{
    pub fn full(&self)->bool{self.room.as_ref().is_some_and(|s|s.open&&s.full)}
    pub fn visible(&self)->bool{self.room.as_ref().is_some_and(|s|s.open)}
    pub fn modal(&self)->bool{self.room.as_ref().is_some_and(|s|s.open&&(s.full||s.blocked()))}
    pub fn blocks(&self,p:Pos2)->bool{self.modal()||self.room.as_ref().is_some_and(|r|r.open&&r.bounds.is_some_and(|a|a.contains(p)))}
    pub fn drawing_box(&self)->bool{
        self.room.as_ref().is_some_and(|s|s.open&&!s.full&&!s.blocked()&&s.page==Page::Boxes&&s.regions.edit)
    }
    pub fn reset_graphics(&mut self){
        if let Some(r)=self.room.as_deref_mut(){
            r.images.clear();r.scene.release();r.mixer.reset_graphics();
        }
    }
    pub fn pressure(&mut self){
        self.reset_graphics();
        if let Some(r)=self.room.as_deref_mut(){
            r.services.encodings.clear();r.quality.cancel();
            r.parked.retain(|_,b|!b.clean());
            for b in r.parked.values_mut(){b.pressure();}
            if let Some(b)=&mut r.book{b.pressure();}
            if !r.open&&r.book.as_ref().is_some_and(|b|b.clean()){r.book=None;}
        }
    }
}
impl Room{
    fn blocked(&self)->bool{
        self.opening.is_some()||self.services.dialog||self.jobs.review.is_some()||self.jobs.stop_prompt||
            self.catalog.open()||self.mixer.open()||self.preview.is_some()||self.confirm_remove.is_some()||
            self.files.modal()||self.check_quit||self.restore
    }
    fn tell(&mut self,r:Result<()>){
        match r{Err(e)=>self.error=e,Ok(())=>self.error.clear()}
    }
    fn hide(&mut self){
        self.open=false;self.bounds=None;self.full=false;self.opening=None;self.drawer=false;
        self.services.dismiss();self.catalog.close();self.regions.cancel(self.book.as_deref_mut());
        self.preview=None;self.scene.release();self.images.clear();
        self.jobs.dismiss();self.close_after_save=false;
        self.confirm_remove=None;self.drop_frame=None;
    }
    fn board_mode(&mut self,full:bool){
        if self.full==full{return;}
        self.regions.cancel(self.book.as_deref_mut());
        if full{
            self.dock_page=self.page;
            self.page=Page::Boxes;
            self.show_strip=true;
        }else{
            self.page=self.dock_page;
            self.scene.release();
        }
        self.regions.edit=false;self.drawer=false;self.full=full;
    }
    fn dismiss(&mut self,d:&Desk)->bool{
        if self.check_quit{self.check_quit=false;self.closing=None;}
        else if self.preview.take().is_some()||self.confirm_remove.take().is_some(){}
        else if self.restore{self.restore=false;}
        else if self.services.dialog{self.services.dismiss();}
        else if self.mixer.open(){self.mixer.back();}
        else if self.catalog.open(){self.catalog.close();}
        else if self.jobs.stop_prompt||self.jobs.review.is_some()||self.jobs.preparing(){self.jobs.dismiss();}
        else if self.files.modal(){self.files.cancel();}
        else if self.opening.is_some(){self.hide();}
        else if self.regions.cancel(self.book.as_deref_mut()){}
        else if self.regions.edit{self.regions.edit=false;}
        else if self.full&&self.drawer{self.drawer=false;}
        else if self.full{self.board_mode(false);}
        else if self.open{
            if let Some(b)=self.book.as_deref_mut()&&!b.clean(){
                self.close_after_save=true;b.due=d.now;
                if !b.failure.is_empty(){self.restore=true;}
            }else{self.hide();}
        }else{return false;}
        true
    }
    fn load(&mut self,d:&Desk)->Result<()>{
        let key=d.projects.current.key;
        self.last_key=key;
        if let Some(b)=self.book.as_ref(){
            if b.matches(d)||b.front(d)&&!b.clean(){return Ok(());}
        }
        self.regions.cancel(self.book.as_deref_mut());
        self.scene.release();
        if let Some(b)=self.book.take()&&!b.clean(){self.parked.insert(b.key,b);}
        if let Some(b)=self.parked.remove(&key){
            self.book=Some(b);
        }else{
            self.opening=Some((key,book::read(d)?));
        }
        Ok(())
    }
    fn start(&mut self,d:&Desk,boxes:bool)->Result<()>{
        self.open=true;self.collapse=false;
        self.close_after_save=false;
        self.info.clear();self.error.clear();
        self.page=if boxes{Page::Boxes}else{Page::Generate};
        self.regions.edit=boxes;
        self.services.init(d);
        self.load(d)
    }
    fn background(&mut self,d:&mut Desk)->Result<()>{
        self.services.tick(d);
        if self.last_key!=d.projects.current.key{
            self.quality=Default::default();self.gallery=Default::default();
            // Modal decisions and deferred save/close intents always belong
            // to the initiating project. A later tab must never inherit them.
            self.files.subject=None;self.files.cancel();self.files.show_board=false;
            self.check_quit=false;self.wait_quit=false;self.restore=false;
            self.closing=None;self.pending_reload=false;self.save_after=false;
            if self.last_key!=0{
                self.hide();self.refs.clear();self.ref_index=0;self.last_action=None;
                if let Some(b)=self.book.take()&&!b.clean(){self.parked.insert(b.key,b);}
                self.mixer=Default::default();
            }
            self.last_key=d.projects.current.key;
            if let Some(b)=self.parked.remove(&self.last_key){self.book=Some(b);self.open=true;}
        }
        if let Some((key,task))=&mut self.opening&&let Some(result)=task.try_take(){
            let allow=d.projects.current.key==*key;
            self.opening=None;
            if allow{
                match result{
                    Ok(b)=>{self.scene.release();self.book=Some(Box::new(b));}
                    Err(e)=>{if self.book.is_none(){self.hide();}else{self.restore=true;}return Err(e);}
                }
            }
        }
        if let Some(b)=&mut self.book&&self.opening.is_none()&&!self.pending_reload&&!self.restore{
            match b.tick(d,self.close_after_save||self.save_after||self.closing.is_some()){
                Ok(false)=>{
                    self.regions.cancel(Some(b));self.scene.release();self.book=None;
                    if self.open{self.load(d)?;}
                }
                Err(e)=>{b.failure=e;self.open=true;self.close_after_save=false;self.save_after=false;self.closing=None;}
                Ok(true)=>{}
            }
        }
        if self.close_after_save&&self.book.as_ref().is_none_or(|b|b.clean()){self.hide();}
        self.images.tick(d);
        self.catalog.tick(d,&self.services);
        self.jobs.tick(d,&mut self.services)?;
        self.gallery.tick(d,&mut self.jobs,&mut self.info,&mut self.error)?;
        if self.opening.is_none()&&let Some(mut b)=self.book.take(){
            let outcome=self.work(d,&mut b);
            self.book=Some(b);
            outcome?;
        }
        if self.jobs.finish_layer(d)?{self.info=d.message.clone();}
        Ok(())
    }
    fn work(&mut self,d:&mut Desk,b:&mut Book)->Result<()>{
        self.files.tick(d,b,&mut self.refs,&mut self.info)?;
        if std::mem::take(&mut self.files.show_board)&&self.open{
            self.regions.cancel(Some(b));self.board_mode(true);
        }
        self.quality.tick(d,b,&mut self.info)?;
        self.mixer.tick(d,b)?;
        if std::mem::take(&mut self.pending_reload){
            match book::read(d){
                Ok(task)=>{self.opening=Some((b.key,task));self.regions.cancel(Some(b));}
                Err(e)=>{self.restore=true;return Err(e);}
            }
            return Ok(());
        }
        if self.open&&self.full&&!self.mixer.open(){self.scene.tick(d,b)?;}

        if !self.jobs.recently_done||self.jobs.placing.is_some()||self.jobs.product.as_ref().is_some_and(|p|!p.issue.is_empty())||d.editor.drawing()||d.paint.busy()||d.input.contact.is_some()||
            !b.clean()||self.mixer.open()||d.gallery.open||d.edits.modal()||d.geometry.active()||d.actions.modal()||d.close{return Ok(());}
        let Some(v)=self.jobs.product.as_ref()else{return Ok(());};
        self.jobs.recently_done=false;
        if v.target.key!=b.key{
            self.info="另一工程的任务已完成，请在生成历史中核对".into();
            if v.issue.is_empty(){self.jobs.product=None;}
            return Ok(());
        }
        if v.target.full&&!v.plan.params.ordinary_layer{
            let late=v.target.late(d,b);
            self.jobs.attach(b,late,d.now)?;
            self.info=self.jobs.messages.front().cloned().unwrap_or_default();
        }else{
            self.jobs.begin_layer(d,false,v.target.full)?;
        }
        Ok(())
    }
}

impl Desk{
    pub(crate) fn ai_command(&mut self,code:u16)->bool{
        if self.gallery.open||self.geometry.active()||self.paint.busy()||self.creative_filling()||self.editor.drawing(){
            self.message="请先完成当前画布操作".into();return true;
        }
        if !self.selection_finish()||!self.guides_finish(){return true;}
        let mut r=self.ai.room.take().unwrap_or_default();
        if r.open&&code==318{r.dismiss(self);}
        else if r.open&&code==347{r.page=Page::Boxes;r.regions.edit=true;r.collapse=false;}
        else if let Err(e)=r.start(self,code==347){self.message=e;r.hide();}
        self.ai.room=Some(r);
        self.context.request_repaint();true
    }
    pub(crate) fn ai_file(&mut self,event:&Event)->bool{
        if !matches!(event,Event::Open(_)|Event::OpenCancelled|Event::SavePath(_)){return false;}
        let Some(mut room)=self.ai.room.take()else{return false;};
        let handled=match room.files.event(self,room.book.as_deref(),event){
            Ok(v)=>v,Err(e)=>{room.error=e;true}
        };
        self.ai.room=Some(room);handled
    }
    pub(crate) fn ai_back(&mut self)->bool{
        if !self.ai.visible()||self.lan.open||self.close||self.projects.modal()||self.shell.settings||self.gallery.open||self.geometry.active(){return false;}
        let Some(mut room)=self.ai.room.take()else{return false;};
        let used=room.dismiss(self);
        self.ai.room=Some(room);
        if used{self.context.request_repaint();}
        used
    }
    pub(crate) fn ai_key(&mut self,key:egui::Key,mods:egui::Modifiers,repeat:bool)->bool{
        if !self.ai.visible()||self.ime.active()||self.context.wants_keyboard_input()&&key!=egui::Key::Escape{return false;}
        if key==egui::Key::Escape&&!repeat{return self.ai_back();}
        let Some(r)=self.ai.room.as_deref_mut()else{return false;};
        if r.services.dialog||r.jobs.review.is_some()||r.check_quit||r.catalog.open(){return false;}
        if mods.command||mods.ctrl{
            if key==egui::Key::S&&!repeat&&r.full{
                r.save_after=true;self.context.request_repaint();return true;
            }
            if matches!(key,egui::Key::Z|egui::Key::Y)&&(r.full||r.regions.edit){
                let redo=key==egui::Key::Y||mods.shift;
                if r.mixer.open(){r.mixer.step(redo);}
                else if let Some(b)=r.book.as_deref_mut(){b.step(redo,self.now);}
                self.context.request_repaint();return true;
            }
        }
        false
    }
    pub(crate) fn ai_interrupt(&mut self){
        if let Some(r)=self.ai.room.as_deref_mut(){
            r.regions.cancel(r.book.as_deref_mut());
            r.mixer.interrupt();
            r.scene.adjusting=false;
            if let Some(b)=r.book.as_mut(){b.due=self.now;}
        }
    }
    pub(crate) fn ai_pointer(&mut self,p:Pointer,pt:Pos2)->bool{
        if !self.ai.visible()||self.gallery.open||self.lan.open||self.close||self.projects.modal()||self.shell.settings{return false;}
        let Some(mut r)=self.ai.room.take()else{return false;};
        let captured=if self.input.ui.is_some(){false}
            else if r.mixer.open(){r.mixer.pointer(self,p,pt)}
            else if r.blocked()||!r.full&&!r.regions.captured()&&r.bounds.is_some_and(|a|a.contains(pt)){false}
            else if r.full||r.regions.captured()||r.page==Page::Boxes&&r.regions.edit{
                if let Some(mut b)=r.book.take(){
                    let used=r.regions.pointer(self,&mut b,r.full,&mut r.scene,p,pt);
                    r.book=Some(b);used
                }else{false}
            }else{false};
        self.ai.room=Some(r);
        if captured{self.context.request_repaint();self.timing.control();}
        captured
    }
    pub(crate) fn ai_scroll(&mut self,at:Pos2,delta:f32)->bool{
        if !self.ai.full()||self.projects.modal()||self.lan.open||self.close{return false;}
        let Some(r)=self.ai.room.as_deref_mut()else{return false;};
        let factor=(delta.clamp(-250.,250.)*0.0016).exp();
        if r.mixer.open(){return r.mixer.scroll(at,factor);}
        if r.blocked()||self.context.layer_id_at(at).is_some_and(|l|l.order>egui::Order::Background){return false;}
        if let Some(view)=r.book.as_mut().and_then(|b|b.view.as_mut())&&view.rect.contains(at){
            view.gesture(at,at,factor,0.);self.timing.transform();self.context.request_repaint();return true;
        }
        false
    }
    pub(crate) fn ai_guard(&mut self,close:Option<bool>)->bool{
        let Some(r)=self.ai.room.as_deref_mut()else{return false;};
        if close==Some(true)&&!r.parked.is_empty(){
            if let Some(&k)=r.parked.keys().next(){
                self.message="请先保存另一个工程的精修草稿".into();
                self.choose_tab(k);
            }
            return true;
        }
        if close.is_some()&&(r.quality.busy()||r.jobs.running()||r.jobs.placing.is_some()||r.files.busy()||r.mixer.open()||
            r.jobs.product.as_ref().is_some_and(|p|!p.issue.is_empty())){
            r.check_quit=true;r.closing=close;r.open=true;self.context.request_repaint();
            return true;
        }
        if let Some(b)=&mut r.book&&b.key==self.projects.current.key&&!b.clean(){
            if !b.failure.is_empty(){r.restore=true;r.open=true;}
            else if close.is_some(){r.closing=close;}
            else{r.save_after=true;}
            b.due=self.now;
            self.context.request_repaint();return true;
        }
        false
    }
    pub(crate) fn tick_ai(&mut self){
        let Some(mut r)=self.ai.room.take()else{return;};
        if let Err(e)=r.background(self){
            if !r.open{self.message=e.clone();}
            r.error=e;
        }
        let clean=r.book.as_ref().is_none_or(|b|b.clean());
        let save=clean&&std::mem::take(&mut r.save_after);
        if r.wait_quit&&!r.quality.busy()&&!r.jobs.running()&&r.jobs.placing.is_none()&&!r.files.busy()&&!r.mixer.open(){
            r.wait_quit=false;
        }
        let close=if clean&&!r.check_quit&&!r.wait_quit{r.closing.take()}else{None};
        self.ai.room=Some(r);
        if save{self.save_project();}
        if let Some(all)=close{self.prompt_close(all);}
    }
    pub(crate) fn ai_overlay(&mut self,ui:&Ui){
        if !self.ai.visible()||self.ai.full(){return;}
        let Some(r)=self.ai.room.as_ref()else{return;};
        if r.page==Page::Boxes&&let Some(book)=&r.book{
            r.regions.paint(ui,book,false,&self.view);
        }
    }
    pub(crate) fn ai_ui(&mut self,ctx:&Context){
        let Some(mut r)=self.ai.room.take()else{return;};
        if r.open&&!self.gallery.open{
            if let Some(mut b)=r.book.take(){
                if r.full{r.independent(self,&mut b,ctx);}
                else{r.floating(self,&mut b,ctx);}
                r.dialogs(self,&mut b,ctx);
                r.book=Some(b);
            }else if r.opening.is_some(){
                egui::Modal::new("refine-preparing".into()).show(ctx,|ui|{
                    ui.horizontal(|ui|{
                        ui.spinner();ui.label("正在读取精修区域");
                        if ui.button("取消").clicked(){r.hide();}
                    });
                });
            }else if let Err(e)=r.load(self){r.hide();self.message=e;}
        }else if !self.gallery.open&&(r.jobs.running()||r.jobs.product.is_some()||r.jobs.preparing()){
            let text=r.jobs.status().map_or_else(||if r.jobs.preparing(){"准备裁片".into()}else{"查看生成结果".into()},|v|v.0);
            egui::Area::new("generation-badge".into()).movable(false).anchor(egui::Align2::CENTER_TOP,vec2(0.,98.)).show(ctx,|ui|{
                if ui.button(text).clicked(){
                    let res=r.start(self,false);r.tell(res);r.page=Page::Queue;
                }
            });
        }
        self.ai.room=Some(r);
    }
}
