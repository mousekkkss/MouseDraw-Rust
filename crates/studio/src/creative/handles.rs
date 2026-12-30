use super::*;
use crate::guides::Preferences;
use egui::Painter;

#[derive(Clone,Copy,PartialEq,Eq)]
pub(super) enum Target{Move,Rotate,Lock,Node(usize),Pitch}
#[derive(Clone,Copy)]
pub(super) struct Grip{
    pub which:Target,
    pub at:Pos2,
    pub anchor:Pos2,
}
pub(super) struct Drag{
    pub first:Pointer,
    pub kind:Target,
    pub initial:Pos2,
    pub current:Pos2,
    pub origin:Pos2,
    pub view:View,
    pub angle:f32,
    pub point:Option<Ruler>,
    pub prefs:Preferences,
}
fn project_to_edge(q:Pos2,frame:Rect)->Pos2{
    if frame.contains(q){return q}
    let v=q-frame.center();
    let x=frame.width()*0.5/v.x.abs().max(1e-5);
    let y=frame.height()*0.5/v.y.abs().max(1e-5);
    frame.center()+v*x.min(y)
}
impl Creative{
    pub(super) fn handle(&mut self,kind:Target,anchor:Pos2,bounds:Rect){
        if !bounds.is_positive()||!anchor.is_finite(){return}
        let target=project_to_edge(anchor,bounds);
        let mut at=target;
        let crowded=|p:Pos2|self.handles.iter().any(|h|h.at.distance(p)<34.);
        if crowded(at){
            'outer:for r in [37.,53.,75.,104.]{
                for k in 0..12{
                    let p=bounds.clamp(target+Vec2::angled(TAU*k as f32/12.)*r);
                    if !crowded(p){at=p;break 'outer;}
                }
            }
        }
        self.handles.push(Grip{which:kind,at,anchor});
    }
    fn restore_grip(&mut self,drag:&Drag){
        if let (Some(space),Some(rule))=(&mut self.space,&drag.point){*space.rule_mut()=rule.clone()}
    }
}
fn adjust_grid(space:&mut Space,drag:&Drag,position:Pos2,shift:bool){
    let Some(before)=&drag.point else{return};
    let from=doc(drag.view.document(drag.initial));
    let to=doc(drag.view.document(position));
    let delta=(to-from)*if space.fine{0.2}else{1.};
    let center=before.points[0];
    match drag.kind{
        Target::Pitch=>{
            let dir=before.directions(before.grid_origin()).into_iter().flatten().next().unwrap_or(Point::new(1.,0.));
            let len=before.spacing+delta.dot(dir);
            space.set_spacing(if shift{(len/5.).round()*5.}else{len});
        }
        Target::Node(i)=>{
            let target=before.points[i]+delta;
            let mut next=before.clone();
            if next.kind==Kind::Isometric&&i!=0{
                let a=before.points[i]-center;
                let b=target-center;
                if a.norm()<1e-5||b.norm()<1e-5{return}
                let mut turn=b.y.atan2(b.x)-a.y.atan2(a.x);
                let stop=(turn.to_degrees()/15.).round()*15.;
                if shift||(space.align&&(turn.to_degrees()-stop).abs()<2.){turn=stop.to_radians()}
                let (s,c)=turn.sin_cos();
                for p in &mut next.points[1..]{
                    let q=*p-center;
                    *p=center+Point::new(c*q.x-s*q.y,s*q.x+c*q.y);
                }
            }else if next.change(i,target,shift).is_err(){return}
            if next.valid(){*space.rule_mut()=next;}
        }
        _=>{}
    }
}

impl Desk{
    pub(crate) fn creative_dragging(&self)->bool{self.creative.drag.is_some()}
    pub(crate) fn creative_abort_drag(&mut self)->bool{
        let Some(drag)=self.creative.drag.take()else{return false};
        if drag.point.is_some(){self.creative.restore_grip(&drag)}
        else{self.aids.restore_preferences(drag.prefs);}
        self.context.request_repaint();
        true
    }
    pub(crate) fn creative_pointer(&mut self,p:Pointer,position:Pos2)->bool{
        if self.creative.drag.is_some(){
            let drag=self.creative.drag.as_ref().unwrap();
            if (drag.first.source,drag.first.id)!=(p.source,p.id){
                if drag.first.source==Source::Finger&&p.phase==Phase::Down{
                    let start=(drag.first,drag.initial);
                    self.creative_abort_drag();
                    if p.source==Source::Finger{
                        self.gesture(start.0,start.1);
                        self.gesture(p,position);
                        return true
                    }
                    return false
                }
                return true
            }
            if !self.creative_active()||self.creative.owner!=Some((self.projects.current.key,self.editor.doc().dimensions()))
                ||matches!(p.phase,Phase::Cancel|Phase::Leave)||!position.is_finite(){
                self.creative_abort_drag();
                return true
            }
            if !matches!(p.phase,Phase::Move|Phase::Up){return true}
            let d=self.creative.drag.as_mut().unwrap();
            d.current=position;
            let screen=|p|d.view.document(p);
            match d.kind{
                Target::Lock=>{
                    if p.phase==Phase::Up&&d.initial.distance(position)<9.{self.creative.axis_lock=true;}
                }
                Target::Rotate=>{
                    let start=screen(d.initial)-d.origin;
                    let now=screen(position)-d.origin;
                    if start.length_sq()>1e-6&&now.length_sq()>1e-6{
                        let mut angle=d.angle+(now.angle()-start.angle()).to_degrees();
                        let exact=(angle/15.).round()*15.;
                        if self.raw.modifiers.shift||(angle-exact).abs()<1.8{angle=exact}
                        let mut prefs=d.prefs.clone();
                        prefs.angle=angle.rem_euclid(360.);
                        self.aids.restore_preferences(prefs);
                    }
                }
                Target::Move=>{
                    let point=d.origin+(screen(position)-screen(d.initial));
                    let mut prefs=d.prefs.clone();
                    prefs.symmetry_origin=Some([point.x/d.view.size.x,point.y/d.view.size.y]);
                    self.aids.restore_preferences(prefs);
                }
                _=>if let Some(space)=&mut self.creative.space{
                    adjust_grid(space,d,position,self.raw.modifiers.shift)
                }
            }
            if p.phase==Phase::Up{self.creative.drag=None;}
            self.context.request_repaint();
            return true
        }
        if !self.creative_active()||self.focus||p.phase!=Phase::Down||!self.in_canvas(position)
            ||self.drafting.captured()||self.input.ruler_drag.is_some()
            ||self.input.contact.is_some()||self.input.ui.is_some()||self.tracing.adjusting()
            ||self.creative.owner!=Some((self.projects.current.key,self.editor.doc().dimensions())){return false}
        let reach=if p.source==Source::Finger{21.}else{16.};
        let Some(grip)=self.creative.handles.iter()
            .filter(|g|g.at.distance(position)<=reach)
            .min_by(|a,b|a.at.distance_sq(position).total_cmp(&b.at.distance_sq(position))).copied()else{return false};
        let point=if matches!(grip.which,Target::Pitch|Target::Node(_)){
            let Some(space)=&self.creative.space else{return false};
            if space.rule().locked{return false}
            Some(space.rule().clone())
        }else{
            if self.creative.axis_lock||self.shell.options.symmetry==Symmetry::None{return false}
            None
        };
        let prefs=self.aids.preferences().clone();
        self.creative.drag=Some(Drag{first:p,kind:grip.which,initial:position,current:position,view:self.view,
            angle:prefs.angle,origin:origin(&self.view,&prefs),prefs,point});
        self.context.request_repaint();
        true
    }

    pub(super) fn grips(&mut self,p:&Painter){
        let v=self.view;
        let mut room=v.rect.shrink(23.);
        room.min.y=room.min.y.max(131.);
        if self.shell.layer_strip&&self.shell.options.rail{
            if self.controls.left_handed{room.min.x+=70.;}else{room.max.x-=70.;}
        }
        if !room.is_positive(){return}
        let sym=self.shell.options.symmetry;
        let prefs=self.aids.preferences();
        if sym!=Symmetry::None&&prefs.symmetry_axis&&!self.creative.axis_lock{
            let at=origin(&v,prefs);
            let p0=v.screen(at);
            let angle=prefs.angle.to_radians()+if sym.base()==Symmetry::X{FRAC_PI_2}else{0.};
            let dir=(v.screen(at+Vec2::angled(angle)*(120./v.zoom))-p0).normalized();
            let reach=(room.width().min(room.height())*0.31).clamp(52.,155.);
            self.creative.handle(Target::Move,p0,room);
            self.creative.handle(Target::Rotate,p0+dir*reach,room);
            self.creative.handle(Target::Lock,p0-dir*(reach*0.63),room);
        }
        if let Some(space)=&self.creative.space&& !space.rule().locked{
            let r=space.rule();
            let mut targets=[Pos2::ZERO;4];
            let n=r.points.len().min(4);
            for (out,&q) in targets.iter_mut().zip(&r.points){*out=v.screen(at(q))}
            let first=r.grid_origin();
            let along=r.directions(first).into_iter().flatten().next().unwrap_or(Point::new(1.,0.));
            let pitch=v.screen(at(first+along*r.spacing.max(49./v.zoom as f64)));
            for (i,q) in targets.into_iter().enumerate().take(n){
                self.creative.handle(Target::Node(i),q,room);
            }
            self.creative.handle(Target::Pitch,pitch,room);
        }
        for &grip in &self.creative.handles{
            let active=self.creative.drag.as_ref().is_some_and(|d|d.kind==grip.which);
            let c=match grip.which{Target::Node(_)|Target::Pitch=>BLUE,_=>C::from_rgb(105,100,230)};
            let center=grip.at;
            if center.distance(grip.anchor)>5.{
                let d=grip.anchor-center;
                p.line_segment([center,center+d.normalized()*d.length().min(42.)],Stroke::new(1.,c));
            }
            let radius=if active{15.}else{12.};
            p.circle_filled(center+vec2(0.,1.5),radius+1.,C::from_black_alpha(60));
            p.circle(center,radius,if active{c}else{BASE},Stroke::new(1.5,C::WHITE));
            let icon=match grip.which{
                Target::Move=>Some(Icon::Move),Target::Lock=>Some(Icon::Lock),Target::Rotate=>Some(Icon::RotateCw),
                Target::Pitch=>Some(Icon::Ruler),Target::Node(_)=>None,
            };
            if let Some(icon)=icon{
                p.text(center,Align2::CENTER_CENTER,char::from(icon),FontId::new(14.,egui::FontFamily::Name("lucide".into())),TEXT);
            }else if let Target::Node(index)=grip.which{
                p.text(center,Align2::CENTER_CENTER,format!("{}",index+1),FontId::proportional(12.5),TEXT);
            }
        }
    }
}
