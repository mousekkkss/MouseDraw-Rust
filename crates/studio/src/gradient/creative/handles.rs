use super::*;

#[derive(Clone,Copy,PartialEq,Eq)]
pub(super)enum Action{None,Apply,Cancel}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Knob{Start,End,Pan,Shift,Stop(usize),Cancel,Accept,Solid,New}
#[derive(Clone,Copy)]
struct Pin{kind:Knob,anchor:Pos2,at:Pos2}
pub(super)struct Drag{
    pub(super) before:Model,
    pointer:Pointer,
    kind:Knob,
    start:Pos2,
    first:Pos2,
    original_t:f64,
    moved:bool,
}

fn line(v:&crate::View,m:&Model)->(Pos2,Pos2){
    (v.screen(display(m.a)),v.screen(display(m.b)))
}
fn project(a:Pos2,b:Pos2,q:Pos2)->f32{
    let d=b-a;
    ((q-a).dot(d)/d.length_sq().max(1e-8)).clamp(0.,1.)
}
fn endpoints(m:&Model,at_end:bool)->Option<usize>{
    let end=at_end!=m.reverse;
    if end{m.ramp.colors.iter().rposition(|c|c.stop.at>=1.-1e-5)}
    else{m.ramp.colors.iter().position(|c|c.stop.at<=1e-5)}
}
fn pins(v:&crate::View,m:&Model)->Vec<Pin>{
    if !m.placed||v.rect.width()<50.||v.rect.height()<50.{return Vec::new();}
    let (bar,s)=panel::layout(v.rect);
    let safe=v.rect.shrink(13.*s);
    let mut pins:Vec<Pin>=vec![];
    let mut add=|kind,anchor:Pos2|{
        let mut q=safe.clamp(anchor);
        if bar.expand(12.*s).contains(q){q.y=bar.bottom()+17.*s;}
        let occupied=|p:Pos2|pins.iter().rev().take(40).any(|x|x.at.distance_sq(p)<(14.*s).powi(2));
        if occupied(q){
            for j in 0..32{
                let offset=Vec2::angled((j%8)as f32*std::f32::consts::FRAC_PI_4);
                let alt=safe.clamp(q+offset*(18.*s*(j/8+1)as f32));
                if !occupied(alt)&&!bar.expand(12.*s).contains(alt){q=alt;break;}
            }
        }
        pins.push(Pin{kind,at:q,anchor});
    };
    let (a,b)=line(v,m);
    let axis=(b-a).normalized();
    if m.style==Style::Solid{
        let center=a.lerp(b,0.5);
        add(Knob::Solid,center);
        add(Knob::Cancel,center-vec2(27.*s,0.));
        add(Knob::Accept,center+vec2(27.*s,0.));
        return pins;
    }
    add(Knob::Start,a);
    add(Knob::End,b);
    add(Knob::Cancel,a-axis*(19.*s));
    add(Knob::Accept,b+axis*(19.*s));
    if m.style==Style::Pattern{add(Knob::Shift,v.screen(m.center()));}
    else{
        for (i,c) in m.ramp.colors.iter().enumerate(){
            let u=c.stop.at as f32;
            if u>1e-5&&u<1.-1e-5{
                add(Knob::Stop(i),a.lerp(b,if m.reverse{1.-u}else{u}));
            }
        }
    }
    pins
}
fn hit(v:&crate::View,m:&Model,pos:Pos2,source:Source)->Knob{
    if !m.placed{return Knob::New;}
    let (_,s)=panel::layout(v.rect);
    let r=if source==Source::Finger{16.*s}else{(10.*s).max(8.)};
    if let Some(item)=pins(v,m).into_iter().filter(|k|k.at.distance_sq(pos)<=r*r)
        .min_by(|a,b|a.at.distance_sq(pos).total_cmp(&b.at.distance_sq(pos))){
        return item.kind;
    }
    let (a,b)=line(v,m);
    if m.style!=Style::Solid&&a.lerp(b,project(a,b,pos)).distance(pos)<8.*s{
        Knob::Pan
    }else{Knob::New}
}

impl Desk{
    pub(crate) fn creative_fill_touch(&mut self,p:Pointer,at:Pos2)->bool{
        let Some(sheet)=&self.gradient.creative else{return false;};
        if p.source!=Source::Finger||p.phase!=Phase::Down||sheet.captured(){return false;}
        if sheet.popup==Popup::None&&hit(&self.view,&sheet.model,at,p.source)==Knob::New{return false;}
        self.creative_fill_pointer(p,at)
    }
}
impl Drag{
    fn update(&mut self,d:&Desk,at:Pos2,m:&mut Model){
        self.moved|=at.distance_sq(self.first)>3.2*3.2;
        if !self.moved{return;}
        let target=d.view.document(at);
        let delta=target-self.start;
        let prior=&self.before;
        let shift=|p:Point|p.translated(f64::from(delta.x),f64::from(delta.y));
        match self.kind{
            Knob::New if m.style==Style::Solid=>{
                let half=(display(prior.b)-display(prior.a))*0.5;
                m.a=point(target-half);m.b=point(target+half);
            }
            k @ (Knob::New|Knob::Start|Knob::End)=>{
                let (mut a,mut b)=match k{
                    Knob::New=>(point(self.start),point(target)),
                    Knob::Start=>(shift(prior.a),prior.b),
                    _=>(prior.a,shift(prior.b)),
                };
                if d.raw.modifiers.shift{
                    let snap=|base:Point,q:Point|{
                        let r=base.distance(q);
                        let step=std::f64::consts::FRAC_PI_4;
                        let angle=((q.y-base.y).atan2(q.x-base.x)/step).round()*step;
                        base.translated(angle.cos()*r,angle.sin()*r)
                    };
                    if k==Knob::Start{a=snap(b,a);}else{b=snap(a,b);}
                }
                if a.distance(b)*f64::from(d.view.zoom)<1.{return;}
                if k==Knob::New{m.shifted=Vec2::ZERO;}
                m.a=a;m.b=b;m.placed=true;
            }
            Knob::Solid|Knob::Pan=>{m.a=shift(prior.a);m.b=shift(prior.b);}
            Knob::Shift=>m.shifted=prior.shifted+delta,
            Knob::Stop(i)=>{
                let (a,b)=line(&d.view,prior);
                // The hit area is larger than the dot, and overlapping
                // pins can be drawn off the line. Use displacement from
                // pointer-down, not the absolute position of the finger.
                let direction=b-a;
                let offset=f64::from((at-self.first).dot(direction)/direction.length_sq().max(1e-8));
                let t=self.original_t+if prior.reverse{-offset}else{offset};
                self.kind=Knob::Stop(m.move_color(i,t.clamp(0.00002,0.99998)));
            }
            _=>{}
        }
    }
}
impl Sheet{
    pub(super) fn pointer(&mut self,d:&mut Desk,p:Pointer,at:Pos2)->Option<Action>{
        if let Some(mut g)=self.grab.take(){
            if (g.pointer.source,g.pointer.id)!=(p.source,p.id){
                if g.pointer.source==Source::Finger&&p.phase==Phase::Down{
                    self.model=g.before;self.queued=true;
                    if p.source==Source::Finger{d.gesture(g.pointer,g.first);d.gesture(p,at);return Some(Action::None);}
                    return None;
                }
                self.grab=Some(g);return Some(Action::None);
            }
            if matches!(p.phase,Phase::Cancel|Phase::Leave)||!at.is_finite()||!self.target.matches(d){
                self.model=g.before;self.queued=true;
                return Some(Action::None);
            }
            if matches!(p.phase,Phase::Move|Phase::Up){g.update(d,at,&mut self.model);}
            d.timing.control();
            if p.phase!=Phase::Up{
                self.queued|=g.moved&&!matches!(g.kind,Knob::Accept|Knob::Cancel);
                self.grab=Some(g);
                return Some(Action::None);
            }
            if !g.moved{
                match g.kind{
                    Knob::Cancel=>return Some(Action::Cancel),
                    Knob::Accept=>return Some(Action::Apply),
                    Knob::Solid=>self.popup=Popup::Colors(None),
                    Knob::Start|Knob::End if self.model.style.gradient()=>{
                        let end=g.kind==Knob::End;
                        let id=endpoints(&self.model,end);
                        if let Some(i)=id{self.popup=Popup::Colors(Some(i));}else{
                            let t=if end!=self.model.reverse{1.}else{0.};
                            self.insert(d,t);
                        }
                    }
                    Knob::Stop(i)=>self.popup=Popup::Colors(Some(i)),
                    Knob::Pan if self.model.style.gradient()=>{
                        let (a,b)=line(&d.view,&self.model);
                        let u=project(a,b,at)as f64;
                        self.insert(d,if self.model.reverse{1.-u}else{u});
                    }
                    Knob::New if self.model.style==Style::Solid=>{
                        let half=(display(g.before.b)-display(g.before.a))*0.5;
                        self.model.a=point(g.start-half);self.model.b=point(g.start+half);
                    }
                    _=>{}
                }
            }
            self.changed(g.before);
            self.queued|=g.moved;
            return Some(Action::None);
        }
        if p.phase!=Phase::Down||self.committing||!d.in_canvas(at)||d.input.space||d.raw.modifiers.alt||
            d.input.contact.is_some()||p.buttons&6!=0||d.edits.modal(){return None;}
        if self.popup!=Popup::None{
            if d.context.memory(|m|m.any_popup_open()){return None;}
            self.popup=Popup::None;return Some(Action::None);
        }
        let kind=hit(&d.view,&self.model,at,p.source);
        if kind==Knob::New&&!d.view.hit(at){return None;}
        let original_t=if let Knob::Stop(i)=kind{self.model.ramp.colors[i].stop.at}else{0.};
        self.grab=Some(Drag{before:self.model.clone(),pointer:p,kind,start:d.view.document(at),first:at,original_t,moved:false});
        d.input.hover=None;
        d.raw.events.push(egui::Event::PointerGone);
        d.timing.control();
        Some(Action::None)
    }
    fn insert(&mut self,d:&Desk,t:f64){
        match self.model.insert_color(d,t){
            Ok(i)=>self.popup=Popup::Colors(Some(i)),
            Err(e)=>self.warning=e,
        }
    }
    pub(in crate::gradient) fn draw(&self,d:&Desk,ui:&Ui){
        let m=&self.model;
        if !m.placed||self.committing{return;}
        let v=&d.view;
        let p=ui.painter().with_clip_rect(v.rect);
        let (_,s)=panel::layout(v.rect);
        let (a,b)=line(v,m);
        let dark=C::from_black_alpha(175);
        let rim=C::from_white_alpha(221);
        if m.style!=Style::Solid{
            p.line_segment([a,b],Stroke::new(s*2.3,dark));
            p.line_segment([a,b],Stroke::new(s,rim));
        }
        if matches!(m.style,Style::Radial|Style::Angle){
            let radius=a.distance(b);
            if radius<30000.{
                p.circle_stroke(a,radius,Stroke::new(s*1.7,C::from_black_alpha(60)));
                p.circle_stroke(a,radius,Stroke::new(s*0.85,C::from_white_alpha(172)));
            }
        }
        if m.style==Style::Pattern{
            let mid=v.screen(m.center());
            let n=(b-a)*0.5;
            let tile=m.pattern.as_ref().unwrap();
            let h=vec2(-n.y,n.x)*(tile.height as f32/tile.width.max(1)as f32);
            let plane=vec![mid-n-h,mid+n-h,mid+n+h,mid-n+h];
            p.add(Shape::closed_line(plane,Stroke::new(s,C::from_white_alpha(139))));
        }
        for pin in pins(v,m){
            let q=pin.at;
            if pin.at!=pin.anchor{p.line_segment([pin.anchor,q],Stroke::new(s,rim));}
            let active=self.grab.as_ref().is_some_and(|g|g.kind==pin.kind);
            if matches!(pin.kind,Knob::Cancel|Knob::Accept|Knob::Shift){
                p.circle(q,7.5*s,if active{panel::BLUE}else{C::WHITE},Stroke::new(s*0.85,dark));
                let stroke=Stroke::new(s*1.3,C::from_gray(40));
                if pin.kind==Knob::Accept{
                    p.add(Shape::line(vec![q+vec2(-3.6,0.)*s,q+vec2(-1.,2.7)*s,q+vec2(3.6,-2.6)*s],stroke));
                }else{
                    let (u,v)=if pin.kind==Knob::Shift{(vec2(4.5,0.),vec2(0.,4.5))}else{(vec2(3.,3.),vec2(-3.,3.))};
                    for v in [u,v]{p.line_segment([q-v*s,q+v*s],stroke);}
                }
            }else{
                let color=match pin.kind{
                    Knob::Stop(i)=>rgb(m.ramp.colors[i].value()),
                    Knob::Solid=>rgb(m.solid),
                    _ if m.style==Style::Pattern=>C::WHITE,
                    _=>{
                        let end=pin.kind==Knob::End;
                        endpoints(m,end).and_then(|i|m.ramp.colors.get(i))
                            .or_else(||if end!=m.reverse{m.ramp.colors.last()}else{m.ramp.colors.first()})
                            .map_or(C::WHITE,|c|rgb(c.value()))
                    }
                };
                let r=if pin.kind==Knob::Solid{10.}else if active{7.}else{5.};
                p.circle(q,(r+0.9)*s,C::WHITE,Stroke::new(s*0.9,dark));
                p.circle_filled(q,(r-0.7)*s,color);
            }
        }
    }
}
