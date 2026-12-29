//! Direct manipulation of a pattern cell inside the proof. Capture these
//! contacts separately from the primary UI pointer and canvas navigation.
//! Rebase on contact changes rather than accumulating per-event rotations.
use super::*;

#[derive(Clone,Copy)]
struct Basis([Point;3]);
impl Basis{
    fn read(q:&Spec)->Self{Self([q.start,q.end,q.axis])}
    fn write(self,q:&mut Spec){[q.start,q.end,q.axis]=self.0;}
}
#[derive(Clone,Copy)]
struct Finger{id:u64,start:Pos2,now:Pos2}
impl Finger{
    fn at(id:u64,pos:Pos2)->Self{Self{id,start:pos,now:pos}}
}

pub(super)struct Touch{
    original:Basis,
    base:Basis,
    preview:Rect,
    scale:f64,
    first:Finger,
    second:Option<Finger>,
}
impl Touch{
    fn rebase(&mut self,q:&Spec){
        self.base=Basis::read(q);
        self.first.start=self.first.now;
        if let Some(p)=&mut self.second{p.start=p.now;}
    }
    fn doc(&self,p:Pos2)->Point{
        let v=p-self.preview.min;
        Point{x:f64::from(v.x)/self.scale,y:f64::from(v.y)/self.scale}
    }
    fn apply(&mut self,q:&mut Spec){
        let (from,to,c,s)=if let Some(b)=self.second{
            let v=b.start-self.first.start;
            let u=b.now-self.first.now;
            // A near-zero span has no stable heading. Rebase on separation.
            if v.length()<9.{
                if u.length()>=9.{self.rebase(q);}
                return;
            }
            if u.length()<5.{return;}
            let span=self.base.0[0].distance(self.base.0[1]).max(1e-6);
            let factor=(f64::from(u.length())/f64::from(v.length())).clamp(0.01/span,1e6/span);
            let angle=f64::from(u.angle())-f64::from(v.angle());
            let (sin,cos)=angle.sin_cos();
            (self.doc(self.first.start+v*0.5),self.doc(self.first.now+u*0.5),factor*cos,factor*sin)
        }else{
            (self.doc(self.first.start),self.doc(self.first.now),1.,0.)
        };
        let moved=Basis(self.base.0.map(|p|{
            let x=p.x-from.x;let y=p.y-from.y;
            to.translated(c*x-s*y,s*x+c*y)
        }));
        if moved.0.iter().all(|p|p.x.is_finite()&&p.y.is_finite()&&p.x.abs()<1e8&&p.y.abs()<1e8){moved.write(q);}
    }
}
impl Panel{
    pub(super) fn frame_for_pattern(&mut self,rect:Rect,width:u32){
        if let Some(g)=&self.touch&&g.preview!=rect{self.cancel_pattern_gesture();}
        self.pattern_rect=(rect.is_positive()&&width!=0).then_some((rect,width));
    }
    pub(in crate::gradient) fn cancel_pattern_gesture(&mut self){
        if let Some(g)=self.touch.take(){g.original.write(&mut self.value.recipe.spec);self.dirty=true;}
    }
    pub(in crate::gradient) fn touch_pattern(&mut self,p:Pointer,pos:Pos2)->bool{
        if p.source!=Source::Finger{return self.touch.is_some();}
        if !matches!(self.value.recipe.spec.fill,Some(Material::Pattern(_)))||self.mode==Mode::Original{return false;}
        let Some((rect,width))=self.pattern_rect else{return false;};
        let Some(mut g)=self.touch.take()else{
            if p.phase!=Phase::Down||!rect.contains(pos)||self.tracking{return false;}
            let base=Basis::read(&self.value.recipe.spec);
            self.touch=Some(Touch{original:base,base,preview:rect,scale:f64::from(rect.width())/f64::from(width),
                first:Finger::at(p.id,pos),second:None});
            return true;
        };
        let q=&mut self.value.recipe.spec;
        if matches!(p.phase,Phase::Cancel|Phase::Leave){
            g.original.write(q);
            self.dirty=true;
            return true;
        }
        if p.phase==Phase::Down&&p.id!=g.first.id&&g.second.is_none()&&rect.contains(pos){
            g.second=Some(Finger::at(p.id,pos));
            g.rebase(q);
        }else if matches!(p.phase,Phase::Move|Phase::Up){
            let primary=g.first.id==p.id;
            if primary{g.first.now=pos;}
            else if let Some(f)=&mut g.second&&f.id==p.id{f.now=pos;}
            else{self.touch=Some(g);return true;}
            g.apply(q);
            self.dirty=true;
            if p.phase==Phase::Up{
                let Some(b)=g.second.take()else{return true;};
                if primary{g.first=b;}
                g.rebase(q);
            }
        }
        self.touch=Some(g);
        true
    }
}
