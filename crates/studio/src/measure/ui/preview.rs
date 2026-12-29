use super::*;

fn candidate(iter:impl Iterator<Item=Point>,at:Point,r:f64)->Option<usize>{
    iter.enumerate().map(|(i,q)|(i,(q-at).norm())).filter(|(_,d)|*d<=r).min_by(|a,b|a.1.total_cmp(&b.1)).map(|v|v.0)
}
impl Panel{
    fn preview_down(&mut self,at:Point,r:f64)->Result<Move,String>{
        let b=&mut self.book;
        match self.tab{
            Tab::Ruler|Tab::Scale=>{
                b.show.ruler=true;
                if let Some(mut l)=b.line{
                    if self.leg{
                        if (at-l.b).norm()<(at-l.a).norm(){std::mem::swap(&mut l.a,&mut l.b);}
                        return Ok(Move::Line(l,Handle::Second));
                    }
                    if let Some(hit)=l.hit(at,r){return Ok(Move::Line(l,hit));}
                }
                Ok(Move::Line(Line{a:at,b:at,c:None},Handle::End))
            }
            Tab::Count=>{
                let index=if let Some(i)=candidate(b.group().points.iter().copied(),at,r){i}else{
                    if b.count()>=measure::MAX_POINTS{return Err("计数点已达上限".into());}
                    let data=Arc::make_mut(&mut b.group_mut().points);
                    data.push(at);data.len()-1
                };
                b.show.counts=true;b.group_mut().visible=true;
                self.focus.count=Some(index);Ok(Move::Count(index,b.group().points[index]))
            }
            Tab::Notes=>{
                let index=if let Some(i)=candidate(b.notes.iter().map(|v|v.at),at,r*1.5){i}
                    else{b.add_note(at,self.prefs.author.clone(),self.prefs.note_color)?};
                b.show.notes=true;self.focus.note=Some(index);
                Ok(Move::Note(index,b.notes[index].at))
            }
            Tab::Samples=>{
                let index=if let Some(i)=candidate(b.samples.iter().map(|v|v.at),at,r){i}
                else{
                    if b.samples.len()+b.hidden_samples.len()>=measure::MAX_SPOTS{return Err("最多可设置 10 个颜色取样点".into());}
                    b.samples.push(Spot{at:Point::new(at.x.floor()+0.5,at.y.floor()+0.5),size:self.sample_side});b.samples.len()-1
                };
                self.focus.spot=Some(index);b.show.samples=true;
                Ok(Move::Spot(index,b.samples[index].at))
            }
            Tab::Log=>Ok(Move::Pan(self.pan)),
        }
    }
    fn preview_move(&mut self,v:&View,at:Point,delta:Vec2,shift:bool){
        let Some((action,start))=self.moving else{return;};
        let place=|from:Point|{
            let p=from+(at-start);
            Point::new(p.x.clamp(0.,v.size.x as f64-1e-5),p.y.clamp(0.,v.size.y as f64-1e-5))
        };
        match action{
            Move::Pan(base)=>self.pan=base+delta,
            Move::Line(line,part)=>{
                let q=line.drag(part,start,at,shift);
                if q.valid(){self.book.line=Some(q);}
            }
            Move::Count(i,q)=>Arc::make_mut(&mut self.book.group_mut().points)[i]=place(q),
            Move::Note(i,q)=>self.book.notes[i].at=place(q),
            Move::Spot(i,q)=>{
                let p=place(q);self.book.samples[i].at=Point::new(p.x.floor()+0.5,p.y.floor()+0.5);
            }
        }
    }
    pub(super) fn preview(&mut self,ui:&mut Ui,d:&Desk,height:f32){
        let color=widgets::color(ui);
        ui.horizontal_wrapped(|ui|{
            if widgets::icon(ui,Icon::Minus,"缩小",false,28.).clicked(){self.zoom=(self.zoom/1.4).max(0.1);}
            if widgets::icon(ui,Icon::Plus,"放大",false,28.).clicked(){self.zoom=(self.zoom*1.4).min(256.);}
            if ui.button("适合").clicked(){self.zoom=1.;self.pan=Vec2::ZERO;}
            ui.selectable_value(&mut self.pan_mode,false,"编辑");
            ui.selectable_value(&mut self.pan_mode,true,"平移");
        });
        let (r,response)=ui.allocate_exact_size(vec2(ui.available_width(),(height-45.).max(84.)),Sense::click_and_drag());
        let clip=r.intersect(ui.clip_rect());
        if !clip.is_positive(){return;}
        let mut v=View::new(d.editor.doc().dimensions());
        v.layout(r);v.zoom=(v.zoom*self.zoom).clamp(0.0001,512.);v.pan=self.pan;
        if response.hovered(){self.zoom=(self.zoom*ui.input(|i|i.zoom_delta())).clamp(0.1,256.);}
        if response.drag_started()||response.clicked(){
            let down=ui.input(|i|i.pointer.press_origin()).or(response.interact_pointer_pos());
            if let Some(q)=down{
                let at=point(v.document(q));
                let next=if self.pan_mode||!v.hit(q){Ok(Move::Pan(self.pan))}else{self.preview_down(at,11./v.zoom as f64)};
                match next{Ok(gesture)=>self.moving=Some((gesture,at)),Err(e)=>self.error=e}
            }
        }
        if (response.dragged()||response.drag_stopped())&&let Some(q)=response.interact_pointer_pos(){
            let delta=q-ui.input(|i|i.pointer.press_origin()).unwrap_or(q);
            self.preview_move(&v,point(v.document(q)),delta,ui.input(|i|i.modifiers.shift));
        }
        if response.drag_stopped()||response.clicked()||!ui.input(|i|i.pointer.any_down()){
            if matches!(self.moving,Some((Move::Line(_,Handle::Second),_))){self.leg=false;}
            self.moving=None;
        }
        let p=ui.painter_at(r);
        p.rect_filled(r,5.,color.field);
        v.pan+=r.center()-clip.center();v.rect=clip;
        self.projection.draw(ui,d.editor.doc(),&v,0,None,None);
        let colors=d.measures.sampling.as_ref().map_or(&[][..],|s|s.result.as_slice());
        let selected=if self.tab==Tab::Ruler||self.tab==Tab::Scale{Some(244)}else{None};
        draw::overlay(&p,&v,&self.book,self.focus,selected,colors);
        if self.tab==Tab::Scale&&let Ok(q)=self.marker.position(d.editor.doc().dimensions(),&self.book.scale){
            p.rect_filled(Rect::from_two_pos(v.screen(pos(q.start)),v.screen(pos(q.end))),0.,ink(self.marker.color));
            if let Some((text,at))=q.text{
                p.text(v.screen(pos(at)),Align2::CENTER_TOP,text,FontId::proportional((self.marker.size as f32*v.zoom).clamp(5.,90.)),ink(self.marker.color));
            }
        }
    }
}
