//! Optional tablet/sketch workspace. Geometry is in logical points, and every
//! guide, handle and navigator shares the active canvas transform.
use crate::{Phase,Pointer,Source,View,desk::Desk,shell::Mode};
use egui::{Align2,Color32 as C,Context,FontId,Pos2,Rect,Sense,Shape,Stroke,StrokeKind,Ui,Vec2,pos2,vec2};
use mousedraw_guides::{self as guides,Kind,Point,Ruler,Rulers};
use mousedraw_ink::Symmetry;
use mousedraw_rulers::Tool as Axis;
use std::{collections::BTreeMap,f32::consts::{FRAC_PI_2,PI,TAU}};
use lucide_icons::Icon;

mod bar;
mod canvas;
mod catalog;
mod controls;
mod handles;
mod navigator;
mod space;
#[cfg(test)]
mod tests;

use handles::{Drag,Grip};
use navigator::Navigator;
use space::Space;

pub(crate) const BASE:C=C::from_rgb(39,40,43);
const TEXT:C=C::from_rgb(240,241,244);
const SUB:C=C::from_rgb(177,179,187);
const FOCUS:C=C::from_rgb(111,197,255);
const BLUE:C=C::from_rgb(62,160,250);
const RED:C=C::from_rgb(238,65,58);

#[derive(Clone,Copy,PartialEq,Eq,Hash,Debug)]
enum Aux{Line,Ellipse,Hatch,Lazy,Symmetry,Space,Clone}
impl Aux{
    const ALL:[Self;7]=[Self::Clone,Self::Space,Self::Symmetry,Self::Line,Self::Ellipse,Self::Hatch,Self::Lazy];
    fn title(self)->&'static str{
        match self{
            Self::Line=>"直尺",Self::Ellipse=>"椭圆尺",Self::Hatch=>"排线",
            Self::Lazy=>"Lazy橡筋",Self::Symmetry=>"对称",Self::Space=>"透视",Self::Clone=>"克隆",
        }
    }
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Pane{Catalog,Parameters,Edit,More,Size,Power}
#[derive(Default)]
pub struct Creative{
    pane:Option<Pane>,
    active:Option<Aux>,
    owner:Option<(u64,[u32;2])>,
    previous:BTreeMap<u64,([u32;2],Space)>,
    space:Option<Space>,
    axis_lock:bool,
    camera_lock:bool,
    drag:Option<Drag>,
    handles:Vec<Grip>,
    navigator:Navigator,
    bounds:Vec<Rect>,
    picker:Option<Rect>,
    rows:[catalog::Row;6],
    edit_rows:[catalog::Row;6],
    edit_offsets:[u8;6],
    scroll:[catalog::Scroll;2],
    slide:Option<(usize,f32)>,
    suspended:bool,
}
impl Creative{
    pub fn reset_graphics(&mut self){
        self.navigator.reset_graphics();
        if let Some(space)=&mut self.space{space.release();}
        self.bounds.clear();
        self.picker=None;
        self.handles.clear();
    }
    fn switch(&mut self,key:u64,size:[u32;2]){
        if self.owner==Some((key,size)){return}
        if let Some((owner,old))=self.owner.take()&&let Some(mut space)=self.space.take(){
            space.release();
            self.previous.insert(owner,(old,space));
            if self.previous.len()>64{self.previous.pop_first();}
        }
        self.owner=Some((key,size));
        self.space=self.previous.remove(&key).filter(|(old,_)|*old==size).map(|(_,s)|s);
        self.handles.clear();
        self.drag=None;
        self.navigator.reset_graphics();
    }
}

impl Desk{
    pub(crate) fn creative_rail_hidden(&self)->bool{
        self.creative_active()&&(self.geometry.active()||self.creative_selecting()||self.creative_filling()||
            matches!(self.creative.pane,Some(Pane::Catalog|Pane::Edit|Pane::More)))
    }
    pub(crate) fn creative_rail_width(&self,screen:Rect)->f32{
        if !self.shell.layer_strip||!self.shell.options.rail||self.shell.palette||self.brush_open||self.panel{0.}
        else if screen.width()<580.{54.}else{69.}
    }
    pub(crate) fn creative_active(&self)->bool{
        self.shell.options.creative&&matches!(self.shell.active_layout,Mode::Tablet|Mode::Sketch)
    }
    pub(crate) fn creative_detach(&mut self){
        if self.creative_filling(){self.creative_fill_close(false);}
        self.restore_space_view();
        self.set_camera_lock(false);
        self.creative_abort_drag();
        self.creative.pane=None;
        self.creative.bounds.clear();
        self.creative.picker=None;
        self.creative.handles.clear();
        if self.drafting.shape().is_some(){self.drafting_select(None);}
        if self.tracing.active(){self.tracing.suspend(true);self.creative.suspended=true;}
        self.creative.navigator.close();
    }
    pub(crate) fn creative_toggle(&mut self){
        if self.creative_selecting()&&!self.creative_selection_close(true){return}
        self.shell.options.creative=!self.shell.options.creative;
        if self.shell.options.creative{
            if !matches!(self.shell.layout(self.context.screen_rect().width()),Mode::Tablet|Mode::Sketch){
                self.choose_layout(Mode::Tablet);
            }
            if self.creative.suspended{self.tracing.suspend(false);self.creative.suspended=false;}
        }else{
            self.creative_detach();
        }
        self.context.request_repaint();
    }
    pub(crate) fn creative_menu(&mut self){
        if !self.shell.options.creative{self.creative_toggle();}
        if !matches!(self.shell.layout(self.context.screen_rect().width()),Mode::Tablet|Mode::Sketch){
            self.choose_layout(Mode::Tablet);
        }
        self.focus=false;
        self.creative_panel(Pane::Catalog);
    }
    pub(crate) fn creative_cancel(&mut self)->bool{
        if self.creative_abort_drag(){return true}
        if !self.creative_active(){return false}
        if self.creative.pane.take().is_some(){self.context.request_repaint();return true}
        false
    }
    pub(crate) fn creative_blocked(&self,pos:Pos2)->bool{
        self.creative_active()&&!self.gallery.open&&(self.transform_dropdown_open()||
            !self.focus&&(self.creative.pane.is_some()||self.creative.bounds.iter().any(|r|r.contains(pos))))
    }
    pub(crate) fn creative_color_button(&self)->Option<Rect>{
        self.creative.picker.filter(|_|self.creative_active()&&!self.focus)
    }
    pub(crate) fn creative_camera_locked(&self)->bool{
        self.creative_active()&&self.creative.camera_lock
    }
    fn set_camera_lock(&mut self,on:bool){
        self.creative.camera_lock=on;
        self.view.locked=on;
        self.context.request_repaint();
    }
    pub(crate) fn creative_space(&self)->Option<&Rulers>{
        if !self.creative_active()||self.creative.owner!=Some((self.projects.current.key,self.editor.doc().dimensions())){return None}
        Some(&self.creative.space.as_ref()?.rules)
    }
    fn creative_panel(&mut self,pane:Pane){
        self.creative.pane=if self.creative.pane==Some(pane){None}else{Some(pane)};
        self.creative.slide=None;
        if self.creative.pane.is_some()&&!self.shell.options.pinned{
            self.brush_open=false;
            self.panel=false;
            if !self.dock.color_pinned(){self.shell.palette=false;}
        }
        self.context.request_repaint();
    }
    fn creative_enabled(&self,kind:Aux)->bool{
        let state=self.tracing.settings();
        match kind{
            Aux::Line=>state.tool==Axis::Line,
            Aux::Ellipse=>state.tool==Axis::Ellipse,
            Aux::Lazy=>state.lazy.enabled,
            Aux::Hatch=>state.hatching.enabled,
            Aux::Symmetry=>self.shell.options.symmetry!=Symmetry::None,
            Aux::Space=>self.creative.space.is_some(),
            Aux::Clone=>self.input.extra==Some(275),
        }
    }
    fn current_aux(&self)->Option<Aux>{
        self.creative.active.filter(|&a|self.creative_enabled(a))
            .or_else(||Aux::ALL.into_iter().find(|&a|self.creative_enabled(a)))
    }
    fn restore_space_view(&mut self){
        if self.creative.owner==Some((self.projects.current.key,self.editor.doc().dimensions()))
            &&let Some(space)=&mut self.creative.space{
            space.restore_camera(&mut self.view);
        }
    }
    fn dismiss_space(&mut self){
        self.restore_space_view();
        self.creative.space=None;
    }
    fn close_aux(&mut self,kind:Aux){
        self.creative_abort_drag();
        let state=self.tracing.settings();
        match kind{
            Aux::Line|Aux::Ellipse=>self.tracing.select(Axis::Off),
            Aux::Lazy=>{self.tracing.set_lazy(mousedraw_rulers::Lazy{enabled:false,..state.lazy});}
            Aux::Hatch=>{self.tracing.set_hatching(mousedraw_rulers::Hatching{enabled:false,..state.hatching});}
            Aux::Symmetry=>self.shell.options.symmetry=Symmetry::None,
            Aux::Space=>self.dismiss_space(),
            Aux::Clone=>{self.run_command(259);}
        }
        if self.current_aux().is_none(){self.creative.pane=None;}
        self.context.request_repaint();
    }
    fn creative_select(&mut self,kind:Aux){
        if self.creative_enabled(kind){self.close_aux(kind);return}
        self.creative_abort_drag();
        let state=self.tracing.settings();
        self.tracing.suspend(false);
        match kind{
            Aux::Clone=>{
                if self.drafting.shape().is_some(){self.drafting_select(None);}
                if self.run_command(275)&&self.input.extra==Some(275){
                    self.tracing.select(Axis::Off);
                    self.dismiss_space();
                    self.creative.active=Some(kind);
                    self.creative_panel(Pane::Parameters);
                }
                return
            }
            Aux::Line|Aux::Ellipse=>{
                if self.drafting.shape().is_some(){self.drafting_select(None);}
                self.dismiss_space();
                self.tracing.select(if kind==Aux::Line{Axis::Line}else{Axis::Ellipse});
            }
            Aux::Lazy=>{self.tracing.set_lazy(mousedraw_rulers::Lazy{enabled:true,..state.lazy});}
            Aux::Hatch=>{self.tracing.set_hatching(mousedraw_rulers::Hatching{enabled:true,..state.hatching});}
            Aux::Symmetry=>self.choose_symmetry(Symmetry::X),
            Aux::Space=>self.choose_space(Kind::Perspective2),
        }
        self.creative.active=Some(kind);
        self.creative_ink_tool();
    }
    fn creative_ink_tool(&mut self){
        if !matches!(self.tool_id(),259|260|276){self.run_command(259);}
    }
    fn choose_space(&mut self,kind:Kind){
        self.creative_abort_drag();
        if self.drafting.shape().is_some(){self.drafting_select(None);}
        self.tracing.select(Axis::Off);
        let size=self.editor.doc().dimensions();
        self.creative.switch(self.projects.current.key,size);
        self.restore_space_view();
        self.creative.space=Some(Space::new(kind,size));
        self.creative.active=Some(Aux::Space);
        self.creative_ink_tool();
        self.context.request_repaint();
    }
    fn choose_symmetry(&mut self,sym:Symmetry){
        self.creative_abort_drag();
        self.shell.options.symmetry=sym;
        self.creative.axis_lock=false;
        self.creative.active=Some(Aux::Symmetry);
        let mut prefs=self.aids.preferences().clone();
        prefs.symmetry_axis=true;
        self.aids.restore_preferences(prefs);
        self.creative_ink_tool();
        self.context.request_repaint();
    }
}

fn doc(p:Pos2)->Point{Point::new(p.x as f64,p.y as f64)}
fn at(p:Point)->Pos2{pos2(p.x as f32,p.y as f32)}
fn from_pair(v:&View,[x,y]:[f32;2])->Pos2{v.screen(pos2(x,y))}
fn origin(v:&View,p:&crate::guides::Preferences)->Pos2{
    let [x,y]=p.symmetry_origin.unwrap_or([0.5;2]);
    pos2(v.size.x*x,v.size.y*y)
}
