//! Canvas gradients and editable fill layers. Captured input, transient
//! controls and committed document data have separate lifetimes.
use crate::{Desk,Pointer,Source,Phase,Event,Request,edits::Target,fills::Pattern,widgets};
use crate::dock::chrome::{Chrome,cell,glyph,label};
use egui::{Color32 as C,Align,Align2,Context,FontId,Layout,Pos2,Rect,Response,Sense,Shape,Stroke,StrokeKind,Ui,Vec2,pos2,vec2};
use lucide_icons::Icon;
use mousedraw_canvas::{Blend,Depth,Document,Coord,rgba8,effect};
use mousedraw_edits::gradient::{Recipe,Destination};
use mousedraw_fill::{self as fill,Point,Spec,Kind,Spread,Material,Ramp,Method,Model,Type,Stop,Ink,Opacity,Link,Repeat,Direction,Tint,Swatch,FULL};
use mousedraw_workset::{Ticket,Priority};
use serde::{Deserialize,Serialize};
use std::sync::{Arc,OnceLock};
#[cfg(test)]use std::time::Duration;
type Result<T>=std::result::Result<T,String>;
const MIB:usize=1<<20;
mod preview;
mod rail;
mod handles;
mod panel;
mod files;
mod bar;
mod controls;
mod stops;
mod strips;
mod dock;
mod creative;
#[cfg(test)]mod tests;
use handles::{Drag,Handles};
use panel::{Panel,Page};
use stops::{Track,Node};
use widgets::icon;
fn wide(rgb:[u8;3])->[u16;3]{rgb.map(|v|v as u16*257)}
fn small(rgb:[u16;3])->[u8;3]{rgb.map(|v|((v as u32+128)/257)as u8)}
fn rgb(c:[u16;3])->C{let [r,g,b]=small(c);C::from_rgb(r,g,b)}
fn display(p:Point)->Pos2{pos2(p.x as f32,p.y as f32)}
fn point(p:Pos2)->Point{Point{x:p.x as f64,y:p.y as f64}}
fn resolve(d:&Desk,mut r:Ramp)->Ramp{r.resolve(wide(d.color),wide(d.background));r}

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Settings{
    pub ramp:Arc<Ramp>,pub layer:bool,pub kind:Kind,pub spread:Spread,pub dither:bool,
    pub reverse:bool,pub aspect:f64,pub handles:bool,pub blend:Blend,pub opacity:u16,pub clip:bool,
}
impl Default for Settings{
    fn default()->Self{
        static DEFAULT:OnceLock<Arc<Ramp>>=OnceLock::new();
        Self{ramp:DEFAULT.get_or_init(||Arc::new(Ramp::linked(false))).clone(),layer:false,kind:Kind::Linear,spread:Spread::Clamp,dither:true,
        reverse:false,aspect:1.,handles:true,blend:Blend::Normal,opacity:FULL,clip:false}}
}
impl Settings{
    pub fn validated(mut self)->Self{
        if Arc::make_mut(&mut self.ramp).validate().is_err(){self.ramp=Arc::new(Ramp::linked(false));}
        if !self.aspect.is_finite(){self.aspect=1.;}
        self.aspect=self.aspect.clamp(0.01,100.);
        self
    }
    fn apply(&self,r:&mut Recipe){
        r.opacity=self.opacity;r.blend=self.blend;r.clip=self.clip;
        let q=&mut r.spec;
        q.kind=self.kind;q.ramp=(*self.ramp).clone();q.spread=self.spread;q.reverse=self.reverse;q.dither=self.dither;
        q.set_line(q.start,q.end,Some(self.aspect));
    }
    fn update(&mut self,r:&Recipe){
        let q=&r.spec;
        self.kind=q.kind;self.spread=q.spread;self.reverse=q.reverse;self.dither=q.dither;
        self.aspect=q.aspect().0.abs().clamp(0.01,100.);
        self.ramp=Arc::new(q.ramp.clone());self.blend=r.blend;self.clip=r.clip;self.opacity=r.opacity;
    }
    fn fresh(&self,size:Coord)->Recipe{
        let mut q=Recipe::new(Spec::new(size,Ramp::default()));
        self.apply(&mut q);
        if !self.layer{q.destination=Destination::Pixels;}
        q
    }
}
#[derive(Default)]
pub struct Gradient{
    creative:Option<Box<creative::Sheet>>,
    pub settings:Settings,
    create_new:bool,
    panel:Option<Box<Panel>>,
    drag:Option<Box<Drag>>,
    adjustment:Option<Handles>,bypass:Option<Target>,
    rail:Option<u16>,
    handles:Option<Handles>,
    focus:Option<Node>,
    overlay:preview::Overlay,
    files:files::Files,
    strips:strips::Cache,
}
impl Gradient{
    pub fn modal(&self)->bool{self.panel.is_some()||self.files.choosing()}
    pub fn captured(&self)->bool{self.drag.is_some()||self.creative.as_ref().is_some_and(|s|s.captured())}
    pub fn busy(&self)->bool{self.files.busy()}
    pub fn reset_graphics(&mut self){
        if let Some(s)=self.creative.as_mut(){s.reset();}
        self.overlay=Default::default();self.strips=Default::default();
        self.rail=None;
        self.handles=None;self.drag=None;self.adjustment=None;self.bypass=None;
        if let Some(panel)=&mut self.panel{panel.reset_graphics();}
    }
    fn active_layer(&self,d:&Desk)->bool{
        let doc=d.editor.doc();
        self.settings.layer&&!self.create_new&&!doc.edit_mask&&effect::gradient(doc.active_layer())
    }
    fn acquire(&mut self,d:&Desk){
        if self.bypass.as_ref().is_some_and(|v|v.matches(d)){return;}
        self.handles=Handles::load(d);
        self.bypass=self.handles.is_none().then(||Target::new(d));
    }
    fn current(&self,d:&Desk)->Recipe{
        if self.active_layer(d)&&let Some(v)=&self.handles&&v.target.matches(d){
            return v.recipe.clone();
        }
        self.settings.fresh(d.editor.doc().dimensions())
    }
    fn panel(&mut self,d:&mut Desk,command:u16)->Result<()>{
        let size=d.editor.doc().dimensions();
        let editing=command==0;
        if command==105&&self.active_layer(d)&&self.handles.is_none(){self.acquire(d);}
        let page=if command==105{Page::Stops}else{Page::Shape};
        let mut q=if editing{Recipe::existing(d.editor.doc().active_layer())?}
            else if command==105{self.current(d)}
            else{self.settings.fresh(size)};
        let mut source=None;
        if !editing&&command!=105{
            q.destination=Destination::Layer;
            if command==100{q.spec=Spec::solid(wide(d.color));}
            if command==101{
                let img=d.current_pattern().unwrap_or_else(panel::initial_pattern);
                q.spec=Spec::swatch(Swatch::new(img.name.clone(),[img.width,img.height]));
                source=Some(img);
            }
        }
        if command!=105||q.destination==Destination::Edit{q.check(d.editor.doc())?;}
        let configure=command==105&&q.destination!=Destination::Edit;
        let mut panel=Panel::new(d,q,source,page,configure);
        if matches!(panel.value.recipe.spec.fill,Some(Material::Pattern(_))){d.load_patterns();}
        if editing{panel.read_pattern(d)?;}
        if let Some(node)=self.focus&&panel.value.recipe.destination==Destination::Edit{panel.activate(node);}
        self.files.load(d);
        self.panel=Some(Box::new(panel));
        Ok(())
    }
}
impl Desk{
    pub fn gradient_command(&mut self,code:u16)->bool{
        if !matches!(code,0|100|101|104|105|270){return false;}
        if self.creative_filling(){
            if matches!(code,100|101|104|270){return self.creative_fill_open(code);}
            self.message="请先确认或取消画布填充".into();return false;
        }
        if self.gradient.modal()||self.edits.modal()||self.gradient.captured(){return true;}
        self.finish_ink();
        if !self.selection_finish()||!self.paths_finish()||!self.retouch_finish(){return true;}
        if self.selections.painting(){self.selection_command(361);}
        if code==270{
            self.selection_tool_reset();self.input.clear_tools();self.input.extra=Some(code);
            self.shell.chooser=false;self.message.clear();
            self.gradient.handles=if self.gradient.active_layer(self){Handles::load(self)}else{None};
            self.context.request_repaint();return true;
        }
        if self.selected_layers().len()!=1&&code!=105{self.message="请只选择一个图层".into();return true;}
        let mut g=std::mem::take(&mut self.gradient);
        if let Err(e)=g.panel(self,code){self.message=e;}
        self.gradient=g;
        self.context.request_repaint();true
    }
    pub fn gradient_interrupt(&mut self){
        if let Some(s)=self.gradient.creative.as_mut(){s.interrupt();}
        if let Some(panel)=&mut self.gradient.panel{panel.cancel_pattern_gesture();}
        self.gradient.drag=None;self.gradient.rail=None;self.gradient.overlay.clear();
        self.gradient.handles=None;self.gradient.adjustment=None;self.gradient.bypass=None;
    }
    pub fn gradient_touch(&mut self,p:Pointer,pos:Pos2)->bool{
        if self.input.ui.is_some()||self.materials.modal()||self.patterns.modal()||self.context.memory(|m|m.any_popup_open()){return false;}
        if let Some(panel)=&mut self.gradient.panel&&panel.touch_pattern(p,pos){
            self.timing.control();
            self.context.request_repaint();
            return true;
        }
        false
    }
    pub fn gradient_cancel(&mut self)->bool{
        if self.materials.modal()||self.patterns.modal(){return false;}
        if self.creative_filling(){return self.creative_fill_cancel();}
        if self.gradient.files.cancel(){return true;}
        if self.gradient.panel.take().is_some(){self.context.request_repaint();return true;}
        if self.gradient.captured(){self.gradient_interrupt();self.context.request_repaint();return true;}
        false
    }
    pub fn gradient_history(&mut self,redo:bool)->bool{
        if let Some(s)=&mut self.gradient.creative{s.history(redo);self.context.request_repaint();return true;}
        if let Some(p)=&mut self.gradient.panel{p.history(redo);self.context.request_repaint();return true;}
        self.gradient.captured()
    }
    pub fn tick_gradient(&mut self){
        if self.gradient.creative.is_none()&&self.input.extra!=Some(270)&&!self.gradient.modal()&&!self.gradient.busy()&&!self.gradient.captured()
            &&self.gradient.handles.is_none()&&self.gradient.adjustment.is_none()&&self.gradient.rail.is_none()&&!self.gradient.overlay.hold{return;}
        let rail=self.shell.adjust.gradient_preview(self);
        let mut g=std::mem::take(&mut self.gradient);
        g.rail_preview(self,rail);
        g.files.tick(self,&mut g.panel);
        if g.creative_tick(self){self.gradient=g;return;}
        if let Some(p)=&mut g.panel{
            if p.target.matches(self){p.tick(self);}else{g.panel=None;self.message="工程已更改，关闭了旧的填充预览".into();}
        }
        if self.input.extra!=Some(270)||self.gallery.open{
            if g.handles.is_some()||g.drag.is_some()||g.adjustment.is_some()||g.overlay.hold{g.handles=None;g.drag=None;g.adjustment=None;g.overlay.clear();}
        }else{
            if g.handles.as_ref().is_some_and(|h|!h.target.matches(self)){g.handles=None;g.focus=None;}
            if g.drag.as_ref().is_some_and(|s|!s.target.matches(self)){g.drag=None;g.overlay.clear();}
            if g.drag.is_none()&&g.active_layer(self)&&g.handles.is_none(){
                g.acquire(self);
            }
            if let Some(drag)=&mut g.drag&&drag.take_change(){g.overlay.request(self,drag.snapshot(),None);}
            g.overlay.tick(self);
        }
        self.gradient=g;
    }
    pub fn gradient_window(&mut self,ctx:&Context){
        if self.creative_filling(){self.creative_fill_window(ctx);return;}
        if self.gradient.panel.is_none()||self.materials.modal()||self.patterns.modal(){return;}
        let mut g=std::mem::take(&mut self.gradient);
        if let Some(mut p)=g.panel.take(){
            match p.show(self,ctx,&mut g.files,&mut g.strips){
                Some(true)=>{
                    if p.configure{
                        g.settings.update(&p.value.recipe);
                        if self.input.extra!=Some(270){self.selection_tool_reset();self.input.clear_tools();self.input.extra=Some(270);}
                    }else{
                        if p.value.recipe.spec.fill.is_none(){
                            g.settings.update(&p.value.recipe);g.settings.layer=true;g.settings.handles=true;
                            self.selection_tool_reset();self.input.clear_tools();self.input.extra=Some(270);
                        }
                        let embedded=matches!(&p.value.recipe.spec.fill,Some(Material::Pattern(t)) if t.tile.attachment.is_some());
                        self.commit_gradient(p.value.recipe,if embedded{None}else{p.value.source});
                        g.create_new=false;
                    }
                    g.handles=None;
                }
                Some(false)=>{}
                None=>g.panel=Some(p),
            }
        }
        self.gradient=g;
    }
    fn commit_gradient(&mut self,mut q:Recipe,pattern:Option<Pattern>){
        q.spec.ramp=resolve(self,q.spec.ramp);
        let label=q.title();
        let action=self.action_gradient(&q,pattern.as_ref());
        self.edit_recorded(label,action,move|doc,w|mousedraw_edits::gradient::apply(doc,&q,pattern.as_ref().map(|p|&p.pixels),w));
    }
}
/// In-place editing for the gradient used by layer effects. No palette
/// dialogs, files or document history are borrowed by an inline editor.
#[derive(Default)]
pub(crate)struct Inline{
    control:controls::Controls,
    cache:strips::Cache,
}
impl Inline{
    pub(crate)fn reset(&mut self){*self=Self::default();}
    pub(crate)fn show(&mut self,ui:&mut Ui,d:&Desk,r:&mut Ramp)->bool{
        let before=r.clone();
        ui.push_id("style-gradient",|ui|{
            ui.spacing_mut().item_spacing=vec2(5.,7.);
            ui.spacing_mut().interact_size.y=30.;
            ui.spacing_mut().combo_width=86.;
            self.control.stops(ui,d,r,&mut self.cache,ui.available_width()<355.);
        });
        if !self.control.warning.is_empty(){ui.colored_label(widgets::color(ui).accent,&self.control.warning);}
        *r!=before
    }
}
