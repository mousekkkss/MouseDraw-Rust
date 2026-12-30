//! Native development controls edit a local stack step. The source is frozen
//! by the session and every accepted edit is one history transaction.
use super::*;
use crate::{Event,Request,dock::chrome::{section,cell},widgets::{icon,stroke_diamond}};
use fx::{Develop,Light,LocalShape,LocalMask,LocalOp,LocalPart,LocalStroke};
use lucide_icons::Icon;
use std::sync::Arc;
use super::gallery::slider;
mod controls;
mod masks;
mod file;
mod print;
mod sensor;
use mousedraw_interchange::camera;
type Snapshot=(Step,Option<camera::Recipe>);
use file::Transfer;
pub(in crate::filters) use file::write_new;
#[derive(Clone,Copy,PartialEq,Eq,Default)]
enum Tool{#[default] Pan,Balance,Mask}
#[derive(Clone,Copy,PartialEq,Eq,Default)]
enum View{Original,Compare,#[default] Result}
#[derive(Default)]
pub(super) struct Panel{
    tab:usize,tool:Tool,view:View,
    curve:Option<usize>,band:usize,channel:usize,original:bool,clip:[bool;2],
    mask:usize,part:usize,overlay:bool,brush:LocalStroke,drag:Option<masks::Drag>,
    gesture:bool,undo:Vec<Snapshot>,redo:Vec<Snapshot>,
    pub(in crate::filters) sensor:Option<sensor::Sensor>,
    pub transfer:Transfer,
    pub print:print::Print,
}
impl Panel{
    pub fn update_print(&mut self,d:&Desk)->bool{self.print.update(d,self.tab==6)}
    pub fn overlay(&self)->Option<usize>{
        (self.tab==4&&self.overlay&&self.view!=View::Original).then_some(self.mask)
    }
    pub fn mark_clipping(&self,proof:&mut fx::Proof,cache:&fx::Preview){
        if self.clip==[false;2]||self.overlay().is_some(){return}
        if let Some(study)=cache.study(){
            for (p,&m) in proof.after.iter_mut().zip(&study.clipped){
                if self.clip[1]&&m&2!=0{*p=[240,54,53,p[3]]}
                else if self.clip[0]&&m&1!=0{*p=[38,106,240,p[3]]}
            }
        }
    }
    fn recipe(&self)->Option<camera::Recipe>{self.sensor.as_ref().map(|s|s.desired)}
    pub(in crate::filters) fn sensor_pending(&self)->bool{self.sensor.as_ref().is_some_and(|s|s.pending())}
    pub(in crate::filters) fn sensor_busy(&self)->bool{self.sensor.as_ref().is_some_and(|s|s.busy())}
    pub(in crate::filters) fn sensor_output(&self)->bool{self.sensor.as_ref().is_some_and(|s|s.changed())}
    fn record(&mut self,before:Step,pressed:bool){
        self.remember(before,self.recipe(),pressed)
    }
    fn remember(&mut self,before:Step,recipe:Option<camera::Recipe>,pressed:bool){
        if !self.gesture{
            if self.undo.len()>=40{self.undo.remove(0);}
            self.undo.push((before,recipe));self.redo.clear()
        }
        self.gesture=pressed
    }
    fn navigate(&mut self,current:&mut Step,redo:bool)->bool{
        let current_recipe=self.recipe();
        let (from,to)=if redo{(&mut self.redo,&mut self.undo)}else{(&mut self.undo,&mut self.redo)};
        let Some((step,recipe))=from.pop()else{return false};
        to.push((std::mem::replace(current,step),current_recipe));
        if recipe!=current_recipe&&let (Some(s),Some(r))=(&mut self.sensor,recipe){s.request(r);}
        self.gesture=false;self.drag=None;self.curve=None;true
    }
    fn tools(&mut self,ui:&mut Ui,display:&mut proof::Display,mask:bool){
        ScrollArea::horizontal().id_salt("develop-tools").show(ui,|ui|{
            ui.horizontal_centered(|ui|{
                let side=if ui.available_width()<390.{27.}else{36.};
                if icon(ui,Icon::Hand,"平移",self.tool==Tool::Pan,side).clicked(){self.tool=Tool::Pan}
                if icon(ui,Icon::Pipette,"点按中性灰校正白平衡",self.tool==Tool::Balance,side).clicked(){
                    self.tool=Tool::Balance;self.view=View::Result;self.tab=1;
                }
                ui.add_enabled_ui(mask,|ui|{
                    if icon(ui,Icon::MousePointer2,"编辑蒙版",self.tool==Tool::Mask,side).clicked(){
                        self.tool=Tool::Mask;self.tab=4;self.view=View::Result;
                    }
                });
                ui.allocate_space(vec2((ui.available_width()-177.).max(0.),1.));
                for (v,name) in [(View::Original,"原稿"),(View::Compare,"对比"),(View::Result,"显影")]{
                    if ui.selectable_value(&mut self.view,v,name).clicked()&&v!=View::Result{self.tool=Tool::Pan}
                }
            });
        });
        display.pan=self.tool==Tool::Pan&&self.view!=View::Compare;
        display.before=self.view==View::Original;
        display.fixed=if self.view==View::Compare{Some(display.fixed.unwrap_or(0.5))}else{None}
    }
    fn canvas(&mut self,ui:&mut Ui,r:Rect,model:&mut Develop,display:&mut proof::Display,sample:Option<&fx::Preview>,d:&Desk,pending:bool){
        let h=if r.height()<360.{35.}else{49.};
        let mut bar=section(ui,"develop-tools",cell(r.left()+6.,r.top(),r.width()-12.,h));
        self.tools(&mut bar,display,!model.masks.is_empty());
        let view=cell(r.left(),r.top()+h,r.width(),(r.height()-h-42.).max(14.));
        let mut drawn=None;
        if let Some((dst,reply))=display.interactive(ui,view,self.view!=View::Compare){
            drawn=Some(dst);
            if !ui.input(|i|i.key_down(egui::Key::Space)){
                if self.tool==Tool::Balance&&let Some(uv)=display.click&&let Some((_,[t,h]))=sample.and_then(|s|s.sample(uv)){
                    model.light.temperature=t;model.light.tint=h;
                }
                if self.tool==Tool::Mask&&self.tab==4{
                    self.board(ui,view,dst,reply,model,sample)
                }
            }
        }
        let mut bar=section(ui,"develop-status",cell(r.left()+6.,r.bottom()-42.,r.width()-12.,41.));
        bar.horizontal_centered(|ui|{
            if icon(ui,Icon::Minus,"缩小",false,28.).clicked(){display.zoom=(display.zoom/1.25).max(0.05)}
            let percent=drawn.map_or(0.,|a|100.*a.width()/d.editor.doc().width as f32);
            if ui.button(format!("{percent:.0}%")).on_hover_text("原始大小").clicked()&&percent>0.{
                let zoom=display.zoom;display.fit();display.zoom=(zoom*100./percent).clamp(0.05,32.);
            }
            if icon(ui,Icon::Plus,"放大",false,28.).clicked(){display.zoom=(display.zoom*1.25).min(32.)}
            if icon(ui,Icon::Maximize,"适合屏幕",false,28.).clicked(){display.fit()}
            if pending{ui.spinner();}
            if ui.available_width()>220.{
                let text=match self.tool{
                    Tool::Balance=>"点按原稿中应为中性灰的位置",
                    Tool::Mask=>"拖动编辑蒙版 · 空格平移",
                    Tool::Pan if self.view==View::Compare=>"拖动分割线 · 空格平移",
                    _=>"滚轮缩放 · 拖动平移",
                };
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{ui.weak(text);});
            }
        });
    }
}
impl Session{
    pub(super) fn development(d:&Desk)->Result<Self,String>{
        if d.editor.doc().edit_mask{return Err("请先选中原稿的图层缩略图".into())}
        let mut s=Self::new(d,Page::Browser)?;
        let layer=d.editor.doc().active_layer();
        if layer.group||effect::adjustment(layer){return Err("请先选择含有像素的图层".into())}
        s.visible=false;
        s.develop.sensor=sensor::Sensor::new(d.editor.doc(),&s.stack);
        if s.develop.sensor.is_some(){s.develop.tab=7;}
        s.output=if s.locked{Output::NewStack}else{Output::Stack};
        if let Some(index)=s.stack.steps.iter().rposition(|p|matches!(p.op,Op::Develop(_))){
            s.step=s.stack.steps[index].clone();s.step.enabled=true;s.edit=Some(index);
        }else{s.step.op=Op::Develop(Develop::default().into())}
        Ok(s)
    }
    pub(super) fn develop_ui(&mut self,ui:&mut Ui,r:Rect,d:&mut Desk,footer:&mut Ui,action:&mut Action){
        self.receive_raw(d);
        let Op::Develop(prior)=&self.step.op else{return};
        let mut model=(**prior).clone();
        let before=self.step.clone();
        let previous=self.develop.recipe();
        let mut image=r;let mut settings=r;
        let compact=browser::compact_layout(r.size());
        if compact&&r.height()>300.{
            settings.min.y=r.bottom()-(r.height()*0.46).min(503.);
            image.max.y=settings.top()-1.;
        }else{
            settings.min.x=r.right()-(r.width()*if compact{0.39}else{0.36}).min(405.);
            image.max.x=settings.left()-1.;
        }
        let c=Chrome::from_visuals(ui.visuals());
        ui.painter().rect_filled(settings,0.,c.mist);
        let mode=self.develop.overlay();let clip=self.develop.clip;
        let busy=self.develop.transfer.busy();
        let mut reset=false;let mut navigate=None;let mut commit=false;
        let mut transfer=None;
        ui.add_enabled_ui(!busy,|ui|{
            self.develop.canvas(ui,image,&mut model,&mut self.compare,self.cache.as_ref(),d,self.proof.is_some()||self.develop.print.busy()||self.develop.sensor_busy());
            let mut panel=section(ui,"develop-control",settings.shrink2(vec2(if compact{8.}else{14.},7.)));
            self.develop.controls(&mut panel,&mut model,self.cache.as_ref().and_then(|c|c.study()),&mut transfer);
        });
        let camera_changed=self.develop.recipe()!=previous;
        let ready=!busy&&!camera_changed&&!self.develop.sensor_pending()&&!self.develop.print.busy()&&self.proof.is_none()&&self.error.is_empty()&&!self.changed;
        let nested=self.nested;
        let mut options=|ui:&mut Ui|{
            ui.add_enabled_ui(!self.develop.undo.is_empty(),|ui|if icon(ui,Icon::Undo2,"撤销",false,30.).clicked(){navigate=Some(false)});
            ui.add_enabled_ui(!self.develop.redo.is_empty(),|ui|if icon(ui,Icon::Redo2,"重做",false,30.).clicked(){navigate=Some(true)});
            reset=icon(ui,Icon::RotateCcw,"重置显影设置",false,30.).clicked();
            if !nested{
                let raw=self.develop.sensor_output();
                let mut create=raw||self.output==Output::NewStack;
                if ui.add_enabled(!self.locked&&!raw,egui::Checkbox::new(&mut create,"新建图层")).changed(){
                    self.output=if create{Output::NewStack}else{Output::Stack};
                }
            }
            if self.step.mask.is_some(){ui.checkbox(&mut self.step.mask_enabled,"选区范围");}
            self.develop.export_strip(ui,ready,&mut transfer)
        };
        footer.horizontal_centered(|ui|{
            let w=(ui.available_width()-146.).max(30.);
            ui.allocate_ui(vec2(w,35.),|ui|{
                if busy{ui.horizontal_centered(|ui|{ui.spinner();ui.label("正在处理文件");});}
                else{ScrollArea::horizontal().id_salt("develop-footer").show(ui,|ui|ui.horizontal_centered(&mut options));}
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                commit=browser::primary(ui,if nested{"更新"}else{"应用"},ready);
                if ui.add_enabled(!busy,egui::Button::new("取消")).clicked(){*action=Action::Cancel}
            });
        });
        if busy{return}
        let (command,shift,z,y,pressed)=ui.input(|i|(i.modifiers.command,i.modifiers.shift,i.key_pressed(egui::Key::Z),i.key_pressed(egui::Key::Y),i.pointer.any_down()));
        if command&&(z||y)&&!ui.ctx().wants_keyboard_input(){navigate=Some(shift||y)}
        if let Some(redo)=navigate{
            if self.develop.navigate(&mut self.step,redo){self.invalidate()}
            return
        }
        if reset{
            model=Develop::default();self.develop.reset_selection();
            if let Some(s)=&mut self.develop.sensor{s.request(camera::Recipe::default());}
        }
        let sensor_edit=self.develop.recipe()!=previous;
        if sensor_edit&&let Some(s)=&mut self.develop.sensor{s.request(s.desired);}
        let edited=**prior!=model||before.mask_enabled!=self.step.mask_enabled;
        if edited||sensor_edit{
            self.step.op=Op::Develop(Arc::new(model));self.develop.remember(before,previous,pressed);self.invalidate();
        }else if clip!=self.develop.clip||mode!=self.develop.overlay(){self.invalidate()}
        if !pressed{self.develop.gesture=false;self.develop.drag=None}
        if let Some(request)=transfer{self.transfer_raw(d,request)}
        if commit&&!self.changed{
            if !self.nested{*action=Action::Apply}
            else{
                if let Some(slot)=self.edit{self.stack.steps[slot]=self.step.clone()}else{self.stack.steps.push(self.step.clone())}
                self.page=Page::Manage;self.edit=None;self.nested=false;self.draft=true;self.invalidate()
            }
        }
    }
}
