//! Canvas-space paths and their editing session. A pen draft stays separate
//! from saved paths and is explicitly completed, cancelled or undone.
use crate::{Event,Request,Pointer,Phase,Source,View,desk::Desk,widgets};
use egui::{Ui,Pos2,Rect,Color32 as C,Stroke,Context,Align2,FontId,Sense,vec2,pos2};
use lucide_icons::Icon;
use mousedraw_canvas::{Document,Layer,Selection,SelectionToken,InkPoint,Tiles,Tool,Depth,Blend,tiles};
use mousedraw_paths::{self as path,Paths as Vector,Curve,Point,Node,Handle,Hit,Bounds,Primitive,Affine,Kind,
    Op,Fill,Dash,Align,At,Arrow,Cap,Join,Unit,Work,Mode,Mask,Book,presets::{self,Preset,Format,Library}};
use mousedraw_workset::{Priority,Ticket};
use mousedraw_selection as mask;
use std::{path::PathBuf,sync::Arc,collections::BTreeSet};
use serde::{Serialize,Deserialize};
mod jobs;
mod tools;
mod overlay;
mod ui;
mod files;
mod operations;
#[cfg(test)]
mod tests;
use jobs::{Index,Job,Stamp};
use tools::{Drag,Draft};
use files::Shelf;
use ui::Dialog;
const MIB:usize=1<<20;

#[derive(Clone,Debug,PartialEq,Eq,Default)]
enum Target{
    #[default] Work,Named(String),Layer(u64),Mask(u64),New(bool),Pixels,
}
#[derive(Clone,Copy,PartialEq,Eq,Serialize,Deserialize,Debug,Default)]
enum Destination{#[default] Layer,Pixels,Path}
#[derive(Clone,Copy,PartialEq,Eq,Serialize,Deserialize,Debug,Default)]
enum Pen{#[default] Bezier,Curvature,Free,Add,Delete,Convert}
#[derive(Clone,Copy,PartialEq,Eq,Serialize,Deserialize,Debug,Default)]
enum Action{#[default] Move,Insert,Remove,Corner,Split,Pinch,Simplify,Connect,Width,Opacity,Redraw,Erase}
const PENS:&[(Pen,&str)]=&[(Pen::Bezier,"钢笔"),(Pen::Curvature,"弯度钢笔"),(Pen::Free,"自由钢笔"),
    (Pen::Add,"添加锚点"),(Pen::Delete,"删除锚点"),(Pen::Convert,"转换点")];
const ACTIONS:&[(Action,&str)]=&[(Action::Move,"移动控制点"),(Action::Insert,"添加控制点"),(Action::Remove,"删除控制点"),
    (Action::Corner,"切换尖角"),(Action::Split,"切断线条"),(Action::Pinch,"捏合线条"),(Action::Simplify,"简化线条"),
    (Action::Connect,"连接线条"),(Action::Width,"调整线宽"),(Action::Opacity,"调整透明度"),(Action::Redraw,"重绘线条"),
    (Action::Erase,"擦除线条")];
const SHAPES:&[(u16,&str,Kind)]=&[(274,"矩形",Kind::Rect),(340,"椭圆",Kind::Ellipse),(341,"多边形",Kind::Star),
    (339,"直线",Kind::Line),(342,"箭头",Kind::Arrow),(343,"自定形状",Kind::CustomShape)];
fn shape_kind(id:u16)->Option<Kind>{SHAPES.iter().find(|entry|entry.0==id).map(|v|v.2)}

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Preferences{
    output:Destination,pen_shape:bool,combine:Option<Op>,pen:Pen,action:Action,
    aa:bool,snap:bool,center:bool,fixed:bool,ratio:bool,size:[f64;2],corners:[f64;4],link:bool,sides:usize,
    inset:f64,radius:f64,smooth:bool,keep_colors:bool,
    fill:bool,stroke:bool,use_foreground:bool,color:[u8;3],second:[u8;3],ink:[u8;3],paint:Fill,angle:f64,scale:f64,
    width:f64,opacity:f64,dash:Dash,align:Align,cap:Cap,join:Join,gap:f64,length:f64,offset:f64,
    arrow:Arrow,heads:bool,
    tolerance:f64,pressure:bool,fit_nodes:bool,handles:bool,show_bounds:bool,rubber:bool,auto:bool,
    tint:[u8;3],weight:f32,magnetic:bool,magnet:f32,magnetic_contrast:f32,magnetic_frequency:f32,
    inside:bool,scale_width:bool,pinch:f64,reach:f64,strength:f64,endpoint_distance:f64,lock_ends:bool,
    current_preset:String,
}
impl Default for Preferences{
    fn default()->Self{
        Self{
            output:Destination::Layer,pen_shape:false,combine:None,pen:Pen::Bezier,action:Action::Move,
            aa:true,snap:true,center:false,fixed:false,ratio:false,size:[160.,100.],corners:[0.;4],link:true,
            sides:6,inset:100.,radius:0.,smooth:false,keep_colors:false,
            fill:true,stroke:false,use_foreground:true,color:[28,28,28],second:[255;3],ink:[0;3],
            paint:Fill::Solid,angle:0.,scale:20.,width:5.,opacity:1.,dash:Dash::Solid,align:Align::Inside,
            cap:Cap::Butt,join:Join::Miter,gap:2.,length:4.,offset:0.,arrow:Arrow::default(),heads:false,
            tolerance:1.6,pressure:true,fit_nodes:true,handles:true,show_bounds:true,rubber:true,auto:true,
            tint:[24,120,220],weight:1.4,magnetic:false,magnet:10.,magnetic_contrast:12.,magnetic_frequency:56.,
            inside:false,scale_width:true,pinch:0.7,reach:46.,strength:2.,endpoint_distance:32.,lock_ends:true,
            current_preset:String::new(),
        }
    }
}
#[derive(Default)]
pub struct Paths{
    key:u64,panel:bool,visible:bool,prefs:Preferences,previous:Option<Box<Preferences>>,
    index:Option<Index>,reading:Option<jobs::Load>,error:Option<(jobs::Key,String)>,
    current:Target,chosen:BTreeSet<usize>,node:Option<usize>,draft:Option<Draft>,drag:Option<Drag>,job:Option<Job>,
    dialog:Option<Dialog>,shelf:Shelf,clipboard:Option<Vector>,failed:Option<String>,
    rendering:overlay::Cache,
}
impl Paths{
    pub(crate) fn shape_parameters(&self, code:u16)->bool{
        shape_kind(code).is_some() || code==288 && self.prefs.pen_shape
    }
    pub(crate) fn shape_rail(&self, size:bool)->f32{
        if size{self.prefs.width as f32}else{(100.*self.prefs.opacity)as f32}
    }
    pub(crate) fn set_shape_rail(&mut self, size:bool, value:f32){
        if size{
            self.prefs.width=(f64::from(value)*10.).round().clamp(1.,24000.)/10.;
            self.prefs.stroke=true;
        }else{
            self.prefs.opacity=(f64::from(value)/100.).clamp(0.,1.);
        }
    }
    pub(crate) fn shape_rail_title(&self, code:u16)->&'static str{
        SHAPES.iter().find(|v|v.0==code).map_or("钢笔形状",|v|v.1)
    }
    pub fn editing(&self)->bool{self.drag.is_some()||self.draft.is_some()}
    pub fn modal(&self)->bool{self.dialog.is_some()}
    pub fn busy(&self)->bool{self.job.is_some()}
    pub fn preferences(&self)->&Preferences{self.previous.as_deref().unwrap_or(&self.prefs)}
    pub fn restore_preferences(&mut self,mut p:Preferences){
        p.tolerance=p.tolerance.clamp(0.01,64.);p.weight=p.weight.clamp(0.5,5.);
        p.width=p.width.clamp(0.1,2400.);p.sides=p.sides.clamp(3,256);p.opacity=p.opacity.clamp(0.,1.);
        p.inset=p.inset.clamp(1.,100.);p.reach=p.reach.clamp(1.,2048.);p.pinch=p.pinch.clamp(0.,1.);
        p.size=p.size.map(|v|v.clamp(1.,65536.));p.corners=p.corners.map(|v|v.clamp(0.,32768.));
        p.current_preset.truncate(p.current_preset.char_indices().nth(96).map_or(p.current_preset.len(),|v|v.0));
        self.prefs=p;
    }
    fn focus(&mut self,target:Target){
        self.current=target;self.visible=true;
        self.chosen.clear();self.node=None;self.rendering=Default::default();
    }
    fn source(&self)->Option<&Vector>{self.index.as_ref()?.find(&self.current)}
    fn show_dialog(&mut self,d:Dialog){
        if matches!(d,Dialog::Settings){self.previous=Some(Box::new(self.prefs.clone()));}
        self.dialog=Some(d);
    }
    fn rollback_dialog(&mut self){
        if let Some(previous)=self.previous.take(){self.prefs=*previous;}
        self.dialog=None;
    }
    fn reset(&mut self,key:u64){
        self.rollback_dialog();
        self.key=key;self.drag=None;self.draft=None;self.job=None;self.reading=None;self.index=None;
        self.error=None;self.failed=None;self.focus(Target::Work);self.visible=false;
    }
}

impl Desk{
    pub fn paths_tool(code:u16)->bool{matches!(code,274|285|288..=290|293|294|339..=343)}
    pub fn paths_supports(code:u16)->bool{matches!(code,106..=108|134|151|191|274|285|288..=295|299|339..=343|413..=420)}
    pub fn paths_captured(&self)->bool{self.paths.drag.is_some()}
    pub fn paths_interrupt(&mut self){
        if self.paths.drag.take().is_some(){self.input.last=None;}
    }
    pub fn paths_cancel(&mut self)->bool{
        if self.paths.modal(){self.paths.rollback_dialog();return true;}
        if self.paths_captured(){self.paths_interrupt();return true;}
        if self.paths.job.take().is_some(){
            self.message="已取消路径运算".into();return true;
        }
        if self.paths.draft.take().is_some(){self.message="已放弃钢笔草稿".into();return true;}
        false
    }
    pub fn paths_history(&mut self,redo:bool)->bool{
        if self.paths.modal()||self.paths.busy()||self.paths_captured(){return true;}
        let Some(draft)=self.paths.draft.as_mut()else{return false;};
        if redo{
            if let Some(n)=draft.undone.pop(){draft.curve.nodes.push(n);}
        }else if let Some(n)=draft.curve.nodes.pop(){draft.undone.push(n);}
        true
    }
    pub fn paths_enter(&mut self)->bool{
        if self.paths.modal()||self.paths.busy()||self.paths_captured(){return true;}
        if self.paths.draft.is_none(){return false;}
        self.commit_pen(false);true
    }
    pub fn paths_finish(&mut self)->bool{
        if self.paths.modal(){self.message="请先处理路径对话框".into();return false;}
        if self.paths.busy(){self.message="路径正在计算，Esc 可取消".into();return false;}
        if self.paths.editing(){self.message="请先完成路径，Enter 结束或 Esc 放弃".into();return false;}
        true
    }
    pub fn tick_paths(&mut self){
        if self.paths.key!=self.projects.current.key{self.paths.reset(self.projects.current.key);}
        self.poll_path_job();
        self.read_paths_if_needed();
        self.poll_path_files();
    }
    pub fn rasterize_path(&mut self,id:u64){
        self.finish_ink();
        if !self.paths_finish()||!self.selection_finish(){return;}
        self.paths.show_dialog(Dialog::Raster(id));
    }
    fn switch_path_tool(&mut self,code:u16){
        self.selection_tool_reset();
        self.input.clear_tools();self.input.extra=Some(code);
        self.shell.chooser=false;self.message.clear();
        let layer=self.editor.doc().active;
        if matches!(code,285|293|294)||matches!(code,289|290)&&self.paths.source().is_none(){
            self.paths.focus(Target::Layer(layer));
        }
        self.paths.visible=true;
        if code==343{self.ensure_presets();}
    }
    pub fn paths_command(&mut self,code:u16)->bool{
        self.path_action(code,None)
    }
    pub(crate) fn edit_path_layer(&mut self,id:u64){
        if self.editor.doc().active==id{
            self.path_action(290,Some(id));
        }
    }
    fn path_action(&mut self,code:u16,target:Option<u64>)->bool{
        if !Self::paths_supports(code){return false;}
        if self.paths.key!=self.projects.current.key{self.paths.reset(self.projects.current.key);}
        if code==414{
            self.paths.panel=!self.paths.panel;
            return true;
        }
        self.finish_ink();
        if !self.paths_finish()||!self.selection_finish(){return true;}
        if self.selections.painting(){self.selection_command(361);}
        self.paths.failed=None;
        match code{
            106|107=>{
                self.ensure_presets();
                self.paths.show_dialog(if code==106{Dialog::Library}else{Dialog::define()});
            }
            108=>self.paths.show_dialog(Dialog::Merge(Op::Add,0.12,false)),
            134=>self.paths.show_dialog(Dialog::AddMask(0)),
            151=>self.open_vector_mask(),
            191=>self.path_selection(Target::Work,Mode::Replace,0.,true),
            291=>{
                let p=self.paths.prefs.pen;
                let i=if self.input.extra==Some(288){
                    (1+PENS.iter().position(|(v,_)|*v==p).unwrap_or(0))%PENS.len()
                }else{0};
                self.paths.prefs.pen=PENS[i].0;self.switch_path_tool(288);
            }
            292=>self.new_ink_layer(),
            295=>self.paths.show_dialog(Dialog::Settings),
            299=>{
                let next=self.input.extra.and_then(|id|SHAPES.iter().position(|e|e.0==id)).map_or(0,|i|(i+1)%SHAPES.len());
                self.switch_path_tool(SHAPES[next].0);
            }
            413=>self.paths.show_dialog(Dialog::Panel),
            415=>self.paths.show_dialog(Dialog::Trace(self.paths.prefs.tolerance,32768)),
            416=>self.paths.show_dialog(Dialog::Select(Mode::Replace,0.,true)),
            417..=420=>self.paths.show_dialog(Dialog::paint(code,self)),
            id if Self::paths_tool(id)=>{
                self.switch_path_tool(id);
                if let Some(layer)=target{self.paths.focus(Target::Layer(layer));}
            }
            _=>return false,
        }
        true
    }
}
