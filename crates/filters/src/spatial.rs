//! Regional kernels always receive absolute coordinates. Intermediate images
//! are sparse RGBA16 pages. A companion coverage plane is never inferred from
//! the brush selection or from a display thumbnail.
mod blur;
mod local;
mod rank;
mod optics;
mod photo;
mod style;
mod art;
mod geometry;
mod cells;
mod edge;
mod threshold;
mod restore;
mod guide;
mod gallery;
pub(crate) use gallery::{encode as encode_srgb,decode as decode_srgb};
mod field;
mod matte;
mod camera;
mod coverage;
pub(crate) use coverage::overlay as develop_overlay;
pub use matte::{Matting,MatteMode};
pub(crate) use gallery::budget as gallery_budget;
mod color;
mod atmosphere;
use crate::{Recipe,Step,render::{mix,valid,put}};
use mousedraw_canvas::{Blend,Color,Coord,Depth,EDGE,SIDE,PIXELS,CLEAR,Tiles,blend,mul,rgba8,rgba16};
use mousedraw_tone::{luma,word,MAX};
use mousedraw_workset::Context;
use std::collections::BTreeSet;

#[derive(Clone,Copy)]
pub(super) struct Input<'a>{pub tex:&'a Tiles,pub size:Coord}
impl Input<'_>{
    fn at(self,x:u32,y:u32)->Color{self.tex.pixel(x,y)}
    fn near(self,x:i64,y:i64)->Color{
        self.at(x.clamp(0,self.size[0] as i64-1) as u32,y.clamp(0,self.size[1] as i64-1) as u32)
    }
    fn read(self,x:f64,y:f64)->Color{
        self.near(x.round() as i64,y.round() as i64)
    }
    fn gather(self,x:f64,y:f64,weight:f64,acc:&mut Sum){
        let u=x.clamp(0.,(self.size[0]-1) as f64);
        let v=y.clamp(0.,(self.size[1]-1) as f64);
        let i=u as u32;let j=v as u32;
        let dx=u.fract();let dy=v.fract();
        acc.add(self.at(i,j),weight*(1.-dx)*(1.-dy));
        if dx!=0.{acc.add(self.at(i+1,j),weight*dx*(1.-dy))}
        if dy!=0.{
            acc.add(self.at(i,j+1),weight*(1.-dx)*dy);
            if dx!=0.{acc.add(self.at(i+1,j+1),weight*dx*dy)}
        }
    }
    fn sample(self,x:f64,y:f64)->Color{
        if x.fract()==0.&&y.fract()==0.{return self.read(x,y)}
        let mut s=Sum::default();self.gather(x,y,1.,&mut s);
        s.result(self.read(x.floor(),y.floor()))
    }
    fn center(self)->[f64;2]{self.size.map(|d|(d as f64-1.)*0.5)}
    fn pages(self,domain:Domain)->BTreeSet<Coord>{
        let mut set=BTreeSet::new();
        let [cw,ch]=self.size.map(|q|q.div_ceil(EDGE));
        let extra=match domain{Domain::Image=>0,Domain::Halo(n)=>n.div_ceil(EDGE),Domain::Full=>{
            for y in 0..ch{set.extend((0..cw).map(|x|[x,y]));}
            return set
        }};
        for ([x,y],_) in self.tex.iter(){
            for j in y.saturating_sub(extra)..=(y+extra).min(ch-1){
                for i in x.saturating_sub(extra)..=(x+extra).min(cw-1){set.insert([i,j]);}
            }
        }
        set
    }
    fn map(self,domain:Domain,ctx:&Context,mut f:impl FnMut(u32,u32,Color)->Color)->Result<Tiles,String>{
        self.map_set(self.pages(domain),ctx,|x,y,c|f(x,y,c))
    }
    fn map_set(self,keys:BTreeSet<Coord>,ctx:&Context,mut f:impl FnMut(u32,u32,Color)->Color)->Result<Tiles,String>{
        let mut out=Tiles::default();
        for key in keys{
            ctx.checkpoint()?;
            let [w,h]=valid(self.size,key);
            let mut pixels=vec![CLEAR;PIXELS];
            let page=self.tex.tile(key);
            for j in 0..h{
                if j&15==15{ctx.checkpoint()?}
                let y=key[1]*EDGE+j as u32;
                let mut scratch=[CLEAR;SIDE];
                let row=page.map(|p|p.scan(j*SIDE,&mut scratch[..w]));
                for i in 0..w{
                    let k=j*SIDE+i;
                    let original=row.map_or(CLEAR,|p|p[i]);
                    pixels[k]=f(key[0]*EDGE+i as u32,y,original);
                }
            }
            if let Some(prior)=page&&prior.matches_pixels(&pixels){
                out.set(key,Some(prior.clone()));
            }else{put(&mut out,key,pixels)}
        }
        Ok(out)
    }
}
#[derive(Clone,Copy)]
enum Domain{Image,Halo(u32),Full}
#[derive(Default,Clone,Copy)]
struct Sum{v:[f64;4],total:f64}
impl Sum{
    #[inline]
    fn add(&mut self,p:Color,weight:f64){
        let a=weight*p[3] as f64;
        self.total+=weight;
        for (v,c) in self.v.iter_mut().zip(p).take(3){*v+=a*c as f64}
        self.v[3]+=a
    }
    fn result(self,mut fallback:Color)->Color{
        if self.total<=0.{return fallback}
        if self.v[3]>0.{for i in 0..3{fallback[i]=word(self.v[i]/self.v[3])}}
        fallback[3]=word(self.v[3]/self.total);
        fallback
    }
}
fn gray(v:f64,a:u16)->Color{let n=word(v);[n,n,n,a]}
fn rgb(v:[f64;3],a:u16)->Color{[word(v[0]),word(v[1]),word(v[2]),a]}
fn dot(x:f64,y:f64,interval:f64,angle:f64,value:f64)->f64{
    let (s,c)=angle.to_radians().sin_cos();
    let u=(x*c+y*s)/interval;
    let v=(y*c-x*s)/interval;
    let dis=(u-u.round()).hypot(v-v.round());
    let radius=((1.-value/MAX).max(0.)/std::f64::consts::PI).sqrt();
    MAX*((dis-radius)*interval+0.5).clamp(0.,1.)
}

pub(crate) fn extra_pages(r:&Recipe,pages:u64,full:u64,scale:f64)->u64{
    if pages==0{return 0}
    let radius=match r.code{
        18|26|31=>4.*r.value(0)*scale,
        19|34=>r.value(0)*scale,
        20=>0.5*r.value(0)*scale+1.,
        24|38|39=>4.*r.value(1)*scale,
        21|22|44..=49|55|83|84=>return full,
        50..=52|63|64|66|67|68|82=>4.*r.value(0)*scale+1.,
        53=>r.values[..4].iter().copied().fold(0f64,f64::max)*scale+1.,
        54=>r.value(0)*scale*3.+1.,
        88=>4.*r.value(0)+1.,
        90|91|94=>(4.*r.value(2)+r.value(0).abs().max(r.value(1).abs()))*scale+1.,
        92|93|95=>4.*r.value(0)*scale+1.,
        96=>(4.*r.value(2)+r.value(1))*scale+1.,
        97..=99=>4.*r.value(0).max(r.value(1))*scale+1.,
        100..=111|113=>4.*24.*scale+1.,
        117=>4.*r.value(1)*scale+1.,
        118|119|127..=133=>return full,
        121=>r.value(1)*scale+1.,
        122|126=>2.*r.value(0)*scale+1.,
        141..=143|147|152|160=>4.*r.value(0)*scale+1.,
        _=>return pages,
    };
    let k=1+2*(radius.ceil() as u64).max(1).div_ceil(EDGE as u64);
    (pages*k*k).min(full)
}
pub(crate) fn run(image:&Tiles,size:Coord,r:&Recipe,depth:Depth,step:&Step,scale:f64,ctx:&Context)->Result<Tiles,String>{
    if image.is_empty(){return Ok(Tiles::default())}
    let src=Input{tex:image,size};
    let result=match r.code{
        18..=49=>local::execute(src,r,scale,ctx)?,
        50..=62=>optics::execute(src,r,scale,ctx)?,
        63..=89=>photo::execute(src,r,scale,ctx)?,
        90..=99=>style::execute(src,r,scale,ctx)?,
        100..=117=>art::execute(src,r,scale,ctx)?,
        118..=133=>geometry::execute(src,r,scale,ctx)?,
        134..=140=>edge::execute(src,r,scale,ctx)?,
        141..=161=>restore::execute(src,r,scale,ctx)?,
        162..=190=>color::execute(src,r,scale,ctx)?,
        _=>return Err("尚未支持的空间滤镜".into()),
    };
    combine(src,result,step,depth,ctx)
}
fn combine(src:Input<'_>,result:Tiles,step:&Step,depth:Depth,ctx:&Context)->Result<Tiles,String>{
    let mask=step.mask.as_ref().filter(|_|step.mask_enabled);
    let focus=step.focus.map(|f|f.field(src.size));
    if step.opacity==65535&&mask.is_none()&&focus.is_none()&&step.blend==Blend::Normal&&depth==Depth::Sixteen{return Ok(result)}
    let mut pages=src.pages(Domain::Image);
    pages.extend(result.iter().map(|(k,_)|k));
    src.map_set(pages,ctx,|x,y,p|{
        let alpha=mask.map_or(step.opacity,|m|mul(step.opacity,m.value(x,y)));
        let alpha=focus.map_or(alpha,|f|f.apply(x,y,alpha));
        if alpha==0{return p}
        let c=mix(p,result.pixel(x,y),alpha,step.blend,x,y,src.size[0]);
        if depth==Depth::Eight{rgba16(rgba8(c))}else{c}
    })
}
pub(crate) fn run_gallery(image:&Tiles,size:Coord,g:&crate::Gallery,depth:Depth,step:&Step,draft:bool,ctx:&Context)->Result<Tiles,String>{
    let input=Input{tex:image,size};
    let result=gallery::apply(input,g,step,draft,ctx)?;
    combine(input,result,step,depth,ctx)
}
pub fn gallery_map(step:&Step,size:Coord,depth:bool,ctx:&Context)->Result<Tiles,String>{
    let crate::Op::Gallery(g)=&step.op else{return Err("当前步骤不是模糊画廊".into())};
    g.validate()?;
    if !size.into_iter().all(|n|(1..=65536).contains(&n)){return Err("画廊尺寸无效".into())}
    let model=field::Field::new(g,size,step.depth.as_ref(),ctx)?;
    let empty=Tiles::default();
    Input{tex:&empty,size}.map(Domain::Full,ctx,|x,y,_|{
        let value=if depth{model.measure(x,y)}else{model.at(x,y).amount};
        let v=word(value*MAX);
        if v==0{CLEAR}else{[65535,65535,65535,v]}
    })
}
pub(crate) fn run_matte(image:&Tiles,size:Coord,m:&Matting,depth:Depth,step:&Step,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let src=Input{tex:image,size};
    let result=matte::execute(src,m,step,scale,ctx)?;
    combine(src,result,step,depth,ctx)
}
pub(crate) fn run_develop(image:&Tiles,size:Coord,d:&crate::Develop,depth:Depth,step:&Step,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let src=Input{tex:image,size};
    let result=camera::execute(src,d,scale,ctx)?;
    combine(src,result,step,depth,ctx)
}
