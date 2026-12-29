use super::*;
use std::f64::consts::{FRAC_PI_2,TAU};

#[derive(Clone,Copy,PartialEq,Eq,Debug,Default,Serialize,Deserialize)]
#[serde(rename_all="camelCase")]
pub enum Kind{#[default] Rect,Ellipse,Line,Star,Arrow,CustomShape}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Primitive{
    pub kind:Kind,pub w:f64,pub h:f64,pub matrix:Affine,
    pub corners:[f64;4],pub sides:usize,pub inset:f64,pub radius:f64,pub smooth:bool,
    #[serde(flatten)]
    pub rest:Extras,
}
impl Default for Primitive{
    fn default()->Self{
        Self{kind:Kind::Rect,w:160.,h:100.,matrix:Affine::IDENTITY,corners:[0.;4],sides:6,
            inset:100.,radius:0.,smooth:false,rest:Extras::new()}
    }
}
impl Primitive{
    pub fn new(kind:Kind,a:Point,b:Point)->Self{
        let bounds=Bounds::new(a,b);
        let d=b-a;
        if matches!(kind,Kind::Line|Kind::Arrow){
            Self{kind,w:d.norm(),h:0.,matrix:Affine::rotate(d.y.atan2(d.x)).then(Affine::translate(a)),..Default::default()}
        }else{
            Self{kind,w:bounds.size().x,h:bounds.size().y,matrix:Affine::translate(bounds.min),..Default::default()}
        }
    }
    pub fn valid(&self)->bool{
        let line=matches!(self.kind,Kind::Line|Kind::Arrow);
        self.matrix.valid()&&self.w>0.&&self.w<=1e7&&self.h>=0.&&self.h<=1e7&&(line||self.h>0.)
            &&(3..=512).contains(&self.sides)&&(1.0..=100.).contains(&self.inset)
            &&self.corners.iter().copied().chain([self.radius]).all(|v|(0.0..=1e7).contains(&v))
    }
    pub fn build(&self,id:impl Into<String>)->Result<Curve>{
        let mut c=Curve::new(id);
        let line=matches!(self.kind,Kind::Line|Kind::Arrow);
        c.filled=!line;c.stroked=line;
        if self.kind==Kind::Arrow{c.style.arrow=Some(Arrow::default());}
        self.rebuild(&mut c)?;
        Ok(c)
    }
    pub fn rebuild(&self,c:&mut Curve)->Result<()>{
        if !self.valid(){return Err("形状的尺寸或变换无效".into());}
        let (w,h)=(self.w,self.h);
        let mut nodes=match self.kind{
            Kind::Rect=>rect(w,h,self.corners),
            Kind::Ellipse=>ellipse(w,h),
            Kind::Star=>star(self),
            Kind::Line|Kind::Arrow=>vec![Node::at(Point::ZERO),Node::at(Point::new(w,0.))],
            Kind::CustomShape=>{
                let prev=c.shape.as_ref().ok_or("自定形状缺少原始几何信息")?;
                let inverse=prev.matrix.inverse().ok_or(INVALID)?;
                let scale=Affine::scale(self.w/prev.w,self.h/prev.h);
                let mut out=c.nodes.clone();
                for n in &mut out{n.transform(inverse.then(scale));}out
            }
        };
        for n in &mut nodes{n.transform(self.matrix);if !n.valid(){return Err(RANGE.into());}}
        if self.kind!=Kind::CustomShape{c.closed=!matches!(self.kind,Kind::Line|Kind::Arrow);}
        c.nodes=nodes;c.shape=Some(self.clone());Ok(())
    }
}

const QUARTER:f64=0.5522847498307936;
fn ellipse(w:f64,h:f64)->Vec<Node>{
    let (x,y)=(w*0.5,h*0.5);
    [(x,0.,x,0.),(w,y,0.,y),(x,h,-x,0.),(0.,y,0.,-y)].into_iter().map(|(x,y,u,v)|{
        let at=Point::new(x,y);
        let k=Point::new(u,v)*QUARTER;
        Node{at,enter:at-k,exit:at+k,smooth:true}
    }).collect()
}
fn rect(w:f64,h:f64,sizes:[f64;4])->Vec<Node>{
    let [a,b,c,d]=sizes;
    let ratio=(w/(a+b)).min(w/(c+d)).min(h/(a+d)).min(h/(b+c)).min(1.);
    let corners=[Point::ZERO,Point::new(w,0.),Point::new(w,h),Point::new(0.,h)];
    let mut out=Vec::<Node>::new();
    for i in 0..4{
        let p=corners[i];
        let r=sizes[i]*ratio;
        if r<1e-8{out.push(Node::at(p));continue;}
        let from=(corners[(i+3)%4]-p).unit()*r;
        let to=(corners[(i+1)%4]-p).unit()*r;
        let mut a=Node::at(p+from);a.exit=a.at-from*QUARTER;a.smooth=true;
        let mut b=Node::at(p+to);b.enter=b.at-to*QUARTER;b.smooth=true;
        out.extend([a,b]);
    }
    // Adjacent arcs can share a tangent at a fully rounded corner.
    let mut i=0;
    while i+1<out.len(){
        if (out[i].at-out[i+1].at).norm()<1e-9{out[i].exit=out.remove(i+1).exit;}else{i+=1;}
    }
    if out.len()>2&&(out[0].at-out.last().unwrap().at).norm()<1e-9{
        out[0].enter=out.pop().unwrap().enter;
    }
    out
}
fn star(g:&Primitive)->Vec<Node>{
    let double=g.inset<100.;
    let count=g.sides*if double{2}else{1};
    let ctr=Point::new(g.w/2.,g.h/2.);
    let points:Vec<_>=(0..count).map(|i|{
        let ray=Point::from_angle(TAU*i as f64/count as f64-FRAC_PI_2);
        let depth=if double&&i%2==1{g.inset/100.}else{1.};
        ctr+Point::new(ctr.x*ray.x,ctr.y*ray.y)*depth
    }).collect();
    if g.radius<=0.&&g.smooth{
        let mut curve=Curve::polyline("s",points,true);curve.smooth();return curve.nodes;
    }
    let mut out=Vec::new();
    for i in 0..count{
        let c=points[i];
        if g.radius<=0.{out.push(Node::at(c));continue;}
        let a=points[(i+count-1)%count]-c;let b=points[(i+1)%count]-c;
        let r=g.radius.min(0.49*a.norm().min(b.norm()));
        let mut p=Node::at(c+a.unit()*r);
        let mut q=Node::at(c+b.unit()*r);
        p.exit=p.at.lerp(c,2./3.);q.enter=q.at.lerp(c,2./3.);p.smooth=true;q.smooth=true;
        out.extend([p,q]);
    }
    out
}
