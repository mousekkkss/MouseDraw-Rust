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
        Mode::Point if example=>vec![Dot::at(212./464.,58./334.)],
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
    fn size(&self,doc:&Document)->[u32;2]{if self.example{core::SAMPLE_SIZE}else{doc.dimensions()}}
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
        let screen=ui.ctx().screen_rect().size();
        let tight=screen.x<=880.;
        let bar_h=if tight{50.}else{54.};
        let bottom:f32=if screen.x<=620.{0.}else if screen.y<=690.{40.}else{54.};
        let frame=Rect::from_min_max(box_rect.min+vec2(1.,bar_h+1.),box_rect.max-vec2(1.,bottom.max(1.)));
        ui.painter().rect(box_rect,7.,c.sheet,Stroke::new(1.,c.edge),egui::StrokeKind::Inside);
        let tools=Rect::from_min_size(box_rect.min,vec2(box_rect.width(),bar_h)).shrink2(vec2(if tight{7.}else{9.},0.));
        let width=if tight{(box_rect.width()*0.64).round()}else{240.};
        let width=width.min((tools.width()-88.).max(82.));
        let tabs=Rect::from_center_size(tools.left_center()+vec2(width*0.5,0.),vec2(width,44.));
        let chosen=crate::workbench::tabs(ui,tabs,&["示例线稿","当前参照"],usize::from(!p.example));
        if (chosen==0)!=p.example{p.example=chosen==0;p.reset(o.mode);}
        let reset=Rect::from_center_size(tools.right_center()-vec2(19.5,0.),Vec2::splat(39.));
        let mask=reset.translate(vec2(-43.,0.));
        if c.icon(ui,mask,"仅查看填充遮罩",if p.mask{Icon::EyeOff}else{Icon::Eye},16.,p.mask).clicked(){
            p.mask=!p.mask;p.invalidate(d.now);
        }
        if c.icon(ui,reset,"重置试填手势",Icon::RotateCcw,16.,false).clicked(){p.reset(o.mode);}
        if !frame.is_positive(){return;}
        let size=p.size(d.editor.doc()).map(|n|n as f32);
        let scale=(frame.width()/size[0]).min(frame.height()/size[1]).max(0.0001);
        let scale=if p.example{scale.min(1.)}else{scale};
        let rect=Rect::from_center_size(frame.center(),vec2(size[0],size[1])*scale);
        let painter=ui.painter_at(frame);
        painter.rect_filled(frame,0.,if p.example{C::from_rgb(251,246,237)}else{c.mist});
        let response=ui.interact(rect,ui.make_persistent_id("bucket-hit"),Sense::click_and_drag());
        if !p.example&&!p.mask{
            painter.rect_filled(rect,1.,C::from_gray(248));
            let step=12.;
            for j in 0..(rect.height()/step).ceil() as usize{
                for i in (j%2..(rect.width()/step).ceil()as usize).step_by(2){
                    let tile=Rect::from_min_size(rect.min+vec2(i as f32*step,j as f32*step),Vec2::splat(step));
                    painter.rect_filled(tile.intersect(rect),0.,C::from_gray(229));
                }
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
        if p.busy(){
            let spin=Rect::from_center_size(frame.right_top()+vec2(-17.,17.),Vec2::splat(18.));
            ui.put(spin,egui::Spinner::new().size(17.).color(c.accent));
        }
        if bottom>0.||!p.error.is_empty(){
            let note=if bottom>0.{Rect::from_min_max(pos2(box_rect.left(),frame.bottom()),box_rect.max)}
                else{Rect::from_min_max(pos2(frame.left(),frame.bottom()-34.),frame.max)};
            let mut note_ui=crate::dock::chrome::section(ui,"bucket-note",note);
            if !p.error.is_empty(){note_ui.painter().rect_filled(note,4.,c.sheet);}
            let left=note.left()+if tight{10.}else{13.};
            let top=note.top()+if tight{7.}else{10.};
            let description=if !p.error.is_empty(){&p.error}else{match o.mode{
                Mode::Point if p.example=>"点按试填，可拖过多个相邻区域。右上方圆环留有 3 px 断口。",
                Mode::Point=>"点按试填，可拖过多个相邻区域。",
                Mode::Area=>"按照目标颜色和封闭条件自动匹配参照区域。",
                Mode::Enclose=>"围住需要填色的区域后松开。",
                Mode::Lasso=>"画出轮廓，松开时自动闭合并试填。",
                Mode::Missed=>"从细小封闭区域上方划过，检查笔径与闭隙范围。",
            }};
            let caption=note_ui.painter().text(pos2(left,top),egui::Align2::LEFT_TOP,
                o.mode.name(),egui::FontId::proportional(12.5),c.text);
            let label=Rect::from_min_max(pos2(caption.right()+10.,top),note.max-vec2(7.,1.));
            let color=if p.error.is_empty(){c.sub}else{c.accent};
            note_ui.put(label,egui::Label::new(RichText::new(description).size(12.).color(color)).wrap())
                .on_hover_text(description);
        }
    }
}
