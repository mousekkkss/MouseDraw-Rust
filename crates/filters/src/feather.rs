//! Blur an A16 mask with three running box filters. Each output tile gets the
//! entire halo it needs. Unallocated pages inherit a constant, including white.
use super::{Mask,MEMORY};
use mousedraw_canvas::{Coord,Selection,SIDE,EDGE};
use mousedraw_workset::Context;
use std::collections::BTreeSet;
pub fn feather_bytes(m:&Mask,size:Coord,r:u32)->usize{
    let extent=(3*r.min(60)).div_ceil(EDGE) as usize*2+1;
    let count=m.pages().saturating_mul(extent*extent).min((size[0].div_ceil(EDGE)*size[1].div_ceil(EDGE)) as usize);
    count.saturating_mul(SIDE*SIDE*2+96).saturating_add(3<<20)
}
fn transpose_box(input:&[f32],out:&mut [f32],n:usize,r:usize){
    let width=(r*2+1) as f64;
    for (y,line) in input.chunks_exact(n).enumerate(){
        let mut sum=line[..=r].iter().map(|v|*v as f64).sum::<f64>()+line[0] as f64*r as f64;
        for x in 0..n{
            out[x*n+y]=(sum/width) as f32;
            sum+=line[(x+r+1).min(n-1)] as f64-line[x.saturating_sub(r)] as f64;
        }
    }
}
pub fn feather(m:&Mask,size:Coord,r:u32,budget:usize,ctx:&Context)->Result<Mask,String>{
    if r==0||m.pages()==0{return Ok(m.clone())}
    if r>60||size.contains(&0)||size.iter().any(|&n|n>mousedraw_canvas::MAX_SIDE)||feather_bytes(m,size,r)>budget{return Err(MEMORY.into())}
    let delta=(3*r).div_ceil(EDGE);
    let mut pages=BTreeSet::new();
    let mut push=|[x,y]:Coord|{
        for j in y.saturating_sub(delta)..=(y+delta).min((size[1]-1)/EDGE){
            for i in x.saturating_sub(delta)..=(x+delta).min((size[0]-1)/EDGE){pages.insert([i,j]);}
        }
    };
    match m{Mask::Luma(t)|Mask::Plane(t,_)=>for (k,_) in t.iter(){push(k)},Mask::Coverage(s)=>for (k,_) in s.iter(){push(k)}}
    let halo=3*r as usize;
    let n=SIDE+2*halo;
    let mut a=vec![0.;n*n];let mut b=a.clone();
    let mut out=Selection::new(size,m.base());
    for key in pages{
        ctx.checkpoint()?;
        let upper=key.map(|q|q*EDGE);
        let index=|axis:usize,k:usize|(upper[axis]+k as u32).saturating_sub(halo as u32).min(size[axis]-1);
        for (j,line) in a.chunks_exact_mut(n).enumerate(){
            let y=index(1,j);
            for (i,v) in line.iter_mut().enumerate(){*v=m.value(index(0,i),y) as f32}
        }
        for _ in 0..3{
            transpose_box(&a,&mut b,n,r as usize);
            transpose_box(&b,&mut a,n,r as usize);
        }
        let mut v=vec![m.base();SIDE*SIDE];let [w,h]=super::render::valid(size,key);
        for j in 0..h{for i in 0..w{
            v[j*SIDE+i]=a[(j+halo)*n+i+halo].round() as u16;
        }}
        out.set_page(key,v)?;
    }
    Ok(Mask::Coverage(out))
}
#[cfg(test)]
mod checks{
    use super::*;
    #[test]
    fn symmetric_impulse_crosses_the_page_boundary(){
        let mut s=Selection::new([257,4],0);s.row_mut(128,0)[0]=65535;
        let m=Mask::Coverage(s);
        let b=feather(&m,[257,4],3,8<<20,&Context::standalone()).unwrap();
        assert!(b.value(127,0)>0);
        assert_eq!(b.value(126,1),b.value(130,1));
        assert_eq!(b.value(115,0),0)
    }
}
