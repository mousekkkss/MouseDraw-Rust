//! Retouch tools share view-space pointer routing, an ordered background
//! queue, source slots and the editor's single-history-entry contract.
use crate::{Pointer,Phase,Source,desk::Desk,widgets::icon};
use egui::{Color32 as C,Context,Pos2,Ui,Rect,Stroke,TextureHandle,pos2,vec2};
use lucide_icons::Icon;
use mousedraw_canvas::{Change,Brush,Blend,InkPoint,Document,SelectionToken,tiles::TilesToken};
use mousedraw_filters::retouch::{self as core,Recipe,Session,Kind,Map,Reference,Range,Sampler};
use mousedraw_workset::{Ticket,Priority};
use std::{collections::VecDeque};
mod queue;
mod adjust;
mod creative;
mod ui;
mod overlay;
mod healing;
mod jobs;
mod patch;
mod lab;
mod perspective;

struct Stamp{
    project:u64,revision:u64,layer:u64,mask:bool,pixels:TilesToken,selection:Option<SelectionToken>,
}
impl Stamp{
    fn new(d:&Desk)->Self{
        let doc=d.editor.doc();
        Self{project:d.projects.current.key,revision:d.editor.revision(),layer:doc.active,mask:doc.edit_mask,
            pixels:doc.active_layer().pixels.token(),selection:doc.selection.as_ref().map(|s|s.token())}
    }
    fn valid(&self,d:&Desk)->bool{
        let doc=d.editor.doc();
        self.project==d.projects.current.key&&self.revision==d.editor.revision()&&self.layer==doc.active&&self.mask==doc.edit_mask
            &&self.pixels.matches(&doc.active_layer().pixels)&&!d.editor.drawing()&&!d.gallery.open
            &&match (&self.selection,&doc.selection){(Some(k),Some(s))=>k.matches(s),(None,None)=>true,_=>false}
    }
}
#[derive(Clone)]
struct Tip{
    diameter:f32,hardness:f32,spacing:f32,opacity:f32,flow:f32,amount:f32,
    pressure:bool,fade:bool,ratio:f32,angle:f32,current:bool,
    linked_size:Option<f32>,linked_hardness:Option<f32>,
}
impl Default for Tip{
    fn default()->Self{
        Self{diameter:38.,hardness:84.,spacing:13.,opacity:100.,flow:100.,amount:100.,
            pressure:true,fade:false,ratio:100.,angle:0.,current:false,linked_size:None,linked_hardness:None}
    }
}
impl Tip{
    fn brush(&self,d:&Desk)->Brush{
        let mut brush=if self.current{
            let mut b=d.brushes[0].clone();
            b.size=self.linked_size.unwrap_or(b.size);
            b.hardness=self.linked_hardness.unwrap_or(b.hardness);
            b
        }else{
            Brush{size:self.diameter,pressure_size:self.pressure,pressure_opacity:self.fade,
                minimum_size:0.12,hardness:self.hardness*0.01,spacing:self.spacing*0.01,
                ratio:self.ratio*0.01,angle:self.angle.to_radians(),..Brush::default()}
        };
        brush.document_per_pixel=1./(d.view.zoom*d.ppp);
        brush.opacity*=self.opacity*0.01;brush.flow*=self.flow*0.01;brush
    }
}
#[derive(Clone)]
struct Anchor{
    point:[f64;2],destination:Option<[f64;2]>,healing_destination:Option<[f64;2]>,name:String,layer:u64,mask:bool,
    mapping:Map,linked:bool,fixed:Option<Reference>,
}
impl Anchor{
    fn transform(&self,aligned:bool,start:[f64;2])->Map{
        let target=if aligned{self.destination.unwrap_or(start)}else{start};
        let mut map=Map{source:self.point,target,..self.mapping};
        if map.flip==[false;2]&&map.angle==0.&&map.scale==[1.;2]{
            for k in 0..2{
                let delta=map.target[k]+map.offset[k]-map.source[k];
                map.offset[k]+=(delta+0.5).floor()-delta;
            }
        }
        map
    }
}
#[derive(Clone)]
struct Sources{
    index:usize,slots:[Option<Anchor>;5],pick:bool,aligned:bool,freeze:bool,ignore:bool,range:Range,
    show:bool,hide:bool,opacity:f32,invert:bool,clip:bool,overlay:Blend,
}
impl Default for Sources{
    fn default()->Self{
        Self{index:0,slots:Default::default(),pick:false,aligned:true,freeze:false,ignore:false,range:Range::Current,
            show:true,hide:true,opacity:55.,invert:false,clip:true,overlay:Blend::Normal}
    }
}
impl Sources{
    fn active(&self)->Option<&Anchor>{self.slots[self.index].as_ref()}
    fn select(&mut self,d:&Desk,point:[f64;2])->Result<(),String>{
        let doc=d.editor.doc();
        let reference=Reference::from_doc(doc,doc.active,doc.edit_mask,self.range,self.ignore)?;
        let fixed=if self.freeze||doc.edit_mask{
            let used=self.slots.iter().enumerate().filter(|(i,_)|*i!=self.index).filter_map(|(_,s)|s.as_ref()?.fixed.as_ref())
                .fold(reference.bytes(),|sum,s|sum.saturating_add(s.bytes()));
            if used>d.resources.limits.bytes()/3{return Err("固定仿制源已达到可用内存上限，请清除其他来源".into())}
            Some(reference)
        }else{None};
        let l=doc.active_layer();
        self.slots[self.index]=Some(Anchor{point,destination:None,healing_destination:None,name:l.name.clone(),layer:l.id,mask:doc.edit_mask,
            mapping:Map::default(),linked:true,fixed});
        self.pick=false;Ok(())
    }
}
#[derive(Clone)]
struct Pattern{scale:f64,angle:f64,smooth:bool,aligned:bool,impression:bool}
impl Default for Pattern{fn default()->Self{Self{scale:100.,angle:0.,smooth:true,aligned:true,impression:false}}}

pub struct Retouch{
    sample_drag:Option<creative::Sample>,
    project:Option<u64>,tips:[Tip;6],healing:healing::Healing,sources:Sources,pattern:Pattern,blend:Blend,
    patch:patch::Patch,lab:Option<Box<lab::Lab>>,plane:Option<Box<perspective::Panel>>,
    painting:queue::Pipeline,source_dialog:Option<Sources>,overlay:overlay::Preview,
}
impl Default for Retouch{
    fn default()->Self{
        let clone=Tip{diameter:44.,hardness:80.,..Default::default()};
        let tone=Tip{diameter:48.,hardness:52.,amount:50.,..Default::default()};
        let push=Tip{diameter:98.,hardness:48.,amount:72.,..Default::default()};
        Self{sample_drag:None,project:None,tips:[clone.clone(),tone.clone(),tone,push,clone,Tip::default()],healing:Default::default(),sources:Default::default(),pattern:Default::default(),blend:Blend::Normal,
            patch:Default::default(),lab:None,plane:None,painting:Default::default(),source_dialog:None,overlay:Default::default()}
    }
}
fn tip_index(code:u16)->usize{match code{275=>0,277|278=>1,344|345=>2,283=>3,279|280=>5,_=>4}}
impl Retouch{
    pub fn modal(&self)->bool{self.source_dialog.is_some()||self.patch.modal()||self.lab.is_some()||self.plane.is_some()}
    pub fn busy(&self)->bool{self.painting.busy()||self.overlay.busy()||self.patch.busy()||self.lab.as_deref().is_some_and(lab::Lab::busy)||self.plane.as_deref().is_some_and(perspective::Panel::busy)}
    pub fn editing(&self)->bool{self.sample_drag.is_some()||self.painting.editing()||self.patch.editing()}
    pub fn preview(&self)->Option<&Document>{self.painting.preview.as_ref()}
    pub fn reset_graphics(&mut self){self.overlay=Default::default();self.patch.reset_image();if let Some(v)=&mut self.lab{v.reset();}if let Some(v)=&mut self.plane{v.reset();}}
}
impl Desk{
    pub fn retouch_tool(code:u16)->bool{code==281||Kind::command(code).is_some()}
    pub fn retouch_supports(code:u16)->bool{Self::retouch_tool(code)||matches!(code,44|282|286|296|297)}
    pub fn retouch_captured(&self)->bool{self.retouch.sample_drag.is_some()||self.retouch.painting.captured()||self.retouch.patch.captured()}
    fn ensure_retouch(&mut self){
        let project=self.projects.current.key;
        if self.retouch.project!=Some(project){
            self.retouch_interrupt();
            self.retouch.project=Some(project);self.retouch.sources.slots=Default::default();
            self.retouch.sources.index=0;self.retouch.sources.pick=false;
            if let Some(mut lab)=self.retouch.lab.take(){lab.cancel();}
            if let Some(mut p)=self.retouch.plane.take(){p.cancel();}
            self.retouch.source_dialog=None;self.retouch.overlay=Default::default();
        }
    }
    pub fn retouch_command(&mut self,code:u16)->bool{
        if !Self::retouch_supports(code){return false}
        self.ensure_retouch();
        if self.retouch.modal(){return true}
        self.finish_ink();
        if !self.retouch_finish()||!self.paths_finish()||!self.selection_finish(){return true}
        if self.selections.painting(){self.selection_command(361);}
        if code==44{self.retouch.lab=Some(Box::new(lab::Lab::new(self)));self.message.clear();return true}
        if code==286{
            match perspective::Panel::new(self){
                Ok(p)=>{self.message.clear();self.retouch.plane=Some(Box::new(p));}
                Err(e)=>self.message=e,
            }
            return true
        }
        if code==296{self.retouch.source_dialog=Some(self.retouch.sources.clone());return true}
        let code=match code{
            297=>if self.input.extra==Some(275){346}else{275},
            282=>match self.input.extra{Some(279)=>280,Some(280)=>281,_=>279},
            _=>code,
        };
        self.selection_tool_reset();self.input.clear_tools();self.input.extra=Some(code);
        self.shell.chooser=false;self.retouch.sources.pick=false;self.retouch.overlay=Default::default();
        self.message=if (code==275||code==280&&!self.retouch.healing.pattern)&&self.retouch.sources.active().is_none(){"按 Alt 点按或使用取样按钮选择来源".into()}else{String::new()};
        true
    }
    pub fn retouch_finish(&mut self)->bool{
        if self.retouch.editing(){self.message="正在处理修饰笔迹".into();return false}
        !self.retouch.modal()
    }
    pub fn retouch_interrupt(&mut self){
        self.retouch.sample_drag=None;
        if self.retouch_captured(){self.input.last=None}
        self.retouch.patch.cancel();
        let change=self.retouch.painting.abort();
        self.projection.invalidate(change);self.retouch.overlay=Default::default()
    }
    pub fn retouch_cancel(&mut self)->bool{
        if self.retouch.sample_drag.take().is_some(){self.context.request_repaint();return true}
        if let Some(p)=&mut self.retouch.plane{p.escape();if p.closed{self.retouch.plane=None}return true}
        if let Some(mut lab)=self.retouch.lab.take(){lab.cancel();return true}
        if self.retouch.source_dialog.take().is_some(){return true}
        if self.retouch.editing(){self.retouch_interrupt();self.message="已取消修饰".into();return true}
        if self.retouch.sources.pick{self.retouch.sources.pick=false;return true}
        false
    }
    pub fn tick_retouch(&mut self){
        self.ensure_retouch();
        self.tick_lab();self.tick_planes();
        if self.retouch.patch.editing()||self.retouch.patch.busy(){
            let mut patch=std::mem::take(&mut self.retouch.patch);patch.tick(self);self.retouch.patch=patch;
        }
        let mut state=std::mem::take(&mut self.retouch.painting);
        if let Err(e)=state.tick(self){self.projection.invalidate(state.abort());self.input.last=None;self.message=e}
        self.retouch.painting=state;
    }
}
#[cfg(test)]
mod tests;
