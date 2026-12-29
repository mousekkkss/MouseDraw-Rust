use super::*;
fn locate(r:Rect,node:Node,ramp:&Ramp)->Pos2{
    let x=r.left()+r.width()*node.at(ramp)as f32;
    let delta=if node.mid{12.}else{15.};
    let y=if node.track==Track::Alpha{r.top()-delta}else{r.bottom()+delta};
    pos2(x,y)
}
fn list(r:Rect,ramp:&Ramp)->Vec<(Node,Pos2)>{
    let mut markers=Vec::with_capacity(12);
    for track in [Track::Alpha,Track::Color]{
        if !track.enabled(ramp){continue;}
        for i in 0..track.len(ramp){
            let mut node=track.node(i);
            markers.push((node,locate(r,node,ramp)));
            if let Some(next)=node.next(ramp)&&(next-node.at(ramp))*r.width()as f64>33.{
                node.mid=true;
                markers.push((node,locate(r,node,ramp)));
            }
        }
    }
    markers
}
fn draw(ui:&Ui,d:&Desk,r:Rect,ramp:&Ramp,node:Node,active:bool,remove:bool){
    let c=widgets::color(ui);
    let pos=locate(r,node,ramp);
    let painter=ui.painter();
    if node.mid{
        widgets::stroke_diamond(ui,pos,6.9,if active{c.accent}else{c.grip},if active{c.pink}else{c.sheet});
        return;
    }
    let rect=Rect::from_center_size(pos,Vec2::splat(15.));
    let edge=if node.track==Track::Color{r.bottom()}else{r.top()};
    let end=if node.track==Track::Color{rect.top()}else{rect.bottom()};
    painter.add(Shape::convex_polygon(vec![pos2(pos.x,edge+0.5),pos2(pos.x-6.,end),pos2(pos.x+6.,end)],c.sub,Stroke::NONE));
    if active{painter.rect_filled(rect.expand(2.7),4.,c.accent);}
    painter.rect(rect,2.,node.color(ramp,d),Stroke::new(1.4,C::WHITE),StrokeKind::Inside);
    if remove{glyph(ui,rect,Icon::X,13.,C::RED);}
}
impl Controls{
    pub(super)fn markers(&mut self,ui:&mut Ui,d:&Desk,ramp:&mut Ramp,cache:&mut strips::Cache,compact:bool){
        let h=if compact{78.}else{102.};
        let (block,res)=ui.allocate_exact_size(vec2(ui.available_width(),h),Sense::click_and_drag());
        let strip=block.shrink2(vec2(13.,29.));
        let pos=res.interact_pointer_pos().unwrap_or(block.center());
        let fraction=|x:f32|((x-strip.left())/strip.width().max(1.)).clamp(0.,1.)as f64;
        let mut remove=false;
        if res.drag_started()||res.clicked()||res.secondary_clicked(){
            let press=ui.input(|i|i.pointer.press_origin()).unwrap_or(pos);
            let hit=list(strip,ramp).into_iter().filter_map(|(n,p)|{
                let dist=p.distance_sq(press);
                (dist<=225.).then_some((n,dist))
            }).min_by(|a,b|a.1.total_cmp(&b.1)).map(|p|p.0);
            let copy=ui.input(|i|i.modifiers.alt);
            let mut node=hit;
            if !res.secondary_clicked(){
                if let Some(n)=node&&copy&&!n.mid{
                    match n.track.insert(ramp,n.at(ramp),Some(n.i),d){
                        Ok(duplicate)=>node=Some(duplicate),Err(e)=>self.warning=e,
                    }
                }else if node.is_none(){
                    let track=if press.y<strip.top()||press.y<=strip.bottom()&&ramp.style==Type::Noise{Track::Alpha}else{Track::Color};
                    if track.enabled(ramp){
                        match track.insert(ramp,fraction(press.x),None,d){
                            Ok(inserted)=>node=Some(inserted),Err(e)=>self.warning=e,
                        }
                    }
                }
            }
            if let Some(n)=node{
                self.focus(n);
                self.marker_drag=res.drag_started();
                remove=res.secondary_clicked();
                if n.mid&&crate::widgets::double(&res){self.graph=true;}
            }
        }
        let erase=self.marker_drag&&(pos.y<block.top()-20.||pos.y>block.bottom()+20.);
        if self.marker_drag&&(res.dragged()||res.drag_stopped()){
            let mut t=fraction(pos.x);
            if ui.input(|i|i.modifiers.shift){t=(t*20.).round()/20.;}
            self.current.move_to(ramp,t);
            remove|=res.drag_stopped()&&erase;
        }
        if res.drag_stopped()||!ui.input(|i|i.pointer.primary_down()){self.marker_drag=false;}
        if !self.graph&&ui.memory(|m|m.focused().is_none())&&ui.input(|i|i.key_pressed(egui::Key::Delete)){remove=true;}
        if remove{self.remove(ramp);}
        cache.paint(d,ui,strip,ramp);
        ui.painter().rect_stroke(strip,2.,Stroke::new(0.9,widgets::color(ui).grip),StrokeKind::Outside);
        for (n,_) in list(strip,ramp){
            if n!=self.current{draw(ui,d,strip,ramp,n,false,false);}
        }
        if self.current.track.enabled(ramp){draw(ui,d,strip,ramp,self.current,true,erase);}
        if res.hovered(){ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);}
    }
}
