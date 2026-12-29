use super::*;
use crate::gesture::Barrel;
mod edit;
mod free;
pub(super) struct Draft{
    pub curve:Curve,pub undone:Vec<Node>,pub stamp:Stamp,pub at:u64,
}
pub(super) struct Drag{
    first:Pointer,origin:Pos2,stamp:Stamp,pub code:u16,pub hit:Option<Hit>,
    moving:Option<Rect>,
    pub points:Vec<InkPoint>,pub shift:bool,pub alt:bool,pub action:Option<Action>,
}
pub(super) fn point(p:&InkPoint)->Point{Point::new(p.x as f64,p.y as f64)}
pub(super) fn snap(a:Point,b:Point)->Point{
    let unit=std::f64::consts::FRAC_PI_4;
    let d=b-a;
    a+Point::from_angle((d.y.atan2(d.x)/unit).round()*unit)*d.norm()
}
impl Drag{
    pub(super) fn start(&self)->Point{point(&self.points[0])}
    pub(super) fn end(&self)->Point{point(self.points.last().unwrap())}
    pub(super) fn primitive(&self,p:&Preferences)->Option<Primitive>{
        let kind=shape_kind(self.code)?;
        let mut a=self.start();let mut b=self.end();
        let line=matches!(kind,Kind::Line|Kind::Arrow);
        if p.fixed||(a-b).norm()<0.05{
            let size=Point::from(p.size);
            b=if line{a+Point::from_angle((b.y-a.y).atan2(b.x-a.x))*size.x}else{a+size};
        }
        if line&&self.shift{b=snap(a,b);}
        else if !line&&(self.shift||p.ratio){
            let ratio=if self.shift{1.}else{(p.size[0]/p.size[1]).clamp(1e-4,1e4)};
            let d=b-a;
            let h=(d.x.abs()/ratio).max(d.y.abs());
            b=a+Point::new(if d.x<0.{-ratio*h}else{ratio*h},if d.y<0.{-h}else{h});
        }
        if self.alt^p.center{
            if p.fixed{let h=(b-a)*0.5;b=a+h;a=a-h;}else{a=a-(b-a);}
        }
        if p.snap{
            let round=|v:Point|Point::new(v.x.round(),v.y.round());a=round(a);b=round(b);
        }
        let mut g=Primitive::new(kind,a,b);
        g.corners=p.corners;g.sides=p.sides;g.inset=p.inset;g.radius=p.radius;g.smooth=p.smooth;
        Some(g)
    }
}
impl Desk{
    fn path_destination(&self,output:Destination)->Target{
        match output{
            Destination::Pixels=>Target::Pixels,
            Destination::Path=>Target::Work,
            Destination::Layer if self.paths.prefs.combine.is_some()&&mousedraw_canvas::effect::vector(self.editor.doc().active_layer())=>
                Target::Layer(self.editor.doc().active),
            Destination::Layer=>Target::New(false),
        }
    }
    pub fn paths_pointer(&mut self,p:Pointer,pos:Pos2)->bool{
        if let Some(drag)=&self.paths.drag{
            let (first,start)=(drag.first,drag.origin);
            if first.id!=p.id||first.source!=p.source{
                if first.source==Source::Finger&&p.phase==Phase::Down{
                    self.paths_interrupt();
                    if p.source==Source::Finger{self.gesture(first,start);self.gesture(p,pos);return true;}
                    return false;
                }
                return true;
            }
            if matches!(p.phase,Phase::Cancel|Phase::Leave){self.paths_interrupt();return true;}
            if !matches!(p.phase,Phase::Move|Phase::Up){return true;}
            let mut raw=self.point(p,pos);
            let pt=pos2(raw.x,raw.y);
            let start=drag.start();
            let origin=pos2(start.x as f32,start.y as f32);
            let adjusted=if let Some(moving)=drag.moving{
                let delta=pt-origin;
                if delta.length()*self.view.zoom>=2.{pt+self.snap_rect(moving.translate(delta))}else{pt}
            }else if shape_kind(drag.code).is_some(){
                self.snap_layout(pt,Some(origin))
            }else{pt};
            raw.x=adjusted.x;raw.y=adjusted.y;
            self.input.hover=Some(pos);self.input.last=Some(raw);
            let drag=self.paths.drag.as_mut().unwrap();
            let free=drag.code==285||drag.code==288&&self.paths.prefs.pen==Pen::Free||drag.action==Some(Action::Redraw);
            if !free&&drag.points.len()>1{drag.points.pop();}
            if free&&drag.points.len()>=65536{
                self.paths_interrupt();self.message="矢量笔迹太长，请分段绘制".into();return true;
            }
            if !free||p.phase==Phase::Up||(drag.end()-point(&raw)).norm()*self.view.zoom as f64>=0.35{
                drag.points.push(raw);
            }
            if p.phase==Phase::Up{
                let drag=self.paths.drag.take().unwrap();self.input.last=None;
                if !drag.stamp.current(self){self.message="原画布已变化，未应用此次手势".into();return true;}
                if let Err(e)=self.complete_path_drag(drag,p.time_us){self.message=e;}
            }
            return true;
        }
        let Some(mut code)=self.input.extra.filter(|v|Self::paths_tool(*v))else{return false;};
        if p.phase!=Phase::Down||!self.in_canvas(pos)||self.input.space||self.input.contact.is_some()
            ||self.input.turn_tool||self.input.zoom_tool||self.input.pan_tool||self.input.picker||p.buttons&4!=0{return false;}
        if p.source==Source::Mouse&&p.buttons&2!=0{
            if self.paths.draft.is_some(){self.commit_pen(false);return true;}
            return false;
        }
        if p.source==Source::Pen&&p.buttons&2!=0&&self.controls.barrel==Barrel::Pick{return false;}
        if p.source==Source::Finger&&!self.finger_paint{return false;}
        if self.paths.modal()||self.paths.busy()||self.selections.busy(){return true;}
        if !self.view.hit(pos)&&self.paths.draft.is_none()&&self.paths.source().is_none(){return false;}
        if self.paint.busy()||self.editor.drawing(){self.finish_ink();}
        let mods=self.raw.modifiers;
        if mods.ctrl&&code==288&&self.paths.draft.is_none(){code=290;}
        let mut raw=self.point(p,pos);let at=point(&raw);
        let radius=(if p.source==Source::Finger{14.}else{7.})/self.view.zoom as f64;
        let eraser=p.source==Source::Eraser||p.buttons&8!=0||p.source==Source::Pen&&p.buttons&2!=0&&self.controls.barrel==Barrel::Erase;
        let action=if eraser&&matches!(code,285|293|294){code=294;Some(Action::Erase)}
            else if code==294{Some(self.paths.prefs.action)}
            else if code==290{Some(Action::Move)}
            else if code==288{match self.paths.prefs.pen{Pen::Add=>Some(Action::Insert),Pen::Delete=>Some(Action::Remove),Pen::Convert=>Some(Action::Corner),_=>None}}
            else{None};
        let hit=if self.paths.draft.is_none()&&(matches!(code,289|290|293|294)||
            code==288&&(action.is_some()||self.paths.prefs.auto)){
            if self.paths.index.as_ref().is_none_or(|i|!i.key.current(self)){
                self.read_paths_if_needed();
                if self.paths.index.is_none(){
                    self.message=self.paths.error.as_ref().map_or_else(||"正在准备路径…".into(),|p|p.1.clone());return true;
                }
            }
            self.paths.source().and_then(|v|v.hit(at,radius,matches!(code,288|290|294),matches!(code,289|293)))
        }else{None};
        if shape_kind(code).is_some()||code==288&&hit.is_none()&&matches!(self.paths.prefs.pen,Pen::Bezier|Pen::Curvature){
            let origin=self.paths.draft.as_ref().and_then(|v|v.curve.nodes.last()).map(|n|pos2(n.at.x as f32,n.at.y as f32));
            let snapped=self.snap_layout(pos2(raw.x,raw.y),origin);
            raw.x=snapped.x;raw.y=snapped.y;
        }
        let moving=hit.and_then(|h|{
            let curve=self.paths.source()?.items.get(h.curve)?;
            if matches!(code,289|293)&&action.is_none(){
                let b=curve.bounds()?;
                Some(Rect::from_min_max(pos2(b.min.x as f32,b.min.y as f32),pos2(b.max.x as f32,b.max.y as f32)))
            }else if action==Some(Action::Move)&&h.part==Handle::Anchor{
                let at=curve.nodes.get(h.node)?.at;
                Some(Rect::from_center_size(pos2(at.x as f32,at.y as f32),egui::Vec2::ZERO))
            }else{None}
        });
        self.input.hover=Some(pos);self.input.last=Some(raw);self.message.clear();
        self.paths.drag=Some(Drag{
            first:p,origin:pos,stamp:Stamp::capture(self),code,hit,moving,points:vec![raw],shift:mods.shift,alt:mods.alt,action,
        });
        true
    }
    fn complete_path_drag(&mut self,drag:Drag,time:u64)->Result<(),String>{
        if let Some(form)=drag.primitive(&self.paths.prefs){
            let delta=self.build_shape(&form)?;
            let target=self.path_destination(self.paths.prefs.output);
            self.append_path(target,delta,self.paths.prefs.combine,"绘制形状");return Ok(());
        }
        if drag.action.is_some()||matches!(drag.code,289|290|293|294){return self.adjust_path(drag);}
        if drag.code==285||self.paths.prefs.pen==Pen::Free{
            return self.free_path(drag);
        }
        if drag.code!=288{return Ok(());}
        if self.paths.prefs.auto&&self.paths.draft.is_none()&&let Some(hit)=drag.hit{
            if hit.part==Handle::Edge{
                return self.adjust_path(Drag{action:Some(Action::Insert),..drag});
            }
            if hit.part==Handle::Anchor&&drag.alt{
                return self.adjust_path(Drag{action:Some(Action::Remove),..drag});
            }
        }
        let radius=(if drag.first.source==Source::Finger{14.}else{7.})/self.view.zoom as f64;
        let mut a=drag.start();let mut b=drag.end();
        if let Some(draft)=&self.paths.draft{
            if !draft.stamp.current(self){return Err("原画布已变化，请取消草稿后重试".into());}
            if draft.curve.nodes.len()>=2{
                if (a-draft.curve.nodes[0].at).norm()<radius{self.commit_pen(true);return Ok(());}
                if time.saturating_sub(draft.at)<350000&&(a-draft.curve.nodes.last().unwrap().at).norm()<radius{
                    self.commit_pen(false);return Ok(());
                }
            }
            if drag.shift&&let Some(prev)=draft.curve.nodes.last(){
                let next=snap(prev.at,a);b=b+(next-a);a=next;
            }
        }
        if self.paths.draft.is_none(){
            self.paths.draft=Some(Draft{curve:Curve::new("pen"),undone:Vec::new(),stamp:Stamp::capture(self),at:0});
        }
        let draft=self.paths.draft.as_mut().unwrap();
        if draft.curve.nodes.len()>=path::MAX_NODES{return Err("当前路径已达锚点上限".into());}
        let mut node=Node::at(a);
        if (b-a).norm()>radius*0.25{
            node.exit=if drag.shift{snap(a,b)}else{b};
            if !drag.alt{node.enter=a-(node.exit-a);node.smooth=true;}
        }
        draft.curve.nodes.push(node);draft.undone.clear();draft.at=time;
        if self.paths.prefs.pen==Pen::Curvature{draft.curve.smooth();}
        self.message="单击首点闭合，Enter 或右键结束，Esc 取消".into();
        Ok(())
    }
    pub(super) fn build_shape(&self,form:&Primitive)->Result<Vector,String>{
        let p=&self.paths.prefs;let fg=self.path_rgb();
        let mut vector=if form.kind==Kind::CustomShape{
            let preset=self.paths.shelf.current(&p.current_preset).ok_or("请先选择形状预设")?;
            let a=form.matrix.map(Point::ZERO);let b=form.matrix.map(Point::new(form.w,form.h));
            preset.instance(a,b,p.keep_colors)?
        }else{Vector::single(form.build("shape")?)};
        if !p.keep_colors||form.kind!=Kind::CustomShape||!self.paths.shelf.current(&p.current_preset).is_some_and(|v|v.colored){
            for c in &mut vector.items{p.color_curve(c,fg,false);}
        }
        Ok(vector)
    }
    pub(super) fn commit_pen(&mut self,closed:bool){
        let Some(draft)=&self.paths.draft else{return;};
        if !draft.stamp.current(self){self.message="原画布已变化，请取消草稿后重试".into();return;}
        if draft.curve.nodes.len()<2{self.message="至少需要两个锚点".into();return;}
        let mut c=draft.curve.clone();c.closed=closed;
        let p=&self.paths.prefs;
        p.color_curve(&mut c,self.path_rgb(),!closed);
        let target=self.path_destination(if p.pen_shape{Destination::Layer}else{Destination::Path});
        self.append_path(target,Vector::single(c),Some(p.combine.unwrap_or(Op::Add)),"绘制钢笔路径");
    }
}
