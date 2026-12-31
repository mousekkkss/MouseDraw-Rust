use super::*;
use std::collections::VecDeque;
pub(super) fn range(src:Input<'_>,radius:u32,threshold:f64,triangle:bool,ctx:&Context)->Result<Tiles,String>{
    let r=radius as i64;
    let t=if triangle{threshold.max(514.)*2.55}else{threshold};
    src.map(Domain::Image,ctx,|x,y,mut p|{
        if p[3]==0{return p}
        let mut weight=[0.;3];let mut sum=[0.;3];
        for j in y as i64-r..=y as i64+r{
            for i in x as i64-r..=x as i64+r{
                let q=src.near(i,j);
                if q[3]==0{continue}
                for k in 0..3{
                    let d=p[k].abs_diff(q[k]) as f64;
                    if d>t{continue}
                    let w=q[3] as f64*if triangle{t-d}else{1.};
                    weight[k]+=w;sum[k]+=w*q[k] as f64;
                }
            }
        }
        for k in 0..3{if weight[k]>0.{p[k]=word(sum[k]/weight[k])}}
        p
    })
}
pub(super) fn median(src:Input<'_>,radius:u32,pad:bool,ctx:&Context)->Result<Tiles,String>{
    let r=radius as i64;
    let mut data:[Vec<u16>;3]=std::array::from_fn(|_|Vec::with_capacity((2*radius as usize+1).pow(2)));
    src.map(Domain::Image,ctx,|x,y,mut p|{
        if p[3]==0{return p}
        for list in &mut data{list.clear()}
        for j in y as i64-r..=y as i64+r{for i in x as i64-r..=x as i64+r{
            if !pad&&(i<0||j<0||i>=src.size[0] as i64||j>=src.size[1] as i64){continue}
            let q=src.near(i,j);
            if q[3]>0{for c in 0..3{data[c].push(q[c])}}
        }}
        for (c,v) in data.iter_mut().enumerate(){
            let mid=v.len()/2;p[c]=*v.select_nth_unstable(mid).1;
        }
        p
    })
}
fn extrema(line:&[u16],dst:&mut [u16],q:&mut VecDeque<usize>,r:usize,high:bool){
    q.clear();
    for (i,&v) in line.iter().enumerate(){
        while q.front().is_some_and(|&j|j+2*r<i){q.pop_front();}
        while q.back().is_some_and(|&j|if high{line[j]<=v}else{line[j]>=v}){q.pop_back();}
        q.push_back(i);
        if i>=2*r{dst[i-2*r]=line[q[0]]}
    }
}
pub(super) fn extrema_image(src:Input<'_>,radius:u32,high:bool,ctx:&Context)->Result<Tiles,String>{
    let mut out=Tiles::default();
    let r=radius as usize;let n=SIDE+2*r;
    let mut q=VecDeque::with_capacity(r*2+1);
    let mut horizontal=vec![0u16;n*SIDE];
    let mut line=vec![0u16;n];let mut column=[0;SIDE];
    for (key,t) in src.tex.iter(){
        ctx.checkpoint()?;
        let mut result=t.read_pixels().into_owned();let [w,h]=valid(src.size,key);
        let [x0,y0]=key.map(|v|v as i64*SIDE as i64-r as i64);
        for c in 0..3{
            for j in 0..n{
                for (i,v) in line.iter_mut().enumerate(){
                    let v0=src.near(x0+i as i64,y0+j as i64);
                    *v=if v0[3]>0{v0[c]}else if high{0}else{65535};
                }
                extrema(&line,&mut horizontal[j*SIDE..j*SIDE+SIDE],&mut q,r,high);
            }
            for x in 0..w{
                for (j,v) in line.iter_mut().enumerate(){*v=horizontal[j*SIDE+x]}
                extrema(&line,&mut column,&mut q,r,high);
                for y in 0..h{
                    let p=&mut result[y*SIDE+x];
                    if p[3]!=0{p[c]=column[y]}
                }
            }
        }
        put(&mut out,key,result);
    }
    Ok(out)
}
