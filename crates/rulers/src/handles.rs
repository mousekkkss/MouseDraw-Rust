use super::*;
use super::geometry::V;
use std::f64::consts::FRAC_PI_4;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Handle{LineStart,LineEnd,Center,Rotate,Flatten,Scale}

#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Knob{
    pub handle:Handle,
    /// Actual document position on the guide.
    pub anchor:Point,
    /// Document position of the visible, clickable knob after edge avoidance.
    pub at:Point,
}

#[derive(Clone,Copy)]
pub(super) struct Drag{
    before:Settings,
    start:V,
    handle:Option<Handle>,
    pixel:f64,
    anchor:V,
    latched:Option<f64>,
}
impl Drag{
    fn angle(&mut self,d:V)->f64{
        let raw=d.angle();
        if !self.before.snap{return raw;}
        let step=(raw/FRAC_PI_4).round()*FRAC_PI_4;
        let held=self.latched.is_some_and(|q|(q-step).cos()>0.999);
        let limit=(if held{6.0_f64}else{3.5_f64}).to_radians();
        self.latched=((raw-step).abs()<=limit).then_some(step);
        self.latched.unwrap_or(raw)
    }
    fn update(&mut self,at:V)->Option<Guide>{
        let delta=at-self.start;
        let p=self.anchor+delta;
        let min=(self.pixel*4.).max(0.001);
        if delta.len()<self.pixel*0.05{return self.before.guide();}
        match self.handle{
            None=>{
                let r=delta.len();
                if r<min{return None;}
                let a=self.angle(delta);
                match self.before.tool{
                    Tool::Off=>None,
                    Tool::Line=>Some(Guide::Line(Line{
                        start:self.start.point(),end:(self.start+V::polar(a)*r).point()
                    })),
                    Tool::Ellipse=>Some(Guide::Ellipse(Ellipse{
                        center:self.start.point(),major:r as f32,minor:(r*0.6)as f32,angle:a as f32
                    })),
                }
            }
            Some(handle @ (Handle::LineStart|Handle::LineEnd))=>{
                let l=self.before.line?;
                let moving_start=handle==Handle::LineStart;
                let fixed=V::from(if moving_start{l.end}else{l.start});
                let radius=(p-fixed).len();
                if radius<min{return None;}
                let at=(fixed+V::polar(self.angle(p-fixed))*radius).point();
                Some(Guide::Line(if moving_start{Line{start:at,..l}}else{Line{end:at,..l}}))
            }
            Some(handle)=>{
                let mut e=self.before.ellipse?;
                let c=V::from(e.center);
                let v=p-c;
                match handle{
                    Handle::Center=>e.center=p.point(),
                    Handle::Rotate=>{
                        if v.len()<min{return None;}
                        // The rotation knob lies opposite the flatten knob,
                        // at the negative end of the minor axis.
                        e.angle=self.angle(v.orthogonal())as f32;
                    }
                    Handle::Scale=>{
                        let r=v.len().max(min)as f32;
                        e.minor=(r*(e.minor/e.major)).clamp(r*0.02,r);
                        e.major=r;
                    }
                    Handle::Flatten=>{
                        let t=v.dot(e.ring().axis.orthogonal())as f32;
                        e.minor=t.clamp(e.major*0.02,e.major);
                    }
                    Handle::LineStart|Handle::LineEnd=>return None,
                }
                Some(Guide::Ellipse(e))
            }
        }
    }
}

impl Rulers{
    /// Fixed screen-space hit targets. A leader from anchor to at can be
    /// drawn when the guide is tiny or a knob would otherwise be off-screen.
    pub fn handles(&self,view:Viewport)->Vec<Knob>{
        let Some(guide)=self.guide().filter(|_|view.valid())else{return Vec::new();};
        let mut result=Vec::with_capacity(4);
        let size=view.size();
        let gap=34.0_f64.min(size.0.min(size.1)*0.34);
        let inset=gap*0.45;
        let limit=|p:V|V(p.0.clamp(inset,size.0-inset),p.1.clamp(inset,size.1-inset));
        let mut place=|kind,anchor:V,at:V|{
            let wanted=view.screen(at);
            let origin=limit(wanted);
            let free=|v:V|result.iter().all(|k:&Knob|(view.screen(k.at.into())-v).len()>=gap-0.01);
            let mut best=origin;
            if !free(origin){
                let mut cost=f64::INFINITY;
                for n in 1..=3{
                    for dir in 0..16{
                        let v=limit(origin+V::polar(dir as f64*FRAC_PI_4*0.5)*(gap*n as f64));
                        let d=(v-wanted).len();
                        if d<cost&&free(v){cost=d;best=v;}
                    }
                }
            }
            result.push(Knob{handle:kind,anchor:anchor.point(),at:view.document(best).point()});
        };
        match guide{
            Guide::Line(l)=>{
                place(Handle::LineStart,l.start.into(),l.start.into());
                place(Handle::LineEnd,l.end.into(),l.end.into());
            }
            Guide::Ellipse(e)=>{
                let ring=e.ring();
                let tip=ring.center+ring.axis*f64::from(e.major);
                let short=ring.axis.orthogonal()*f64::from(e.minor);
                // Leave the rim clear for a stroke. Dragging still applies
                // the true radius change, independent of the display offset.
                let margin=(size.0.min(size.1)*43./450.).clamp(26.,76.)*f64::from(view.pixel());
                place(Handle::Center,ring.center,ring.center);
                place(Handle::Scale,tip,tip+ring.axis*margin);
                place(Handle::Rotate,ring.center-short,ring.center-short);
                place(Handle::Flatten,ring.center+short,ring.center+short);
            }
        }
        result
    }

    pub fn hit(&self,at:Point,view:Viewport)->Option<Knob>{
        if !V::from(at).valid(){return None;}
        let distance=|k:&Knob|(V::from(k.at)-V::from(at)).len();
        self.handles(view).into_iter().filter(|k|distance(k)<=14.*f64::from(view.pixel()))
            .min_by(|a,b|distance(a).total_cmp(&distance(b)))
    }
    pub fn adjusting(&self)->bool{self.drag.is_some()}
    pub fn moving(&self)->Option<Handle>{self.drag.and_then(|d|d.handle)}
    pub fn snapped_angle(&self)->Option<f32>{self.drag.and_then(|d|d.latched).map(|a|a as f32)}

    /// Returns true for an axis-setting gesture or a claimed handle only.
    /// Ordinary contact near a line is still an ink gesture.
    pub fn begin_adjust(&mut self,at:Point,view:Viewport)->bool{
        if self.suspended||self.drag.is_some()||self.state.tool==Tool::Off
            ||!view.valid()||!V::from(at).valid(){return false;}
        let knob=self.hit(at,view);
        if knob.is_none()&&!self.awaiting_axis(){return false;}
        self.drag=Some(Drag{before:self.state,start:at.into(),pixel:f64::from(view.pixel()),
            anchor:knob.map_or(at,|k|k.anchor).into(),handle:knob.map(|k|k.handle),latched:None});
        true
    }
    pub fn adjust(&mut self,at:Point)->bool{
        if !V::from(at).valid(){return false;}
        let Some(drag)=&mut self.drag else{return false;};
        let mut value=drag.before;
        if let Some(guide)=drag.update(at.into()){value.put(guide);}
        if !value.valid()||self.state==value{return false;}
        self.state=value;
        true
    }
    pub fn end_adjust(&mut self,at:Point)->bool{
        if !V::from(at).valid(){self.cancel_adjust();return false;}
        self.adjust(at);
        let Some(drag)=self.drag.take()else{return false;};
        let resolved=std::mem::replace(&mut self.state,drag.before);
        self.replace(resolved)
    }
    pub fn cancel_adjust(&mut self){
        if let Some(drag)=self.drag.take(){self.state=drag.before;}
    }
}
