use super::*;
use std::{f32::consts::{TAU,PI},ops::{Add,Sub,Mul}};

#[derive(Default,Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Point{pub x:f32,pub y:f32}
impl Point{
    pub const ZERO:Self=Self{x:0.,y:0.};
    pub fn new(x:f32,y:f32)->Self{Self{x,y}}
    fn valid(self)->bool{self.x.abs()<=1e7&&self.y.abs()<=1e7}
    pub fn length(self)->f32{self.x.hypot(self.y)}
    pub fn rotate(self,angle:f32)->Self{
        let (s,c)=angle.sin_cos();
        Self{x:c*self.x-s*self.y,y:s*self.x+c*self.y}
    }
    pub fn normal(self)->Self{Self::new(-self.y,self.x)}
    fn swapped(self)->Self{Self::new(self.y,self.x)}
    pub fn matrix(self,[a,b,c,d]:[f32;4])->Self{
        Self::new(a*self.x+c*self.y,b*self.x+d*self.y)
    }
}
impl Add for Point{type Output=Self;fn add(self,v:Self)->Self{Self::new(self.x+v.x,self.y+v.y)}}
impl Sub for Point{type Output=Self;fn sub(self,v:Self)->Self{Self::new(self.x-v.x,self.y-v.y)}}
impl Mul<f32> for Point{type Output=Self;fn mul(self,n:f32)->Self{Self::new(self.x*n,self.y*n)}}

#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Pose{pub sx:f32,pub sy:f32,pub angle:f32,pub shear:f32}
impl Pose{
    pub fn matrix(self)->[f32;4]{
        let (s,c)=self.angle.to_radians().sin_cos();
        let k=self.shear.to_radians().tan();
        [self.sx*c,self.sx*s,self.sy*(k*c-s),self.sy*(k*s+c)]
    }
}
impl Spec{
    pub fn pose(&self)->Pose{
        let [a,b,c,d]=self.matrix;
        let sx=a.hypot(b).max(1e-8);
        let det=a*d-b*c;
        Pose{sx,sy:det/sx,angle:b.atan2(a).to_degrees(),shear:((a*c+b*d)/det).atan().to_degrees()}
    }
    pub fn world(&self,p:Point)->Point{p.matrix(self.matrix)+Point::new(self.x,self.y)}
    pub fn local(&self,p:Point)->Point{
        let [a,b,c,d]=self.matrix;
        (p-Point::new(self.x,self.y)).matrix([d,-b,-c,a])*(1./(a*d-b*c))
    }
    pub fn pose_around(&mut self,anchor:Point,pose:Pose){
        let at=self.world(anchor);
        self.matrix=pose.matrix();
        let delta=at-self.world(anchor);
        self.x+=delta.x;self.y+=delta.y;
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize,Default)]
#[serde(rename_all="camelCase")]
pub enum Axis{#[default]Horizontal,Vertical}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize,Default)]
#[serde(rename_all="camelCase")]
pub enum Envelope{
    #[default]None,Arc,ArcLower,ArcUpper,Arch,Bulge,ShellLower,ShellUpper,Flag,Wave,Fish,Rise,Fisheye,Inflate,Squeeze,Twist,
}
impl Envelope{
    pub const ALL:[Self;16]=[Self::None,Self::Arc,Self::ArcLower,Self::ArcUpper,Self::Arch,Self::Bulge,Self::ShellLower,Self::ShellUpper,
        Self::Flag,Self::Wave,Self::Fish,Self::Rise,Self::Fisheye,Self::Inflate,Self::Squeeze,Self::Twist];
    pub fn label(self)->&'static str{
        ["无","弧形","下弧","上弧","拱形","凸出","下贝壳","上贝壳","旗帜","波浪","鱼形","上升","鱼眼","膨胀","挤压","扭转"][self as usize]
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Warp{
    pub style:Envelope,pub axis:Axis,pub bend:f32,pub horizontal:f32,pub vertical:f32,
}
impl Default for Warp{
    fn default()->Self{Self{style:Envelope::None,axis:Axis::Horizontal,bend:0.32,horizontal:0.,vertical:0.}}
}
impl Warp{
    pub(crate) fn valid(self)->bool{[self.bend,self.horizontal,self.vertical].iter().all(|n|n.abs()<=1.)}
    pub fn active(self)->bool{self.style!=Envelope::None&&(self.bend!=0.||self.horizontal!=0.||self.vertical!=0.)}
    /// Deform outline coordinates directly, before the layer's affine matrix.
    pub fn map(self,p:Point,[x,y,w,h]:[f32;4])->Point{
        if !self.active(){return p;}
        let center=Point::new(x+w*0.5,y+h*0.5);
        let vertical=self.axis==Axis::Vertical;
        let mut half=Point::new(w.max(1.)*0.5,h.max(1.)*0.5);
        let mut d=p-center;
        if vertical{d=d.swapped();half=half.swapped();}
        let u=d.x/half.x;let v=d.y/half.y;
        let z=self.bend;
        let q=u.clamp(-1.,1.);let r=v.clamp(-1.,1.);
        let arch=1.-q*q;
        let bow=1.-r*r;
        let amp=z*(half.x/half.y).min(4.)*0.64;
        let (a,b)=match self.style{
            Envelope::Arc if z.abs()>1e-5=>{
                let theta=z.abs()*1.35;
                let radius=half.x/theta;
                let k=radius-z.signum()*d.y;
                let (sin,cos)=(theta*u).sin_cos();
                (k*sin/half.x,z.signum()*(radius*(1.+theta.cos())*0.5-k*cos)/half.y)
            }
            Envelope::ArcLower=>(u,(v+1.)*(1.+amp*arch*0.46).max(0.14)-1.),
            Envelope::ArcUpper=>(u,(v-1.)*(1.+amp*arch*0.46).max(0.14)+1.),
            Envelope::Arch=>(u,v-amp*(arch-0.45)),
            Envelope::Bulge=>(u*(1.+z*bow*0.28),v*(1.+z*arch*0.68)),
            Envelope::ShellLower=>(u*(1.+z*(r+1.)*0.17),(v+1.)*(1.+z*arch*0.64)-1.),
            Envelope::ShellUpper=>(u*(1.+z*(1.-r)*0.17),(v-1.)*(1.+z*arch*0.64)+1.),
            Envelope::Flag=>(u,v-amp*0.45*(PI*q).sin()),
            Envelope::Wave=>(u,v-amp*0.4*(PI*(1.75*q+0.35)).sin()),
            Envelope::Fish=>(u,v*(1.-z*q*0.64)),
            Envelope::Rise=>(u,v-amp*q*0.64),
            Envelope::Fisheye=>{
                let radius=u.hypot(v);
                let scale=1.+z*0.76*(1.-radius).max(0.);
                (u*scale,v*scale)
            }
            Envelope::Inflate=>(u*(1.+z*bow*0.32),v*(1.+z*arch*0.32)),
            Envelope::Squeeze=>(u*(1.-z*bow*0.39),v*(1.+z*arch*0.64)),
            Envelope::Twist=>{
                let t=Point::new(u,v).rotate(z*PI*0.67*(1.-(u*u+v*v)*0.66).max(0.));
                (t.x,t.y)
            }
            _=>(u,v),
        };
        let out=Point::new(a*half.x*(1.+0.48*self.horizontal*b.clamp(-1.,1.)),b*half.y*(1.+0.48*self.vertical*a.clamp(-1.,1.)));
        center+if vertical{out.swapped()}else{out}
    }
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Node{
    pub x:f32,pub y:f32,pub enter:Point,pub exit:Point,
}
impl Node{
    fn position(&self)->Point{Point::new(self.x,self.y)}
    pub fn map(&self,f:impl Fn(Point)->Point)->Self{
        let p=f(self.position());Self{x:p.x,y:p.y,enter:f(self.enter),exit:f(self.exit)}
    }
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="camelCase")]
pub enum PathMode{#[default]Curve,Ellipse,Snapshot}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct TextPath{
    pub mode:PathMode,pub width:f32,pub height:f32,pub start:f32,pub offset:f32,
    pub reverse:bool,pub fit:bool,pub closed:bool,pub name:String,pub nodes:Vec<Node>,
}
impl Default for TextPath{fn default()->Self{Self::new(32.,false)}}
impl TextPath{
    pub fn new(size:f32,ellipse:bool)->Self{
        let (mode,width,height,start)=if ellipse{(PathMode::Ellipse,size*8.,size*7.,0.82)}else{(PathMode::Curve,size*11.,size*2.6,0.)};
        Self{mode,width:width.round(),height:height.round(),start,offset:0.,reverse:false,fit:false,closed:ellipse,name:String::new(),nodes:vec![]}
    }
    pub(crate) fn valid(&self)->bool{
        (1.0..=65536.).contains(&self.width)&&self.height.abs()<=65536.&&(0.0..=1.).contains(&self.start)
            &&self.offset.abs()<=65536.&&(self.mode!=PathMode::Ellipse||self.height>=1.)
            &&self.name.len()<=640&&self.nodes.len()<=13500&&(self.mode!=PathMode::Snapshot||self.nodes.len()>=2)
            &&self.nodes.iter().all(|n|n.position().valid()&&n.enter.valid()&&n.exit.valid())
    }
}
#[derive(Clone)]
pub struct Route{
    samples:Vec<(f32,Point)>,
    pub total:f32,
    pub span:f32,
    reverse:bool,
    closed:bool,
    at:f32,
}
impl Route{
    fn blank()->Self{Self{samples:vec![],total:0.,span:0.,reverse:false,closed:false,at:0.}}
    fn push(&mut self,p:Point){
        if let Some(&(last,a))=self.samples.last(){
            let next=last+(p-a).length();
            if next-last<1e-6{return;}
            self.total=next;self.span=next;
        }
        self.samples.push((self.total,p));
    }
    fn curve(&mut self,a:Point,b:Point,c:Point,d:Point,depth:u8)->Result<()>{
        if self.samples.len()>65536{return Err(LIMIT.into());}
        let excess=(a-b).length()+(b-c).length()+(c-d).length()-(a-d).length();
        if depth>=10||excess<0.005{self.push(d);return Ok(());}
        let e=(a+b)*0.5;let f=(b+c)*0.5;let g=(c+d)*0.5;
        let h=(e+f)*0.5;let i=(f+g)*0.5;let mid=(h+i)*0.5;
        self.curve(a,e,h,mid,depth+1)?;self.curve(mid,i,g,d,depth+1)
    }
    pub fn new(path:&TextPath)->Result<Self>{
        if !path.valid(){return Err(INVALID.into());}
        let mut out=Self::blank();
        let (w,h)=(path.width,path.height);
        match path.mode{
            PathMode::Curve=>{
                // The parabola has its crest at (width/2, 0).
                let steps=((h.abs()+w).sqrt()*5.).clamp(40.,2048.) as usize;
                for i in 0..=steps{let t=i as f32/steps as f32;out.push(Point::new(t*w,(2.*t-1.).powi(2)*h));}
            }
            PathMode::Ellipse=>{
                let steps=(((w+h).sqrt()*12.).clamp(96.,4096.) as usize).next_multiple_of(4);
                for i in 0..=steps{
                    let (s,c)=(TAU*(i as f32/steps as f32)).sin_cos();
                    out.push(Point::new((1.+s)*w*0.5,(1.-c)*h*0.5));
                }
            }
            PathMode::Snapshot=>{
                let n=path.nodes.len();
                out.push(path.nodes[0].position());
                for i in 0..n-1+usize::from(path.closed){
                    let a=&path.nodes[i];
                    let b=&path.nodes[(i+1)%n];
                    out.curve(a.position(),a.exit,b.enter,b.position(),0)?;
                }
            }
        }
        if out.total<0.01||out.samples.len()<2{return Err("路径过短，无法排字".into());}
        out.reverse=path.reverse;out.closed=path.mode==PathMode::Ellipse||path.closed;
        out.at=path.start*out.total;
        if !out.closed{out.span=(out.total-out.at).max(0.001);}
        Ok(out)
    }
    pub fn point(&self,s:f32)->(Point,Point){
        let d=if self.closed{(self.at+s).rem_euclid(self.total)}else{(self.at+s).clamp(0.,self.total)};
        let d=if self.reverse{self.total-d}else{d};
        let i=self.samples.partition_point(|&(v,_)|v<d).clamp(1,self.samples.len()-1);
        let (a,p)=self.samples[i-1];let (b,q)=self.samples[i];
        let dir=(q-p)*(1./(b-a));
        (p+dir*(d-a),dir*if self.reverse{-1.}else{1.})
    }
    pub fn nearest(&self,p:Point)->f32{
        let (mut min,mut index)=(f32::INFINITY,0.);
        for pair in self.samples.windows(2){
            let (s,a)=pair[0];let (t,b)=pair[1];
            let v=b-a;let q=p-a;
            let u=((v.x*q.x+v.y*q.y)/(v.x*v.x+v.y*v.y)).clamp(0.,1.);
            let distance=(q-v*u).length();
            if distance<min{min=distance;index=(s+(t-s)*u)/self.total;}
        }
        if self.reverse{1.-index}else{index}
    }
    pub fn guide(&self)->Vec<Point>{
        let stride=self.samples.len().div_ceil(720);
        let mut p:Vec<_>=self.samples.iter().step_by(stride).map(|s|s.1).collect();
        if let Some(last)=self.samples.last(){p.push(last.1);}
        p
    }
    pub(crate) fn offset(&self,distance:f32)->Option<Self>{
        if distance.abs()<0.01{return None;}
        let n=((self.span/3.).ceil() as usize).clamp(64,1536);
        let delta=(distance.abs()*0.22).max(self.span/n as f32).min(self.span*0.04);
        let mut next=Self::blank();
        for i in 0..=n{
            let at=self.span*(i as f32/n as f32);
            let (p,t)=self.point(at);
            let dir=self.point(at+delta).0-self.point(at-delta).0;
            let tangent=if dir.length()<0.001{t}else{dir*(1./dir.length())};
            next.push(p+tangent.normal()*distance);
        }
        (next.total>0.01).then_some(next)
    }
}
