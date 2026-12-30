//! Local action library. A captured step is accepted only after the matching
//! operation has committed. Playback never dispatches studio commands.
use crate::{Desk,Request,Event,edits::Target,widgets};
use egui::{Context,Key,Modifiers,Ui,Color32 as C,RichText,vec2};
use lucide_icons::Icon;
use mousedraw_actions::{self as act,Book,Recipe,Set,Step,Playback,Pause,Colors,BatchOptions,Result};
use mousedraw_canvas::{Document,rgba16};
use mousedraw_workset::{Priority,Ticket};
use serde_json::{Value,json};
use std::{path::PathBuf,sync::{Arc,Mutex},time::Duration};
mod capture;
mod files;
mod jobs;
mod ui;
#[cfg(test)]
mod tests;
use capture::Capture;
pub(crate) use capture::ActionParam;
use files::{Picker,Library};
use jobs::{Player,Task};
use ui::{Dialog,Settings};

const MIB:usize=1<<20;
fn colors(d:&Desk)->Colors{
    let [r,g,b]=d.background;
    Colors{fg:d.color16(),bg:rgba16([r,g,b,255])}
}
fn budget(d:&Desk)->usize{d.resources.limits.bytes()/if d.low_memory(){4}else{2}}

#[derive(Default)]
struct Sources{
    paths:Vec<PathBuf>,
    include_current:bool,
    options:BatchOptions,
    progress:Option<Arc<Mutex<Option<act::Progress>>>>,
    report:Option<act::BatchReport>,
}

pub struct Actions{
    book:Book,
    open:bool,
    step:Option<usize>,
    dialog:Option<Dialog>,
    recording:Option<Capture>,
    library:Library,
    waiting:Option<Picker>,
    task:Option<Task>,
    player:Option<Player>,
    batch:Sources,
    error:String,
    notice:String,
    collapsed:bool,
    dragging:Option<usize>,
    scroll_to:bool,
    relative:bool,
}
impl Default for Actions{
    fn default()->Self{
        Self::with_book(Book::default())
    }
}
impl Actions{
    fn with_book(book:Book)->Self{
        Self{book,open:false,step:None,dialog:None,recording:None,library:Library::default(),
            waiting:None,task:None,player:None,batch:Sources::default(),error:String::new(),notice:String::new(),
            collapsed:false,dragging:None,scroll_to:false,relative:true}
    }
}
impl Actions{
    pub fn busy(&self)->bool{self.task.is_some()||self.waiting.is_some()||self.player.is_some()||self.finishing_recording()}
    pub fn modal(&self)->bool{self.dialog.is_some()||self.busy()}
    pub fn saving(&self)->bool{self.library.saving()||self.task.as_ref().is_some_and(|t|t.saving)}
    pub fn recording(&self)->bool{self.recording.is_some()}
    pub(crate) fn palette_open(&self) -> bool { self.open }
    pub(crate) fn hide_palette(&mut self) {
        self.open = false;
        self.dragging = None;
    }
    fn finishing_recording(&self)->bool{self.recording.as_ref().is_some_and(|r|r.closing)}
    fn fail(&mut self,d:&mut Desk,msg:impl Into<String>){
        self.error=msg.into();
        d.message=self.error.clone();
        self.notice.clear();
    }
    fn status(&mut self,d:&mut Desk,msg:impl Into<String>){
        self.notice=msg.into();
        d.message=self.notice.clone();self.error.clear();
    }
    fn dirty(&mut self,d:&Desk){self.library.changed(d);}
    fn chosen(&self)->Option<&Step>{self.book.selected()?.steps.get(self.step?)}
    fn select(&mut self,d:&Desk,set:usize,item:usize){
        if self.recording(){return;}
        self.book.select(set,item);
        self.step=None;
        self.collapsed=false;
        self.dirty(d);
    }
    fn insert(&mut self,d:&Desk,step:Step,at:Option<usize>)->Result<()>{
        let a=self.book.selected_mut().ok_or("请先建立动作")?;
        if a.steps.len()>=act::MAX_STEPS{return Err("单个动作最多 300 步".into());}
        let pos=at.unwrap_or(a.steps.len()).min(a.steps.len());
        a.steps.insert(pos,step);
        self.step=Some(pos);
        self.collapsed=false;self.scroll_to=true;
        if !self.recording(){self.dirty(d);}
        Ok(())
    }
    fn command(&mut self,d:&mut Desk,code:u16)->Result<()>{
        self.error.clear();
        if self.library.loading(){
            self.library.then=Some(code);
            return Ok(());
        }
        if self.modal(){return Err("请先完成当前动作操作".into());}
        if code==401{
            self.open=!self.open;
            return Ok(());
        }
        if code==403{
            if !self.recording(){return Err("当前没有录制动作".into());}
            self.end_capture(d);
            return Ok(());
        }
        if self.recording(){return Err("请先停止本次录制".into());}
        if d.gallery.open{return Err("请先打开一个工程".into());}
        match code{
            402=>{self.open=true;self.dialog=Some(Dialog::Properties(Settings::new(self,false,true)));}
            404=>self.play(d,0,false)?,
            405=>{
                if self.book.count()==0{return Err("请先建立动作".into());}
                self.open=true;self.dialog=Some(Dialog::Batch);
            }
            _=>return Err("动作命令无效".into()),
        }
        Ok(())
    }
    fn cancel(&mut self,d:&mut Desk)->bool{
        if self.waiting.is_some(){return true;}
        if self.task.is_some()||self.player.is_some(){
            self.cancel_task(d);return true;
        }
        if self.dialog.take().is_some(){self.error.clear();return true;}
        if self.recording(){self.end_capture(d);return true;}
        if self.open{self.open=false;return true;}
        false
    }
}

impl Desk{
    fn with_actions<T>(&mut self,f:impl FnOnce(&mut Actions,&mut Desk)->T)->T{
        // Swapping only when cross-module state is needed avoids borrowing the
        // entire desk during a worker callback.
        let blank=Book{version:1,sets:vec![],set:String::new(),selected:String::new(),buttons:false,tools:false,pace:0};
        let mut actions=std::mem::replace(&mut self.actions,Actions::with_book(blank));
        let value=f(&mut actions,self);
        self.actions=actions;
        value
    }
    pub fn actions_supports(code:u16)->bool{(401..=405).contains(&code)}
    pub fn actions_command(&mut self,code:u16)->bool{
        if !Self::actions_supports(code){return false;}
        self.with_actions(|a,d|{
            a.restore(d);
            if let Err(reason)=a.command(d,code){a.fail(d,reason);}
        });
        self.context.request_repaint();
        true
    }
    pub fn actions_key(&mut self,key:Key,m:Modifiers)->bool{
        if self.actions.modal()||self.actions.recording()||self.context.wants_keyboard_input()||self.gallery.open||self.input.contact.is_some(){return false;}
        let n=match key{Key::F1=>1,Key::F2=>2,Key::F3=>3,Key::F4=>4,Key::F5=>5,Key::F6=>6,Key::F7=>7,
            Key::F8=>8,Key::F9=>9,Key::F10=>10,Key::F11=>11,Key::F12=>12,_=>return false};
        let key=format!("{}{}{}F{n}",if m.ctrl{"Ctrl+"}else{""},if m.alt{"Alt+"}else{""},if m.shift{"Shift+"}else{""});
        let Some((set,item))=self.actions.book.sets.iter().enumerate().find_map(|(i,s)|s.items.iter().position(|r|r.key==key).map(|j|(i,j)))else{return false;};
        self.with_actions(|a,d|a.select(d,set,item));
        self.actions_command(404)
    }
    pub fn actions_finish(&mut self)->bool{
        if self.actions.modal(){self.message="请先完成或取消动作".into();return false;}
        if self.actions.recording(){
            self.with_actions(|a,d|a.end_capture(d));
            return !self.actions.recording()
        }
        true
    }
    pub fn actions_cancel(&mut self)->bool{
        if !self.actions.modal()&&!self.actions.recording()&&!self.actions.open{return false;}
        self.with_actions(Actions::cancel)
    }
    pub fn actions_file(&mut self,event:&Event)->bool{
        if self.actions.waiting.is_none(){return false;}
        self.with_actions(|a,d|a.file(d,event))
    }
    pub fn tick_actions(&mut self){
        if self.actions.library.idle()&&!self.actions.recording()&&self.actions.task.is_none()&&self.actions.player.is_none(){return;}
        self.with_actions(|a,d|{
            a.restore(d);
            a.poll_capture(d);
            a.poll_job(d);
            a.flush(d);
        });
    }
    pub(crate) fn action_palette(&mut self, ui: &mut egui::Ui) {
        self.with_actions(|a,d| {
            let height=ui.available_height().max(96.);
            a.palette_contents(d, ui, false, 29., height);
            if !ui.input(|i| i.pointer.primary_down()) { a.dragging = None; }
        });
    }
    pub fn actions_ui(&mut self,ctx:&Context){
        if !self.actions.open&&!self.actions.modal()&&!self.actions.recording(){return;}
        self.with_actions(|a,d|a.show(d,ctx));
    }
}
