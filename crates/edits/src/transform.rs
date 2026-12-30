//! Layer and document transforms. Control points are in image boundary
//! coordinates, never display pixels. A drag preview and a final resample use
//! the same invertible field. Composition with other layers happens afterwards.
use super::*;
use crate::geometry::{Kernel,Accumulator};
use mousedraw_canvas::{MAX_SIDE,tiles};
use serde::{Serialize,Deserialize};
mod matrix;
mod raster;
mod layers;
#[cfg(test)]mod tests;
pub use matrix::{Matrix,convex,bilinear,add,sub,scale,mix};
pub use layers::{Scope,Options,targets,apply,range,remap_document};
/// Keep the original unprojected cache before any operation changes a plane.
pub(crate) fn prepare_smart(doc:&mut Document,depth_only:bool,w:&mut Work<'_>)->Result<()>{
    let charge=mousedraw_smart::prepare_canvas(doc,depth_only,w.remaining(),w.ctx)?;
    w.reserve(charge)
}
pub(crate) fn replace_smart(doc:&mut mousedraw_canvas::Document,matrix:[f64;9],w:&mut crate::Work<'_>)->crate::Result<()>{
    for i in 0..doc.layers.len(){
        let l=&doc.layers[i];
        if mousedraw_smart::is_smart(l){
            let id=l.id;
            let bytes=mousedraw_smart::transform_canvas(doc,id,matrix,w.remaining(),w.ctx)?;
            w.reserve(bytes)?;
        }
    }
    Ok(())
}
use matrix::cross;
pub type Pt=[f64;2];
pub type Quad=[Pt;4];
pub type Bounds=[f64;4];
const INVALID:&str="变换角点重叠、交叉或超出范围，未修改画布";
pub fn valid(p:Pt)->bool{p.iter().all(|v|v.is_finite()&&v.abs()<1e7)}
pub fn rectangle([l,t,r,b]:Bounds)->Quad{[[l,t],[r,t],[r,b],[l,b]]}
pub fn canvas([w,h]:Coord)->Bounds{[0.,0.,w as f64,h as f64]}
pub fn bbox(p:impl IntoIterator<Item=Pt>)->Bounds{
    let mut r=[f64::INFINITY,f64::INFINITY,f64::NEG_INFINITY,f64::NEG_INFINITY];
    for [x,y] in p{r=[r[0].min(x),r[1].min(y),r[2].max(x),r[3].max(y)];}
    r
}
pub fn center([l,t,r,b]:Bounds)->Pt{[(l+r)*0.5,(t+b)*0.5]}
#[inline]fn intersects(a:Bounds,b:Bounds)->bool{a[0]<=b[2]&&b[0]<=a[2]&&a[1]<=b[3]&&b[1]<=a[3]}
// Projecting a corner and inverting the homography can put an exact
// boundary point a few ulps outside the rectangle. Keep it on the mesh.
#[inline]fn contains([x,y]:Pt,[l,t,r,b]:Bounds)->bool{
    const EPS:f64=1e-8;
    x>=l-EPS&&x<=r+EPS&&y>=t-EPS&&y<=b+EPS
}

#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Pin{pub origin:Pt,pub target:Pt}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Mesh{pub columns:usize,pub rows:usize,pub source:Vec<Pt>,pub destination:Vec<Pt>}
impl Mesh{
    pub fn uniform(frame:Bounds,columns:usize,rows:usize)->Result<Self>{
        if !(1..=128).contains(&rows)||!(1..=128).contains(&columns){return Err("网格密度无效".into());}
        let q=rectangle(frame);
        let mut source=Vec::with_capacity((columns+1)*(rows+1));
        for y in 0..=rows{for x in 0..=columns{
            source.push(bilinear(q,[x as f64/columns as f64,y as f64/rows as f64]));
        }}
        Ok(Self{columns,rows,destination:source.clone(),source})
    }
    pub fn distort(frame:Bounds,quad:Quad,steps:usize)->Result<Self>{
        if !convex(quad){return Err(INVALID.into());}
        let mut mesh=Self::uniform(frame,steps,steps)?;
        for (i,p) in mesh.destination.iter_mut().enumerate(){
            *p=bilinear(quad,[(i%(steps+1)) as f64/steps as f64,(i/(steps+1)) as f64/steps as f64]);
        }
        Ok(mesh)
    }
    /// Weighted moving least squares in similarity coordinates. A single pin
    /// translates, two pins also rotate/scale, fixed pins hold the surround.
    pub fn puppetry(frame:Bounds,pins:&[Pin],steps:usize,stiffness:f64)->Result<Self>{
        if pins.is_empty()||pins.len()>256||pins.iter().any(|p|!valid(p.origin)||!valid(p.target))||!stiffness.is_finite(){
            return Err("请添加有效图钉".into());
        }
        let mut mesh=Self::uniform(frame,steps,steps)?;
        for p in &mut mesh.destination{*p=deform(*p,pins,stiffness);}
        Ok(mesh)
    }
    pub fn cells(&self)->impl Iterator<Item=[usize;4]>+'_{
        let stride=self.columns+1;
        (0..self.rows).flat_map(move|r|(0..self.columns).map(move|c|{
            let i=r*stride+c;[i,i+1,i+stride+1,i+stride]
        }))
    }
}
pub fn deform(p:Pt,pins:&[Pin],stiffness:f64)->Pt{
    if pins.is_empty(){return p;}
    let weight=|q:Pt|{
        let [x,y]=sub(p,q);
        1./(x*x+y*y+1e-8).powf(1.55-stiffness.clamp(0.,1.)*0.95)
    };
    let(mut a,mut b,mut total)=([0.;2],[0.;2],0.);
    for pin in pins{
        if pin.origin==p{return pin.target;}
        let w=weight(pin.origin);
        a=add(a,scale(pin.origin,w));b=add(b,scale(pin.target,w));total+=w;
    }
    a=scale(a,1./total);b=scale(b,1./total);
    let (mut dot,mut skew,mut norm)=(0.,0.,0.);
    for pin in pins{
        let w=weight(pin.origin);
        let u=sub(pin.origin,a);let v=sub(pin.target,b);
        dot+=w*(u[0]*v[0]+u[1]*v[1]);skew+=w*cross(u,v);
        norm+=w*(u[0]*u[0]+u[1]*u[1]);
    }
    let [x,y]=sub(p,a);
    if norm<1e-12{return add(b,[x,y]);}
    add(b,[(dot*x-skew*y)/norm,(skew*x+dot*y)/norm])
}

#[derive(Clone,Copy,Debug)]
struct Triangle{
    origin:Pt,du:Pt,dv:Pt,
    from:Pt,right:Pt,down:Pt,
    bbox:Bounds,source:Bounds,
}
impl Triangle{
    fn new([a,b,c]:[Pt;3],[x,y,z]:[Pt;3])->Option<Self>{
        let u=sub(y,x);let v=sub(z,x);let det=cross(u,v);
        if det.abs()<1e-10{return None;}
        Some(Self{origin:x,du:scale([v[1],-v[0]],det.recip()),dv:scale([-u[1],u[0]],det.recip()),
            from:a,right:sub(b,a),down:sub(c,a),bbox:bbox([x,y,z]),source:bbox([a,b,c])})
    }
    #[inline]fn at(&self,p:Pt)->Option<Pt>{
        if !contains(p,self.bbox){return None;}
        let [x,y]=sub(p,self.origin);
        let u=self.du[0]*x+self.du[1]*y;let v=self.dv[0]*x+self.dv[1]*y;
        if u.min(v)< -1e-8||u+v>1.00000001{return None;}
        Some(add(self.from,add(scale(self.right,u),scale(self.down,v))))
    }
}
#[derive(Clone,Debug)]
pub struct Field{
    pub source:Bounds,pub dest:Bounds,
    projection:Option<(Matrix,Matrix)>,
    triangles:Vec<Triangle>,
    lattice:Option<Mesh>,
}
impl Field{
    pub fn projection(src:Quad,dst:Quad)->Result<Self>{
        let matrix=Matrix::projection(src,dst)?;
        Ok(Self{source:bbox(src),dest:bbox(dst),projection:Some((matrix,matrix.inverse()?)),triangles:vec![],lattice:None})
    }
    pub fn mapped(src:Bounds,m:Matrix)->Result<Self>{
        let corners=rectangle(src);
        let dst=corners.map(|p|m.map(p));
        if !convex(dst)||!convex(corners){return Err(INVALID.into());}
        Ok(Self{source:src,dest:bbox(dst),projection:Some((m,m.inverse()?)),triangles:vec![],lattice:None})
    }
    pub fn mesh(grid:&Mesh)->Result<Self>{
        if !(1..=128).contains(&grid.rows)||!(1..=128).contains(&grid.columns)
            ||grid.source.len()!=(grid.rows+1)*(grid.columns+1)||grid.destination.len()!=grid.source.len()
            ||grid.source.iter().chain(&grid.destination).any(|&p|!valid(p)){return Err(INVALID.into());}
        let mut triangles=Vec::with_capacity(grid.rows*grid.columns*2);
        for [a,b,c,d] in grid.cells(){
            for indices in [[a,b,c],[a,c,d]]{
                if let Some(t)=Triangle::new(indices.map(|i|grid.source[i]),indices.map(|i|grid.destination[i])){
                    triangles.push(t);
                }
            }
        }
        if triangles.is_empty(){return Err(INVALID.into());}
        Ok(Self{source:bbox(grid.source.iter().copied()),dest:bbox(grid.destination.iter().copied()),projection:None,triangles,lattice:Some(grid.clone())})
    }
    /// Forward map editable anchors on the same triangulation used for
    /// inverse raster lookup. Uniform source lattices have constant-time
    /// lookup even on a dense grid with thousands of path knots.
    pub fn map_point(&self,p:Pt)->Pt{
        if let Some(m)=self.forward(){return m.map(p);}
        let Some(g)=&self.lattice else{return p;};
        let [l,t,r,b]=self.source;
        let u=(p[0]-l)*g.columns as f64/(r-l).max(1e-12);
        let v=(p[1]-t)*g.rows as f64/(b-t).max(1e-12);
        let x=(u as usize).min(g.columns-1);let y=(v as usize).min(g.rows-1);
        let (u,v)=(u-x as f64,v-y as f64);
        let stride=g.columns+1;let i=y*stride+x;
        let [a,b,c,d]=[i,i+1,i+stride+1,i+stride].map(|i|g.destination[i]);
        if u>=v{add(a,add(scale(sub(b,a),u-v),scale(sub(c,a),v)))}
        else{add(a,add(scale(sub(c,a),u),scale(sub(d,a),v-u)))}
    }
    pub fn forward(&self)->Option<Matrix>{self.projection.map(|v|v.0)}
    pub fn source_at(&self,p:Pt)->Option<Pt>{
        if let Some((_,inv))=self.projection{
            let q=inv.map(p);
            return contains(q,self.source).then_some(q);
        }
        self.triangles.iter().rev().find_map(|t|t.at(p))
    }
}
