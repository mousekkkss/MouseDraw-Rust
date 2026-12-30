//! Optional on-canvas effects for the floating workbench. The controls are
//! local to a filter draft. Applying delegates to the normal transaction.
use super::*;
use crate::{Phase,Pointer,Source,View,dock::chrome::glyph};
use egui::{Align2,FontId,Pos2,Response,Vec2};
use lucide_icons::Icon;
use mousedraw_tone::{Adjustment,Knot};
use std::sync::Arc;
mod browse;
mod chart;
mod dock;
mod handles;
#[cfg(test)]mod tests;

const PANEL:C=C::from_rgb(39,40,43);
const ACTIVE:C=C::from_rgb(65,66,71);
const TEXT:C=C::from_gray(234);
const DIM:C=C::from_gray(156);
const LIGHT:C=C::from_rgb(116,200,251);

#[derive(Clone,PartialEq)]
struct Setting{
    op:Op,
    focus:Option<fx::Focus>,
    opacity:u16,
}
impl Setting{
    fn current(step:&Step)->Self{Self{op:step.op.clone(),focus:step.focus,opacity:step.opacity}}
    fn restore(self,s:&mut Step){s.op=self.op;s.focus=self.focus;s.opacity=self.opacity;}
}
#[derive(Default)]
struct LocalHistory{
    past:Vec<Setting>,
    future:Vec<Setting>,
    held:Option<Setting>,
}
impl LocalHistory{
    fn begin(&mut self,step:&Step){
        if self.held.is_none(){self.held=Some(Setting::current(step));}
    }
    fn push(&mut self,a:Setting){
        if self.past.len()==40{self.past.remove(0);}
        self.past.push(a);self.future.clear();
    }
    fn finish(&mut self,s:&Step){
        if let Some(a)=self.held.take()&&a!=Setting::current(s){self.push(a);}
    }
    fn rollback(&mut self,s:&mut Step){
        if let Some(a)=self.held.take(){a.restore(s);}
    }
    fn step(&mut self,s:&mut Step,redo:bool){
        self.finish(s);
        let (src,dest)=if redo{(&mut self.future,&mut self.past)}else{(&mut self.past,&mut self.future)};
        if let Some(x)=src.pop(){dest.push(Setting::current(s));x.restore(s);}
    }
}
#[derive(Default)]
pub(super) struct Panel{
    pub(super) grid:bool,
    from_grid:bool,
    shelf:browse::Shelf,
    selected:usize,
    last_focus:fx::Focus,
    graph:chart::Graph,
    view:Option<View>,
    history:LocalHistory,
    drag:Option<handles::Drag>,
    last_frame:Option<u64>,
    preview:bool,
    auto_accept:bool,
    detach:bool,
}
impl Panel{
    pub(super) fn open(code:u16,s:&mut Step,d:&Desk)->Result<Box<Self>,String>{
        let grid=code==319;
        if code==79{s.op=Op::Tone(Arc::new(Adjustment::new(79,d.color,d.background)?));}
        if code==84{s.op=Op::Grade(fx::Grade::default());}
        Ok(Box::new(Self{grid,from_grid:grid,last_focus:s.focus.unwrap_or_default(),..Self::default()}))
    }
    pub(super) fn reopen(s:&Step)->Option<Box<Self>>{
        let needs=matches!(s.op,Op::Grade(_))||matches!(&s.op,Op::Tone(a) if a.command==79)
            ||s.focus.is_some()&&matches!(s.op,Op::Filter(_));
        needs.then(||Box::new(Self{last_focus:s.focus.unwrap_or_default(),..Self::default()}))
    }
    pub(super) fn reset_graphics(&mut self){self.shelf=Default::default();}
    #[cfg(test)]
    pub(super) fn shelf_ready(&self)->Result<bool,String>{self.shelf.ready()}
    fn select(&mut self,op:Op,s:&mut Step){
        self.grid=false;self.auto_accept=false;self.selected=0;
        self.graph=Default::default();self.history=Default::default();
        self.drag=None;self.preview=false;
        s.op=op;s.opacity=65535;
    }
    fn can_return(&self)->bool{self.from_grid&&!self.grid}
    pub(super) fn back_to_grid(&mut self,s:&mut Step)->bool{
        if !self.can_return(){return false;}
        self.history.rollback(s);self.grid=true;self.drag=None;
        self.preview=false;self.auto_accept=false;true
    }
}

impl Session{
    pub(super) fn tablet_window(&mut self,d:&Desk,ctx:&Context)->Action{
        let Some(mut state)=self.tablet.take()else{return Action::None};
        let was_grid=state.grid;
        let old=Setting::current(&self.step);
        let mut result=Action::None;
        egui::Modal::new("floating-effects".into()).frame(Frame::NONE).backdrop_color(C::TRANSPARENT)
            .show(ctx,|ui|{
                let screen=ui.allocate_exact_size(ctx.screen_rect().size(),Sense::hover()).0;
                if state.grid{
                    state.gallery(self,d,ui,screen,&mut result);
                }else{
                    state.on_canvas(self,d,ui,screen,&mut result);
                }
            });
        if matches!(result,Action::Cancel)&&state.back_to_grid(&mut self.step){
            result=Action::None;
        }
        if state.grid{
            self.proof=None;
        }else if was_grid||old!=Setting::current(&self.step){
            self.invalidate();
            ctx.request_repaint();
        }
        if !self.error.is_empty(){state.auto_accept=false;}
        if !state.grid&&state.auto_accept&&self.error.is_empty()&&self.proof.is_none()&&!self.changed&&self.cache.is_some()
            &&matches!(result,Action::None){
            if self.nested{
                if let Some(k)=self.edit{self.stack.steps[k]=self.step.clone()}else{self.stack.steps.push(self.step.clone())}
                self.page=Page::Manage;self.edit=None;self.nested=false;self.draft=true;self.invalidate();
                state.detach=true;
            }else{
                state.auto_accept=false;
                result=Action::Apply;
            }
        }
        if state.detach{
            self.proof=None;self.invalidate();ctx.request_repaint();
        }else{self.tablet=Some(state);}
        result
    }
}
#[derive(Clone,Copy)]
struct Layout{
    screen:Rect,scale:f32,curve:bool,
    bar:Rect,history:Rect,graph:Rect,
}
impl Layout{
    fn new(screen:Rect,state:&Panel,step:&Step)->Self{
        let curve=matches!(&step.op,Op::Tone(a) if a.command==79);
        let scale=(screen.width()/800.).min(screen.height()/500.).clamp(1.,1.65)
            .min((screen.height()/303.).max(0.66)).min((screen.width()/302.).max(0.62));
        let gap=10.*scale;
        let narrow=screen.width()<624.*scale;
        let h=if curve{44.}else if dock::parameter_count(step)>1{137.}else{91.};
        let w=if curve{310.}else if matches!(step.op,Op::Grade(_)){506.}else{438.};
        let width=(w*scale).min((screen.width()-2.*gap).max(1.));
        let top=if curve{screen.top()+gap}else{screen.bottom()-h*scale-gap};
        let bar=Rect::from_min_size(pos2(screen.center().x-width/2.,top),vec2(width,h*scale));
        let history=Rect::from_min_size(if curve&&narrow{screen.center_bottom()-vec2(66.,48.)*scale}
            else{screen.min+Vec2::splat(gap)},vec2(132.,38.)*scale);
        let graph=state.graph.area(screen,scale,bar,history);
        Self{screen,scale,curve,bar,history,graph}
    }
    fn blocked(self,p:Pos2)->bool{self.bar.contains(p)||self.history.contains(p)}
}
impl Panel{
    fn on_canvas(&mut self,s:&mut Session,d:&Desk,ui:&mut Ui,screen:Rect,action:&mut Action){
        let p=ui.painter().clone();
        p.rect_filled(screen,0.,C::from_rgb(53,54,57));
        let layout=Layout::new(screen,self,&s.step);
        let mut view=self.view.unwrap_or(d.view);
        if view.size!=d.view.size{view=d.view;}
        if view.rect!=screen{view.layout(screen);}
        let time=d.frame_count;
        if self.last_frame!=Some(time)&&!self.auto_accept{
            self.last_frame=Some(time);
            self.process(d,ui,&mut s.step,&mut view,layout);
        }
        self.view=Some(view);
        let paper_start=p.add(egui::Shape::Noop);
        self.dock(s,d,ui,layout,action);
        if let Some(id)=s.compare.texture(self.preview){
            let (paper,tex)=paper_shapes(id,&view,d.editor.doc().paper);
            p.set(paper_start,egui::Shape::Vec(vec![paper,tex]));
        }else{
            p.circle_stroke(screen.center(),12.,Stroke::new(2.,TEXT));
        }
        if !self.preview&&!self.auto_accept{
            if layout.curve{
                self.graph.draw(ui,layout,&s.step);
            }else if let Some(f)=s.step.focus{handles::rings(ui,&view,layout,f);}
        }
        if !s.error.is_empty()||self.auto_accept{
            let text=if self.auto_accept{"正在完成调整…"}else{&s.error};
            let g=p.layout(text.into(),FontId::proportional(14.),TEXT,(screen.width()-32.).clamp(64.,480.));
            let r=Rect::from_center_size(screen.center(),g.size()+vec2(27.,14.));
            p.rect_filled(r,8.,C::from_black_alpha(210));
            p.galley(r.center()-g.size()*0.5,g,TEXT);
        }
    }
}

fn icon(ui:&Ui,r:Rect,key:impl std::hash::Hash,mark:Icon,label:&str,on:bool,enabled:bool)->Response{
    let hit=ui.interact(r,ui.id().with(key),if enabled{Sense::click()}else{Sense::hover()});
    if enabled&&(on||hit.hovered()){ui.painter().rect_filled(r.shrink(3.),6.,ACTIVE);}
    let color=if !enabled{C::from_gray(98)}else if on{LIGHT}else{TEXT};
    glyph(ui,r,mark,r.width().min(r.height())*0.48,color);
    hit.on_hover_text(label)
}

fn paper_shapes(texture:egui::TextureId,view:&View,paper:Option<mousedraw_canvas::Color>)->(egui::Shape,egui::Shape){
    use egui::{Shape,Mesh,epaint::Vertex};
    let mut mesh=Mesh::with_texture(texture);
    let pts=view.corners(Pos2::ZERO,view.size.to_pos2());
    let uv=[Pos2::ZERO,pos2(1.,0.),pos2(1.,1.),pos2(0.,1.)];
    for (pos,uv) in pts.into_iter().zip(uv){mesh.vertices.push(Vertex{pos,uv,color:C::WHITE});}
    mesh.indices.extend_from_slice(&[0,1,2,0,2,3]);
    let color=paper.map_or(C::from_gray(220),|v|{
        let [r,g,b,a]=mousedraw_canvas::rgba8(v);C::from_rgba_unmultiplied(r,g,b,a)
    });
    (Shape::convex_polygon(pts.to_vec(),color,Stroke::NONE),Shape::mesh(mesh))
}
