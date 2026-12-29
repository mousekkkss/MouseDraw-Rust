use super::*;
use egui::{ColorImage,TextureOptions,Sense};
#[derive(PartialEq,Eq)]
struct Key{
    example:bool,reference:Reference,refs:BTreeSet<u64>,exclusions:[bool;6],
}
struct Sheet{key:Key,doc:Document}
struct Frame{sheet:Sheet,result:core::Preview}

pub(super) struct State{
    example:bool,mask:bool,path:Vec<Dot>,previous:Option<Vec<Dot>>,at:Option<f64>,
    texture:Option<TextureHandle>,sheet:Option<Sheet>,ticket:Option<Ticket<Frame>>,error:String,
}
fn start(mode:Mode,example:bool)->Vec<Dot>{
    match mode{
        Mode::Enclose=>(0..64).map(|i|{
            let (s,c)=(std::f32::consts::TAU*i as f32/64.).sin_cos();
            if example{Dot::at(0.45+0.33*c,0.41+0.39*s)}else{Dot::at(0.5+0.4*c,0.5+0.4*s)}
        }).collect(),
        Mode::Lasso=>vec![Dot::at(0.20,0.28),Dot::at(0.67,0.30),Dot::at(0.73,0.62),Dot::at(0.37,0.79)],
        Mode::Point if example=>vec![Dot::at(0.44,0.18)],
        Mode::Missed if example=>vec![Dot::at(0.44,0.37)],
        _=>vec![Dot::at(0.5,0.5)],
    }
}
impl State{
    pub(super) fn new(mode:Mode)->Self{
        Self{example:true,mask:false,path:start(mode,true),previous:None,at:Some(0.),
            texture:None,sheet:None,ticket:None,error:String::new()}
    }
    pub(super) fn busy(&self)->bool{self.at.is_some()||self.ticket.is_some()}
    #[cfg(test)]
    pub(super) fn ready(&self)->Result<bool>{
        if self.busy(){return Ok(false);}
        if self.texture.is_some(){Ok(true)}else{Err(self.error.clone())}
    }
    pub(super) fn interrupt(&mut self)->bool{
        if let Some(old)=self.previous.take(){self.path=old;return true;}
        false
    }
    pub(super) fn invalidate(&mut self,at:f64){
        self.at=Some(at);
        self.ticket=None;
        self.error.clear();
        if at==0.{self.texture=None;self.sheet=None;}
    }
    pub(super) fn reset(&mut self,mode:Mode){
        self.previous=None;self.path=start(mode,self.example);self.invalidate(0.);
    }
    fn size(&self,doc:&Document)->[u32;2]{if self.example{[480,346]}else{doc.dimensions()}}
    fn update(&mut self,d:&Desk){
        if let Some(frame)=self.ticket.as_mut().and_then(Ticket::try_take){
            self.ticket=None;
            match frame{
                Ok(Frame{sheet,result})=>{
                    let im=ColorImage::from_rgba_unmultiplied(result.size.map(|s|s as usize),&result.rgba);
                    if let Some(handle)=&mut self.texture{handle.set(im,TextureOptions::LINEAR);}
                    else{self.texture=Some(d.context.load_texture("bucket-preview",im,TextureOptions::LINEAR));}
                    self.sheet=Some(sheet);
                    self.error=result.notice;
                }
                Err(e)=>{self.texture=None;self.error=e;}
            }
            d.context.request_repaint();
        }
    }
}
impl Dialog{
    fn launch(&mut self,d:&Desk)->Result<()>{
        let p=&mut self.preview;
        let o=self.settings.options;
        let size=p.size(d.editor.doc());
        let [width,height]=size.map(|n|n as f32);
        let path=p.path.iter().map(|point|Dot{x:point.x*width,y:point.y*height,pressure:point.pressure}).collect();
        let req=Request{size,points:path,options:o,color:pigment(d,&o),mask:false};
        let visible=if o.mode==Mode::Lasso{Options::default()}else{o};
        let key=Key{example:p.example,reference:visible.reference,refs:self.refs.clone(),
            exclusions:[visible.vector,visible.skip_paper,visible.skip_draft,visible.skip_locked,visible.skip_text,visible.skip_active]};
        let cache=p.sheet.as_ref().filter(|s|s.key==key).map(|s|s.doc.clone());
        let original=(!key.example&&cache.is_none()).then(||d.editor.doc().clone());
        let rows=self.selected.clone();
        let only=p.mask;
        let bytes=(d.resources.limits.bytes()/4).min(if d.low_memory(){24}else{64}*MIB);
        p.ticket=Some(d.resources.queue()?.submit(Priority::Interactive,bytes,move|ctx|{
            let mut w=edit::Work::new(ctx,bytes);
            let doc=if let Some(doc)=cache{doc}
                else if let Some(ref source)=original{core::thumbnail(source,&rows,&key.refs,&visible,640,&mut w)?}
                else{core::example(&mut w)?};
            let result=core::render(doc.clone(),req,only,&mut w)?;
            ctx.checkpoint()?;
            Ok(Frame{sheet:Sheet{key,doc},result})
        })?);
        Ok(())
    }
    pub(super) fn tick(&mut self,d:&Desk){
        self.preview.update(d);
        if let Some(at)=self.preview.at{
            if at<=d.now{
                self.preview.at=None;
                if let Err(e)=self.launch(d){self.preview.error=e;}
            }else{d.context.request_repaint_after(Duration::from_secs_f64((at-d.now).min(0.09)));}
        }
    }
    pub(super) fn demo(&mut self,d:&Desk,ui:&mut Ui,box_rect:Rect){
        let p=&mut self.preview;
        let o=&self.settings.options;
        let c=widgets::color(ui);
        let mut bar=crate::dock::chrome::section(ui,"bucket-source",Rect::from_min_size(box_rect.min,vec2(box_rect.width(),36.)));
        bar.spacing_mut().item_spacing.x=3.;
        bar.horizontal_centered(|ui|{
            let prior=p.example;
            ui.selectable_value(&mut p.example,true,"示例");
            ui.selectable_value(&mut p.example,false,"当前参照");
            if p.example!=prior{p.reset(o.mode);}
            if ui.checkbox(&mut p.mask,"遮罩").changed(){p.invalidate(d.now);}
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                if widgets::icon(ui,Icon::RotateCcw,"重置试填手势",false,29.).clicked(){p.reset(o.mode);}
                if p.busy(){ui.spinner();}
            });
        });
        let frame=Rect::from_min_max(box_rect.min+vec2(0.,38.),box_rect.max-vec2(0.,30.));
        let size=p.size(d.editor.doc()).map(|n|n as f32);
        let scale=((frame.width()-10.)/size[0]).min((frame.height()-10.)/size[1]).max(0.0001);
        let rect=Rect::from_center_size(frame.center(),vec2(size[0],size[1])*scale);
        let painter=ui.painter_at(frame);
        painter.rect_filled(frame,5.,c.mist);
        let response=ui.interact(rect,ui.make_persistent_id("bucket-hit"),Sense::click_and_drag());
        painter.rect_filled(rect,1.,C::from_gray(248));
        let step=12.;
        for j in 0..(rect.height()/step).ceil() as usize{
            for i in (j%2..(rect.width()/step).ceil()as usize).step_by(2){
                let tile=Rect::from_min_size(rect.min+vec2(i as f32*step,j as f32*step),Vec2::splat(step));
                painter.rect_filled(tile.intersect(rect),0.,C::from_gray(229));
            }
        }
        if let Some(texture)=&p.texture{
            painter.image(texture.id(),rect,Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)),C::WHITE);
        }
        if response.hovered(){ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);}
        let (at,pressed,held,released)=ui.input(|i|(i.pointer.interact_pos(),i.pointer.primary_pressed(),i.pointer.primary_down(),i.pointer.primary_released()));
        if let Some(at)=at{
            let dot=Dot::at(((at.x-rect.left())/rect.width()).clamp(0.,0.99999),((at.y-rect.top())/rect.height()).clamp(0.,0.99999));
            if pressed&&response.contains_pointer(){
                p.previous=Some(std::mem::replace(&mut p.path,vec![dot]));
            }else if p.previous.is_some()&&o.tracks()&&(held||released)&&p.path.len()<8192&&
                p.path.last().is_none_or(|last|((last.x-dot.x)*rect.width()).hypot((last.y-dot.y)*rect.height())>0.5){
                p.path.push(dot);
            }
        }
        if !held&&p.previous.is_some(){
            if released&&(!o.polygon()||p.path.len()>=3){p.previous=None;p.invalidate(d.now);}
            else{p.interrupt();}
        }
        interaction::hints(&painter.with_clip_rect(rect),o,&p.path,scale,
            |pt|rect.min+vec2(pt.x*rect.width(),pt.y*rect.height()),pigment(d,o));
        let mut note=crate::dock::chrome::section(ui,"bucket-note",Rect::from_min_max(pos2(box_rect.left(),frame.bottom()+1.),box_rect.max));
        note.horizontal_centered(|ui|{
            let description=if !p.error.is_empty(){&p.error}else if o.mode==Mode::Area{"自动处理参照范围内的目标区域"}
                else if o.polygon(){"在图上拖出闭合轮廓试填"}else{"点击或拖动试填，不会修改工程"};
            let color=if p.error.is_empty(){c.sub}else{c.accent};
            ui.add(egui::Label::new(RichText::new(description).color(color)).truncate()).on_hover_text(description);
        });
    }
}
