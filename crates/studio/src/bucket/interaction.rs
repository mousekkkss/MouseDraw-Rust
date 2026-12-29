use super::*;
use mousedraw_canvas::InkPoint;

fn dot(p:InkPoint,last:f32)->Dot{
    let pressure=if p.pressure.is_finite()&&p.pressure>0.{p.pressure.min(1.)}else{last};
    Dot{x:p.x,y:p.y,pressure}
}
pub(super) fn append(path:&mut Vec<Dot>,at:Dot)->bool{
    if let Some(old)=path.last()&&(old.x-at.x).hypot(old.y-at.y)<0.20&&(old.pressure-at.pressure).abs()<0.05{return true;}
    if path.len()>=core::MAX_POINTS{return false;}
    path.push(at);true
}
impl Desk{
    pub fn bucket_pointer(&mut self,p:Pointer,pos:Pos2)->bool{
        if let Some(active)=&self.bucket.drag{
            if self.input.extra!=Some(269)||matches!(p.phase,Phase::Cancel|Phase::Leave)&&p.id==active.first.id&&p.source==active.first.source{
                self.bucket_interrupt();return true;
            }
            if (p.id,p.source)!=(active.first.id,active.first.source){
                if p.phase==Phase::Down&&active.first.source==Source::Finger{
                    let (finger,origin)=(active.first,active.origin);
                    self.bucket_interrupt();
                    if p.source==Source::Finger{self.gesture(finger,origin);self.gesture(p,pos);return true;}
                    return self.bucket_pointer(p,pos);
                }
                return true;
            }
            if !matches!(p.phase,Phase::Move|Phase::Up){return true;}
            let sample=self.point(p,pos);
            let drag=self.bucket.drag.as_mut().unwrap();
            let points=&mut drag.request.points;
            if drag.request.options.tracks(){
                let last=points.last().map_or(1.,|q|q.pressure);
                let mut at=dot(sample,last);
                if p.phase==Phase::Up&&p.pressure<=0.{at.pressure=last;}
                if !append(points,at){
                    self.bucket_interrupt();self.message="填充路径过长，请分段操作".into();return true;
                }
            }
            self.input.hover=Some(pos);
            self.input.last=Some(sample);
            if p.phase==Phase::Up{
                let done=self.bucket.drag.take().unwrap();
                self.input.last=None;
                self.publish_bucket(done);
            }
            self.context.request_repaint();
            return true;
        }
        if self.input.extra!=Some(269)||p.phase!=Phase::Down||self.bucket.modal()||!self.in_canvas(pos)||
            !self.view.hit(pos)||self.input.contact.is_some()||self.input.space||self.raw.modifiers.alt||p.buttons&4!=0||
            p.source==Source::Mouse&&p.buttons&2!=0{return false;}
        let side=p.source==Source::Pen&&p.buttons&2!=0;
        if side&&self.controls.barrel!=Barrel::Erase{return false;}
        self.finish_ink();
        let doc=self.editor.doc();
        if let Err(e)=edit::writeable(doc){self.message=e;return true;}
        let mut o=self.bucket.settings.options;
        if !o.valid(){o=Options::default();}
        o.pressure&=self.controls.pressure_enabled;
        if p.source==Source::Eraser||p.buttons&8!=0||side{o.ink=Ink::Erase;}
        let sample=self.point(p,pos);
        let request=Request{options:o,color:pigment(self,&o),size:doc.dimensions(),mask:doc.edit_mask,points:vec![dot(sample,1.)]};
        self.bucket.drag=Some(Drag{stamp:Stamp::new(self),first:p,origin:pos,selected:self.selected_layers(),request});
        self.input.last=Some(sample);self.input.hover=Some(pos);self.message.clear();
        self.context.request_repaint();
        true
    }
    pub fn bucket_overlay(&self,ui:&Ui){
        if self.input.extra!=Some(269)||self.bucket.modal(){return;}
        let view=self.view;
        let painter=ui.painter_at(view.rect);
        let Some(active)=self.bucket.drag.as_ref()else{
            if self.bucket.settings.options.mode==Mode::Missed&&let Some(pos)=self.input.hover&&view.hit(pos){
                ring(&painter,pos,f32::from(self.bucket.settings.options.diameter)*view.zoom*0.5);
            }
            return;
        };
        let req=&active.request;
        if req.options.mode==Mode::Area{
            let doc=self.editor.doc();
            let [x,y,r,b]=doc.selection.as_ref().and_then(|m|m.bounds()).unwrap_or([0,0,doc.width,doc.height]);
            let corners=view.corners(pos2(x as f32,y as f32),pos2(r as f32,b as f32));
            painter.add(egui::Shape::closed_line(corners.to_vec(),Stroke::new(1.5,C::WHITE)));
        }else{
            hints(&painter,&req.options,&req.points,view.zoom,|p|view.screen(pos2(p.x,p.y)),req.color);
        }
    }
}
fn ring(p:&egui::Painter,at:Pos2,r:f32){
    let r=r.clamp(2.,32768.);
    p.circle_stroke(at,r,Stroke::new(2.5,C::from_black_alpha(160)));
    p.circle_stroke(at,r,Stroke::new(1.,C::WHITE));
}
pub(super) fn hints(p:&egui::Painter,o:&Options,dots:&[Dot],scale:f32,project:impl Fn(Dot)->Pos2,color:Color){
    let Some(&last)=dots.last()else{return;};
    let n=dots.len().div_ceil(2048).max(1);
    let mut points:Vec<_>=dots.iter().copied().step_by(n).map(&project).collect();
    let end=project(last);
    if points.last()!=Some(&end){points.push(end);}
    if o.mode==Mode::Missed{
        let [r,g,b,_]=rgba8(color);
        let color=C::from_rgba_unmultiplied(r,g,b,80);
        for (index,pair) in points.windows(2).enumerate(){
            let width=dots[(index*n).min(dots.len()-1)].radius(o)*2.*scale;
            p.line_segment([pair[0],pair[1]],Stroke::new(width.max(1.),color));
        }
        ring(p,end,last.radius(o)*scale);
    }else if points.len()==1{ring(p,end,5.);}
    else if o.mode!=Mode::Area{
        if o.polygon(){points.push(points[0]);}
        p.add(egui::Shape::line(points.clone(),Stroke::new(2.5,C::from_black_alpha(168))));
        let length=points.windows(2).map(|v|v[0].distance(v[1])).sum::<f32>();
        if length<12288.{
            p.extend(egui::Shape::dashed_line(&points,Stroke::new(1.,C::WHITE),4.,4.));
        }else{p.add(egui::Shape::line(points,Stroke::new(1.,C::WHITE)));}
    }
}
