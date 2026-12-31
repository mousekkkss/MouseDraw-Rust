use super::*;
use egui::{ColorImage,TextureOptions,Sense};
#[derive(PartialEq,Eq)]
struct Key{
    example:bool,reference:Reference,refs:BTreeSet<u64>,exclusions:[bool;6],
}
struct Sheet{key:Key,doc:Document}
struct Frame{sheet:Sheet,image:ColorImage,notice:String}
struct Trial{
    owner:(Source,u64),path:Vec<Dot>,texture:Option<TextureHandle>,error:String,refresh:bool,
}

pub(super) struct State{
    example:bool,mask:bool,path:Vec<Dot>,previous:Option<Trial>,at:Option<f64>,
    next_live:f64,input_frame:Option<u64>,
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
        Mode::Missed if example=>vec![Dot::at(65./464.,65./334.)],
        _=>vec![Dot::at(0.5,0.5)],
    }
}
impl State{
    pub(super) fn new(mode:Mode)->Self{
        Self{example:true,mask:false,path:start(mode,true),previous:None,at:Some(0.),next_live:0.,input_frame:None,
            texture:None,sheet:None,ticket:None,error:String::new()}
    }
    pub(super) fn busy(&self)->bool{self.at.is_some()||self.ticket.is_some()}
    #[cfg(test)]
    pub(super) fn ready(&self)->Result<bool>{
        if self.busy(){return Ok(false);}
        if self.texture.is_some(){Ok(true)}else{Err(self.error.clone())}
    }
    pub(super) fn interrupt(&mut self)->bool{
        let Some(old)=self.previous.take()else{return false;};
        self.ticket=None;
        self.at=old.refresh.then_some(0.);
        self.path=old.path;
        self.texture=old.texture;
        self.error=old.error;
        self.next_live=0.;
        true
    }
    pub(super) fn invalidate(&mut self,at:f64){
        self.at=Some(at);
        self.ticket=None;
        self.error.clear();
        if at==0.{
            self.texture=None;self.sheet=None;
            if let Some(previous)=&mut self.previous{
                previous.texture=None;
                previous.refresh=true;
            }
        }
    }
    pub(super) fn reset(&mut self,mode:Mode){
        self.previous=None;self.path=start(mode,self.example);
        self.at=Some(0.);self.next_live=0.;self.ticket=None;self.error.clear();
        if self.sheet.as_ref().is_some_and(|s|s.key.example!=self.example){
            self.texture=None;self.sheet=None;
        }
    }
    fn size(&self,doc:&Document)->[u32;2]{if self.example{core::SAMPLE_SIZE}else{doc.dimensions()}}
    fn samples(&self,o:&Options)->&[Dot]{
        if o.tracks(){&self.path}else{&self.path[..self.path.len().min(1)]}
    }
    fn hints(&self,o:&Options)->&[Dot]{
        if self.mask||o.mode==Mode::Area{&[]}else{self.samples(o)}
    }
    fn trace(&mut self,d:&Desk,area:Rect,o:&Options,p:Pointer,eligible:bool)->bool{
        let owner=(p.source,p.id);
        let at=pos2(p.x,p.y)/d.ppp.max(0.01);
        if p.phase==Phase::Down{
            if !eligible||!area.contains(at)||p.buttons&6!=0||o.mode==Mode::Area{return false;}
            if let Some(current)=&self.previous{
                if current.owner.0!=Source::Finger||owner==current.owner{return false;}
                // A second finger retracts the trial. A real pen may take
                // over the same surface without keeping the accidental seed.
                self.interrupt();
                if !matches!(p.source,Source::Pen|Source::Eraser){return true;}
            }
            let refresh=self.busy()||self.texture.is_none();
            self.previous=Some(Trial{
                owner,path:std::mem::take(&mut self.path),texture:self.texture.take(),
                error:std::mem::take(&mut self.error),refresh,
            });
            self.ticket=None;
            self.at=None;
            self.next_live=d.now;
        }
        if self.previous.as_ref().is_none_or(|prev|prev.owner!=owner){return false;}
        if matches!(p.phase,Phase::Cancel|Phase::Leave){return self.interrupt();}
        if p.phase==Phase::Hover{return false;}
        let usable=at.is_finite();
        if usable&&(p.phase==Phase::Down||o.tracks()){
            let mut dot=Dot::at(((at.x-area.left())/area.width()).clamp(0.,0.99999),
                ((at.y-area.top())/area.height()).clamp(0.,0.99999));
            if o.mode==Mode::Missed&&o.pressure&&matches!(p.source,Source::Pen|Source::Eraser){
                dot.pressure=if p.pressure.is_finite()&&p.pressure>0.{
                    d.controls.pressure(p.pressure)
                }else{self.path.last().map_or_else(||d.controls.pressure(0.),|v|v.pressure)};
            }
            let changed=self.path.last().is_none_or(|last|{
                let dx=(last.x-dot.x)*area.width();
                let dy=(last.y-dot.y)*area.height();
                dx*dx+dy*dy>0.0625||(last.pressure-dot.pressure).abs()>0.001
            });
            if changed{
                if self.path.len()>=core::MAX_POINTS{
                    self.interrupt();
                    self.error="试填轨迹过长，请分段尝试。".into();
                    return true;
                }
                self.path.push(dot);
                if !o.polygon()||self.path.len()>=3{
                    let due=d.now.max(self.next_live);
                    self.at=Some(self.at.map_or(due,|existing|existing.min(due)));
                }
            }
        }
        if p.phase==Phase::Up{
            if self.path.is_empty()||o.polygon()&&self.path.len()<3{return self.interrupt();}
            if let Some(trial)=self.previous.take()&&self.texture.is_none(){
                self.texture=trial.texture;
            }
            if self.at.is_some(){self.at=Some(d.now);}
            self.next_live=0.;
        }
        true
    }
    fn input(&mut self,d:&Desk,ui:&Ui,area:Rect,o:&Options,response:&egui::Response,enabled:bool){
        let prior=self.input_frame.replace(d.frame_count);
        if prior.is_none()||prior==Some(d.frame_count){return;}
        let mut handled=false;
        for &sample in &d.input.palette_packets{
            let eligible=enabled&&(sample.phase!=Phase::Down||{
                let at=pos2(sample.x,sample.y)/d.ppp.max(0.01);
                ui.ctx().layer_id_at(at).is_none_or(|layer|layer==ui.layer_id())
            });
            handled|=self.trace(d,area,o,sample,eligible);
        }
        // Also support accessibility or UI integrations which only send
        // egui pointer events. Never replay a native packet by this path.
        let mouse=(Source::Mouse,u64::MAX);
        if d.input.palette_packets.is_empty()&&self.previous.as_ref().is_none_or(|old|old.owner==mouse){
            let (at,start,held,end)=ui.input(|i|(i.pointer.interact_pos(),i.pointer.primary_pressed(),
                i.pointer.primary_down(),i.pointer.primary_released()));
            if let Some(at)=at{
                let point=Pointer{source:mouse.0,id:mouse.1,phase:Phase::Move,
                    x:at.x*d.ppp,y:at.y*d.ppp,buttons:1,pressure:1.,time_us:0,
                    tilt_x:0.,tilt_y:0.,azimuth:0.};
                if start&&response.contains_pointer(){
                    handled|=self.trace(d,area,o,Pointer{phase:Phase::Down,..point},enabled);
                }
                if end{
                    handled|=self.trace(d,area,o,Pointer{phase:Phase::Up,..point},false);
                }else if held&&!start{
                    handled|=self.trace(d,area,o,point,false);
                }
            }
            if !held&&self.previous.is_some(){handled|=self.interrupt();}
        }
        if handled{
            if let Some(at)=self.at{
                d.context.request_repaint_after(Duration::from_secs_f64((at-d.now).max(0.)));
            }else{d.context.request_repaint();}
        }
    }
    fn update(&mut self,d:&Desk){
        if let Some(frame)=self.ticket.as_mut().and_then(Ticket::try_take){
            self.ticket=None;
            match frame{
                Ok(Frame{sheet,image,notice})=>{
                    if let Some(handle)=&mut self.texture{handle.set(image,TextureOptions::LINEAR);}
                    else{self.texture=Some(d.context.load_texture("bucket-preview",image,TextureOptions::LINEAR));}
                    self.sheet=Some(sheet);
                    self.error=notice;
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
        let path=p.samples(&o).iter().map(|point|Dot{x:point.x*width,y:point.y*height,pressure:point.pressure}).collect();
        let req=Request{size,points:path,options:o,color:pigment(d,&o),mask:false};
        let visible=if p.example||o.mode==Mode::Lasso{Options::default()}else{o};
        let refs=if !p.example&&visible.reference==Reference::Reference{self.refs.clone()}else{BTreeSet::new()};
        let key=Key{example:p.example,reference:visible.reference,refs,
            exclusions:[visible.vector,visible.skip_paper,visible.skip_draft,visible.skip_locked,visible.skip_text,visible.skip_active]};
        let cache=p.sheet.as_ref().filter(|s|s.key==key).map(|s|s.doc.clone());
        let original=(!key.example&&cache.is_none()).then(||d.editor.doc().clone());
        let rows=if original.is_some(){self.selected.clone()}else{Vec::new()};
        let only=p.mask;
        let bytes=(d.resources.limits.bytes()/4).min(if d.limit_previews(){24}else{64}*MIB);
        p.ticket=Some(d.resources.queue()?.submit(Priority::Interactive,bytes,move|ctx|{
            let mut w=edit::Work::new(ctx,bytes);
            let doc=if let Some(doc)=cache{doc}
                else if let Some(ref source)=original{core::thumbnail(source,&rows,&key.refs,&visible,640,&mut w)?}
                else{core::example(&mut w)?};
            let result=core::render(doc.clone(),req,only,&mut w)?;
            w.reserve(result.rgba.len())?;
            let image=ColorImage::from_rgba_unmultiplied(result.size.map(|s|s as usize),&result.rgba);
            ctx.checkpoint()?;
            Ok(Frame{sheet:Sheet{key,doc},image,notice:result.notice})
        })?);
        Ok(())
    }
    pub(super) fn tick(&mut self,d:&Desk){
        self.preview.update(d);
        // While drawing, replace only the pending request. Never cancel a
        // slow preview on every move or start multiple jobs for one drag.
        if self.preview.ticket.is_some(){return;}
        if let Some(at)=self.preview.at{
            if at<=d.now{
                self.preview.at=None;
                self.preview.next_live=d.now+1./30.;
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
        if let Some(texture)=p.texture.as_ref().or_else(||p.previous.as_ref()?.texture.as_ref()){
            painter.image(texture.id(),rect,Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)),C::WHITE);
        }
        if response.hovered()&&o.mode!=Mode::Area{ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);}
        p.input(d,ui,rect,o,&response,self.name.is_none()&&!self.remove);
        interaction::hints(&painter.with_clip_rect(rect),o,p.hints(o),scale,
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
                Mode::Point if !o.contiguous=>"点按一种颜色，试填所有符合容差的像素。",
                Mode::Point if !o.multi=>"点按一个相邻区域试填。",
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
            let mut message=crate::dock::chrome::section(&mut note_ui,"bucket-tip",label);
            message.add(egui::Label::new(RichText::new(description).size(12.).color(color)).wrap())
                .on_hover_text(description);
        }
    }
}

#[cfg(test)]
mod tests{
    use super::*;

    fn point(phase:Phase,x:f32,pressure:f32)->Pointer{
        Pointer{id:8,source:Source::Pen,phase,x,y:150.,pressure,
            tilt_x:0.,tilt_y:0.,azimuth:0.,buttons:1,time_us:9000}
    }
    fn scene()->(Desk,State,Options,Rect){
        let mut d=Desk::new(Default::default(),true,None);
        d.ppp=2.;d.now=2.;
        let opt=Options{mode:Mode::Missed,pressure:true,..Default::default()};
        let area=Rect::from_min_size(pos2(40.,25.),vec2(200.,100.));
        (d,State::new(opt.mode),opt,area)
    }
    #[test]
    fn fingers_cannot_leave_an_accidental_seed_when_a_pen_takes_over(){
        let (d,mut p,o,r)=scene();
        let saved=p.path.clone();
        let first=Pointer{id:11,source:Source::Finger,..point(Phase::Down,105.,1.)};
        let second=Pointer{id:12,x:250.,..first};
        assert!(p.trace(&d,r,&o,first,true));
        assert!(p.trace(&d,r,&o,second,true));
        assert!(p.previous.is_none());
        assert_eq!(p.path,saved);
        assert!(!p.trace(&d,r,&o,Pointer{phase:Phase::Up,..first},true));
        assert!(p.trace(&d,r,&o,first,true));
        assert!(p.trace(&d,r,&o,point(Phase::Down,215.,0.41),true));
        assert_eq!(p.path.len(),1);
        assert_eq!(p.path[0].pressure,d.controls.pressure(0.41));
        assert!(!p.trace(&d,r,&o,second,true));
        assert!(p.trace(&d,r,&o,point(Phase::Cancel,225.,0.),true));
        assert_eq!(p.path,saved);
    }
    #[test]
    fn clean_mask_view_and_inactive_multi_do_not_add_a_gesture_overlay(){
        let mut state=State::new(Mode::Point);
        let mut o=Options::default();
        state.path.push(Dot::at(0.7,0.5));
        assert_eq!(state.hints(&o).len(),2);
        state.mask=true;
        assert!(state.hints(&o).is_empty());
        assert_eq!(state.samples(&o).len(),2);
        state.mask=false;
        o.contiguous=false;
        assert_eq!(state.hints(&o),&state.path[..1]);
        o.contiguous=true;
        o.multi=false;
        assert_eq!(state.samples(&o),&state.path[..1]);
        o.mode=Mode::Area;
        assert!(state.hints(&o).is_empty());
        assert_eq!(state.samples(&o).len(),1);
    }
    #[test]
    fn same_frame_pressure_and_zero_pressure_lift_keep_the_last_real_width(){
        let (mut d,mut p,o,r)=scene();
        assert!(p.trace(&d,r,&o,point(Phase::Down,180.,0.2),true));
        assert_eq!(p.path[0].x,0.25);
        assert_eq!(p.path[0].y,0.5);
        assert_eq!(p.at,Some(2.));
        p.at=None;p.next_live=2.033;d.now=2.01;
        assert!(p.trace(&d,r,&o,point(Phase::Move,180.,0.77),true));
        assert!(p.trace(&d,r,&o,point(Phase::Move,220.,0.84),true));
        assert_eq!(p.at,Some(2.033));
        let other=Pointer{source:Source::Finger,..point(Phase::Cancel,230.,0.)};
        assert!(!p.trace(&d,r,&o,other,true));
        assert!(p.trace(&d,r,&o,point(Phase::Up,240.,0.),true));
        assert!(p.previous.is_none());
        assert_eq!(p.path.len(),4);
        assert_eq!(p.path[0].pressure,d.controls.pressure(0.2));
        assert_eq!(p.path[1].pressure,d.controls.pressure(0.77));
        assert_eq!(p.path[3].pressure,d.controls.pressure(0.84));
        assert_eq!(p.at,Some(d.now));
    }

    #[test]
    fn cancel_restores_the_pre_drag_picture_and_discards_late_updates(){
        let (d,mut p,o,r)=scene();
        let first=p.path.clone();
        p.at=None;
        let texture=d.context.load_texture("before-trial",
            ColorImage::from_rgba_unmultiplied([1,1],&[22,31,42,255]),TextureOptions::LINEAR);
        let id=texture.id();
        p.texture=Some(texture);
        p.error="先前的提示".into();
        let revision=d.editor.revision();
        assert!(p.trace(&d,r,&o,point(Phase::Down,180.,0.2),true));
        assert!(p.trace(&d,r,&o,point(Phase::Move,190.,0.64),true));
        assert_ne!(p.path,first);
        assert!(p.trace(&d,r,&o,point(Phase::Cancel,230.,0.),true));
        assert!(!p.trace(&d,r,&o,point(Phase::Up,245.,0.),true));
        assert_eq!(p.path,first);
        assert_eq!(p.texture.as_ref().unwrap().id(),id);
        assert_eq!(p.error,"先前的提示");
        assert!(!p.busy());
        assert_eq!(d.editor.revision(),revision);
    }
    #[test]
    fn modal_reads_coalesced_native_samples_before_the_ui_clears_them(){
        let mut d=Desk::new(Default::default(),false,None);
        d.size=[800,500];
        d.bucket.settings.options.mode=Mode::Missed;
        assert!(d.bucket_command());
        if !d.bucket.modal(){d.open_bucket_settings();}
        for i in 0..4{let _=d.run(Duration::from_millis(i*16));}
        let center=d.bucket.panel.as_ref().unwrap().bounds[2].center()*d.ppp;
        for (phase,dx,pressure) in [(Phase::Down,0.,0.2),(Phase::Move,14.,0.83),(Phase::Up,28.,0.)]{
            d.pointer(Pointer{y:center.y,..point(phase,center.x+dx,pressure)});
        }
        assert_eq!(d.input.palette_packets.len(),3);
        let _=d.run(Duration::from_millis(80));
        assert!(d.input.palette_packets.is_empty());
        let p=&d.bucket.panel.as_ref().unwrap().preview;
        assert_eq!(p.path.len(),3);
        assert_eq!(p.path[1].pressure,d.controls.pressure(0.83));
        assert_eq!(p.path[2].pressure,p.path[1].pressure);
        assert!(p.previous.is_none());
        assert!(d.bucket_cancel());
    }
    #[test]
    fn blocked_starts_incomplete_lassos_and_disabled_pressure_are_respected(){
        let (d,mut p,mut o,r)=scene();
        let before=p.path.clone();
        assert!(!p.trace(&d,r,&o,point(Phase::Down,180.,0.2),false));
        assert!(!p.trace(&d,r,&o,point(Phase::Down,20.,0.2),true));
        o.mode=Mode::Lasso;
        assert!(p.trace(&d,r,&o,point(Phase::Down,120.,0.2),true));
        assert!(p.trace(&d,r,&o,point(Phase::Up,180.,0.4),true));
        assert_eq!(p.path,before);
        o.mode=Mode::Missed;o.pressure=false;
        assert!(p.trace(&d,r,&o,point(Phase::Down,180.,0.2),true));
        assert!(p.trace(&d,r,&o,point(Phase::Up,180.,0.),true));
        assert_eq!(p.path.len(),1);
        assert_eq!(p.path[0].pressure,1.);
    }
}
