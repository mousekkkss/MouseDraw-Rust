//! Histograms are made from the linear source and encoded result of the proof,
//! before display clipping, screen conversion and mask overlays.
use super::{Light,spatial};
use mousedraw_canvas::{Coord,Tiles,SIDE,Color};
use mousedraw_workset::Context;
use std::sync::Arc;

const N:usize=1024;
pub struct Analysis{
    pub channels:[Vec<u32>;4],
    pub count:u32,
    pub shadows:u32,
    pub highlights:u32,
}
pub struct DevelopStudy{
    pub source:Analysis,
    pub result:Analysis,
    pub suggested:Light,
    pub clipped:Vec<u8>,
}
fn unit(v:f64)->f64{v.clamp(0.,1.)}
fn linear(c:Color)->[f64;3]{
    let t=spatial::decode_srgb();
    [c[0],c[1],c[2]].map(|q|t[q as usize] as f64)
}
fn neutral([r,g,b]:[f64;3])->[f64;2]{
    if r.min(g).min(b)<1e-6{return [0.;2]}
    let temperature=(b/r).log2()*50.;
    let tint=(g/(r*b).sqrt()).log2()*(200./3.);
    [temperature,tint].map(|q|q.round().clamp(-100.,100.))
}
impl Analysis{
    fn new()->Self{Self{channels:std::array::from_fn(|_|vec![0;N]),count:0,shadows:0,highlights:0}}
    fn push(&mut self,c:[f64;3],clip:u8){
        self.count+=1;
        if clip&1!=0{self.shadows+=1}
        if clip&2!=0{self.highlights+=1}
        let [r,g,b]=c;let y=0.2126*r+0.7152*g+0.0722*b;
        for (v,bins) in [r,g,b,y].into_iter().zip(&mut self.channels){
            bins[(v*65535.).round() as usize>>6]+=1
        }
    }
    fn quantile(&self,fraction:f64)->f64{
        let target=fraction*self.count as f64;
        let mut total=0;
        for (i,&n) in self.channels[3].iter().enumerate(){
            total+=n;
            if total as f64>=target{return (i as f64+0.5)/N as f64}
        }
        1.
    }
}
fn clipping([r,g,b,_]:Color)->u8{
    u8::from(r.min(g).min(b)==0)+2*u8::from(r.max(g).max(b)==65535)
}
pub(crate) fn analyze(src:&Tiles,image:&Tiles,size:Coord,ctx:&Context)->Result<Arc<DevelopStudy>,String>{
    let mut source=Analysis::new();
    let mut result=Analysis::new();
    let mut clipped=vec![0;(size[0]*size[1]) as usize];
    let mut average=[0.;3];
    for (key,tile) in src.iter(){
        ctx.checkpoint()?;
        let [w,h]=super::render::valid(size,key);
        for y in 0..h{for x in 0..w{
            let p=tile.pixels()[y*SIDE+x];
            if p[3]==0{continue}
            let c=linear(p);
            source.push(c,clipping(p));
            let [r,g,b]=c;
            let min=r.min(g).min(b);let max=r.max(g).max(b);
            if min>0.01&&max<0.99&&min>0.5*max{
                let weight=(2.*min/max-1.).powi(2);
                for k in 0..3{average[k]+=weight*c[k]}
            }
        }}
    }
    for (key,tile) in image.iter(){
        ctx.checkpoint()?;
        let [w,h]=super::render::valid(size,key);
        for y in 0..h{for x in 0..w{
            let p=tile.pixels()[y*SIDE+x];
            if p[3]==0{continue}
            let clip=clipping(p);
            clipped[(key[1] as usize*SIDE+y)*size[0] as usize+key[0] as usize*SIDE+x]=clip;
            result.push([p[0],p[1],p[2]].map(|v|v as f64/65535.),clip);
        }}
    }
    let mut suggested=Light::default();
    if source.count>0{
        let black=source.quantile(0.01);
        let ev=(0.18/source.quantile(0.5).max(0.002)).log2().clamp(-2.5,2.5);
        let white=source.quantile(0.99)*ev.exp2();
        suggested.exposure=(ev*70.).round()/100.;
        suggested.shadows=(40.-1000.*black).round().clamp(0.,35.);
        suggested.highlights=(-70.*unit(white-0.72)).round();
        suggested.whites=(36.*(0.92-white)).round().clamp(-22.,27.);
        suggested.blacks=(-170.*black).round().max(-25.);
        suggested.vibrance=9.;
        [suggested.temperature,suggested.tint]=neutral(average);
    }
    Ok(Arc::new(DevelopStudy{source,result,suggested,clipped}))
}
pub(crate) fn sample(image:&Tiles,size:Coord,uv:[f32;2])->Option<([u8;3],[f64;2])>{
    let [x,y]=[0,1].map(|k|((uv[k]*size[k] as f32) as u32).min(size[k]-1));
    let mut total=0.;let mut sum=[0.;3];
    for j in y.saturating_sub(2)..=(y+2).min(size[1]-1){
        for i in x.saturating_sub(2)..=(x+2).min(size[0]-1){
            let p=image.pixel(i,j);
            let a=p[3] as f64;total+=a;
            for (v,q) in sum.iter_mut().zip(linear(p)){*v+=q*a}
        }
    }
    if total==0.{return None}
    let c=sum.map(|q|unit(q/total));
    Some((c.map(|q|(spatial::encode_srgb(q)*255.).round() as u8),neutral(c)))
}
