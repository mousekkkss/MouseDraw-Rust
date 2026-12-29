//! Isolated RGBA16 editor with an A16 target. Cancelling drops this history
//! without a single mutation of the project or its shared undo stack.
use super::*;
use crate::{Phase,Source,dock::chrome::{cell,section},widgets::icon};
use mousedraw_canvas::{Depth,Brush,Tool,Editor,InkPoint,StrokeSpec,Tiles,rgba8};
use lucide_icons::Icon;
pub(super) struct Painter{
    editor:Editor,
    hide:bool,
    overlay:bool,
    diameter:f32,
    opacity:f32,
    feather:u32,
    texture:Option<TextureHandle>,
    changed:bool,
    owner:Option<(Source,u64)>,
    last:f32,
    frame:Option<u64>,
    pending:Option<Ticket<Mask>>,
}
impl Painter{
    pub(super) fn new(doc:&Document,mask:Option<&Mask>,budget:usize)->Result<Self,String>{
        let initial=mask.cloned().or_else(||doc.selection.clone().map(Mask::Coverage))
            .unwrap_or_else(||Mask::Plane(Tiles::default(),65535));
        if matches!(initial,Mask::Coverage(_))&&initial.pages().saturating_mul(mousedraw_canvas::tiles::BYTES)>budget/2{
            return Err("滤镜蒙版超出工作内存预算".into())
        }
        let mut copy=Document::new(doc.width,doc.height,Depth::Sixteen)?;
        copy.active_mut().mask=Some(initial.tiles());
        copy.active_mut().mask_default=initial.base();copy.edit_mask=true;
        let mut editor=Editor::new(copy);editor.set_history_limit((budget/5).min(192<<20),32);
        Ok(Self{editor,hide:true,overlay:true,diameter:(doc.width.min(doc.height) as f32*0.1).clamp(4.,1200.),
            opacity:100.,feather:0,texture:None,changed:true,owner:None,last:1.,frame:None,pending:None})
    }
    pub(super) fn reset(&mut self){self.texture=None;self.changed=true;}
    fn mask(&self)->Mask{
        let l=self.editor.doc().active_layer();
        Mask::Plane(l.mask.clone().unwrap_or_default(),l.mask_default)
    }
    fn replace(&mut self,m:Mask)->Result<(),String>{
        self.editor.edit("更改滤镜蒙版",|d|{
            d.active_mut().mask=Some(m.tiles());
            d.active_mut().mask_default=m.base();Ok(())
        })?;
        self.changed=true;Ok(())
    }
    fn begin(&mut self,erase:bool)->bool{
        let spec=StrokeSpec{
            brush:Brush{size:self.diameter,spacing:0.12,opacity:self.opacity*0.01,flow:1.,hardness:1.,
                minimum_size:0.03,pressure_size:true,pressure_opacity:false,stabilization:0.,..Brush::default()},
            tool:Tool::Brush,color:if erase{[0,0,0,65535]}else{[65535;4]},seed:1,
        };
        self.editor.begin(spec)
    }
    fn draw(&mut self,d:&Desk,ui:&Ui,area:Rect){
        if self.pending.is_some()||self.frame==Some(d.frame_count){return}
        self.frame=Some(d.frame_count);
        let size=self.editor.doc().dimensions();
        let pos=|p:egui::Pos2,pressure:f32,time:u64|
            InkPoint::new((p.x-area.left())*size[0] as f32/area.width(),(p.y-area.top())*size[1] as f32/area.height(),pressure,time);
        let mut handled=false;
        for &p in &d.input.palette_packets{
            let id=(p.source,p.id);
            let at=pos2(p.x,p.y)/d.ppp.max(0.01);
            if p.phase==Phase::Down{
                if !area.contains(at)||p.buttons&6!=0||self.owner.is_some()||p.source==Source::Finger&&!d.finger_paint{continue}
                if !self.begin(self.hide||p.source==Source::Eraser){continue}
                self.owner=Some(id);self.last=0.03;
            }
            if self.owner!=Some(id){continue}
            self.changed=true;handled=true;
            if matches!(p.phase,Phase::Cancel|Phase::Leave){self.owner=None;self.editor.cancel();continue}
            if matches!(p.source,Source::Finger|Source::Mouse){self.last=1.}
            else if p.pressure.is_finite()&&p.pressure>0.{self.last=d.controls.pressure(p.pressure).clamp(0.03,1.)}
            let point=pos(at,self.last,p.time_us);
            if p.phase==Phase::Up{self.editor.end_at(point);self.owner=None;}
            else{self.editor.push(point);}
        }
        if !handled&&self.owner.is_none()&&d.input.palette_packets.is_empty(){
            let (at,down,start)=ui.input(|i|(i.pointer.interact_pos(),i.pointer.primary_down(),i.pointer.primary_pressed()));
            if let Some(p)=at&&start&&area.contains(p){self.begin(self.hide);}
            if self.editor.drawing(){
                if let Some(p)=at{
                    let sample=pos(p,1.,(d.now*1e6) as u64);
                    if down{self.editor.push(sample);}else{self.editor.end_at(sample);}
                }else if !down{self.editor.end();}
                self.changed=true;
            }
        }
    }
    fn paint(&mut self,ui:&Ui,r:Rect,d:&Desk){
        if !r.is_positive(){return}
        let doc=d.editor.doc();
        let ratio=(r.width()/doc.width as f32).min(r.height()/doc.height as f32);
        let area=Rect::from_center_size(r.center(),vec2(doc.width as f32,doc.height as f32)*ratio);
        self.draw(d,ui,area);
        if self.changed||self.texture.is_none(){
            let m=self.mask();
            if let Some(done)=self.pending.as_mut()&&done.is_finished(){return}
            let scale=(700./area.width().max(area.height())).min(1.);
            let [w,h]=[area.width(),area.height()].map(|n|(n*scale).round().max(1.) as usize);
            let mut image=Vec::<[u8;4]>::with_capacity(w*h);
            let mut alpha=Vec::with_capacity(w*h);
            let columns:Vec<_>=(0..w).map(|i|(((i as u64*2+1)*doc.width as u64)/(2*w as u64)) as u32).collect();
            for j in 0..h{
                let y=(((j as u64*2+1)*doc.height as u64)/(2*h as u64)) as u32;
                for &x in &columns{
                    image.push(rgba8(doc.active_layer().pixels.pixel(x,y)));
                    alpha.push(m.value(x,y) as f32);
                }
            }
            if self.feather>0&&!self.editor.drawing(){
                let radius=(self.feather as f32*w as f32/doc.width as f32).round() as usize;
                if radius>0{soft_preview(&mut alpha,w,h,radius.min(60))}
            }
            for (p,value) in image.iter_mut().zip(alpha){
                let a=(value/257.).round() as u8;
                if self.overlay{
                    let red=[55000,3200,11500,31000];
                    *p=rgba8(mousedraw_canvas::blend(mousedraw_canvas::rgba16(*p),red,u16::from(255-a)*257,Blend::Normal))
                }else{*p=[a,a,a,255]}
            }
            let img=egui::ColorImage::from_rgba_unmultiplied([w,h],bytemuck::cast_slice(&image));
            if let Some(t)=self.texture.as_mut(){t.set(img,egui::TextureOptions::LINEAR)}
            else{self.texture=Some(ui.ctx().load_texture("滤镜蒙版",img,egui::TextureOptions::LINEAR))}
            self.changed=false;
        }
        proof::checker(ui,area);
        if let Some(t)=&self.texture{ui.painter().image(t.id(),area,Rect::from_min_max(pos2(0.,0.),pos2(1.,1.)),C::WHITE);}
        if let Some(p)=ui.input(|i|i.pointer.hover_pos())&&area.contains(p){
            ui.painter().with_clip_rect(area).circle_stroke(p,0.5*self.diameter*ratio,Stroke::new(1.,C::from_gray(109)));
        }
    }
    fn options(&mut self,ui:&mut Ui,d:&Desk)->Result<(),String>{
        ui.spacing_mut().item_spacing=vec2(6.,8.);
        let mut invert=false;
        let mut next=None;
        ui.horizontal_wrapped(|ui|{
            ui.selectable_value(&mut self.hide,true,"隐藏");ui.selectable_value(&mut self.hide,false,"显示");
        });
        ui.spacing_mut().slider_width=(ui.available_width()-78.).max(24.);
        ui.label("直径");
        ui.add(egui::Slider::new(&mut self.diameter,1.0..=1200.).logarithmic(true).suffix(" px"));
        ui.label("笔触浓度");
        ui.add(egui::Slider::new(&mut self.opacity,1.0..=100.).suffix(" %"));
        ui.label("羽化");
        self.changed|=ui.add(egui::Slider::new(&mut self.feather,0..=60).suffix(" px")).changed();
        ui.horizontal_wrapped(|ui|{
            self.changed|=ui.selectable_value(&mut self.overlay,true,"叠加显示").changed();
            self.changed|=ui.selectable_value(&mut self.overlay,false,"黑白蒙版").changed();
        });
        ui.weak(if self.overlay{"红色表示不生效的区域。蒙版只作用于这一项滤镜。"}else{"白色显示效果，黑色隐藏效果。"});
        ui.horizontal_wrapped(|ui|{
            if icon(ui,Icon::Undo2,"撤销",false,31.).clicked(){self.changed|=self.editor.undo()}
            if icon(ui,Icon::Redo2,"重做",false,31.).clicked(){self.changed|=self.editor.redo()}
            invert=ui.button("反相").clicked();
        });
        if invert{
            let mut selection=self.mask().selection(self.editor.doc().dimensions())?;
            selection.invert();next=Some(Mask::Coverage(selection));
        }
        ui.horizontal_wrapped(|ui|{
            for (name,value) in [("全部显示",65535),("全部隐藏",0)]{
                if ui.button(name).clicked(){next=Some(Mask::Plane(Tiles::default(),value))}
            }
        });
        let s=d.editor.doc().selection.as_ref();
        if ui.add_enabled(s.is_some(),egui::Button::new("使用当前选区")).clicked(){next=s.cloned().map(Mask::Coverage)}
        if let Some(m)=next{
            if m.pages().saturating_mul(mousedraw_canvas::tiles::BYTES)>d.resources.limits.bytes()/2{return Err("滤镜蒙版超出内存预算".into())}
            self.replace(m)?
        }
        Ok(())
    }
}
fn soft_preview(a:&mut [f32],w:usize,h:usize,r:usize){
    let mut temp=vec![0.;a.len()];
    let pass=|src:&[f32],dst:&mut [f32],w:usize,h:usize|{
        for j in 0..h{
            let row=&src[j*w..j*w+w];
            let mut sum=0.;
            for i in 0..=2*r{sum+=row[i.saturating_sub(r).min(w-1)]}
            for i in 0..w{
                dst[i*h+j]=sum/(2*r+1) as f32;
                sum+=row[(i+r+1).min(w-1)]-row[i.saturating_sub(r)];
            }
        }
    };
    for _ in 0..3{pass(a,&mut temp,w,h);pass(&temp,a,h,w)}
}
impl Session{
    pub(super) fn mask_controls(&mut self,ui:&mut Ui,r:Rect,d:&Desk,bottom:&mut Ui,a:&mut Action){
        let (Some(index),Some(painter))=(self.edit,self.painter.as_mut())else{*a=Action::Cancel;return};
        let pad=r.shrink(12.);
        let (area,controls)=if pad.width()<570.&&pad.height()>250.{
            let end=pad.top()+pad.height()*0.56;
            (Rect::from_min_max(pad.min,pos2(pad.right(),end)),Rect::from_min_max(pos2(pad.left(),end+8.),pad.max))
        }else{
            let w=(pad.width()*0.39).min(282.);
            (cell(pad.left(),pad.top(),pad.width()-w-12.,pad.height()),cell(pad.right()-w,pad.top(),w,pad.height()))
        };
        painter.paint(ui,area,d);
        let mut done=None;
        if let Some(result)=painter.pending.as_mut().and_then(Ticket::try_take){
            painter.pending=None;
            match result{Ok(m)=>done=Some(Some(m)),Err(e)=>self.error=e}
        }
        let mut sub=section(ui,"mask-parameters",controls);
        ScrollArea::vertical().show(&mut sub,|ui|{
            ui.add_enabled_ui(painter.pending.is_none(),|ui|{
                if let Err(e)=painter.options(ui,d){self.error=e}
            });
        });
        bottom.horizontal_centered(|ui|{
            if self.stack.steps[index].mask.is_some()&&ui.button("删除蒙版").clicked(){done=Some(None)}
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                if browser::primary(ui,"应用蒙版",painter.pending.is_none()&&!painter.editor.drawing()){
                    let m=painter.mask();
                    let r=painter.feather;
                    let dimensions=d.editor.doc().dimensions();
                    if r==0{done=Some(Some(m))}else{
                        let bytes=fx::feather_bytes(&m,dimensions,r);
                        match d.resources.queue().and_then(|q|q.submit(Priority::Background,bytes,move|ctx|fx::feather(&m,dimensions,r,bytes,ctx))){
                            Ok(t)=>painter.pending=Some(t),Err(e)=>self.error=e,
                        }
                    }
                }
                if ui.button("取消").clicked(){*a=Action::Cancel}
                if painter.pending.is_some(){ui.spinner();}
            });
        });
        if let Some(m)=done{
            self.stack.steps[index].mask=m;self.stack.steps[index].mask_enabled=true;
            self.page=Page::Manage;self.painter=None;self.edit=None;self.draft=true;self.invalidate();
        }
    }
}
