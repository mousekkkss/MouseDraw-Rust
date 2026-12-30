//! Selection editing is independent of painting tool presets. Geometry,
//! sampling and channel calculations run against immutable document snapshots.
use crate::{desk::{Desk,slot},Phase,Pointer,Source as Device,View,widgets};
use egui::{Color32 as C,Context,FontId,Pos2,Rect,Sense,Stroke,Ui,Vec2,pos2,vec2};
use mousedraw_canvas::{Blend,Brush,Color,Depth,Document,InkPoint,Layer,PaintMode,Selection,SelectionToken,Tool,Tiles,tiles};
use mousedraw_selection::{self as mask,Channel,Component,Corner,Display,Input,Match,Mode,Modify,Point,Source,Transform,Work};
use mousedraw_workset::{Priority,Ticket};
use std::{collections::VecDeque,time::Duration};

mod jobs;
mod pointer;
mod overlay;
mod inspection;
mod tray;
mod ui;
mod channels;
mod paint;
mod lab;
mod preferences;
mod creative;
pub use preferences::Preferences;
#[cfg(test)]
mod tests;

use jobs::{Answer,Job,Request};
use pointer::{Drag,Path};
use channels::Panel;
use ui::{Dialog,Settings};
const MIB:usize=1<<20;

#[derive(Clone,Debug,PartialEq,serde::Serialize,serde::Deserialize)]
#[serde(default)]
struct Options{
    #[serde(skip)]
    mode:Mode,
    aa:bool,feather:f32,radius:f32,tolerance:f32,contiguous:bool,diagonal:bool,
    all_layers:bool,paper:bool,sample:u8,gap:u8,diameter:f32,hardness:f32,opacity:f32,spacing:f32,
    angle:f32,roundness:f32,pressure:bool,magnet:f32,contrast:f32,frequency:f32,
}
impl Default for Options{
    fn default()->Self{Self{
        mode:Mode::Replace,aa:true,feather:0.,radius:0.,tolerance:32.,contiguous:true,diagonal:false,
        all_layers:false,paper:false,sample:0,gap:0,diameter:38.,hardness:1.,opacity:1.,spacing:0.12,
        angle:0.,roundness:1.,pressure:true,magnet:13.,contrast:12.,frequency:64.,
    }}
}
impl Options{
    fn source(&self,doc:&Document)->Source{
        if self.all_layers||doc.active_layer().group{
            if self.paper{Source::Visible}else{Source::Merged}
        }else{Source::Layer(doc.active)}
    }
    fn matching(&self,doc:&Document)->Match{
        Match{
            source:self.source(doc),tolerance:self.tolerance,contiguous:self.contiguous,diagonal:self.diagonal,
            sample_radius:self.sample,gap:self.gap,antialias:self.aa,
        }
    }
}
#[derive(Clone,Copy)]
struct Previous{
    tool:Tool,fg:[u8;3],bg:[u8;3],transparent:bool,area:Option<u16>,
    extra:Option<u16>,pan:bool,pick:bool,background_pick:bool,turn:bool,zoom:bool,
}
impl Previous{
    fn capture(d:&Desk)->Self{
        Self{tool:d.tool,fg:d.color,bg:d.background,transparent:d.shell.transparent,area:d.selections.tool,
            extra:d.input.extra,pan:d.input.pan_tool,pick:d.input.picker,background_pick:d.input.pick_background,
            turn:d.input.turn_tool,zoom:d.input.zoom_tool}
    }
    fn restore(self,d:&mut Desk){
        d.color=self.fg;d.background=self.bg;d.shell.transparent=self.transparent;
        self.restore_tools(d);
    }
    fn restore_tools(self,d:&mut Desk){
        d.tool=self.tool;d.input.clear_tools();d.selections.tool=self.area;d.input.extra=self.extra;
        d.input.pan_tool=self.pan;d.input.picker=self.pick;d.input.pick_background=self.background_pick;
        d.input.turn_tool=self.turn;d.input.zoom_tool=self.zoom;
    }
}
struct Quick{
    original:Previous,key:u64,mask:Selection,before:Option<SelectionToken>,
    past:VecDeque<Selection>,future:Vec<Selection>,changed:bool,truncated:bool,
}
impl Quick{
    fn update(&mut self,mask:Selection,budget:usize){
        self.future.clear();
        self.past.push_back(std::mem::replace(&mut self.mask,mask));
        let mut bytes:usize=self.past.iter().map(|m|m.bytes()).sum();
        while self.past.len()>1 && (bytes>budget || self.past.len()>64) {
            self.truncated=true;
            bytes=bytes.saturating_sub(self.past.pop_front().unwrap().bytes());
        }
        self.changed=true;
    }
    fn step(&mut self,redo:bool){
        if redo{
            if let Some(next)=self.future.pop(){self.past.push_back(std::mem::replace(&mut self.mask,next));self.changed=true;}
        }else if let Some(next)=self.past.pop_back(){
            self.future.push(std::mem::replace(&mut self.mask,next));
            self.changed=self.truncated||!self.past.is_empty();
        }
    }
}

#[derive(Default)]
pub struct Selections{
    creative:Option<Box<creative::Session>>,
    key:u64,tool:Option<u16>,options:Options,drag:Option<Drag>,path:Option<Path>,
    return_to:Option<Previous>,last_area:Option<u16>,
    hidden:bool,quick:Option<Quick>,channels:Panel,dialog:Option<Dialog>,settings:Settings,
    lab:Option<Box<lab::Workspace>>,
    backup:Option<Box<Preferences>>,
    inspection:inspection::Mask,
    overlay:overlay::Overlay,job:Option<Job>,pending:VecDeque<Request>,
}
impl Selections{
    pub(crate) fn magnetic_width(&self)->f32{self.options.magnet}
    pub(crate) fn set_magnetic_width(&mut self, value:f32){
        self.options.magnet=value.round().clamp(1.,256.);
    }
    pub(crate) fn pen_value(&self, kind:crate::ui::adjust::Param)->f32{
        use crate::ui::adjust::Param::*;
        match kind{
            Size=>self.options.diameter,
            Power=>self.options.opacity*100.,
            Hardness=>self.options.hardness*100.,
            _=>0.,
        }
    }
    pub(crate) fn set_pen_value(&mut self, kind:crate::ui::adjust::Param, value:f32){
        use crate::ui::adjust::Param::*;
        match kind{
            Size=>self.options.diameter=value,
            Power=>self.options.opacity=value*0.01,
            Hardness=>self.options.hardness=value*0.01,
            _=>{}
        }
    }
    #[cfg(test)]
    pub fn channel_ready(&self)->Result<bool,String>{self.channels.previews.ready()}
    #[cfg(test)]
    pub fn preview_ready(&self)->Result<bool,String>{
        self.lab.as_ref().ok_or("选区预览未打开")?.ready()
    }
    pub(crate) fn has_open_draft(&self) -> bool {
        self.modal() || self.quick.is_some() || self.path.is_some() || self.drag.is_some()
            || self.creative.is_some() || self.busy()
    }
    pub fn modal(&self)->bool{self.dialog.is_some()||self.lab.is_some()}
    pub fn release_textures(&mut self){
        self.inspection.reset_graphics();
        self.channels.previews=Default::default();
        self.overlay=overlay::Overlay::default();
        if let Some(workspace)=&mut self.lab{workspace.release();}
    }
    pub(crate) fn special_view(&self)->bool{self.painting()||self.channels.overlay()}
    pub fn painting(&self)->bool{self.quick.is_some()||self.channels.editing()}
    pub(crate) fn quick_active(&self)->bool { self.quick.is_some() }
    pub(crate) fn edges_shown(&self)->bool { !self.hidden }
    pub fn busy(&self)->bool{self.job.is_some()||!self.pending.is_empty()}
}
fn matches_selection(token:&Option<SelectionToken>,current:Option<&Selection>)->bool{
    match (token,current){(None,None)=>true,(Some(id),Some(s))=>id.matches(s),_=>false}
}
impl Desk {
    pub fn selection_supports(code:u16)->bool{
        matches!(code,171..=175|184..=189|192..=208|271..=273|300..=302|328..=338|354..=372)
    }
    pub fn selection_tool_id(&self)->Option<u16>{self.selections.tool}
    pub fn selection_restore_tool(&mut self,id:Option<u16>){
        if self.selection_captured(){return;}
        self.selections.tool=id.filter(|c|matches!(*c,271..=273|328..=338)&&Self::selection_supports(*c));
    }
    pub fn selection_captured(&self)->bool{
        self.selections.drag.is_some()||self.selections.creative.as_ref().is_some_and(|s|s.captured())
    }
    pub fn selection_tool_reset(&mut self){
        if self.creative_selecting()&&!self.creative_selection_close(true){return;}
        self.selection_interrupt();
        self.selections.path=None;
        self.selections.tool=None;
    }
    pub fn selection_interrupt(&mut self){
        if let Some(s)=self.selections.creative.as_mut(){s.interrupt();}
        if let Some(drag)=self.selections.drag.take(){
            if let Some(path)=&mut self.selections.path{
                path.points.truncate(drag.fixed);
            }
            self.input.last=None;
        }
    }
    pub fn selection_cancel(&mut self)->bool{
        if self.selections.lab.take().is_some(){return true;}
        if self.cancel_creative_popup(){return true;}
        if self.selection_captured(){self.selection_interrupt();return true;}
        if self.selections.path.take().is_some(){return true;}
        if self.selections.dialog.take().is_some(){self.selections.revert_options();return true;}
        if self.selections.busy(){
            self.selections.job=None; self.selections.pending.clear();
            self.creative_polled(false);
            self.message="已取消选区处理".into();return true;
        }
        if let Some(s)=self.selections.creative.as_mut()&&s.drawing(){s.drop_path();return true;}
        if self.creative_selecting(){return self.creative_selection_close(false);}
        if let Some(quick)=self.selections.quick.take(){
            quick.original.restore(self);
            self.selections.overlay.invalidate();
            self.message="已放弃快速蒙版修改".into();return true;
        }
        if self.selections.channels.editing(){self.end_channel_edit();return true;}
        if self.selections.channels.open{self.selections.channels.open=false;return true;}
        false
    }
    pub fn selection_history(&mut self,redo:bool)->bool{
        if let Some(s)=&mut self.selections.lab{s.history(redo,self.now);return true;}
        if self.selection_captured(){return self.selection_cancel();}
        if let Some(path)=&mut self.selections.path{
            if !redo{path.points.pop();}
            if path.points.is_empty(){self.selections.path=None;}
            return true;
        }
        if self.selections.busy(){
            if !redo&&self.selections.pending.pop_back().is_none(){
                self.selections.job=None;self.creative_polled(false);
            }
            return true;
        }
        if let Some(quick)=&mut self.selections.quick{
            quick.step(redo);self.selections.overlay.invalidate();return true;
        }
        if let Some(session)=self.selections.creative.as_mut(){
            session.step(redo);self.selections.overlay.invalidate();return true;
        }
        false
    }
    pub fn selection_enter(&mut self)->bool{
        if self.creative_selecting(){self.creative_accept();return true;}
        if self.selections.path.is_some(){self.close_selection_path();return true;}
        if self.selections.quick.is_some(){self.selection_finish();return true;}
        false
    }
    /// Barrier for save/switch/close. Never block the render thread on a job.
    pub fn selection_finish(&mut self)->bool{
        if !self.geometry_finish()||!self.paths_finish()||!self.guides_finish()||!self.retouch_finish()||!self.measure_finish(){return false;}
        if self.selections.modal(){self.message="请先确认或取消选区对话框".into();return false;}
        if self.selections.busy(){
            self.poll_selection_jobs();
            if self.selections.busy(){
                self.message="选区计算尚未完成，请稍后重试或按 Esc 取消".into();return false;
            }
        }
        if self.selection_captured()||self.selections.path.is_some(){
            self.message="请先完成当前选区，或按 Esc 取消".into();return false;
        }
        if self.creative_selecting(){return self.creative_selection_close(true);}
        if let Some(q)=self.selections.quick.take(){
            if q.changed{
                let doc=self.editor.doc();
                if q.key!=self.projects.current.key || q.mask.size()!=doc.dimensions()
                    ||!matches_selection(&q.before,doc.selection.as_ref()){
                    self.selections.quick=Some(q);
                    self.message="原工程或选区已变化，快速蒙版草稿仍保留".into();
                    return false;
                }
                if let Err(e)=self.commit_mask("快速蒙版",Some(q.mask.clone())){
                    self.selections.quick=Some(q);self.message=e;return false;
                }
            }
            q.original.restore(self);
            self.selections.overlay.invalidate();
        }
        true
    }
    fn start_quick(&mut self){
        self.end_channel_edit();
        let original=Previous::capture(self);
        self.selection_tool_reset();self.input.clear_tools();
        let d=self.editor.doc();
        self.selections.quick=Some(Quick{
            key:self.projects.current.key,original,mask:d.selection.clone().unwrap_or_else(||Selection::new(d.dimensions(),65535)),
            before:d.selection.as_ref().map(Selection::token),past:VecDeque::new(),future:Vec::new(),changed:false,truncated:false
        });
        self.color=[0;3];self.background=[255;3];self.shell.transparent=false;self.tool=Tool::Brush;
        self.selections.overlay.invalidate();
        self.message="快速蒙版 · 黑色保护，白色选中，Q 应用，Esc 放弃".into();
    }
    fn selection_set_tool(&mut self,code:u16){
        self.end_channel_edit();
        if self.selections.tool.is_none(){self.selections.return_to=Some(Previous::capture(self));}
        self.selections.last_area=Some(code);
        self.input.clear_tools();
        self.selections.path=None;self.selections.tool=Some(code);
        self.shell.chooser=false;
        self.message.clear();
    }
    pub fn selection_command(&mut self,code:u16)->bool{
        if !Self::selection_supports(code){return false;}
        if self.selection_captured(){return true;}
        if self.creative_active(){
            let slot=match code{272=>Some(0),271=>Some(1),273=>Some(2),335|336=>Some(3),331=>Some(4),328=>Some(6),_=>None};
            if let Some(slot)=slot{
                self.creative_selection_tool(slot);
                if matches!(code,335|336)&&self.creative_selection_brush(){
                    self.selections.options.mode=if code==336{Mode::Subtract}else{Mode::Add};
                }
                return true;
            }
        }
        self.finish_ink();
        self.check_selection_project();
        if code==205{
            self.selections.hidden=!self.selections.hidden;
            return true;
        }
        if self.selections.path.is_some()&&matches!(code,271..=273|300..=302|328..=338){
            self.selections.path=None;
        }
        let was_quick=self.selections.quick.is_some();
        if !self.selection_finish(){return true;}
        match code{
            271..=273|328..=338=>self.selection_set_tool(code),
            300..=302=>{
                let choices:&[u16]=match code{
                    300=>&[271,328,329,330],301=>&[272,331,332],_=>&[273,333,334]
                };
                let next=choices.iter().position(|c|Some(*c)==self.selections.tool).map_or(0,|i|(i+1)%choices.len());
                self.selection_set_tool(choices[next]);
            }
            184..=189=>self.open_lab(code),
            192..=195=>{
                let pick=[Component::Luma,Component::Red,Component::Green,Component::Blue][(code-192) as usize];
                self.load_source(Input::new(Source::Merged,pick),Mode::Replace);
            }
            201|202=>{
                let mut opts=self.selections.options.matching(self.editor.doc());
                opts.contiguous=code==201;
                let title=if code==201{"扩大选取"}else{"选取相似"};
                let action=self.action_match(title,opts);
                self.select_recorded(title,action,move|d,_,w|{
                    Ok(Answer::Selection(Some(mask::similar(d,opts,w)?)))
                });
            }
            204=>if !was_quick{self.start_quick();},
            196..=200|203|206..=208=>self.open_selection_dialog(code),
            171..=175|354..=372=>self.channel_command(code),
            _=>return false,
        }
        true
    }
    fn check_selection_project(&mut self){
        let key=self.projects.current.key;
        if self.selections.key==key{return;}
        if self.creative_selecting(){self.creative_selection_close(false);}
        if let Some(q)=self.selections.quick.take(){q.original.restore(self);}
        self.end_channel_edit();
        self.selections.key=key;
        self.selections.dialog=None;self.selections.path=None;self.selections.drag=None;
        self.selections.revert_options();
        self.selections.lab=None;
        self.selections.overlay=Default::default();
        self.selections.job=None;self.selections.pending.clear();
        let open=self.selections.channels.open;
        let colored=self.selections.channels.colored;
        self.selections.channels=Panel::default();self.selections.channels.open=open;
        self.selections.channels.colored=colored;
    }
    pub fn tick_selection(&mut self){
        self.check_selection_project();
        self.poll_selection_jobs();
        self.tick_channels();
    }
    fn current_mask(&self)->Option<&Selection>{
        if let Some(s)=self.selections.creative.as_ref(){return s.current.as_ref();}
        self.selections.quick.as_ref().map(|q|&q.mask).or_else(||self.editor.doc().selection.as_ref())
    }
}
