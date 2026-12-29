use super::*;
mod ink;
#[derive(Clone,Copy)]
enum Grip{Corner(usize),Side(usize),Body}
enum Action{
    Pan{origin:Vec2},Plane{face:Box<Plane>,grip:Grip},
    Paste{index:usize,texture:Box<Paste>,face:Box<Plane>,handle:Option<usize>,start:Point},
    Gauge{index:usize,anchor:Point,before:Point,first:bool},
    Area(Point),Ink(ink::Stroke),
}
pub(super) struct Gesture{
    pub edit:Edit,id:(Source,u64),start:Point,press:Pos2,action:Action,changed:bool,
}
fn axis(p:&Plane,start:Point,q:Point)->Point{
    let delta=p.metric(q-start);
    if delta.x.abs()>delta.y.abs(){Point::new(q.x,start.y)}else{Point::new(start.x,q.y)}
}
fn locked(p:&Plane,anchor:Point,before:Point,to:Point,mode:Constraint)->Point{
    let reference=p.metric(before-anchor);
    let length=reference.len();
    if mode==Constraint::Free||length<1e-7{return to}
    let aim=p.metric(to-anchor);
    if mode==Constraint::Length{
        if aim.len()<1e-7{return before}
        let v=anchor+p.uv(aim.normalized()*length);
        return if v.inside(){v.clamp()}else{before}
    }
    let dir=reference.normalized();let step=p.uv(dir);
    let cap=|x:f64,dx:f64|if dx>1e-10{(1.-x)/dx}else if dx< -1e-10{-x/dx}else{f64::INFINITY};
    (anchor+step*aim.dot(dir).clamp(0.,cap(anchor.x,step.x).min(cap(anchor.y,step.y)))).clamp()
}
fn grip(p:&Plane,xy:Point,tol:f64)->Option<Grip>{
    if !p.visible||p.locked{return None}
    for i in 0..4{
        if (p.points[i]-xy).len()<=tol{return Some(Grip::Corner(i))}
    }
    for i in 0..4{
        if ((p.points[i]+p.points[(i+1)%4])*0.5-xy).len()<=tol{return Some(Grip::Side(i))}
    }
    None
}
pub(super) fn stamp_handles(p:&Plane,t:&Paste,scale:f64)->Option<[Point;5]>{
    let map=p.transform().ok()?;
    let mut q=[Point::default();5];
    for (i,v)in CORNERS.into_iter().enumerate(){q[i]=map.map(t.location(p,v))?}
    let top=(q[0]+q[1])*0.5;
    let mid=map.map(t.center)?;
    q[4]=top+(top-mid).normalized()*(23./scale.max(1e-6));
    Some(q)
}
fn displaced(p:&Plane,t:&Paste,handle:Option<usize>,start:Point,to:Point,shift:bool)->Paste{
    let mut next=t.clone();
    if let Some(i)=handle{
        let u=p.metric(start-t.center);
        let v=p.metric(to-t.center);
        if i==4{
            let a=t.angle+(v.y.atan2(v.x)-u.y.atan2(u.x)).to_degrees();
            next.angle=if shift{(a/15.).round()*15.}else{a};
        }else{
            let v=p.uv(v.rotate(-t.angle));
            let mut x=(v.x.abs()*2.).clamp(0.0001,100.);
            let mut y=(v.y.abs()*2.).clamp(0.0001,100.);
            if shift{
                let k=(x/t.extent.x).max(y/t.extent.y);
                x=t.extent.x*k;y=t.extent.y*k;
            }
            next.extent=Point::new(x,y);
        }
    }else{
        let offset=if shift{axis(p,start,to)}else{to};
        next.center=t.center+offset-start;
        next.center.x=next.center.x.clamp(-99.,99.);next.center.y=next.center.y.clamp(-99.,99.);
    }
    next
}
#[derive(Clone,Copy,Default)]
pub(super) struct Modifiers{pub shift:bool,pub ctrl:bool,pub alt:bool,pub hand:bool}
impl Panel{
    fn begin(&mut self,d:&Desk,at:Pos2,q:Point,p:Pointer,m:Modifiers)->Result<(),String>{
        let mode=if m.hand||p.buttons&4!=0{Tool::Hand}else if p.source==Source::Eraser&&self.tool.ink(){Tool::Erase}else{self.tool};
        let reach=if p.source==Source::Finger{17.}else{9.}/self.scale as f64;
        let mut edit=self.history.edit.clone();
        let mut changed=false;
        let active=edit.scene.book.current().cloned();
        let hit=edit.scene.book.hit(q).map(|(face,uv)|(face.clone(),uv));
        let action=match mode{
            Tool::Hand=>Action::Pan{origin:self.pan},
            Tool::Define=>{
                let mut v=q;
                if m.shift&&let Some(&prior)=self.pending.last(){
                    let a=q-prior;
                    if a.x.abs()>a.y.abs(){v.y=prior.y}else{v.x=prior.x}
                }
                if self.pending.len()<3{self.pending.push(v);return Ok(())}
                let quad=[self.pending[0],self.pending[1],self.pending[2],v];
                edit.scene.book.add(self.size,Some(quad))?;edit.activate();
                self.change(edit,None,d);self.select(Tool::Edit);return Ok(())
            }
            Tool::Edit=>{
                let handle=active.as_ref().and_then(|p|grip(p,q,reach).map(|g|(p.clone(),g)));
                let (mut face,grip)=handle.or_else(||hit.map(|(p,_)|(p,Grip::Body))).ok_or("请在平面内部或边界手柄上拖动")?;
                edit.choose(face.id.clone());
                if face.locked{self.history.edit=edit;self.notice="平面已锁定".into();return Ok(())}
                if let Grip::Corner(i)=grip{self.corner=i;}
                if let Grip::Side(i)=grip&&m.ctrl{
                    edit.scene.book.extend(self.size,i,None)?;edit.activate();self.change(edit,None,d);return Ok(())
                }
                if m.alt&&matches!(grip,Grip::Body){
                    edit.scene.book.duplicate(self.size)?;edit.activate();
                    let offset=Point::new(self.size[0]as f64,self.size[1]as f64)*0.03;
                    face=edit.plane()?.clone();face.points=face.points.map(|v|v-offset);
                    changed=true;
                }
                Action::Plane{face:Box::new(face),grip}
            }
            Tool::Paste=>{
                let selected=edit.selected.and_then(|i|{
                    let p=active.as_ref()?;
                    let t=edit.scene.paste(i)?;
                    let handles=stamp_handles(p,t,self.scale as f64)?;
                    let k=handles.iter().position(|v|(*v-q).len()<=reach)?;
                    Some((i,p.clone(),Some(k)))
                });
                let selected=selected.or_else(||edit.scene.art.iter().enumerate().rev().find_map(|(i,a)|{
                    let face=edit.scene.book.items.iter().find(|p|p.visible&&p.id==a.plane)?;
                    let uv=face.transform().ok()?.hit(q)?;
                    edit.scene.paste(i)?.contains(face,uv).then(||(i,face.clone(),None))
                }));
                let Some((mut index,face,handle))=selected else{
                    let (face,_)=hit.ok_or("请选择可见平面")?;
                    face.editable()?;
                    let other=edit.selected.and_then(|i|edit.scene.paste(i)).map(|t|t.texture.clone());
                    let swap=edit.scene.book.active!=face.id;
                    edit.choose(face.id);self.history.edit=edit;
                    if swap&&self.fit!=Fit::Actual&&let Some(src)=other{return self.receive_copy(d,src)}
                    return self.acquire(d,self.source,false)
                };
                face.editable()?;
                let start=face.transform()?.inverse(q).ok_or("贴图超出透视范围")?;
                edit.choose(face.id.clone());
                let texture=Box::new(edit.scene.paste(index).unwrap().clone());
                if m.alt{index=edit.scene.push(face.id.clone(),Item::Paste(texture.clone()))?;changed=true}
                edit.selected=Some(index);
                Action::Paste{index,texture,face:Box::new(face),handle,start}
            }
            Tool::Measure|Tool::Select=>{
                let (face,uv)=hit.or_else(||{
                    let p=active.as_ref()?;
                    let projected=p.transform().ok()?.inverse(q)?.clamp();
                    ((p.transform().ok()?.map(projected)?-q).len()<reach).then(||(p.clone(),projected))
                }).ok_or("请在平面内拖动")?;
                face.editable()?;edit.choose(face.id.clone());
                let uv=if self.snap{face.snap(uv)}else{uv};
                if mode==Tool::Select{Action::Area(uv)}else{
                    let map=face.transform()?;
                    let near=face.gauges.iter().enumerate().rev().find_map(|(i,g)|{
                        for (point,anchor,first) in [(g.a,g.b,true),(g.b,g.a,false)]{
                            if (map.map(point)?-q).len()<=reach{return Some((i,anchor,point,first))}
                        }
                        None
                    });
                    let (index,anchor,before,first)=near.unwrap_or((face.gauges.len(),uv,uv,false));
                    edit.gauge=Some(index);
                    Action::Gauge{index,anchor,before,first}
                }
            }
            Tool::Paint|Tool::Erase|Tool::Clone=>{
                let (face,uv)=hit.ok_or("请在平面内绘制")?;
                edit.choose(face.id.clone());
                if mode==Tool::Clone&&(m.alt||self.pen.sampling||self.pen.source.is_none()){
                    let ctx=mousedraw_workset::Context::standalone();
                    let texture=Texture::capture(d.editor.doc(),vp::Input::Surface(Box::new(face.clone()),Area::full()),false,&ctx)?;
                    self.pen.source=Some(CloneSource{face:face.id,from:uv,to:None,texture});
                    self.pen.sampling=false;self.history.edit=edit;self.notice="已设置仿制源".into();return Ok(())
                }
                if mode==Tool::Paint&&m.alt{
                    let doc=d.editor.doc();
                    let [r,g,b,_]=rgba8(mousedraw_canvas::sample(doc,(q.x as u32).min(doc.width-1),(q.y as u32).min(doc.height-1),false));
                    self.pen.color=[r,g,b];self.notice="已吸取图像颜色".into();return Ok(())
                }
                let stroke=ink::Stroke::begin(mode,self,&edit,q,p,m.shift,d)?;
                changed=true;Action::Ink(stroke)
            }
        };
        self.gesture=Some(Gesture{edit,id:(p.source,p.id),start:q,press:at,action,changed});Ok(())
    }
    pub(super) fn packet(&mut self,d:&Desk,at:Pos2,world:Point,p:Pointer,m:Modifiers)->Result<(),String>{
        if !world.finite()||self.blocked(){return Ok(())}
        if p.phase==Phase::Down{
            if self.gesture.is_some()||p.buttons&2!=0||self.pen.stylus_only&&self.tool.ink()&&p.source==Source::Finger{return Ok(())}
            self.warning.clear();self.notice.clear();
            return self.begin(d,at,world,p,m)
        }
        if self.gesture.as_ref().is_none_or(|v|v.id!=(p.source,p.id)){return Ok(())}
        let mut g=self.gesture.take().unwrap();
        if matches!(p.phase,Phase::Cancel|Phase::Leave){return Ok(())}
        if matches!(p.phase,Phase::Up|Phase::Move){
            let result=g.drag(self,d,at,world,p,m);
            if let Err(e)=result{
                if p.phase!=Phase::Up{self.gesture=Some(g)}
                return Err(e)
            }
        }
        if p.phase==Phase::Up{
            if let Action::Ink(stroke)=g.action{stroke.finish(self,d,&mut g.edit)?;}
            if g.changed{
                self.change(g.edit,None,d);
                if self.tool==Tool::Select{self.source=SourceChoice::Marquee;}
            }else{self.history.edit=g.edit;}
        }else{self.gesture=Some(g)}
        Ok(())
    }
}
impl Gesture{
    pub(super) fn traces(&self)->Option<impl Iterator<Item=(&str,&[InkPoint])>>{
        if let Action::Ink(v)=&self.action{Some(v.preview())}else{None}
    }
    fn drag(&mut self,panel:&mut Panel,d:&Desk,at:Pos2,q:Point,p:Pointer,m:Modifiers)->Result<(),String>{
        let delta=q-self.start;
        match &mut self.action{
            Action::Pan{origin}=>{panel.pan=*origin+(at-self.press);return Ok(())}
            Action::Ink(stroke)=>return stroke.drag(&self.edit,q,p,d,m.shift),
            _ if at.distance(self.press)<1.25&&!self.changed=>return Ok(()),
            Action::Plane{face,grip}=>{
                let mut next=(**face).clone();next.link=None;
                next.points=match *grip{
                    Grip::Corner(i)=>{
                        let mut points=face.points;
                        let mut v=delta;
                        if m.shift{if v.x.abs()>v.y.abs(){v.y=0.}else{v.x=0.}}
                        points[i]=points[i]+v;points
                    }
                    Grip::Side(i)=>face.moved_edge(i,delta)?,
                    Grip::Body=>face.points.map(|v|v+delta),
                };
                self.edit.scene.book.update(next,panel.size)?;
            }
            Action::Paste{index,face,texture,handle,start}=>{
                let scene=&mut self.edit.scene;
                if handle.is_none()&&scene.book.multi&&let Some((row,v))=scene.book.hit(q)&&!row.locked&&row.id!=face.id{
                    let key=row.id.clone();scene.book.active=key.clone();
                    Arc::make_mut(&mut scene.art[*index]).plane=key;
                    scene.paste_mut(*index).unwrap().center=v;
                }else{
                    let uv=face.transform()?.inverse(q).ok_or("请选择有效透视区域")?;
                    scene.book.active=face.id.clone();
                    Arc::make_mut(&mut scene.art[*index]).plane=face.id.clone();
                    *scene.paste_mut(*index).unwrap()=displaced(face,texture,*handle,*start,uv,m.shift);
                }
            }
            Action::Area(first)=>{
                let face=self.edit.editable()?;
                let mut uv=face.transform()?.inverse(q).ok_or("选框已超出透视范围")?.clamp();
                if panel.snap{uv=face.snap(uv)}
                self.edit.area=Some((face.id.clone(),Area::new(*first,uv)?));
            }
            Action::Gauge{index,anchor,before,first}=>{
                let plane=self.edit.scene.book.current_mut().ok_or("请选择平面")?;
                let mut to=plane.transform()?.inverse(q).ok_or("请在平面内测量")?.clamp();
                if panel.snap{to=plane.snap(to)}
                if m.shift{to=axis(plane,*anchor,to)}
                to=locked(plane,*anchor,*before,to,panel.constraint);
                if *index>=plane.gauges.len(){plane.add_gauge(*anchor,to)?;}
                else{
                    let line=&mut Arc::make_mut(&mut plane.gauges)[*index];
                    if *first{line.a=to}else{line.b=to}
                }
            }
        }
        self.changed=true;Ok(())
    }
}
