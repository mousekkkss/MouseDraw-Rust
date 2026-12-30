use super::*;
use canvas::{EDGE,SIDE,PIXELS,Tile};
const GEOMETRY:&str="智能对象变换越界、折叠或不可逆";
#[derive(Clone,Copy,Debug,PartialEq,Eq,Default)]
#[repr(u8)]
pub enum Fit{#[default]Small,Actual,Contain,Cover,Stretch}
impl Fit{
    pub const ALL:[Fit;5]=[Fit::Small,Fit::Actual,Fit::Contain,Fit::Cover,Fit::Stretch];
    pub fn label(self)->&'static str{
        ["适应画布 · 小图保持原寸","实际像素 · 居中","适应画布 · 允许放大","填满画布","拉伸到画布"][self as usize]
    }
    pub fn size(self,source:Coord,target:Coord)->Coord{
        if self==Self::Actual{return source;}
        if self==Self::Stretch{return target;}
        let [x,y]=[0,1].map(|i|target[i] as f64/source[i].max(1) as f64);
        let ratio=match self{Self::Cover=>x.max(y),Self::Small=>x.min(y).min(1.),_=>x.min(y)};
        source.map(|n|(f64::from(n)*ratio).round().max(1.) as u32)
    }
    pub fn matrix(self,source:Coord,target:Coord)->Matrix{
        let size=self.size(source,target);
        let [x,y]=[0,1].map(|i|((target[i] as f64-size[i] as f64)*0.5).trunc());
        Matrix([size[0] as f64/source[0] as f64,0.,x,0.,size[1] as f64/source[1] as f64,y,0.,0.,1.])
    }
}
/// Row-major homogeneous matrix acting on continuous pixel coordinates.
/// Multiplication composes from source to destination, then the next map.
#[derive(Clone,Copy,Debug,Serialize,Deserialize,PartialEq)]
#[serde(transparent)]
pub struct Matrix(pub [f64;9]);
impl Matrix{
    pub const IDENTITY:Self=Self([1.,0.,0.,0.,1.,0.,0.,0.,1.]);
    pub fn rescale(source:Coord,target:Coord)->Self{Fit::Stretch.matrix(source,target)}
    pub fn then(self,m:Self)->Self{
        let mut v=[0.;9];
        for row in 0..3{for col in 0..3{
            v[row*3+col]=(0..3).map(|k|m.0[row*3+k]*self.0[k*3+col]).sum();
        }}
        Self(v)
    }
    pub fn affine(self)->Option<[f32;6]>{
        let [a,b,c,d,e,f,g,h,i]=self.0;
        if g.abs()>1e-12||h.abs()>1e-12||i.abs()<1e-12{return None;}
        Some([a,d,b,e,c,f].map(|v|(v/i) as f32))
    }
    fn div(self,[x,y]:[f64;2])->f64{self.0[6]*x+self.0[7]*y+self.0[8]}
    pub fn map(self,p:[f64;2])->[f64;2]{
        let [a,b,c,d,e,f,_,_,_]=self.0;
        let [x,y]=p;let scale=self.div(p).recip();
        [(a*x+b*y+c)*scale,(d*x+e*y+f)*scale]
    }
    pub(super) fn inverse(self)->Result<Self>{
        let [a,b,c,d,e,f,g,h,i]=self.0;
        let v=[e*i-f*h,c*h-b*i,b*f-c*e,f*g-d*i,a*i-c*g,c*d-a*f,d*h-e*g,b*g-a*h,a*e-b*d];
        let determinant=a*v[0]+b*v[3]+c*v[6];
        if !determinant.is_finite()||determinant.abs()<1e-14{return Err(GEOMETRY.into());}
        Ok(Self(v.map(|x|x/determinant)))
    }
    pub fn check(self,[w,h]:Coord)->Result<()>{
        self.inverse()?;
        for p in corners(0.,0.,w as f64,h as f64){
            if self.div(p)*self.0[8]<=1e-14||self.map(p).iter().any(|n|!n.is_finite()||n.abs()>1e7){
                return Err(GEOMETRY.into());
            }
        }
        Ok(())
    }
}
fn corners(l:f64,t:f64,r:f64,b:f64)->[[f64;2];4]{[[l,t],[r,t],[r,b],[l,b]]}
fn pages(src:&Tiles,size:Coord,target:Coord,map:Matrix,budget:usize,ctx:&Context)->Result<BTreeSet<Coord>>{
    let mut out=BTreeSet::new();
    let mut work=budget.saturating_mul(2).min(128<<20);
    for ([x,y],_) in src.iter(){
        ctx.checkpoint()?;
        let x=x*EDGE;let y=y*EDGE;
        if x>=size[0]||y>=size[1]{continue;}
        let mut lo=target.map(f64::from);let mut hi=[0f64;2];
        for p in corners(x.saturating_sub(1) as f64,y.saturating_sub(1) as f64,
            (x+EDGE+1).min(size[0]) as f64,(y+EDGE+1).min(size[1]) as f64){
            let q=map.map(p);
            for i in 0..2{lo[i]=lo[i].min(q[i]);hi[i]=hi[i].max(q[i]);}
        }
        let [x0,y0]=lo.map(|v|v.floor().max(0.) as u32/EDGE);
        let [x1,y1]=[0,1].map(|i|(hi[i].ceil() as u32).min(target[i]).div_ceil(EDGE));
        for cy in y0..y1{for cx in x0..x1{
            work=work.checked_sub(1).ok_or(LIMIT)?;
            out.insert([cx,cy]);
            if out.len()>budget/1024{return Err(LIMIT.into());}
        }}
    }
    Ok(out)
}
fn sample(source:&Tiles,[w,h]:Coord,base:Color,[px,py]:[f64;2])->Color{
    if px<0.||py<0.||px>=w as f64||py>=h as f64||!px.is_finite()||!py.is_finite(){return base;}
    let x=(px-0.5).clamp(0.,(w-1) as f64);
    let y=(py-0.5).clamp(0.,(h-1) as f64);
    let x0=x as u32;let y0=y as u32;let x1=(x0+1).min(w-1);let y1=(y0+1).min(h-1);
    let at=|x,y|source.tile(tiles::coord(x,y)).map_or(base,|t|t.span(tiles::offset(x,y),1)[0]);
    let u=x-x0 as f64;let v=y-y0 as f64;
    if u<1e-10&&v<1e-10{return at(x0,y0);}
    let weights=[(1.-u)*(1.-v),u*(1.-v),(1.-u)*v,u*v];
    let mut sum=[0.;4];
    for (p,k) in [at(x0,y0),at(x1,y0),at(x0,y1),at(x1,y1)].into_iter().zip(weights){
        let a=k*f64::from(p[3]);
        sum[3]+=a;
        for c in 0..3{sum[c]+=f64::from(p[c])*a;}
    }
    if sum[3]<=0.{return [0;4];}
    let mut color=[0;4];
    for c in 0..3{color[c]=(sum[c]/sum[3]).round() as u16;}
    color[3]=sum[3].round() as u16;
    color
}
pub(super) fn plane(src:&Tiles,size:Coord,target:Coord,depth:Depth,map:Matrix,base:Color,free:&mut usize,ctx:&Context)->Result<Tiles>{
    map.check(size)?;
    if size==target&&map==Matrix::IDENTITY&&depth==Depth::Sixteen{return Ok(src.clone());}
    let inverse=map.inverse()?;
    let pending=pages(src,size,target,map,*free,ctx)?;
    let scratch=pending.len()*96;
    let mut output=Tiles::default();
    for [cx,cy] in pending{
        ctx.checkpoint()?;
        if *free<scratch+PAGE{return Err(LIMIT.into());}
        let x=cx*EDGE;let y=cy*EDGE;
        let mut data=vec![base;PIXELS];let mut changed=false;
        for j in 0..EDGE.min(target[1]-y){for i in 0..EDGE.min(target[0]-x){
            let pos=inverse.map([f64::from(x+i)+0.5,f64::from(y+j)+0.5]);
            let p=sample(src,size,base,pos);
            let q=if depth==Depth::Eight{canvas::rgba16(canvas::rgba8(p))}else{p};
            data[(j as usize)*SIDE+i as usize]=q;
            changed|=q!=base;
        }}
        if changed{
            *free-=PAGE;
            output.set([cx,cy],Tile::from_pixels(data).map(Arc::new));
        }
    }
    Ok(output)
}
pub(super) fn instance(src:&Tiles,size:Coord,target:Coord,depth:Depth,map:Matrix,free:&mut usize,ctx:&Context)->Result<Tiles>{
    if size==target&&map==Matrix::IDENTITY&&depth==Depth::Sixteen{return Ok(src.clone());}
    for fit in Fit::ALL{
        if fit.matrix(size,target)==map{
            let output=fit.size(size,target);
            if output.iter().all(|n|*n<=canvas::MAX_SIDE){
                let mut image=Document::new(size[0],size[1],Depth::Sixteen)?;
                image.paper=None;
                image.active_mut().pixels=src.clone();
                let pixels=mousedraw_output::place(&image,output,target,depth,*free,ctx)?;
                *free=free.checked_sub(pixels.len()*PAGE).ok_or(LIMIT)?;
                return Ok(pixels);
            }
        }
    }
    plane(src,size,target,depth,map,[0;4],free,ctx)
}
