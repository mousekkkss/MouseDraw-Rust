use super::*;
use egui::{Mesh,Shape,TextureId,epaint::Vertex};

pub(super) fn paper(ui:&Ui,view:&View,texture:TextureId,paper:Option<mousedraw_canvas::Color>){
    let points=view.corners(Pos2::ZERO,view.size.to_pos2());
    let p=ui.painter_at(view.rect);
    let sheet=paper.map_or(C::from_gray(223),|color|{
        let [r,g,b,a]=mousedraw_canvas::rgba8(color);
        C::from_rgba_unmultiplied(r,g,b,a)
    });
    p.add(Shape::convex_polygon(points.to_vec(),sheet,Stroke::NONE));
    let mut mesh=Mesh::with_texture(texture);
    let uv=[Pos2::ZERO,pos2(1.,0.),pos2(1.,1.),pos2(0.,1.)];
    for (pos,uv) in points.into_iter().zip(uv){mesh.vertices.push(Vertex{pos,uv,color:C::WHITE});}
    mesh.indices.extend_from_slice(&[0,1,2,0,2,3]);
    p.add(Shape::mesh(mesh));
}
impl Panel{
    fn rollback_touch(&mut self,model:&mut Liquify){
        self.strip.pan=None;
        if self.capture.take().is_some(){self.dirty|=self.queue.abort_stroke(model);}
    }
    pub(super) fn process_input(&mut self,d:&Desk,ui:&Ui,view:&mut View,layout:&Layout,model:&mut Liquify)->Result<(),String>{
        if self.frame==Some(d.frame_count){return Ok(())}
        self.frame=Some(d.frame_count);
        let (alt,space,at,wheel,focused)=ui.input(|i|(i.modifiers.alt,i.key_down(egui::Key::Space),
            i.pointer.hover_pos(),i.smooth_scroll_delta.y,i.focused));
        if !focused{
            self.rollback_touch(model);
            return Ok(())
        }
        if wheel!=0.&&self.capture.is_none()&&let Some(p)=at.filter(|&p|!layout.blocked(p)){
            view.gesture(p,p,(wheel*0.004).exp(),0.);
            view.constrain_touch();
        }
        for &packet in &d.input.palette_packets{
            self.send(d,view,layout,model,packet,space,alt)?;
        }
        if d.input.ui.is_none()&&d.input.palette_packets.is_empty(){
            self.rollback_touch(model);
        }
        self.sustain(d,ui,model,alt)
    }
    pub(super) fn send(&mut self,d:&Desk,view:&mut View,layout:&Layout,model:&mut Liquify,
        packet:crate::Pointer,space:bool,alt:bool)->Result<(),String>{
        let at=pos2(packet.x,packet.y)/d.ppp.max(0.01);
        if let Some((source,id,last))=self.strip.pan{
            if (source,id)!=(packet.source,packet.id){return Ok(())}
            if matches!(packet.phase,Phase::Move|Phase::Up){
                view.gesture(last,at,1.,0.);
                view.constrain_touch();
                self.strip.pan=Some((source,id,at));
            }
            if matches!(packet.phase,Phase::Cancel|Phase::Leave|Phase::Up){self.strip.pan=None;}
            return Ok(())
        }
        if packet.phase==Phase::Down{
            if layout.blocked(at)||self.capture.is_some()||!view.rect.contains(at){
                return Ok(())
            }
            if space||self.tool==Tool::Hand||packet.source==Source::Finger&&self.pen{
                self.strip.pan=Some((packet.source,packet.id,at));
                return Ok(())
            }
            if self.tool==Tool::Zoom{
                view.gesture(at,at,if alt{0.625}else{1.6},0.);
                view.constrain_touch();
                return Ok(())
            }
            if !view.hit(at){return Ok(())}
        }
        // Mapping through the canvas inverse accounts for both rotation and
        // mirroring, even when the brush crosses the floating toolbar.
        let p=view.document(at);
        self.packet(d,p,packet,Rect::from_min_size(Pos2::ZERO,view.size),alt,model)
    }
    pub(super) fn cursor(&self,ui:&Ui,layout:&Layout,view:&View,model:&Liquify){
        let Some(grid)=model.grid() else{return};
        let Some(at)=ui.input(|i|i.pointer.hover_pos())else{return};
        if !view.hit(at)||layout.blocked(at)||self.strip.pan.is_some()||matches!(self.tool,Tool::Hand|Tool::Zoom){return}
        let pressure=self.capture.as_ref().map_or(1.,|c|c.pressure());
        let radius=(grid.radius([view.size.x as u32,view.size.y as u32],self.brush,pressure)as f32*view.zoom).max(1.);
        let painter=ui.painter_at(view.rect);
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
        for (width,tint) in [(2.7,C::from_black_alpha(156)),(1.2,C::WHITE)]{
            painter.circle_stroke(at,radius,Stroke::new(width,tint));
        }
    }
}
