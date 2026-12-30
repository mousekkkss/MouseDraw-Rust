use super::*;
use std::ops::{Add,Sub,Mul};

/// Document position in pixels, x right and y down.
pub type Point=[f32;2];

/// Double precision for nearly flat ellipses, long lines and repeated turns.
#[derive(Clone,Copy,Debug,Default,PartialEq)]
pub(super) struct V(pub f64,pub f64);
impl From<Point> for V{
    fn from(p:Point)->Self{Self(f64::from(p[0]),f64::from(p[1]))}
}
impl From<InkPoint> for V{
    fn from(p:InkPoint)->Self{[p.x,p.y].into()}
}
impl Add for V{type Output=Self;fn add(self,b:Self)->Self{Self(self.0+b.0,self.1+b.1)}}
impl Sub for V{type Output=Self;fn sub(self,b:Self)->Self{Self(self.0-b.0,self.1-b.1)}}
impl Mul<f64> for V{type Output=Self;fn mul(self,t:f64)->Self{Self(self.0*t,self.1*t)}}
impl V{
    pub fn point(self)->Point{[self.0 as f32,self.1 as f32]}
    pub fn valid(self)->bool{self.0.abs()<=1_048_576.&&self.1.abs()<=1_048_576.}
    pub fn dot(self,b:Self)->f64{self.0*b.0+self.1*b.1}
    pub fn orthogonal(self)->Self{Self(-self.1,self.0)}
    pub fn len(self)->f64{self.dot(self).sqrt()}
    pub fn unit(self)->Self{self*(1./self.len().max(1e-12))}
    pub fn angle(self)->f64{self.1.atan2(self.0)}
    pub fn polar(t:f64)->Self{let(s,c)=t.sin_cos();Self(c,s)}
}

#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Line{
    pub start:Point,
    pub end:Point,
}
impl Line{
    pub fn valid(self)->bool{
        V::from(self.start).valid()&&V::from(self.end).valid()&&self.length()>=0.001
    }
    pub fn length(self)->f32{self.delta().len()as f32}
    pub(super) fn delta(self)->V{V::from(self.end)-V::from(self.start)}
}

#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Ellipse{
    pub center:Point,
    /// Major and minor radii in document pixels.
    pub major:f32,
    pub minor:f32,
    /// Clockwise angle of the major axis in radians.
    pub angle:f32,
}
impl Ellipse{
    pub fn valid(self)->bool{
        V::from(self.center).valid()&&self.angle.is_finite()&&(0.001..=1_048_576.).contains(&self.major)
            &&self.minor<=self.major&&self.minor>=self.major*0.02
    }
    pub fn at(self,phase:f32)->Point{
        self.ring().at(f64::from(phase),f64::from(self.major)).point()
    }
    pub(super) fn ring(self)->Ring{
        Ring{center:self.center.into(),axis:V::polar(self.angle.into()),ratio:f64::from(self.minor)/f64::from(self.major)}
    }
}

#[derive(Clone,Copy,Debug)]
pub(super) struct Ring{pub center:V,pub axis:V,pub ratio:f64}
impl Ring{
    pub fn local(self,p:V)->V{
        let r=p-self.center;
        V(r.dot(self.axis),r.dot(self.axis.orthogonal())/self.ratio)
    }
    pub fn at(self,t:f64,r:f64)->V{
        let (s,c)=t.sin_cos();
        self.center+self.axis*(r*c)+self.axis.orthogonal()*(r*self.ratio*s)
    }
    pub fn tangent(self,t:f64)->V{
        let (s,c)=t.sin_cos();
        self.axis*(-s)+self.axis.orthogonal()*(self.ratio*c)
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub enum Guide{Line(Line),Ellipse(Ellipse)}
impl Guide{
    pub fn center(self)->Point{
        match self{
            Self::Line(l)=>(V::from(l.start)+l.delta()*0.5).point(),
            Self::Ellipse(e)=>e.center,
        }
    }
    pub fn angle(self)->f32{
        match self{Self::Line(l)=>l.delta().angle()as f32,Self::Ellipse(e)=>e.angle}
    }
    pub(super) fn translated(self,delta:Point)->Self{
        let d=V::from(delta);
        let add=|p:Point|(V::from(p)+d).point();
        match self{
            Self::Line(l)=>Self::Line(Line{start:add(l.start),end:add(l.end)}),
            Self::Ellipse(e)=>Self::Ellipse(Ellipse{center:add(e.center),..e}),
        }
    }
    pub(super) fn rotated(self,angle:f32)->Self{
        match self{
            Self::Line(l)=>{
                let c=V::from(self.center());
                let a=V::polar(f64::from(angle))*(l.delta().len()*0.5);
                Self::Line(Line{start:(c-a).point(),end:(c+a).point()})
            }
            Self::Ellipse(e)=>Self::Ellipse(Ellipse{angle,..e}),
        }
    }
}

/// Orthographic viewport. Supply the document coordinates of the three
/// indicated viewport corners and its size in logical UI points. This also
/// represents a rotated, mirrored or split canvas without a UI dependency.
#[derive(Clone,Copy,Debug)]
pub struct Viewport{
    origin:V,right:V,down:V,extent:V,scale:f64,
}
impl Viewport{
    pub fn new(top_left:Point,top_right:Point,bottom_left:Point,size:Point)->Self{
        let a=V::from(top_left);
        let b=V::from(top_right)-a;
        let c=V::from(bottom_left)-a;
        let size=V::from(size);
        let scale=b.len()/size.0;
        Self{origin:a,right:b.unit(),down:c.unit(),extent:size,scale}
    }
    pub fn axis_aligned([x,y,w,h]:[f32;4],doc_per_ui:f32)->Self{
        Self::new([x,y],[x+w,y],[x,y+h],[w/doc_per_ui,h/doc_per_ui])
    }
    pub fn pixel(self)->f32{self.scale as f32}
    pub fn valid(self)->bool{
        self.origin.0.is_finite()&&self.origin.1.is_finite()
            &&(1e-6..=1e5).contains(&self.scale)&&self.extent.valid()
            &&self.extent.0>0.&&self.extent.1>0.
            &&self.right.len()>0.99&&self.down.len()>0.99
            &&self.right.dot(self.down).abs()<0.001
    }
    pub(super) fn size(self)->V{self.extent}
    pub(super) fn screen(self,p:V)->V{
        let d=p-self.origin;
        V(d.dot(self.right),d.dot(self.down))*(1./self.scale)
    }
    pub(super) fn document(self,p:V)->V{
        self.origin+self.right*(p.0*self.scale)+self.down*(p.1*self.scale)
    }
}
