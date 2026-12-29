use super::*;
use std::ops::{Add,Sub,Mul};

#[derive(Clone,Copy,Default,Debug,PartialEq,Serialize,Deserialize)]
pub struct Point{pub x:f64,pub y:f64}
impl Point{
    pub const ZERO:Self=Self{x:0.,y:0.};
    pub const fn new(x:f64,y:f64)->Self{Self{x,y}}
    pub fn from_angle(angle:f64)->Self{Self::new(angle.cos(),angle.sin())}
    pub fn xy(self)->[f64;2]{[self.x,self.y]}
    pub fn coord(self)->[f32;2]{[self.x as f32,self.y as f32]}
    pub fn valid(self)->bool{self.x.abs()<=1e7&&self.y.abs()<=1e7}
    pub fn norm(self)->f64{self.x.hypot(self.y)}
    pub fn unit(self)->Self{let len=self.norm();if len<1e-12{Self::ZERO}else{self*len.recip()}}
    pub fn perp(self)->Self{Self::new(-self.y,self.x)}
    pub fn dot(self,b:Self)->f64{self.x*b.x+self.y*b.y}
    pub fn cross(self,b:Self)->f64{self.x*b.y-self.y*b.x}
    pub fn lerp(self,b:Self,t:f64)->Self{self+(b-self)*t}
    pub fn project(self,a:Self,b:Self)->f64{
        let v=b-a;let den=v.dot(v);
        if den<=1e-20{0.}else{((self-a).dot(v)/den).clamp(0.,1.)}
    }
    pub fn distance_to(self,a:Self,b:Self)->f64{(a.lerp(b,self.project(a,b))-self).norm()}
}
impl Add for Point{type Output=Self;fn add(self,o:Self)->Self{Self::new(self.x+o.x,self.y+o.y)}}
impl Sub for Point{type Output=Self;fn sub(self,o:Self)->Self{Self::new(self.x-o.x,self.y-o.y)}}
impl Mul<f64> for Point{type Output=Self;fn mul(self,k:f64)->Self{Self::new(self.x*k,self.y*k)}}
impl From<[f64;2]> for Point{fn from([x,y]:[f64;2])->Self{Self::new(x,y)}}
impl From<[f32;2]> for Point{fn from([x,y]:[f32;2])->Self{Self::new(x as f64,y as f64)}}

#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
#[serde(transparent)]
pub struct Affine(pub [f64;6]);
impl Default for Affine{fn default()->Self{Self::IDENTITY}}
impl Affine{
    pub const IDENTITY:Self=Self([1.,0.,0.,1.,0.,0.]);
    pub fn valid(self)->bool{self.0.iter().all(|x|x.abs()<=1e7)&&self.det().abs()>=1e-10}
    pub fn det(self)->f64{let [a,b,c,d,_,_]=self.0;a*d-b*c}
    pub fn translate(p:Point)->Self{Self([1.,0.,0.,1.,p.x,p.y])}
    pub fn scale(x:f64,y:f64)->Self{Self([x,0.,0.,y,0.,0.])}
    pub fn rotate(radians:f64)->Self{let(s,c)=radians.sin_cos();Self([c,s,-s,c,0.,0.])}
    /// Apply this transform first, followed by b.
    pub fn then(self,b:Self)->Self{
        let [a,b0,c,d,e,f]=self.0;
        let [g,h,i,j,k,l]=b.0;
        Self([g*a+i*b0,h*a+j*b0,g*c+i*d,h*c+j*d,g*e+i*f+k,h*e+j*f+l])
    }
    pub fn around(self,center:Point)->Self{
        Self::translate(center*(-1.)).then(self).then(Self::translate(center))
    }
    pub fn map(self,p:Point)->Point{
        let [a,b,c,d,e,f]=self.0;
        Point::new(a*p.x+c*p.y+e,b*p.x+d*p.y+f)
    }
    pub fn inverse(self)->Option<Self>{
        if !self.valid(){return None;}
        let [a,b,c,d,e,f]=self.0;
        let r=self.det().recip();
        Some(Self([d*r,-b*r,-c*r,a*r,(c*f-d*e)*r,(b*e-a*f)*r]))
    }
}

#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Bounds{pub min:Point,pub max:Point}
impl Bounds{
    pub fn new(a:Point,b:Point)->Self{
        Self{min:Point::new(a.x.min(b.x),a.y.min(b.y)),max:Point::new(a.x.max(b.x),a.y.max(b.y))}
    }
    pub fn include(&mut self,p:Point){
        self.min=Point::new(self.min.x.min(p.x),self.min.y.min(p.y));
        self.max=Point::new(self.max.x.max(p.x),self.max.y.max(p.y));
    }
    pub fn center(self)->Point{self.min.lerp(self.max,0.5)}
    pub fn size(self)->Point{self.max-self.min}
    pub fn contains(self,p:Point)->bool{p.x>=self.min.x&&p.x<=self.max.x&&p.y>=self.min.y&&p.y<=self.max.y}
    pub fn intersects(self,b:Self)->bool{self.max.x>=b.min.x&&self.min.x<=b.max.x&&self.max.y>=b.min.y&&self.min.y<=b.max.y}
    pub fn expand(self,r:f64)->Self{let v=Point::new(r,r);Self::new(self.min-v,self.max+v)}
}

#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Node{
    #[serde(flatten)]
    pub at:Point,
    pub enter:Point,pub exit:Point,
    #[serde(default)]
    pub smooth:bool,
}
impl Node{
    pub fn at(at:Point)->Self{Self{at,enter:at,exit:at,smooth:false}}
    pub fn valid(self)->bool{self.at.valid()&&self.enter.valid()&&self.exit.valid()}
    pub fn transform(&mut self,m:Affine){self.at=m.map(self.at);self.enter=m.map(self.enter);self.exit=m.map(self.exit);}
    pub fn shift(&mut self,d:Point){self.at=self.at+d;self.enter=self.enter+d;self.exit=self.exit+d;}
    pub fn bend(&mut self,arm:Handle,target:Point,independent:bool){
        if arm==Handle::Anchor{self.shift(target-self.at);return;}
        let (moving,other)=if arm==Handle::In{(&mut self.enter,&mut self.exit)}else{(&mut self.exit,&mut self.enter)};
        *moving=target;
        if independent{self.smooth=false;}
        else if self.smooth{*other=self.at-(target-self.at).unit()*(*other-self.at).norm();}
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Handle{Anchor,In,Out,Edge,Interior}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Hit{pub curve:usize,pub node:usize,pub part:Handle,pub t:f64,pub distance:f64}

#[derive(Clone,Copy,Debug)]
pub struct Segment(pub [Point;4]);
impl Segment{
    pub fn new(a:Node,b:Node)->Self{Self([a.at,a.exit,b.enter,b.at])}
    pub fn split(self,t:f64)->[Self;2]{
        let [a,b,c,d]=self.0;
        let (u,v,w)=(a.lerp(b,t),b.lerp(c,t),c.lerp(d,t));
        let (l,r)=(u.lerp(v,t),v.lerp(w,t));let m=l.lerp(r,t);
        [Self([a,u,l,m]),Self([m,r,w,d])]
    }
    pub fn eval(self,t:f64)->Point{self.split(t)[0].0[3]}
    pub fn bounds(self)->Bounds{
        let [a,b,c,d]=self.0;
        let mut bounds=Bounds::new(a,d);
        // Each coordinate reaches an extremum at a root of its derivative.
        for [x,y,z,w] in [[a.x,b.x,c.x,d.x],[a.y,b.y,c.y,d.y]]{
            let (p,q,r)=(w-3.*z+3.*y-x,2.*(x-2.*y+z),y-x);
            let disc=q*q-4.*p*r;
            if disc<0.{continue;}
            let ts=if p.abs()<=1e-14{[-r/q,f64::NAN]}else{
                let root=disc.sqrt();[(-q+root)/(2.*p),(-q-root)/(2.*p)]
            };
            for t in ts{if (0.0..1.0).contains(&t){bounds.include(self.eval(t));}}
        }
        bounds
    }
    fn flat(self,tol:f64)->bool{
        let [a,b,c,d]=self.0;
        b.distance_to(a,d)<=tol && c.distance_to(a,d)<=tol
    }
    pub fn project(self,p:Point)->(f64,f64){
        let mut best=(f64::INFINITY,0.);
        let mut a=self.0[0];
        for n in 1..=16{
            let b=self.eval(n as f64/16.);
            let f=p.project(a,b);
            let dist=(p-a.lerp(b,f)).norm();
            if dist<best.0{best=(dist,(n as f64-1.+f)/16.);}
            a=b;
        }
        let (mut lo,mut hi)=((best.1-0.0625).max(0.),(best.1+0.0625).min(1.));
        for _ in 0..24{
            let t=(hi-lo)/3.;
            if (self.eval(lo+t)-p).norm()<(self.eval(hi-t)-p).norm(){hi-=t;}else{lo+=t;}
        }
        let t=(lo+hi)*0.5;
        let mut result=((self.eval(t)-p).norm(),t);
        for t in [0.,1.,best.1]{
            let d=(self.eval(t)-p).norm();
            if d<result.0{result=(d,t);}
        }
        result
    }
    fn append(self,out:&mut Vec<Point>,tol:f64,limit:usize,depth:u8)->Result<()>{
        if out.len()>=limit {return Err(COMPLEX.into());}
        if self.flat(tol){out.push(self.0[3]);return Ok(());}
        if depth>=24{return Err(COMPLEX.into());}
        for half in self.split(0.5){half.append(out,tol,limit,depth+1)?;}
        Ok(())
    }
}

impl Curve{
    pub fn segments(&self)->impl Iterator<Item=Segment>+'_{
        self.nodes.windows(2).map(|n|Segment::new(n[0],n[1])).chain(
            (self.closed&&self.nodes.len()>1).then(||Segment::new(*self.nodes.last().unwrap(),self.nodes[0])))
    }
    pub fn bounds(&self)->Option<Bounds>{
        let mut b=Bounds::new(self.nodes.first()?.at,self.nodes.last()?.at);
        for segment in self.segments(){
            let t=segment.bounds();b.include(t.min);b.include(t.max);
        }
        Some(b)
    }
    pub fn flatten(&self,tolerance:f64,limit:usize)->Result<Vec<Point>>{
        if !tolerance.is_finite()||tolerance<=0.||self.nodes.len()>limit{return Err(COMPLEX.into());}
        let mut points=vec![self.nodes.first().ok_or(INVALID)?.at];
        for segment in self.segments(){
            segment.append(&mut points,tolerance,limit.min(MAX_EDGES),0)?;
        }
        points.dedup();
        if self.closed&&points.len()>1&&points.first()==points.last(){points.pop();}
        Ok(points)
    }
    pub fn insert(&mut self,edge:usize,t:f64)->Result<usize>{
        let n=self.nodes.len();
        if !(0.0..1.0).contains(&t)||t==0.||n>=MAX_INK_NODES{return Err(INVALID.into());}
        let [a,b]=self.segments().nth(edge).ok_or(INVALID)?.split(t);
        self.nodes[edge].exit=a.0[1];self.nodes[(edge+1)%n].enter=b.0[2];
        self.nodes.insert(edge+1,Node{at:a.0[3],enter:a.0[2],exit:b.0[1],smooth:true});
        self.shape=None;Ok(edge+1)
    }
    pub fn reverse(&mut self){
        self.nodes.reverse();
        for n in &mut self.nodes{std::mem::swap(&mut n.enter,&mut n.exit);}
    }
    pub fn transform(&mut self,m:Affine,scale_width:bool)->Result<()>{
        if !m.valid(){return Err(INVALID.into());}
        let mut nodes=self.nodes.clone();
        for n in &mut nodes{n.transform(m);if !n.valid(){return Err(RANGE.into());}}
        if let Some(g)=&mut self.shape{
            let next=g.matrix.then(m);
            if !next.valid(){return Err(RANGE.into());}
            g.matrix=next;
        }
        if scale_width{self.width=(self.width*m.det().abs().sqrt()).clamp(0.1,2400.);}
        self.style.angle=(self.style.angle+m.0[1].atan2(m.0[0]).to_degrees()).rem_euclid(360.);
        self.nodes=nodes;Ok(())
    }
    /// Catmull-Rom tangents with a length limit on each side of the joint.
    pub fn smooth_node(&mut self,i:usize){
        let n=self.nodes.len();if i>=n||n<2{return;}
        let p=self.nodes[i].at;
        let a=if i==0&&!self.closed{p}else{self.nodes[(i+n-1)%n].at};
        let b=if i==n-1&&!self.closed{p}else{self.nodes[(i+1)%n].at};
        let v=(b-a).unit();
        self.nodes[i]=Node{at:p,enter:p-v*((p-a).norm()/3.),exit:p+v*((b-p).norm()/3.),smooth:true};
    }
    pub fn smooth(&mut self){for i in 0..self.nodes.len(){self.smooth_node(i);}}
    pub fn contains(&self,p:Point)->bool{
        if !self.closed{return false;}
        let Ok(points)=self.flatten(0.25,MAX_EDGES)else{return false;};
        let Some(mut a)=points.last().copied()else{return false;};
        let mut crossings=0_i32;
        for b in points{
            if (a.y>p.y)!=(b.y>p.y) && p.x<a.x+(b.x-a.x)*(p.y-a.y)/(b.y-a.y){
                crossings+=if a.y>b.y{-1}else{1};
            }
            a=b;
        }
        match self.style.rule{Rule::Evenodd=>crossings%2!=0,Rule::Nonzero=>crossings!=0}
    }
}
impl Paths{
    pub fn bounds(&self)->Option<Bounds>{
        self.items.iter().filter_map(Curve::bounds).reduce(|mut b,t|{b.include(t.min);b.include(t.max);b})
    }
    pub fn hit(&self,p:Point,r:f64,handles:bool,inside:bool)->Option<Hit>{
        let mut hit=None;
        let mut limit=r;
        if handles{
            for (k,c) in self.items.iter().enumerate().rev(){
                for (i,n) in c.nodes.iter().enumerate(){
                    for (part,q) in [(Handle::Anchor,n.at),(Handle::In,n.enter),(Handle::Out,n.exit)]{
                        let distance=(p-q).norm();
                        if distance<limit{
                            hit=Some(Hit{curve:k,node:i,part,t:0.,distance});limit=distance;
                        }
                    }
                }
            }
            if hit.is_some(){return hit;}
        }
        for (k,c) in self.items.iter().enumerate().rev(){
            let radius=if c.stroked{r+c.width*0.5}else{r};
            if !c.bounds()?.expand(radius).contains(p){continue;}
            for (i,s) in c.segments().enumerate(){
                if !s.bounds().expand(radius).contains(p){continue;}
                let (distance,t)=s.project(p);
                if distance<=radius && (hit.is_none()||distance<limit){
                    hit=Some(Hit{curve:k,node:i,part:Handle::Edge,t,distance});limit=distance;
                }
            }
            if inside&&hit.is_none()&&c.contains(p){
                return Some(Hit{curve:k,node:0,part:Handle::Interior,t:0.,distance:0.});
            }
        }
        hit
    }
}

/// Ramer–Douglas–Peucker with a stack, bounded effort and preserved endpoints.
pub fn reduce(src:&[Point],tol:f64)->Result<Vec<Point>>{
    if src.len()>MAX_EDGES||src.iter().any(|p|!p.valid())||!tol.is_finite()||tol<0.{return Err(INVALID.into());}
    if src.len()<=2{return Ok(src.to_vec());}
    let end=src.len()-1;
    let mut stack=vec![(0,end)];let mut keep=vec![false;src.len()];
    keep[0]=true;keep[end]=true;
    let mut effort=0;
    while let Some((a,b))=stack.pop(){
        effort+=b-a;
        if effort>24_000_000{return Err(COMPLEX.into());}
        let mut best=(tol,a);
        for i in a+1..b{
            let d=src[i].distance_to(src[a],src[b]);
            if d>best.0{best=(d,i);}
        }
        if best.1!=a{keep[best.1]=true;stack.extend([(a,best.1),(best.1,b)]);}
    }
    Ok(src.iter().zip(keep).filter_map(|(&p,keep)|keep.then_some(p)).collect())
}
