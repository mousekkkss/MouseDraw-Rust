use super::*;
use std::time::Duration;
struct Prepared{
    area:Option<[u32;4]>,definition:Definition,pixels:Result<egui::ColorImage,String>,
}
pub(super) struct Define{
    pub stamp:Stamp,size:[u32;2],area:Option<[u32;4]>,selection:bool,group:bool,
    def:Definition,name:String,folder:String,repeat:bool,
    initialized:bool,preview:Option<TextureHandle>,ticket:Option<Ticket<Prepared>>,due:Option<f64>,
    pub warning:String,shift:Vec2,
}
impl Define{
    pub fn new(d:&Desk)->Self{
        let doc=d.editor.doc();let name=store::clean(&doc.active_layer().name,140);
        Self{stamp:Stamp::new(d),size:doc.dimensions(),area:None,selection:doc.selection.is_some(),group:doc.active_layer().group,
            def:Definition::new(doc.dimensions(),None),name:format!("{name} · 图案"),folder:HOME.into(),repeat:true,
            initialized:false,preview:None,ticket:None,due:Some(0.),warning:String::new(),shift:Vec2::ZERO}
    }
    pub fn stop(&mut self){if let Some(t)=self.ticket.take(){t.cancel()}self.due=None;}
    fn schedule(&mut self,now:f64){
        self.stop();self.due=Some(if now>0.{now+0.065}else{0.});self.warning.clear();
    }
    pub fn reset_graphics(&mut self){self.preview=None;self.schedule(0.);}
    pub fn busy(&self)->bool{self.ticket.is_some()||self.due.is_some()}
    #[cfg(test)]
    pub fn ready(&self)->Result<bool,String>{
        if !self.warning.is_empty(){return Err(self.warning.clone())}
        Ok(!self.busy()&&self.preview.is_some())
    }
    fn launch(&mut self,d:&Desk)->Result<(),String>{
        let doc=d.editor.doc().clone();let def=self.def;
        let first=!self.initialized;let previous=self.area;
        let budget=jobs::budget(d).min(72<<20);
        self.ticket=Some(d.resources.queue()?.submit(Priority::Interactive,budget,move|ctx|{
            let area=if first{capture::selected(&doc)}else{previous};
            let definition=if first{Definition::new(doc.dimensions(),area)}else{def};
            ctx.checkpoint()?;
            let pixels=capture::extract(&doc,definition,String::new(),512,budget,ctx).map(|p|capture::image(&p));
            ctx.checkpoint()?;
            Ok(Prepared{area,definition,pixels})
        })?);Ok(())
    }
    pub fn tick(&mut self,d:&Desk){
        if !self.stamp.valid(d){self.stop();self.warning="画布已变化，请重新定义图案".into();return}
        if let Some(result)=self.ticket.as_mut().and_then(Ticket::try_take){
            self.ticket=None;
            match result{
                Ok(frame)=>{
                    if !self.initialized{self.area=frame.area;self.def=frame.definition;self.initialized=true;}
                    match frame.pixels{
                        Ok(img)=>{
                            let options=if self.def.area[2].max(self.def.area[3])<48{egui::TextureOptions::NEAREST}else{egui::TextureOptions::LINEAR};
                            if let Some(t)=&mut self.preview{t.set(img,options)}
                            else{self.preview=Some(d.context.load_texture("图案取样",img,options));}
                            self.warning.clear()
                        }
                        Err(e)=>{self.preview=None;self.warning=e;}
                    }
                }
                Err(e)=>self.warning=e,
            }
            d.context.request_repaint();
        }
        if let Some(due)=self.due{
            if d.now>=due{self.due=None;if let Err(e)=self.launch(d){self.warning=e}}
            else{d.context.request_repaint_after(Duration::from_secs_f64((due-d.now).min(0.1)))}
        }
    }
    fn preview(&mut self,ui:&mut Ui,r:Rect,c:Chrome){
        let tabs=cell(r.left(),r.top(),r.width().min(288.),36.);
        self.repeat=crate::workbench::tabs(ui,tabs,&["单个图案","平铺预览"],usize::from(self.repeat))==1;
        let tray=Rect::from_min_max(r.left_top()+vec2(0.,42.),r.right_bottom()-vec2(0.,25.));
        if !tray.is_positive(){return}
        ui.painter().rect(tray,6.,c.field,Stroke::new(1.,c.edge),egui::StrokeKind::Inside);
        let repeat=if self.repeat{3}else{1};
        if let Some(texture)=&self.preview{
            let bounds=tray.shrink(10.);
            let ratio=self.def.area[2]as f32/self.def.area[3]as f32;
            let w=bounds.width().min(bounds.height()*ratio).max(1.);
            let size=vec2(w,w/ratio);
            let box_=Rect::from_center_size(tray.center(),size);
            dialog::checker(ui,box_,c);
            let piece=size/repeat as f32;
            for j in 0..repeat{for i in 0..repeat{
                let origin=box_.left_top()+vec2(i as f32*piece.x,j as f32*piece.y);
                let output=Rect::from_min_size(origin,piece);
                ui.painter().image(texture.id(),output,dialog::unit(),C::WHITE);
            }}
            let response=ui.interact(tray,ui.id().with("pattern-offset"),Sense::drag()).on_hover_text("拖动预览可检查接缝");
            if response.drag_started(){self.shift=vec2(self.def.offset[0]as f32,self.def.offset[1]as f32);}
            if response.dragged(){
                let [w,h]=self.def.size();
                let delta=response.drag_delta();
                self.shift+=vec2(delta.x*w as f32/piece.x.max(1.),delta.y*h as f32/piece.y.max(1.));
                self.def.offset=[self.shift.x.round()as i32%w as i32,self.shift.y.round()as i32%h as i32];
            }
        }else{
            ui.painter().text(tray.center(),Align2::CENTER_CENTER,if self.busy(){"正在生成预览…"}else{"请调整取样区域"},FontId::proportional(13.),c.sub);
        }
        ui.painter().text(r.left_bottom()-vec2(0.,3.),Align2::LEFT_BOTTOM,"调整位移检查接缝",FontId::proportional(12.),c.sub);
        ui.painter().text(r.right_bottom()-vec2(0.,3.),Align2::RIGHT_BOTTOM,format!("{repeat} × {repeat}"),FontId::proportional(12.),c.sub);
    }
    fn controls(&mut self,ui:&mut Ui,store:&Store){
        ui.label("图案名称");
        ui.add_sized([ui.available_width(),35.],dialog::input(&mut self.name,150));
        ui.label("存储分组");
        ui.horizontal(|ui|{
            let many=store.index.folders.len()>1;
            let w=(ui.available_width()-if many{50.}else{0.}).max(65.);
            ui.add_sized([w,35.],dialog::input(&mut self.folder,48));
            if !many{return}
            egui::ComboBox::from_id_salt("pattern-folders").width(34.).selected_text("").show_ui(ui,|ui|{
                for folder in &store.index.folders{
                    if ui.selectable_label(self.folder==*folder,folder).clicked(){self.folder=folder.clone();}
                }
            });
        });
        egui::ComboBox::from_id_salt("pattern-source").width(ui.available_width())
            .selected_text(if self.def.visible{"合并可见图层"}else{"仅当前图层"}).show_ui(ui,|ui|{
                ui.selectable_value(&mut self.def.visible,true,"合并可见图层");
                if !self.group{ui.selectable_value(&mut self.def.visible,false,"仅当前图层");}
            });
        ui.horizontal_wrapped(|ui|{
            if ui.button("整个画布").clicked(){self.def.bounds([0,0,self.size[0],self.size[1]],self.size);}
            if ui.add_enabled(self.area.is_some(),egui::Button::new("选区边界")).clicked()&&let Some(a)=self.area{
                self.def.bounds(a,self.size);
            }
        });
        let mut area=self.def.area;
        let [width,height]=self.size;
        for n in [0,2]{
            ui.columns(2,|columns|{
                for (i,ui)in columns.iter_mut().enumerate(){
                    let k=n+i;
                    ui.label(["左边界","上边界","图案宽度","图案高度"][k]);
                    let (lo,hi)=match k{0=>(0,width-1),1=>(0,height-1),2=>(1,width-area[0]),_=>(1,height-area[1])};
                    ui.add_sized([ui.available_width(),35.],egui::DragValue::new(&mut area[k]).speed(1.).range(lo..=hi));
                }
            });
        }
        if area!=self.def.area{self.def.bounds(area,self.size);}
        if self.selection{ui.checkbox(&mut self.def.selection,"按选区透明度裁切");}
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            ui.strong("循环位移");
            if ui.button("接缝居中").clicked(){self.def.offset=self.def.size().map(|n|n as i32/2);}
            if icon(ui,Icon::RotateCcw,"重置循环位移",false,27.).clicked(){self.def.offset=[0,0];self.def.edge=0;}
        });

        for (i,label)in ["水平位移","垂直位移"].into_iter().enumerate(){
            let span=self.def.area[i+2]as f32;
            let mut amount=self.def.offset[i]as f32;
            if crate::workbench::slider(ui,label,&mut amount,-span,span,"px").changed(){self.def.offset[i]=amount.round()as i32;}
        }
        let max=self.def.limit();
        let mut edge=self.def.edge as f32;
        if max!=0&&crate::workbench::slider(ui,"边缘融合",&mut edge,0.,max as f32,"px").changed(){self.def.edge=edge.round()as u32;}
        ui.weak("边缘融合会混合相对两边的颜色和透明度，保留原图层内容。");
    }
    pub fn body(&mut self,ui:&mut Ui,r:Rect,c:Chrome,store:&Store,d:&Desk){
        let before=self.def;
        let (preview,fields)=if r.width()<590.&&r.height()>335.{
            let split=r.top()+r.height()*0.48;
            (Rect::from_min_max(r.left_top(),pos2(r.right(),split)),Rect::from_min_max(pos2(r.left(),split+6.),r.right_bottom()))
        }else{
            let right=if r.width()>760.{(r.width()*0.36).clamp(296.,354.)}else{(r.width()*0.4).clamp(175.,326.).min(r.width()*0.62)};
            (Rect::from_min_max(r.left_top(),pos2(r.right()-right-14.,r.bottom())),
                Rect::from_min_max(pos2(r.right()-right,r.top()),r.right_bottom()))
        };
        self.preview(ui,preview,c);
        let mut pane=section(ui,"pattern-definition",fields);
        if !self.initialized{pane.disable();}
        dialog::spacing(&mut pane,d.android);
        egui::ScrollArea::vertical().id_salt("pattern-definition-scroll").auto_shrink([false,false]).show(&mut pane,|ui|self.controls(ui,store));
        if self.def!=before{self.schedule(d.now);}
    }
    pub fn footer(&self,ui:&mut Ui,d:&Desk,c:Chrome,read_only:bool)->Act{
        let mut result=Act::None;
        ui.horizontal_centered(|ui|{
            let [w,h]=self.def.size();
            if ui.available_width()>348.{ui.weak(format!("所选范围 {w} × {h} px"));}
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                let name=store::clean(&self.name,150);let folder=store::clean(&self.folder,48);
                let enabled=self.initialized&&!self.busy()&&self.warning.is_empty()&&!name.is_empty()&&!folder.is_empty()&&!read_only&&self.stamp.valid(d)&&store::valid([w,h]).is_ok();
                if dialog::primary(ui,"存储图案",enabled,c){result=Act::Task(Task::Capture(self.def,name,folder));}
                if ui.add_sized([52.,39.],egui::Button::new("取消")).clicked(){result=Act::Close}
            });
        });
        result
    }
}
