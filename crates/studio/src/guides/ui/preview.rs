use super::*;

impl Dialog{
    fn preview_view(&self,rect:Rect)->View{
        let mut v=View::new(self.size);
        v.layout(rect);
        let mut limits=Rect::from_min_size(Pos2::ZERO,v.size);
        if self.fit_nodes&&!self.trial&&self.code==230&&self.tab!=Tab::Symmetry&&let Some(i)=self.state.rulers.current(){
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
        if self.trial&&self.area.contains(loc){
            self.constraint=self.state.rulers.begin(loc,pixel(v),&self.layer);
            if self.practice.len()==14{self.practice.remove(0);}
            self.practice.push(vec![self.constraint.as_ref().map_or(loc,Constraint::start)]);
            return Handle::Trial;
        }
        if self.code==230&&self.tab==Tab::Symmetry{
            if (draw::center(v,&self.prefs)-loc).norm()<=tolerance*1.5{return Handle::Center;}
        }else if self.code==230&&let Some(i)=self.state.rulers.current(){
            if self.place{
                self.place=false;
                self.error=self.state.rulers.items[i].change(self.node,loc,false).err();
                return Handle::Point(self.node);
            }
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
            Some(Handle::Trial)=>{
                if let Some(path)=self.practice.last_mut()&&path.len()<4096{
                    let p=if let Some(rail)=&mut self.constraint{
                        rail.update(loc,false,|p,_|{if path.len()<4095{path.push(p);}})
                    }else{loc};
                    if path.last().is_none_or(|q|(p-*q).norm()>pixel(v)*0.28){path.push(p);}
                }
            }
            None=>{}
        }
    }
    pub(super) fn preview(&mut self,ui:&mut Ui,height:f32,doc:&Document){
        let color=widgets::color(ui);
        let top=ui.cursor().top();
        ui.horizontal_wrapped(|ui|{
            if self.code==230&&self.tab!=Tab::Symmetry{
                for (wide,trial,title) in [(true,false,"全景"),(false,false,"画布"),(false,true,"试画")]{
                    if ui.selectable_label(self.fit_nodes==wide&&self.trial==trial,title).clicked(){
                        self.zoom=1.;self.pan=Vec2::ZERO;self.fit_nodes=wide;self.trial=trial;self.place=false;
                    }
                }
                if self.trial{
                    if ui.button("清空").clicked(){self.practice.clear();}
                }else if self.state.rulers.current().is_some()&&widgets::icon(ui,Icon::Crosshair,"点按设置当前控制点",self.place,28.).clicked(){
                    self.place=!self.place;
                }
            }else{self.trial=false;self.place=false;}
            if widgets::icon(ui,Icon::Minus,"缩小预览",false,27.).clicked(){self.zoom=(self.zoom/1.32).max(0.05);}
            if widgets::icon(ui,Icon::Plus,"放大预览",false,27.).clicked(){self.zoom=(self.zoom*1.32).min(48.);}
            if ui.button("适合").clicked(){self.zoom=1.;self.pan=Vec2::ZERO;}
        });
        let size=vec2(ui.available_width(),(height-(ui.cursor().top()-top)-4.).max(86.));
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
        if (hit.dragged()||hit.drag_stopped()&&matches!(self.handle,Some(Handle::Trial)))&&let Some(pt)=hit.interact_pointer_pos(){
            let delta=ui.input(|i|i.pointer.press_origin()).map_or_else(||hit.drag_delta(),|a|pt-a);
            self.adjust(&v,pt,delta,ui.input(|i|i.modifiers.shift));
            if matches!(self.handle,Some(Handle::Pan(_))){self.fixed_view=None;}
        }
        if hit.drag_stopped()||hit.clicked()||!ui.input(|i|i.pointer.any_down()){
            self.handle=None;self.fixed_view=None;self.constraint=None;
        }
        let p=ui.painter_at(rect);
        p.rect_filled(rect,6.,color.field);
        let paper=Rect::from_two_pos(v.screen(Pos2::ZERO),v.screen(v.size.to_pos2()));
        let clip=rect.intersect(ui.clip_rect());
        if !clip.is_positive(){return;}
        let mut scene=v;scene.rect=clip;scene.pan+=rect.center()-clip.center();
        self.canvas.draw(ui,doc,&scene,0,None,None);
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
            if self.trial{
                let paper_clip=clip.intersect(paper);
                if !paper_clip.is_positive(){return;}
                let paint=p.with_clip_rect(paper_clip);
                let c=if ui.visuals().dark_mode{C::from_rgb(32,157,218)}else{C::from_rgb(21,88,171)};
                for path in &self.practice{
                    if path.len()==1{paint.circle_filled(screen(&v,path[0]),1.6,c);}
                    else{paint.add(egui::Shape::line(path.iter().map(|&q|screen(&v,q)).collect(),Stroke::new(2.35,c)));}
                }
            }else if self.tab==Tab::Symmetry{
                let center=screen(&v,draw::center(&v,&self.prefs));
                p.circle_filled(center,6.,color.accent);p.circle_stroke(center,7.,Stroke::new(1.,C::WHITE));
            }else if let Some(i)=rs.current(){
                let r=&rs.items[i];
                let mut label=None;
                for (j,&q) in r.points.iter().enumerate(){
                    let center=screen(&v,q);
                    let c=if r.locked||r.fixed.contains(&j){color.sub}else if j==self.node{color.accent}else{C::from_rgb(104,95,198)};
                    let radius=if j==self.node{7.2}else{5.9};
                    p.circle_filled(center,radius+5.,c.gamma_multiply(0.21));
                    p.circle_stroke(center,radius+1.,Stroke::new(2.8,C::from_black_alpha(137)));
                    p.circle(center,radius,c,Stroke::new(1.7,C::WHITE));
                    for d in [vec2(3.,0.),vec2(0.,3.)]{p.line_segment([center-d,center+d],Stroke::new(1.2,C::WHITE));}
                    if r.kind.perspective()&&rect.contains(center)&&j!=self.node{
                        draw::badge(&p,center-vec2(16.,40.),r.kind.labels()[j],C::WHITE);
                    }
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

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn trial_strokes_are_constrained_bounded_and_never_written(){
        let mut d=Desk::new(Default::default(),false,None);
        d.guide_example();
        let revision=d.editor.revision();
        let dialog=d.aids.dialog.as_mut().unwrap();
        let state=dialog.state.clone();
        dialog.trial=true;
        let view=dialog.preview_view(Rect::from_min_size(Pos2::ZERO,vec2(480.,360.)));
        let start=screen(&view,dialog.area.center());
        for _ in 0..20{
            let h=dialog.touch(&view,start);
            assert!(matches!(h,Handle::Trial));assert!(dialog.constraint.is_some());
            dialog.handle=Some(h);
            dialog.adjust(&view,start+vec2(36.,19.),Vec2::ZERO,false);
        }
        assert_eq!(dialog.practice.len(),14);
        assert!(dialog.practice.iter().all(|path|path.len()>=2));
        assert_eq!(dialog.state,state);
        assert!(d.guides_cancel());assert_eq!(d.editor.revision(),revision);
    }
}
