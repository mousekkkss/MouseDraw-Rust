//! Reconstruct straight edge colours while preserving the original alpha.
//! The optional layer mask describes the old matte, not the region to edit.
use super::*;
use serde::{Deserialize,Serialize};
#[derive(Debug,Clone,Copy,Serialize,Deserialize,PartialEq,Eq)]
pub enum MatteMode{Defringe,White,Black,Custom}
impl MatteMode{
    pub fn name(self)->&'static str{match self{
        Self::Defringe=>"去边",Self::White=>"移除白色杂边",Self::Black=>"移除黑色杂边",Self::Custom=>"移除指定底色"
    }}
}
#[derive(Debug,Clone,Copy,Serialize,Deserialize,PartialEq)]
pub struct Matting{
    pub mode:MatteMode,pub width:u16,pub threshold:f64,pub amount:f64,pub color:[u8;3],pub density:u16,
}
impl Matting{
    pub fn new(mode:MatteMode)->Self{
        Self{mode,width:1,threshold:95.,amount:100.,color:[255;3],density:65535}
    }
    pub fn validate(&self)->Result<(),String>{
        if !(1..=128).contains(&self.width)||!(1.0..=100.).contains(&self.threshold)||!(0.0..=100.).contains(&self.amount){
            return Err("修边范围或强度无效".into())
        }
        Ok(())
    }
    fn coverage(&self,p:Color,x:u32,y:u32,step:&Step)->f64{
        let mut value=p[3] as f64;
        if let Some(mask)=&step.depth{
            value*=1.-(1.-mask.value(x,y) as f64/MAX)*(self.density as f64/MAX)
        }
        value
    }
}
fn unmatte(src:Input<'_>,m:&Matting,step:&Step,ctx:&Context)->Result<Tiles,String>{
    let old=match m.mode{MatteMode::White=>[MAX;3],MatteMode::Black=>[0.;3],_=>m.color.map(|v|v as f64*257.)};
    src.map(Domain::Image,ctx,|x,y,p|{
        let alpha=m.coverage(p,x,y,step);
        if alpha<=0.||alpha>=MAX{return p}
        let q=std::array::from_fn(|k|{
            let stored=p[k] as f64;
            let straight=(old[k]+(stored-old[k])*MAX/alpha).clamp(0.,MAX);
            stored+(straight-stored)*m.amount*0.01
        });
        rgb(q,p[3])
    })
}
const INTERIOR:u8=255;
const QUEUED:u8=254;
fn neighbours(i:usize,w:usize,h:usize,mut f:impl FnMut(usize)){
    let x=i%w;let y=i/w;
    for j in y.saturating_sub(1)..=(y+1).min(h-1){
        for k in x.saturating_sub(1)..=(x+1).min(w-1){
            let pos=j*w+k;if pos!=i{f(pos)}
        }
    }
}
/// Use a two-radius halo. The first radius decides whether a point is a
/// donor, and the second bounds how far that colour can propagate.
fn defringe(src:Input<'_>,m:&Matting,step:&Step,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let radius=(m.width as f64*scale).round().clamp(1.,128.) as usize;
    let pad=(2*radius+2) as u32;
    let gate=(MAX*m.threshold*0.01).round().max(1.);
    let mut field=Vec::<u8>::new();let mut donors=Vec::<u32>::new();
    let mut frontier=Vec::<u32>::new();let mut out=Tiles::default();
    for (key,page) in src.tex.iter(){
        ctx.checkpoint()?;
        let [ox,oy]=key.map(|v|v*EDGE);
        let x0=ox.saturating_sub(pad);let y0=oy.saturating_sub(pad);
        let xmax=src.size[0].min(ox+EDGE+pad);let ymax=src.size[1].min(oy+EDGE+pad);
        let w=(xmax-x0) as usize;let h=(ymax-y0) as usize;let len=w*h;
        field.resize(len,0);
        let position=|i:usize|[x0+(i%w) as u32,y0+(i/w) as u32];
        for y in 0..h{
            if y&31==0{ctx.checkpoint()?}
            for x in 0..w{
                let i=y*w+x;
                let [u,v]=position(i);
                let alpha=m.coverage(src.at(u,v),u,v,step);
                if alpha<=0.{field[i]=0;continue}
                let mut d=INTERIOR;
                if x>0{d=d.min(field[i-1])}
                if y>0{
                    d=d.min(field[i-w]);
                    if x>0{d=d.min(field[i-w-1])}
                    if x+1<w{d=d.min(field[i-w+1])}
                }
                field[i]=if d<radius as u8{d+1}else{INTERIOR}
            }
        }
        for y in (0..h).rev(){for x in (0..w).rev(){
            let i=y*w+x;
            if field[i]<2{continue}
            let mut d=INTERIOR;
            if x+1<w{d=d.min(field[i+1])}
            if y+1<h{
                d=d.min(field[i+w]);
                if x>0{d=d.min(field[i+w-1])}
                if x+1<w{d=d.min(field[i+w+1])}
            }
            if d<radius as u8{field[i]=field[i].min(d+1)}
        }}
        frontier.clear();
        donors.resize(len,u32::MAX);donors.fill(u32::MAX);
        for i in 0..len{
            if field[i]!=INTERIOR{continue}
            let [x,y]=position(i);
            if m.coverage(src.at(x,y),x,y,step)<gate{field[i]=radius as u8}
            else{donors[i]=i as u32}
        }
        for i in 0..len{
            if field[i]==0||field[i]==INTERIOR{continue}
            let mut ready=false;
            neighbours(i,w,h,|p|ready|=field[p]==INTERIOR);
            if ready{field[i]=QUEUED;frontier.push(i as u32)}
        }
        let mut head=0;
        for _ in 0..radius{
            ctx.checkpoint()?;
            let end=frontier.len();if head==end{break}
            for j in head..end{
                let i=frontier[j] as usize;
                let mut best=(2*radius*radius+1,u32::MAX);
                neighbours(i,w,h,|p|{
                    if field[p]!=INTERIOR{return}
                    let k=donors[p] as usize;
                    let distance=(i%w).abs_diff(k%w).pow(2)+(i/w).abs_diff(k/w).pow(2);
                    if distance<best.0{best=(distance,donors[p])}
                });
                donors[i]=best.1
            }
            for j in head..end{
                let i=frontier[j] as usize;
                if donors[i]==u32::MAX{continue}
                field[i]=INTERIOR;
                neighbours(i,w,h,|p|{
                    if field[p]>0&&field[p]<QUEUED{field[p]=QUEUED;frontier.push(p as u32)}
                });
            }
            head=end
        }
        let mut pixels=page.read_pixels().into_owned();
        let [width,height]=valid(src.size,key);
        for y in 0..height{for x in 0..width{
            let i=(oy as usize-y0 as usize+y)*w+ox as usize-x0 as usize+x;
            let j=donors[i];
            if j==u32::MAX||j==i as u32{continue}
            let [u,v]=position(j as usize);
            let donor=src.at(u,v);
            let p=&mut pixels[y*SIDE+x];
            for k in 0..3{p[k]=word(p[k] as f64+(donor[k] as f64-p[k] as f64)*m.amount*0.01)}
        }}
        if page.matches_pixels(&pixels){out.set(key,Some(page.clone()))}else{put(&mut out,key,pixels)}
    }
    Ok(out)
}
pub(super) fn execute(src:Input<'_>,m:&Matting,step:&Step,scale:f64,ctx:&Context)->Result<Tiles,String>{
    if m.amount==0.{return Ok(src.tex.clone())}
    if m.mode==MatteMode::Defringe{defringe(src,m,step,scale,ctx)}else{unmatte(src,m,step,ctx)}
}
