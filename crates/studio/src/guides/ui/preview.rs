use super::*;

impl Dialog{
    fn preview_view(&self,rect:Rect)->View{
        let mut v=View::new(self.size);
        v.layout(rect);
        let mut limits=Rect::from_min_size(Pos2::ZERO,v.size);
        if self.fit_nodes&&self.code==230&&self.tab!=Tab::Symmetry&&let Some(i)=self.state.rulers.current(){
            for &pt in &self.state.rulers.items[i].points{limits.extend_with(pos(pt));}
        }
        let fit=((rect.width()-44.)/limits.width()).min((rect.height()-44.)/limits.height()).max(1e-7);
        v.zoom=(fit*self.zoom).clamp(1e-7,1024.);
        v.pan=self.pan+(v.size*0.5-limits.center().to_vec2())*v.zoom;
        v
    }
    fn touch(&mut self,v:&View,at:Pos2)->Handle{
        let loc=point(v.document(at));
        let tolerance=15.*pixel(v);
        if self.code==230&&self.tab==Tab::Symmetry{
            if (draw::center(v,&self.prefs)-loc).norm()<=tolerance*1.5{return Handle::Center;}
        }else if self.code==230&&let Some(i)=self.state.rulers.current(){
            let r=&self.state.rulers.items[i];
            if let Some((j,_))=r.points.iter().enumerate().map(|(j,&q)|(j,(q-loc).norm()))
                .filter(|(_,d)|*d<=tolerance).min_by(|a,b|a.1.total_cmp(&b.1)){
                self.node=j;
                return Handle::Point(j);
            }
        }else if matches!(self.code,225|226)&&!self.prefs.locked&&let Some(i)=self.state.guides.hit(loc,tolerance)
            &&(self.code==225||i==self.selected){
            self.selected=i;return Handle::Line(i);
        }
        Handle::Pan(self.pan)
    }
    fn adjust(&mut self,v:&View,at:Pos2,delta:Vec2,shift:bool){
        let loc=point(v.document(at));
        match self.handle{
            Some(Handle::Line(i))=>{
                let l=&mut self.state.guides.items[i];
                l.at=l.normal().dot(loc).clamp(-1e7,1e7);
            }
            Some(Handle::Point(j))=>{
                if let Some(i)=self.state.rulers.current(){
                    self.error=self.state.rulers.items[i].change(j,loc,shift).err();
                }
            }
            Some(Handle::Center)=>{
                self.prefs.symmetry_origin=Some([(loc.x as f32/v.size.x).clamp(0.,1.),(loc.y as f32/v.size.y).clamp(0.,1.)]);
                self.prefs.symmetry_axis=true;
            }
            Some(Handle::Pan(start))=>self.pan=start+delta,
            None=>{}
        }
    }
    pub(super) fn preview(&mut self,ui:&mut Ui,height:f32){
        let color=widgets::color(ui);
        ui.horizontal_wrapped(|ui|{
            if widgets::icon(ui,Icon::Minus,"缩小预览",false,27.).clicked(){self.zoom=(self.zoom/1.32).max(0.05);}
            if widgets::icon(ui,Icon::Plus,"放大预览",false,27.).clicked(){self.zoom=(self.zoom*1.32).min(48.);}
            if ui.button("适合").clicked(){self.zoom=1.;self.pan=Vec2::ZERO;}
            if self.code==230&&self.tab!=Tab::Symmetry{ui.checkbox(&mut self.fit_nodes,"包含控制点");}
        });
        let size=vec2(ui.available_width(),(height-42.).max(78.));
        let (rect,hit)=ui.allocate_exact_size(size,Sense::click_and_drag());
        let v=self.fixed_view.unwrap_or_else(||self.preview_view(rect));
        if hit.hovered(){
            let scale=ui.input(|i|i.zoom_delta());
            self.zoom=(self.zoom*scale).clamp(0.05,48.);
        }
        if hit.drag_started()||hit.clicked(){
            let pt=ui.input(|i|i.pointer.press_origin()).or(hit.interact_pointer_pos());
            if let Some(pt)=pt{
                self.handle=Some(self.touch(&v,pt));
                self.fixed_view=Some(v);
            }
        }
        if hit.dragged()&&let Some(pt)=hit.interact_pointer_pos(){
            let delta=ui.input(|i|i.pointer.press_origin()).map_or_else(||hit.drag_delta(),|a|pt-a);
            self.adjust(&v,pt,delta,ui.input(|i|i.modifiers.shift));
            if matches!(self.handle,Some(Handle::Pan(_))){self.fixed_view=None;}
        }
        if hit.drag_stopped()||hit.clicked()||!ui.input(|i|i.pointer.any_down()){
            self.handle=None;self.fixed_view=None;
        }
        let p=ui.painter_at(rect);
        p.rect_filled(rect,6.,color.field);
        let paper=Rect::from_two_pos(v.screen(Pos2::ZERO),v.screen(v.size.to_pos2()));
        p.rect_filled(paper,0.,C::from_black_alpha(27));
        p.rect_filled(paper.translate(vec2(0.,-1.)),0.,C::from_rgb(253,253,253));
        let world=Bounds::new(point(v.document(rect.min)),point(v.document(rect.max)));
        let guides=&self.state.guides;
        if self.grid||self.code==228{
            let part=rect.intersect(paper);
            if part.is_positive(){
                draw::grid(&p,&v,guides,Bounds::new(point(v.document(part.min)),point(v.document(part.max))),false);
            }
        }
        if self.selected_area&&let Some(sel)=self.selection{
            p.rect_stroke(Rect::from_two_pos(screen(&v,sel.min),screen(&v,sel.max)),0.,Stroke::new(1.2,color.accent),egui::StrokeKind::Inside);
        }
        if self.prefs.show||matches!(self.code,225..=227){
            draw::guides(&p,&v,world,guides,matches!(self.code,225|226).then_some(self.selected),false);
        }
        if self.code==230{
            let rs=&self.state.rulers;
            draw::rulers(&p,&v,world,rs,None);
            draw::symmetry(&p,&v,self.area,&self.prefs,self.symmetry);
            if self.tab==Tab::Symmetry{
                let center=screen(&v,draw::center(&v,&self.prefs));
                p.circle_filled(center,6.,color.accent);p.circle_stroke(center,7.,Stroke::new(1.,C::WHITE));
            }else if let Some(i)=rs.current(){
                let r=&rs.items[i];
                let mut label=None;
                for (j,&q) in r.points.iter().enumerate(){
                    let center=screen(&v,q);
                    let c=if r.locked||r.fixed.contains(&j){color.sub}else if j==self.node{color.accent}else{C::from_rgb(104,95,198)};
                    p.circle_filled(center,if j==self.node{6.}else{4.6},c);
                    p.circle_stroke(center,if j==self.node{6.5}else{5.},Stroke::new(1.,C::WHITE));
                    if j==self.node&&rect.contains(center){label=Some((center,r.kind.labels()[j]));}
                }
                if let Some((pt,name))=label{draw::badge(&p,pt,name,C::WHITE);}
            }
        }
        if self.code==228{
            let q=screen(&v,guides.origin);
            for u in [vec2(9.,0.),vec2(0.,9.)]{p.line_segment([q-u,q+u],Stroke::new(1.5,color.accent));}
        }
    }
}
