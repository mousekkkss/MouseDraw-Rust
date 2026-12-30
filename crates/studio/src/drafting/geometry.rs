//! Editable geometry lives in paper coordinates. A live rectangle retains its
//! own local basis, so dragging a side after rotation fixes the opposite side.
use super::*;

pub(super) const MAX_NODES:usize=512;
const MAX_STEPS:usize=16384;

#[derive(Clone,Copy,Debug,PartialEq)]
pub(crate) struct Knot{
    pub at:Pos2,
    pub smooth:bool,
    pub handle:Option<Vec2>,
    /// A path shape can bow a single span without moving either node.
    pub rise:f32,
}
impl Knot{
    pub fn new(at:Pos2)->Self{Self{at,smooth:false,handle:None,rise:0.}}
}

#[derive(Clone,Copy,Debug,PartialEq)]
pub(super) struct Block{
    pub center:Pos2,
    pub size:Vec2,
    pub angle:f32,
}
impl Block{
    pub fn new(a:Pos2,b:Pos2)->Self{
        let r=Rect::from_two_pos(a,b);
        Self{center:r.center(),size:r.size(),angle:0.}
    }
    fn side(i:usize)->Vec2{
        [vec2(-1.,-1.),vec2(0.,-1.),vec2(1.,-1.),vec2(1.,0.),
            vec2(1.,1.),vec2(0.,1.),vec2(-1.,1.),vec2(-1.,0.)][i%8]
    }
    fn axis(self)->egui::emath::Rot2{egui::emath::Rot2::from_angle(self.angle)}
    pub fn handle(self,i:usize,pixel:f32)->Pos2{
        let q=match i{
            8=>Vec2::ZERO,
            9=>vec2(0.,-0.5*self.size.y-38.*pixel),
            _=>Self::side(i)*self.size*0.5,
        };
        self.center+self.axis()*q
    }
    pub fn drag(self,i:usize,delta:Vec2,pixel:f32)->Self{
        if i==8{return Self{center:self.center+delta,..self};}
        if i==9{
            let v=self.handle(9,pixel)+delta-self.center;
            if v.length()<pixel*2.{return self;}
            let angle=v.angle()+std::f32::consts::FRAC_PI_2;
            return Self{angle:(angle+std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)-std::f32::consts::PI,..self};
        }
        let sign=Self::side(i);
        let d=egui::emath::Rot2::from_angle(-self.angle)*delta;
        let size=(self.size+sign*d).max(Vec2::splat(pixel.max(0.005)));
        Self{center:self.center+self.axis()*(sign*(size-self.size)*0.5),size,..self}
    }
}

#[derive(Clone,Copy,Debug,PartialEq)]
pub(crate) struct Bow{pub a:Pos2,pub b:Pos2,pub rise:f32}
impl Bow{
    fn normal(self)->Vec2{let a=(self.b-self.a).normalized();vec2(-a.y,a.x)}
    pub fn mid(self)->Pos2{self.a.lerp(self.b,0.5)+self.normal()*self.rise}
    pub fn drag(self,i:usize,delta:Vec2)->Self{
        match i{
            0=>Self{a:self.a+delta,..self},
            1=>Self{b:self.b+delta,..self},
            _=>Self{rise:(self.rise+delta.dot(self.normal())).clamp(-131072.,131072.),..self},
        }
    }
    fn flatten(self,tol:f32,budget:usize)->Vec<Pos2>{
        let half=f64::from(self.a.distance(self.b))*0.5;
        let h=f64::from(self.rise);
        if budget<2||half<1e-5||h.abs()<f64::from(tol)*0.2{return vec![self.a,self.b];}
        let c=(h*h-half*half)/(2.*h);
        let radius=c.hypot(half);
        let arc=-4.*(h/half).atan();
        let segments=((arc.abs()*(radius/(8.*f64::from(tol))).sqrt()).ceil()as usize)
            .clamp(2,budget.min(MAX_STEPS-2)&!1usize).next_multiple_of(2);
        let mut out=Vec::with_capacity(segments+1);
        let o=self.a.lerp(self.b,0.5);
        let axis=(self.b-self.a).normalized();
        let normal=vec2(-axis.y,axis.x);
        out.push(self.a);
        for i in 1..segments{
            if 2*i==segments{out.push(self.mid());continue;}
            // Rotate in the chord basis, avoiding precision loss from
            // subtracting two far-away absolute centres in a shallow arc.
            let t=arc*i as f64/segments as f64;
            let (s,co)=t.sin_cos();
            let x= -half*co+c*s;
            let y=c*(1.-co)-half*s;
            out.push(o+axis*(x as f32)+normal*(y as f32));
        }
        out.push(self.b);
        out
    }
}

#[derive(Clone,Copy,Debug,PartialEq)]
pub(super) struct Ring{pub center:Pos2,pub rim:Pos2}
impl Ring{
    pub fn drag(self,i:usize,delta:Vec2)->Self{
        Self{center:if i==0{self.center+delta}else{self.center},rim:self.rim+delta}
    }
    fn flatten(self,tol:f32)->Vec<Pos2>{
        let axis=self.rim-self.center;
        let steps=((std::f32::consts::PI*(axis.length()/(2.*tol)).sqrt()).ceil()as usize)
            .clamp(12,MAX_STEPS-4).next_multiple_of(4);
        let mut result=Vec::with_capacity(steps+1);
        result.push(self.rim);
        for i in 1..steps{
            let r=std::f32::consts::TAU*i as f32/steps as f32;
            result.push(self.center+egui::emath::Rot2::from_angle(r)*axis);
        }
        result.push(self.rim);
        result
    }
}

#[derive(Clone,Debug,Default,PartialEq)]
pub(crate) struct Draft{
    pub nodes:Vec<Knot>,
    pub closed:bool,
    pub locked:bool,
    pub(super) block:Option<Block>,
    pub bow:Option<Bow>,
    pub(super) ring:Option<Ring>,
    pub sensors:Vec<InkPoint>,
}
impl Draft{
    pub fn anchor(&self)->Option<Pos2>{
        self.nodes.first().map(|p|p.at).or_else(||self.block.map(|r|r.handle(0,1.)))
            .or_else(||self.bow.map(|b|b.a)).or_else(||self.ring.map(|c|c.rim))
    }
    pub fn span(&self,i:usize)->Bow{
        Bow{a:self.nodes[i].at,b:self.nodes[(i+1)%self.nodes.len()].at,rise:self.nodes[i].rise}
    }
    pub fn same_outline(&self,other:&Self)->bool{
        self.nodes==other.nodes&&self.closed==other.closed&&self.block==other.block&&
            self.ring==other.ring&&self.bow==other.bow
    }
    pub fn tangent(&self,i:usize)->Vec2{
        let n=self.nodes.len();
        let knot=self.nodes[i];
        if !knot.smooth||n<2{return Vec2::ZERO;}
        if let Some(v)=knot.handle{return v;}
        let a=if i>0{self.nodes[i-1].at}else if self.closed{self.nodes[n-1].at}else{knot.at};
        let b=if i+1<n{self.nodes[i+1].at}else if self.closed{self.nodes[0].at}else{knot.at};
        let length=a.distance(knot.at).min(b.distance(knot.at));
        if length<0.0001{return (b-a)/3.;}
        (b-a).normalized()*(length/3.)
    }
    pub fn points(&self,tol:f32)->Vec<Pos2>{
        let tol=tol.clamp(0.002,2.);
        if let Some(r)=self.block{return [0,2,4,6,0].map(|i|r.handle(i,1.)).to_vec();}
        if let Some(b)=self.bow{return b.flatten(tol,MAX_STEPS-1);}
        if let Some(c)=self.ring{return c.flatten(tol);}
        let n=self.nodes.len();
        if n==0{return vec![];}
        let mut out=vec![self.nodes[0].at];
        if n<2{return out;}
        let closed=self.closed&&n>=3;
        let steps=n-1+usize::from(closed);
        for i in 0..steps{
            let j=(i+1)%n;
            let a=self.nodes[i].at;
            let b=self.nodes[j].at;
            let c=a+self.tangent(i);
            let d=b-self.tangent(j);
            let budget=MAX_STEPS-(steps-i);
            if self.nodes[i].rise.abs()>0.0001{
                let spare=budget.saturating_sub(out.len());
                out.extend(self.span(i).flatten(tol,spare).into_iter().skip(1));
            }else{
                flatten([a,c,d,b],tol*tol,budget,0,&mut out);
            }
        }
        out
    }
}

fn flatten([a,b,c,d]:[Pos2;4],limit:f32,budget:usize,depth:u8,out:&mut Vec<Pos2>){
    let chord=d-a;
    let distance=|p:Pos2|{
        let v=p-a;
        let t=(v.dot(chord)/chord.length_sq().max(1e-10)).clamp(0.,1.);
        (v-chord*t).length_sq()
    };
    if depth>=13||out.len()+1>=budget||distance(b).max(distance(c))<=limit{
        out.push(d);
        return;
    }
    let ab=a.lerp(b,0.5);
    let bc=b.lerp(c,0.5);
    let cd=c.lerp(d,0.5);
    let ac=ab.lerp(bc,0.5);
    let bd=bc.lerp(cd,0.5);
    let m=ac.lerp(bd,0.5);
    flatten([a,ab,ac,m],limit,budget-1,depth+1,out);
    flatten([m,bd,cd,d],limit,budget,depth+1,out);
}
