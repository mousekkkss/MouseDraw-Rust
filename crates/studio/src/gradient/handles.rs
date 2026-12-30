use super::*;

pub(super)struct Handles{pub target:Target,pub recipe:Recipe}
impl Handles{
    pub fn load(d:&Desk)->Option<Self>{
        let q=Recipe::existing(d.editor.doc().active_layer()).ok()?;
        (q.spec.fill.is_none()).then(||Self{target:Target::new(d),recipe:q})
    }
}
#[derive(Clone,Copy,PartialEq)]
enum Hit{New,Start,End,Axis,Line,Stop(Node),Insert(Track)}
pub(super)struct Drag{
    first:Pointer,from:Pos2,start:Point,initial:Recipe,changed:bool,mode:Hit,
    pub target:Target,recipe:Recipe,queued:bool,last:Point,discard:bool,
}
fn to_view(d:&Desk,p:Point)->Pos2{d.view.screen(display(p))}
fn line(d:&Desk,q:&Spec)->(Pos2,Pos2,Vec2){
    let a=to_view(d,q.start);let b=to_view(d,q.end);let n=(b-a).normalized();
    let sign=if d.view.mirror{-1.}else{1.};
    (a,b,vec2(-n.y,n.x)*sign)
}
fn projection(d:&Desk,q:&Spec,cursor:Pos2)->(f64,f32){
    let (a,_,n)=line(d,q);
    let offset=(cursor-a).dot(n);
    let pos=point(d.view.document(cursor-offset*n));
    let t=q.uv(pos).map_or(0.,|p|p[0]);
    (if q.reverse{1.-t}else{t},offset)
}
fn control_points(d:&Desk,q:&Spec)->Vec<(Hit,Pos2)>{
    let (a,b,normal)=line(d,q);
    let mut list=vec![(Hit::Start,a),(Hit::End,b)];
    if matches!(q.kind,Kind::Radial|Kind::Diamond){list.push((Hit::Axis,to_view(d,q.axis)));}
    if a.distance(b)<38.{return list;}
    for track in [Track::Color,Track::Alpha]{
        if !track.enabled(&q.ramp){continue;}
        let offset=if track==Track::Alpha{-20.}else{20.};
        let pos=|v:f64|to_view(d,q.location(if q.reverse{1.-v}else{v},0.))+normal*offset;
        for i in 0..track.len(&q.ramp){
            let mut h=track.node(i);
            let p=pos(h.at(&q.ramp));
            list.push((Hit::Stop(h),p));
            if let Some(next)=h.next(&q.ramp)&&pos(next).distance(p)>38.{
                h.mid=true;list.push((Hit::Stop(h),pos(h.at(&q.ramp))));
            }
        }
    }
    list
}
fn hit(d:&Desk,q:&Spec,pos:Pos2,source:Source)->Hit{
    let radius=if source==Source::Finger{15.}else{12.};
    if let Some((target,_))=control_points(d,q).into_iter().filter(|(_,p)|p.distance(pos)<radius)
        .min_by(|a,b|a.1.distance_sq(pos).total_cmp(&b.1.distance_sq(pos))){return target;}
    let (t,k)=projection(d,q,pos);
    if (0.0..=1.0).contains(&t){
        if k.abs()<=9.{return Hit::Line;}
        let track=if k<0.{Track::Alpha}else{Track::Color};
        if k.abs()<30.&&track.enabled(&q.ramp){return Hit::Insert(track);}
    }
    Hit::New
}
fn constrain(a:Point,b:Point)->Point{
    let angle=(b.y-a.y).atan2(b.x-a.x);
    let step=std::f64::consts::PI/4.;
    let (s,c)=((angle/step).round()*step).sin_cos();
    let len=a.distance(b);
    a.translated(c*len,s*len)
}
impl Drag{
    fn new(d:&Desk,g:&mut Gradient,p:Pointer,from:Pos2)->Result<Self>{
        let mut recipe=g.current(d);
        let mut mode=if g.settings.handles&&recipe.destination==Destination::Edit{
            hit(d,&recipe.spec,from,p.source)
        }else{Hit::New};
        if mode==Hit::New{
            if recipe.destination==Destination::Edit{
                recipe.spec.perspective=None;
            }else if recipe.destination==Destination::Layer&&matches!(d.editor.doc().active_layer().group,true){
                recipe.clip=false;
            }
            recipe.spec.ramp=resolve(d,recipe.spec.ramp);
        }
        let initial=recipe.clone();
        let mut changed=false;
        let q=&mut recipe.spec;
        if d.raw.modifiers.alt&&let Hit::Stop(node)=mode&&!node.mid{
            mode=Hit::Stop(node.track.insert(&mut q.ramp,node.at(&initial.spec.ramp),Some(node.i),d)?);
            changed=true;
        }
        if let Hit::Insert(track)=mode{
            let (t,_)=projection(d,q,from);
            mode=Hit::Stop(track.insert(&mut q.ramp,t,None,d)?);changed=true;
        }
        let focus=match mode{Hit::Stop(node)=>Some(node),_=>None};
        if mode==Hit::New{q.perspective=None;}
        recipe.check(d.editor.doc())?;
        g.focus=focus;
        Ok(Self{first:p,from,start:point(d.view.document(from)),mode,initial,target:Target::new(d),recipe,changed,queued:changed,last:point(d.view.document(from)),discard:false})
    }
    pub fn take_change(&mut self)->bool{std::mem::take(&mut self.queued)}
    pub fn snapshot(&self)->Recipe{self.recipe.clone()}
    fn update(&mut self,d:&Desk,pos:Pos2)->Result<()>{
        if pos.distance(self.from)<0.3&&!self.changed{return Ok(());}
        let p=point(d.view.document(pos));
        let q=&mut self.recipe.spec;
        let prev=&self.initial.spec;
        let snap=d.raw.modifiers.shift;
        let previous=std::mem::replace(&mut self.last,p);
        if d.input.space&&self.mode==Hit::New&&self.changed{
            q.translate(p.x-previous.x,p.y-previous.y);
            self.start=q.start;
            return Ok(());
        }
        match &mut self.mode{
            Hit::New|Hit::End|Hit::Start=>{
                let (a,b)=if self.mode==Hit::New{(self.start,p)}else if self.mode==Hit::Start{(p,prev.end)}else{(prev.start,p)};
                let (a,b)=if !snap{(a,b)}else if self.mode==Hit::Start{(constrain(b,a),b)}else{(a,constrain(a,b))};
                if a.distance(b)*f64::from(d.view.zoom)<1.{
                    if self.mode==Hit::New{self.changed=false;}
                    return Ok(());
                }
                q.start=prev.start;q.end=prev.end;q.axis=prev.axis;
                q.set_line(a,b,None);
            }
            Hit::Axis=>{
                let (ux,uy)=(q.end.x-q.start.x,q.end.y-q.start.y);
                let ratio=((p.y-q.start.y)*ux-(p.x-q.start.x)*uy)/(ux*ux+uy*uy).max(1e-12);
                if ratio.abs()<0.01{return Ok(());}
                if d.raw.modifiers.ctrl{q.axis=p;}
                else{q.set_line(q.start,q.end,Some(if snap{ratio.signum()}else{ratio.clamp(-100.,100.)}));}
            }
            Hit::Line=>{
                q.start=prev.start;q.end=prev.end;q.axis=prev.axis;
                q.translate(p.x-self.start.x,p.y-self.start.y);
            }
            Hit::Stop(node)=>{
                let (value,offset)=projection(d,prev,pos);
                let side=if node.track==Track::Color{20.}else{-20.};
                self.discard=!node.mid&&node.track.len(&q.ramp)>1&&(offset-side).abs()>45.;
                node.move_to(&mut q.ramp,if snap{(value*20.).round()/20.}else{value});
            }
            Hit::Insert(_)=>return Err("未找到插入的色标".into()),
        }
        self.changed=self.discard||self.recipe.spec!=self.initial.spec;
        Ok(())
    }
}
impl Desk{
    pub fn gradient_pointer(&mut self,p:Pointer,pos:Pos2)->bool{
        if self.creative_filling(){return self.creative_fill_pointer(p,pos);}
        if let Some(mut drag)=self.gradient.drag.take(){
            if p.source!=drag.first.source||p.id!=drag.first.id{
                if drag.first.source==Source::Finger&&p.phase==Phase::Down{
                    self.gradient.overlay.clear();
                    if p.source==Source::Finger{self.gesture(drag.first,drag.from);self.gesture(p,pos);return true;}
                    return false;
                }
                self.gradient.drag=Some(drag);return true;
            }
            if matches!(p.phase,Phase::Cancel|Phase::Leave)||!drag.target.matches(self){
                self.gradient_interrupt();return true;
            }
            if matches!(p.phase,Phase::Move|Phase::Up){
                if let Err(e)=drag.update(self,pos){self.message=e;self.gradient_interrupt();return true;}
                if p.phase==Phase::Up&&drag.mode==Hit::Line&&!drag.changed&&pos.distance(drag.from)<2.
                    &&Track::Color.enabled(&drag.recipe.spec.ramp){
                    let (t,_)=projection(self,&drag.recipe.spec,pos);
                    match Track::Color.insert(&mut drag.recipe.spec.ramp,t,None,self){
                        Ok(node)=>{drag.mode=Hit::Stop(node);drag.changed=true;}
                        Err(e)=>self.message=e,
                    }
                }
                if let Hit::Stop(mut node)=drag.mode{
                    if drag.discard&&p.phase==Phase::Up{
                        node.remove(&mut drag.recipe.spec.ramp);
                        drag.changed=drag.recipe.spec!=drag.initial.spec;
                    }
                    self.gradient.focus=Some(node);
                }
                self.input.hover=Some(pos);
                drag.queued=drag.changed;
                if drag.changed&&p.phase==Phase::Up{
                    let mut overlay=std::mem::take(&mut self.gradient.overlay);
                    overlay.request(self,drag.recipe.clone(),None);
                    self.gradient.overlay=overlay;
                }
                if p.phase==Phase::Up{
                    if drag.changed{
                        if drag.recipe.destination==Destination::Edit{self.gradient.settings.update(&drag.recipe);}
                        self.commit_gradient(drag.recipe,None);
                        self.gradient.overlay.hold=true;self.gradient.create_new=false;
                    }else{self.gradient.overlay.clear();}
                    self.context.request_repaint();return true;
                }
            }
            self.gradient.drag=Some(drag);self.context.request_repaint();return true;
        }
        if self.input.extra!=Some(270)||p.phase!=Phase::Down||self.input.space
            ||self.input.contact.is_some()||p.buttons&6!=0||!self.in_canvas(pos)||self.gradient.modal(){return false;}
        let mut g=std::mem::take(&mut self.gradient);
        if g.active_layer(self)&&g.handles.as_ref().is_none_or(|h|!h.target.matches(self)){g.acquire(self);}
        let outside=!self.view.hit(pos)&&g.handles.as_ref().is_none_or(|h|hit(self,&h.recipe.spec,pos,p.source)==Hit::New);
        let duplicate=self.raw.modifiers.alt&&g.settings.handles&&g.active_layer(self)&&g.handles.as_ref().is_some_and(|h|matches!(hit(self,&h.recipe.spec,pos,p.source),Hit::Stop(n)if !n.mid));
        if outside||self.raw.modifiers.alt&&!duplicate{self.gradient=g;return false;}
        match Drag::new(self,&mut g,p,pos){
            Ok(drag)=>{g.drag=Some(Box::new(drag));self.message.clear();}
            Err(e)=>self.message=e,
        }
        self.gradient=g;self.context.request_repaint();true
    }
    pub fn gradient_overlay(&self,ui:&Ui){
        if self.input.extra!=Some(270)||self.gradient.modal(){return;}
        let g=&self.gradient;
        g.overlay.paint(self,ui);
        if let Some(sheet)=&g.creative{sheet.draw(self,ui);return;}
        if !g.settings.handles{return;}
        let model=if let Some(drag)=&g.drag{
            if drag.mode==Hit::New&&!drag.changed{return;}
            &drag.recipe
        }else if !g.create_new&&g.settings.layer&&let Some(h)=&g.handles{&h.recipe}else{return;};
        let q=&model.spec;
        let (a,b,_)=line(self,q);
        let paint=ui.painter().with_clip_rect(self.view.rect);
        if a.distance(b)<1.{return;}
        let shadow=C::from_black_alpha(172);
        let thread=C::from_white_alpha(226);
        if matches!(q.kind,Kind::Radial|Kind::Diamond){
            let count=if q.kind==Kind::Radial{96}else{4};
            let mut shape=Vec::with_capacity(count+1);
            for i in 0..=count{
                let angle=i as f64*std::f64::consts::TAU/count as f64;
                shape.push(to_view(self,q.location(angle.cos(),angle.sin())));
            }
            if shape.iter().all(|p|p.is_finite()&&p.distance(a)<20000.)&&a.distance(b)<20000.{
                for (color,width) in [(shadow,2.),(thread,0.9)]{
                    paint.extend(Shape::dashed_line(&shape,Stroke::new(width,color),4.,4.));
                    paint.extend(Shape::dashed_line(&[a,to_view(self,q.axis)],Stroke::new(width,color),4.,4.));
                }
            }
        }
        paint.line_segment([a,b],Stroke::new(3.,shadow));paint.line_segment([a,b],Stroke::new(1.,thread));
        for (item,at) in control_points(self,q){
            if !self.view.rect.expand(12.).contains(at){continue;}
            let black=C::from_rgb(24,25,33);
            if matches!(item,Hit::Stop(stop)if Some(stop)==g.focus){
                let removing=g.drag.as_ref().is_some_and(|v|v.discard);
                paint.circle_filled(at,10.,if removing{C::RED}else{C::from_rgb(235,162,51)});
            }
            match item{
                Hit::Start|Hit::End=>{
                    paint.circle_filled(at,7.5,black);paint.circle(at,6.,if item==Hit::Start{C::WHITE}else{black},Stroke::new(1.,C::WHITE));
                }
                Hit::Stop(node)if node.mid=>{
                    paint.add(Shape::convex_polygon(vec![at-vec2(5.,0.),at-vec2(0.,5.),at+vec2(5.,0.),at+vec2(0.,5.)],C::WHITE,Stroke::new(1.,black)));
                }
                _=>{
                    let (color,size)=if let Hit::Stop(node)=item{(node.color(&q.ramp,self),11.)}else{(C::from_rgb(197,221,235),9.)};
                    let r=Rect::from_center_size(at,Vec2::splat(size));
                    paint.rect_filled(r.expand(1.),1.,black);
                    paint.rect(r,1.,color,Stroke::new(1.,C::WHITE),StrokeKind::Inside);
                }
            }
        }
    }
}
