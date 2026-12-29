//! Image menu adjustments and live adjustment layers use the same model.
//! The dialog is detached from the main editor until the user confirms.
use super::*;
use crate::{Event,Request,dock::chrome::{section,cell},widgets::{icon,stroke_diamond}};
use lucide_icons::Icon;
use mousedraw_canvas::{Color,EDGE,SIDE,Layer,Depth,Tiles};
use mousedraw_tone as tone;
use tone::{Adjustment,Knot,Samples,Histogram,Statistics,Sample,Stop};
use std::{sync::Arc,path::PathBuf};
mod file;
mod curves;
mod controls;
mod analysis;
use analysis::Study;
use file::Transfer;
#[derive(PartialEq,Eq,Copy,Clone)]
enum Picker{Pan,Black,Gray,White,Target,Include,Exclude}
#[derive(PartialEq,Eq,Copy,Clone)]
enum Clip{Off,Shadows,Highlights}
struct History{
    undo:Vec<Adjustment>,redo:Vec<Adjustment>,holding:bool,
}
impl History{
    fn record(&mut self,a:Adjustment){
        if !self.holding{
            if self.undo.len()>=32{self.undo.remove(0);}
            self.undo.push(a);self.redo.clear();
        }
    }
    fn undo(&mut self,a:&mut Adjustment,redo:bool)->bool{
        let (from,to)=if redo{(&mut self.redo,&mut self.undo)}else{(&mut self.undo,&mut self.redo)};
        if let Some(m)=from.pop(){to.push(std::mem::replace(a,m));self.holding=false;true}else{false}
    }
}
pub(super) struct Panel{
    pub origin:Origin,
    model:Adjustment,history:History,
    direct:bool,edit:bool,
    include:bool,clip:bool,opacity:u16,
    channel:usize,point:usize,current_stop:usize,band:usize,
    draw:bool,grid:bool,histogram:bool,
    brush_position:Option<[u16;2]>,grab:bool,
    pick:Picker,sample_radius:u32,clip_view:Clip,
    pub error:String,
    display:proof::Display,
    dirty:bool,
    preview:Option<Ticket<(fx::Preview,fx::Proof)>>,
    cache:Option<fx::Preview>,
    analysis:Option<Ticket<Study>>,
    study:Option<Study>,
    full_histogram:bool,
    source:Option<u64>,
    pub transfer:Transfer,
}
pub(super) enum Done{Open,Close,Apply}
impl Panel{
    pub fn new(d:&Desk,code:u16,edit:bool)->Result<Box<Self>,String>{
        let doc=d.editor.doc();let l=doc.active_layer();
        if edit&&(!doc.editable(l.id)||l.lock_pixels){return Err("请先解锁调整图层".into())}
        let model=if edit{effect::compiled(l).ok_or("此调整图层暂时不能编辑")?.settings.as_ref().clone()}
            else{Adjustment::new(if code==112{79}else{code},d.color,d.background)?};
        let direct=code!=112&&!edit&&(doc.edit_mask||!l.group&&!effect::protected(l))&&doc.editable(l.id)&&(!l.lock_pixels||doc.edit_mask);
        let mut p=Self{origin:Origin::capture(d),model,direct,edit,include:doc.selection.is_some()&&!edit,
            clip:edit&&l.clip,opacity:if edit{l.opacity}else{65535},
            channel:0,point:0,current_stop:0,band:0,draw:false,grid:false,histogram:true,brush_position:None,grab:false,
            pick:Picker::Pan,sample_radius:0,clip_view:Clip::Off,
            history:History{undo:vec![],redo:vec![],holding:false},
            display:Default::default(),error:String::new(),dirty:true,preview:None,cache:None,
            analysis:None,study:None,full_histogram:false,source:None,transfer:Transfer::default()};
        p.reset_controls();Ok(Box::new(p))
    }
    pub(super) fn new_layer(d:&Desk,code:u16)->Result<Box<Self>,String>{
        let mut panel=Self::new(d,code,false)?;
        panel.direct=false;
        Ok(panel)
    }
    fn reset_controls(&mut self){
        self.channel=if self.model.command==81{1}else{0};
        self.point=0;self.band=0;self.current_stop=0;self.draw=false;self.clip_view=Clip::Off;
        self.pick=if self.model.command==95{Picker::Include}else{Picker::Pan};
        self.display.pan=true;self.display.before=false;
        self.study=None;self.analysis=None;
        self.dirty=true
    }
    pub fn busy(&self)->bool{self.preview.is_some()||self.analysis.is_some()||self.transfer.busy()}
    pub fn reset_graphics(&mut self){self.display=Default::default();self.display.pan=true;self.dirty=true;}
    fn restart(&mut self,source:bool){
        self.error.clear();self.dirty=true;
        if let Some(t)=self.preview.take(){t.cancel()}
        if source{self.study=None;self.analysis=None;self.cache=None}
    }
    fn scene(&self,d:&Desk)->Document{
        let mut doc=d.editor.doc().clone();
        if !self.direct{
            doc.edit_mask=false;
            let a=doc.active_index().unwrap();
            let owner=doc.active;
            let cut=if self.edit{a}else{a+1};
            let parents:BTreeSet<u64>=doc.ancestors(owner).map(|l|l.id).collect();
            for (i,l) in doc.layers.iter_mut().enumerate(){
                if i>=cut&&!parents.contains(&l.id){l.visible=false}
            }
        }
        if !self.include{doc.selection=None}
        doc
    }
    pub fn job(&self,doc:&Document)->Result<Job,String>{
        let visible=!self.direct;
        let mode=if visible{Output::New}else{Output::Replace};
        let mut j=Job::single(doc,Op::Tone(Arc::new(self.model.clone())),mode,visible)?;
        let s=&mut j.steps[0];
        s.opacity=self.opacity;
        if self.edit{
            let l=doc.active_layer();
            s.blend=l.blend;
            s.mask=l.mask.as_ref().filter(|_|l.mask_enabled).map(|m|Mask::Plane(m.clone(),l.mask_default));
        }else if !self.include{s.mask=None}
        Ok(j)
    }
    fn submit(&mut self,d:&Desk)->Result<(),String>{
        let doc=self.scene(d);let j=self.job(&doc)?;
        let limit=if d.android{540}else{780};let bytes=j.working_bytes(&doc,Quality::Preview(limit))?;
        let cache=self.cache.clone().filter(|c|c.accepts(&j));
        let clip=self.clip_view;
        self.preview=Some(d.resources.queue()?.submit(Priority::Background,bytes,move|ctx|{
            let mut c=match cache{Some(c)=>c,None=>fx::Preview::build(&doc,&j,limit,bytes,ctx)?};
            let mut p=c.render(&j,0,ctx)?;
            if clip!=Clip::Off{
                for pixel in &mut p.after{
                    let show=if clip==Clip::Shadows{pixel[..3].contains(&0)}else{pixel[..3].contains(&255)};
                    if !show{pixel[..3].fill(if clip==Clip::Shadows{255}else{0})}
                }
            }
            Ok((c,p))
        })?);Ok(())
    }
    fn refresh(&mut self,d:&mut Desk,ctx:&Context){
        self.receive_cube(d);
        if let Some(result)=self.preview.as_mut().and_then(Ticket::try_take){
            self.preview=None;
            match result{
                Ok((cache,image))=>{self.cache=Some(cache);self.display.show_proof(ctx,image)}
                Err(e)=>self.error=e,
            }
        }
        self.statistics(d);
        if self.dirty{
            self.dirty=false;
            if let Err(e)=self.submit(d){self.error=e}
        }
    }
    pub fn show(&mut self,d:&mut Desk,ctx:&Context)->Done{
        self.refresh(d,ctx);
        let c=Chrome::from_visuals(&ctx.style().visuals);
        let mut done=Done::Open;
        let mut changed=false;
        let mut navigation=false;
        let before=self.model.clone();
        let settings=(self.direct,self.include,self.opacity,self.clip_view,self.source,self.full_histogram);
        let want_undo=ctx.input(|i|i.modifiers.command&&i.key_pressed(egui::Key::Z));
        let redo=ctx.input(|i|i.modifiers.command&&i.key_pressed(egui::Key::Y)||i.modifiers.shift&&want_undo);
        if !ctx.wants_keyboard_input()&&(want_undo||redo){navigation=self.history.undo(&mut self.model,redo)}
        egui::Modal::new("adjustment-edit".into()).frame(Frame::new().fill(c.sheet).corner_radius(7.))
        .show(ctx,|ui|{
            let size=(ctx.screen_rect().size()-vec2(10.,10.)).min(vec2(1180.,882.)).max(vec2(230.,180.));
            let r=ui.allocate_exact_size(size,Sense::hover()).0;
            let compact=browser::compact_layout(size);
            let header=cell(r.left(),r.top(),size.x,if compact{40.}else{51.});
            ui.painter().hline(header.left()..=header.left()+header.width()*0.24,r.top()+1.5,Stroke::new(3.,C::from_rgb(163,31,47)));
            ui.painter().hline(header.x_range(),header.bottom(),Stroke::new(1.,c.edge));
            let text=if self.edit{"编辑调整图层"}else if self.direct{self.model.name()}else{"新建调整图层"};
            stroke_diamond(ui,pos2(r.left()+22.,header.center().y),8.,c.accent,c.pink);
            crate::dock::chrome::label(ui,cell(r.left()+42.,header.top(),164.,header.height()),text,16.,c.text);
            if !compact{crate::dock::chrome::label(ui,cell(r.left()+193.,header.top()+2.,140.,header.height()),"ADJUSTMENT",10.,c.sub)}
            if c.icon(ui,cell(r.right()-45.,header.center().y-17.,34.,34.),"close-adjust",Icon::X,17.,false).clicked(){done=Done::Close}
            let bottom=cell(r.left(),r.bottom()-51.,size.x,51.);
            let bounds=Rect::from_min_max(pos2(r.left()+9.,header.bottom()+7.),pos2(r.right()-9.,bottom.top()-6.));
            let mut left=bounds;let mut right=bounds;
            if compact&&bounds.height()>300.{
                left.max.y=bounds.top()+bounds.height()*0.54;right.min.y=left.bottom()+8.;
            }else{
                left.max.x=bounds.right()-(bounds.width()*0.45).min(457.);right.min.x=left.right()+11.;
            }
            let mut tools=section(ui,"tone-view",cell(left.left(),left.top(),left.width(),33.));
            tools.horizontal_centered(|ui|{
                if left.width()>365.{ui.strong(if self.direct{"当前图层预览"}else{"下方图层合成预览"});}
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if icon(ui,Icon::Eye,"调整前",self.display.before,30.).clicked(){self.display.before=!self.display.before}
                    if icon(ui,Icon::Maximize,"适应预览",false,30.).clicked(){self.display.fit()}
                    if icon(ui,Icon::Plus,"放大",false,30.).clicked(){self.display.zoom=(self.display.zoom*1.25).min(32.)}
                    ui.label(format!("{:.0} %",self.display.zoom*100.));
                    if ui.button("−").clicked(){self.display.zoom=(self.display.zoom/1.25).max(0.05)}
                    if self.preview.is_some(){ui.spinner();}
                });
            });
            let palette=cell(left.left(),left.bottom()-34.,left.width(),34.);
            let area=Rect::from_min_max(pos2(left.left(),left.top()+34.),pos2(left.right(),palette.top()-5.));
            if area.is_positive(){
                self.display.pan=self.pick==Picker::Pan;
                self.display.paint(ui,area);
                if let Some(at)=self.display.click.take(){self.pick_at(d,at)}
            }
            let mut picker=section(ui,"adjustment-pick",palette);
            self.pickers(&mut picker);
            let mut controls=section(ui,"adjustment-params",right);
            controls.spacing_mut().item_spacing=vec2(6.,6.);
            ScrollArea::vertical().id_salt("tone-options").show(&mut controls,|ui|{
                ui.set_width(ui.available_width().max(120.));
                ui.horizontal_wrapped(|ui|{
                    let command=self.model.command;
                    let mut key=command;
                    ui.add_enabled_ui(!self.edit,|ui|{
                        egui::ComboBox::from_id_salt("change-tone-type").selected_text(self.model.name()).width((ui.available_width()-140.).max(90.))
                        .show_ui(ui,|ui|{
                            for def in tone::DEFINITIONS{ui.selectable_value(&mut key,def.command,def.name);}
                        });
                    });
                    if key!=command{
                        self.model=Adjustment::new(key,d.color,d.background).unwrap();
                        self.reset_controls();
                    }
                    if icon(ui,Icon::Undo2,"撤销调整",false,29.).clicked(){navigation=self.history.undo(&mut self.model,false)}
                    if icon(ui,Icon::Redo2,"重做调整",false,29.).clicked(){navigation=self.history.undo(&mut self.model,true)}
                    if icon(ui,Icon::RotateCcw,"还原参数",false,29.).clicked(){
                        self.model=Adjustment::new(self.model.command,d.color,d.background).unwrap();
                        self.reset_controls();
                    }
                });
                ui.separator();
                self.controls(ui,d);
                ui.separator();
                let mut opacity=self.opacity as f64/655.35;
                if ui.add(egui::Slider::new(&mut opacity,0.0..=100.).text("不透明度").suffix("%")).changed(){
                    self.opacity=tone::word(opacity*655.35)
                }
                if !self.error.is_empty(){ui.colored_label(c.accent,&self.error);}
            });
            ui.painter().hline(bottom.x_range(),bottom.top(),Stroke::new(1.,c.edge));
            let mut foot=section(ui,"adjustment-footer",bottom.shrink2(vec2(8.,6.)));
            foot.horizontal_centered(|ui|{
                if !self.edit{
                    let l=d.editor.doc().active_layer();
                    if !d.editor.doc().edit_mask&&!effect::protected(l)&&!l.group&&!l.lock_pixels&&d.editor.doc().editable(l.id){
                        let mut create=!self.direct;
                        if ui.checkbox(&mut create,if compact{"新图层"}else{"新建调整图层"}).changed(){self.direct=!create}
                    }
                    if d.editor.doc().selection.is_some(){ui.checkbox(&mut self.include,"选区");}
                }
                if !self.direct{ui.checkbox(&mut self.clip,if compact{"剪贴"}else{"剪贴到下方"});}
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    let title=if self.direct||compact{"应用"}else if self.edit{"更新调整图层"}else{"创建调整图层"};
                    if browser::primary(ui,title,self.preview.is_none()&&self.error.is_empty()&&!self.transfer.busy()&&!self.dirty){
                        done=Done::Apply
                    }
                    if ui.button("取消").clicked(){done=Done::Close}
                });
            });
        });
        if navigation{self.reset_controls();changed=true}
        else if before!=self.model{
            self.history.record(before);self.history.holding=ctx.input(|i|i.pointer.primary_down());changed=true
        }
        if !ctx.input(|i|i.pointer.primary_down()){self.history.holding=false}
        let (direct,selection,opacity,view,source,full)=settings;
        let rebuild=direct!=self.direct||selection!=self.include||source!=self.source||full!=self.full_histogram;
        if changed||rebuild||opacity!=self.opacity||view!=self.clip_view{self.restart(rebuild)}
        done
    }
}
pub(super) struct ApplyLayer{
    origin:Origin,task:Ticket<Layer>,edit:bool,include:bool,
}
impl Filters{
    pub(super) fn apply_tone(&mut self,d:&Desk)->Result<(),String>{
        let p=self.adjust.as_ref().ok_or("调整窗口已关闭")?;
        let doc=d.editor.doc();
        if p.direct{return self.run(d,p.job(doc)?,None)}
        let edit=p.edit;
        if !edit&&doc.layers.len()>=mousedraw_canvas::MAX_LAYERS{return Err("图层数量已达到上限".into())}
        let mut layer=if edit{doc.active_layer().clone()}else{
            let mut l=Layer::empty(doc.next_id(),p.model.name());l.parent=doc.active_layer().parent;l
        };
        let mask=if p.include&&!edit{doc.selection.clone().map(Mask::Coverage)}else{None};
        let bytes=mask.as_ref().map_or(0,Mask::pages).saturating_mul(mousedraw_canvas::tiles::BYTES).saturating_add(4<<20);
        let model=p.model.clone();
        layer.opacity=p.opacity;layer.clip=p.clip;
        let task=d.resources.queue()?.submit(Priority::Background,bytes,move|ctx|{
            ctx.checkpoint()?;
            effect::set_adjustment(&mut layer,&model)?;
            if !edit{
                layer.mask_default=mask.as_ref().map_or(65535,Mask::base);
                layer.mask=Some(mask.as_ref().map_or_else(Tiles::default,Mask::tiles));
                layer.mask_enabled=true;
            }
            ctx.checkpoint()?;Ok(layer)
        })?;
        self.layer_job=Some(ApplyLayer{origin:Origin::capture(d),task,edit,include:p.include});Ok(())
    }
    pub(super) fn poll_tone(&mut self,d:&mut Desk){
        let Some(done)=self.layer_job.as_mut().and_then(|pending|pending.task.try_take())else{return};
        let pending=self.layer_job.take().unwrap();
        let result=done.and_then(|l|{
            if !pending.origin.matches(d){return Err("工程内容有变，未创建调整层".into())}
            d.editor.edit(if pending.edit{"编辑调整图层"}else{"新建调整图层"},|doc|{
                if pending.edit{
                    if doc.active!=l.id||!doc.editable(l.id){return Err("请重新选择调整层".into())}
                    *doc.active_mut()=l;
                }else{
                    let at=doc.active_index().ok_or("缺少目标图层")?+1;
                    doc.active=l.id;doc.layers.insert(at,l);doc.edit_mask=false;
                }
                Ok(())
            })?;
            d.action_adjustment(pending.edit,pending.include);
            d.after_history();self.adjust=None;Ok(())
        });
        if let Err(e)=result{self.error(d,e)}
    }
}
impl Desk{
    pub fn edit_adjustment(&mut self)->bool{
        if self.filters.modal()||self.gallery.open||!effect::adjustment(self.editor.doc().active_layer()){return false}
        self.finish_ink();
        match Panel::new(self,112,true){Ok(p)=>self.filters.adjust=Some(p),Err(e)=>self.message=e}
        true
    }
}
