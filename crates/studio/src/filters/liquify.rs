//! Interactive liquid mesh editor. The UI queues calibrated samples and
//! keeps COW mesh snapshots. Both field updates and the pixel proof run on
//! background workers. The document is updated only by the filter commit.
use super::*;
use crate::{Phase,Source,widgets::icon,dock::chrome::{cell,section}};
use fx::liquify::{self as lq,Brush,Edge,Grid,Liquify,MaskOp,Motion,Operation,Point,Tool};
use std::{collections::VecDeque,sync::Arc};
use lucide_icons::Icon;
mod controls;
mod canvas;
mod file;
mod guide;
mod pipeline;
mod creative;
#[cfg(test)]mod tests;
use pipeline::{History,Pipeline};
use canvas::Capture;
use guide::Guide;
use file::Transfer;

#[derive(Default,Clone,Copy,PartialEq)]
enum Tab{#[default] Brush,Mask,View}
#[derive(Default,Clone,Copy,PartialEq)]
enum Input{#[default] Selection,Alpha,Layer,Filter}
pub(super) struct Panel{
    tab:Tab,tool:Tool,brush:Brush,pen:bool,limit:bool,scope:Option<Mask>,
    guide:Guide,mask_source:Input,combine:MaskOp,rebuild:f32,relax:f32,
    last:Option<Arc<Liquify>>,frame:Option<u64>,capture:Option<Capture>,queue:Pipeline,history:History,
    transfer:Transfer,pub(super) dirty:bool,
    strip:creative::Strip,
}
impl Default for Panel{
    fn default()->Self{
        Self{tab:Tab::Brush,tool:Tool::Warp,brush:Brush::default(),pen:false,limit:true,scope:None,
            guide:Guide::default(),mask_source:Input::Alpha,combine:MaskOp::Replace,rebuild:50.,relax:65.,
            last:None,frame:None,capture:None,queue:Pipeline::default(),history:History::default(),transfer:Transfer::default(),dirty:false,
            strip:Default::default()}
    }
}
impl Panel{
    pub(super) fn for_step(step:&Step,size:[u32;2])->Self{
        let mut p=Self::default();
        p.limit=step.mask_enabled;
        p.scope=step.mask.clone();
        if p.scope.is_some(){p.mask_source=Input::Filter;}
        p.guide.grid_step=((size[0].min(size[1])as f32/12.).round()as u32).clamp(15,128);
        p
    }
    fn restriction(&self)->Option<Mask>{if self.limit{self.scope.clone()}else{None}}
    pub(super) fn busy(&self)->bool{self.queue.busy()||self.transfer.busy()||self.dirty}
    pub(super) fn picking(&self)->bool{self.transfer.busy()}
    pub(super) fn guide(&self)->Option<Guide>{self.guide.active().then(||self.guide.clone())}
}
impl Session{
    pub(super) fn liquid(d:&Desk,last:Option<Arc<Liquify>>)->Result<Self,String>{
        let mut p=Self::new(d,Page::Browser)?;
        let size=d.editor.doc().dimensions();
        let grid=Grid::blank(size,d.android)?;
        p.step.op=Op::Liquify(Liquify::new(grid).into());
        p.liquid=Panel::for_step(&p.step,size);
        p.liquid.last=last;p.liquid.pen=!d.finger_paint;
        if let Some(s)=&d.editor.doc().selection{
            p.liquid.scope=Some(Mask::Coverage(s.clone()));p.liquid.mask_source=Input::Selection;
        }
        if !p.locked&&!p.visible&&p.stack.steps.is_empty()&&!effect::smart(d.editor.doc().active_layer()){
            p.output=Output::Replace;
        }
        Ok(p)
    }
    pub(super) fn liquid_ui(&mut self,ui:&mut Ui,r:Rect,d:&mut Desk,footer:&mut Ui,action:&mut Action){
        let Op::Liquify(previous)=&self.step.op else{return};
        let mut model=(**previous).clone();
        let size=d.editor.doc().dimensions();
        let c=Chrome::from_visuals(ui.visuals());
        let p=&mut self.liquid;
        if let Err(e)=p.poll(d,&mut model){self.error=e;}
        let mobile=browser::compact_layout(r.size());
        let stacked=mobile&&r.height()>332.;
        let side=if mobile{36.}else{32.};
        let horizontal=stacked||r.height()<13.*side+56.;
        let mut canvas=r;let mut panel=r;
        if stacked{
            panel.min.y=r.bottom()-(r.height()*0.37).min(364.);
            canvas.max.y=panel.top()-1.;
        }else{
            panel.min.x=r.right()-(r.width()*0.37).min(329.);
            canvas.max.x=panel.left()-1.;
        }
        ui.painter().rect_filled(panel,0.,c.mist);
        let mut toolbar=canvas;
        if horizontal{toolbar.max.y=toolbar.top()+side+8.;canvas.min.y=toolbar.bottom();}
        else{toolbar.max.x=toolbar.left()+side+10.;canvas.min.x=toolbar.right();}
        let mut rail=section(ui,"warp-tools",toolbar.shrink2(vec2(4.,2.)));
        p.tool_bar(&mut rail,horizontal,side);
        p.key_bindings(ui,&mut model,d);
        let mut bars=section(ui,"warp-nav",cell(canvas.left()+4.,canvas.top(),canvas.width()-8.,36.));
        p.top_bar(&mut bars,&mut model,&mut self.compare,d);
        let view=cell(canvas.left(),canvas.top()+36.,canvas.width(),(canvas.height()-69.).max(28.));
        self.compare.pan=p.tool==Tool::Hand;
        if let Some((dst,response))=self.compare.interactive(ui,view,true){
            if let Err(e)=p.board(d,ui,view,dst,response,&mut model,&mut self.compare){self.error=e;}
        }
        let mut info=section(ui,"warp-stats",cell(view.left()+7.,view.bottom(),view.width()-13.,31.));
        info.horizontal_centered(|ui|{
            ui.weak(format!("{} × {} px",size[0],size[1]));
            if let Some(g)=model.grid()&&view.width()>311.{
                let [x,y]=g.shape();ui.separator();ui.weak(format!("网格 {x} × {y}"));
            }
            if self.proof.is_some()||p.busy(){ui.spinner();}
            if !p.transfer.note.is_empty(){ui.small(&p.transfer.note);}
        });
        let mut controls=section(ui,"warp-panel",panel.shrink2(vec2(10.,6.)));
        if mobile{controls.spacing_mut().interact_size.y=30.;}
        p.panel(&mut controls,d,&mut model,&mut self.step);
        if let Err(e)=p.submit(d,&mut model){self.error=e;}
        let mut commit=false;
        let output=self.output;
        let valid=!self.changed&&!p.busy()&&p.capture.is_none()&&self.proof.is_none()&&self.cache.is_some()&&self.error.is_empty();
        footer.horizontal_centered(|ui|{
            let width=(ui.available_width()-150.).max(42.);
            ui.allocate_ui(vec2(width,34.),|ui|{
                ScrollArea::horizontal().id_salt("liquid-output").show(ui,|ui|ui.horizontal_centered(|ui|{
                    if !self.nested&&!d.editor.doc().edit_mask{
                        let choices:&[(Output,&str)]=if self.visible||self.locked{
                            &[(Output::New,"新图层"),(Output::NewStack,"新可编辑图层")]
                        }else if !self.stack.steps.is_empty()||effect::smart(d.editor.doc().active_layer()){
                            &[(Output::Stack,"可编辑滤镜"),(Output::NewStack,"新可编辑图层"),(Output::New,"新图层")]
                        }else{
                            &[(Output::Replace,"当前图层"),(Output::Stack,"可编辑滤镜"),(Output::New,"新图层"),(Output::NewStack,"新可编辑图层")]
                        };
                        controls::choice(ui,"输出",&mut self.output,choices);
                    }
                    if self.nested{ui.label("可编辑滤镜");}
                    if d.editor.doc().edit_mask{ui.label("图层蒙版");}
                    if ui.checkbox(&mut self.compare.before,"原图").changed(){ui.ctx().request_repaint();}
                    if let Some(g)=model.grid()&&!g.active()&&!self.output.editable(){ui.weak("尚未变形");}
                }));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                commit=browser::primary(ui,if self.nested{"更新"}else{"确定"},valid&&(self.output.editable()||model.grid().is_some_and(Grid::active)));
                if ui.button("取消").clicked(){*action=Action::Cancel}
            });
        });
        self.step.op=Op::Liquify(Arc::new(model));
        if output!=self.output{p.dirty=true;}
        if p.dirty&&self.proof.is_none(){p.dirty=false;self.invalidate();}
        if commit&&!self.changed{
            if self.nested{
                if let Some(k)=self.edit{self.stack.steps[k]=self.step.clone()}else{self.stack.steps.push(self.step.clone())}
                self.page=Page::Manage;self.nested=false;self.edit=None;self.draft=true;self.liquid=Panel::default();self.invalidate();
            }else{*action=Action::Apply;}
        }
    }
}
