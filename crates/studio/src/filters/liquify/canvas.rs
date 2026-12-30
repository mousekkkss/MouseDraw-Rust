use super::*;
use egui::{Key,Pos2};
pub(super) struct Capture{
    id:(Source,u64),tool:Tool,brush:Brush,scope:Option<Mask>,
    last:Point,time:u64,tick:f64,
}
impl Capture{
    pub(super) fn pressure(&self)->f32{self.last.pressure}
    #[cfg(test)]
    pub(super) fn sample(&self)->Point{self.last}
}
impl Panel{
    pub(super) fn packet(&mut self,d:&Desk,at:Pos2,p:crate::Pointer,area:Rect,alt:bool,model:&mut Liquify)->Result<(),String>{
        let id=(p.source,p.id);
        if self.capture.as_ref().is_some_and(|c|c.id!=id){return Ok(())}
        let doc=d.editor.doc();
        let pos=[(at.x-area.left())/area.width()*doc.width as f32,(at.y-area.top())/area.height()*doc.height as f32];
        let pressure=if matches!(p.source,Source::Mouse|Source::Finger){1.}
            else if p.pressure>0.&&p.pressure.is_finite(){d.controls.pressure(p.pressure).clamp(0.01,1.)}
            else{self.capture.as_ref().map_or(0.03,|c|c.last.pressure)};
        let to=Point{xy:pos,pressure};
        let down=p.phase==Phase::Down;
        let up=p.phase==Phase::Up;
        if down{
            if self.capture.is_some()||p.buttons&6!=0||self.transfer.busy()||model.grid().is_none()
                ||(self.pen&&p.source==Source::Finger)||!area.contains(at){return Ok(())}
            let tool=if p.source==Source::Eraser{if self.tool.mask(){Tool::Thaw}else{Tool::Rebuild}}else{self.tool};
            self.capture=Some(Capture{id,tool,brush:self.brush,scope:self.restriction(),last:to,time:p.time_us,tick:d.now});
        }
        let Some(c)=&mut self.capture else{return Ok(())};
        if matches!(p.phase,Phase::Cancel|Phase::Leave){
            self.dirty|=self.queue.abort_stroke(model);self.capture=None;return Ok(())
        }
        if !matches!(p.phase,Phase::Down|Phase::Move|Phase::Up){return Ok(())}
        let seconds=if down{1./60.}else{(p.time_us.saturating_sub(c.time)as f32*1e-6).clamp(0.,0.1)};
        let motion=Motion{from:c.last,to,seconds,reverse:alt};
        c.last=to;c.time=p.time_us;c.tick=d.now;
        if let Err(e)=self.queue.motion(c.tool,c.brush,c.scope.clone(),motion,down,up){
            if !down{self.dirty|=self.queue.abort_stroke(model);}
            self.capture=None;return Err(e)
        }
        if up{self.capture=None;}
        Ok(())
    }
    pub(super) fn board(&mut self,d:&Desk,ui:&mut Ui,view:Rect,area:Rect,response:egui::Response,
        model:&mut Liquify,display:&mut proof::Display)->Result<(),String>{
        let pan=self.tool==Tool::Hand||ui.input(|i|i.key_down(Key::Space));
        let alt=ui.input(|i|i.modifiers.alt);
        if pan&&self.capture.is_none(){
            if response.hovered(){ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);}
            if crate::widgets::double(&response){display.fit();}
            return Ok(())
        }
        if self.tool==Tool::Zoom&&self.capture.is_none(){
            if response.hovered(){ui.ctx().set_cursor_icon(if alt{egui::CursorIcon::ZoomOut}else{egui::CursorIcon::ZoomIn});}
            if response.clicked()&&let Some(v)=response.interact_pointer_pos(){display.zoom_at(view,v,if alt{0.625}else{1.6});}
            return Ok(())
        }
        let visible=area.intersect(view);
        if let Some(g)=model.grid()&&let Some(at)=ui.input(|i|i.pointer.hover_pos())&&visible.contains(at){
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            let pressure=self.capture.as_ref().map_or(1.,|c|c.last.pressure);
            let extent=d.editor.doc().dimensions();
            let radius=g.radius(extent,self.brush,pressure)as f32*area.width()/extent[0]as f32;
            let pen=ui.painter().with_clip_rect(view);
            let t=if self.tool.mask(){C::from_rgb(self.guide.tint[0],self.guide.tint[1],self.guide.tint[2])}else{C::WHITE};
            for mx in 0..=u8::from(self.brush.mirror[0]){for my in 0..=u8::from(self.brush.mirror[1]){
                let p=pos2(if mx>0{2.*area.center().x-at.x}else{at.x},if my>0{2.*area.center().y-at.y}else{at.y});
                pen.circle_stroke(p,radius.max(1.),Stroke::new(2.6,C::from_black_alpha(166)));
                pen.circle_stroke(p,radius.max(1.),Stroke::new(1.,t));
                pen.circle_stroke(p,(radius*self.brush.density*0.96).max(0.5),Stroke::new(1.,C::from_white_alpha(117)));
            }}
        }
        if self.frame==Some(d.frame_count){return Ok(())}
        self.frame=Some(d.frame_count);
        for &packet in &d.input.palette_packets{
            let at=pos2(packet.x,packet.y)/d.ppp.max(0.01);
            if packet.phase==Phase::Down&&!visible.contains(at){continue}
            self.packet(d,at,packet,area,alt,model)?;
        }
        if d.input.palette_packets.is_empty()&&self.capture.as_ref().is_none_or(|c|c.id.1==u64::MAX){
            let (down,start,end,pos)=ui.input(|i|(i.pointer.primary_down(),i.pointer.primary_pressed(),i.pointer.primary_released(),i.pointer.interact_pos()));
            if let Some(at)=pos{
                let raw=|phase|crate::Pointer{id:u64::MAX,source:Source::Mouse,phase,x:at.x,y:at.y,pressure:1.,buttons:1,
                    time_us:(d.now*1e6)as u64,tilt_x:0.,tilt_y:0.,azimuth:0.};
                if start&&visible.contains(at){self.packet(d,at,raw(Phase::Down),area,alt,model)?;}
                if end||!down&&self.capture.is_some(){self.packet(d,at,raw(Phase::Up),area,alt,model)?;}
                else if !start&&down&&ui.input(|i|i.pointer.delta()!=egui::Vec2::ZERO){self.packet(d,at,raw(Phase::Move),area,alt,model)?;}
            }
        }
        self.sustain(d,ui,model,alt)
    }
    pub(super) fn sustain(&mut self,d:&Desk,ui:&Ui,model:&mut Liquify,alt:bool)->Result<(),String>{
        if let Some(c)=&mut self.capture&&c.tool.steady(){
            let elapsed=(d.now-c.tick).max(0.);
            if elapsed>=0.014&&self.queue.commands_len()<4{
                let motion=Motion{from:c.last,to:c.last,seconds:elapsed.min(0.085)as f32,reverse:alt};
                if let Err(e)=self.queue.motion(c.tool,c.brush,c.scope.clone(),motion,false,false){
                    self.capture=None;
                    self.dirty|=self.queue.abort_stroke(model);
                    return Err(e)
                }
                c.time=c.time.saturating_add((elapsed*1e6)as u64);c.tick=d.now;
            }
            ui.ctx().request_repaint_after(Duration::from_millis(16));
        }
        Ok(())
    }
}
