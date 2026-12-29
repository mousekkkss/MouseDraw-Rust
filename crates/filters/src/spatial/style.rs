use super::*;
use std::collections::VecDeque;
/// Sliding envelope of a 32-bit associated channel or the unscaled alpha.
fn window(line:&[u32],dst:&mut [u32],queue:&mut VecDeque<usize>,r:usize,high:bool){
    queue.clear();
    for (x,&n) in line.iter().enumerate(){
        while queue.front().is_some_and(|&i|i+2*r<x){queue.pop_front();}
        while queue.back().is_some_and(|&i|if high{line[i]<=n}else{line[i]>=n}){queue.pop_back();}
        queue.push_back(x);
        if x>=2*r{dst[x-2*r]=line[queue[0]]}
    }
}
fn envelope(src:Input<'_>,r:[usize;2],high:bool,alpha_only:bool,ctx:&Context)->Result<Tiles,String>{
    if r==[0,0]{return Ok(src.tex.clone())}
    let [rx,ry]=r;
    let nx=SIDE+2*rx;let ny=SIDE+2*ry;
    let mut horizontal=vec![0;SIDE*ny];
    let mut line=vec![0;nx.max(ny)];let mut result=[0;SIDE];
    let mut queue=VecDeque::with_capacity(nx.max(ny));let mut dst=Tiles::default();
    let domain=if high{Domain::Halo(rx.max(ry) as u32)}else{Domain::Image};
    for key in src.pages(domain){
        ctx.checkpoint()?;
        let [w,h]=valid(src.size,key);
        let ox=key[0] as i64*EDGE as i64-rx as i64;let oy=key[1] as i64*EDGE as i64-ry as i64;
        let mut values=vec![CLEAR;PIXELS];
        for c in [3,0,1,2]{
            if alpha_only&&c!=3{break}
            for j in 0..ny{
                for (i,v) in line[..nx].iter_mut().enumerate(){
                    let q=src.near(ox+i as i64,oy+j as i64);
                    *v=if c==3{u32::from(q[3])}else{u32::from(q[3])*u32::from(q[c])};
                }
                window(&line[..nx],&mut horizontal[j*SIDE..j*SIDE+SIDE],&mut queue,rx,high);
            }
            for i in 0..w{
                for j in 0..ny{line[j]=horizontal[j*SIDE+i]}
                window(&line[..ny],&mut result,&mut queue,ry,high);
                for j in 0..h{
                    let p=&mut values[j*SIDE+i];
                    p[c]=if c==3{result[j] as u16}else if p[3]>0{word(result[j] as f64/p[3] as f64)}
                        else{src.at(key[0]*EDGE+i as u32,key[1]*EDGE+j as u32)[c]};
                }
            }
        }
        put(&mut dst,key,values);
    }
    Ok(dst)
}
fn colorize(p:[u8;3],alpha:u16)->Color{
    if alpha==0{CLEAR}else{[u16::from(p[0])*257,u16::from(p[1])*257,u16::from(p[2])*257,alpha]}
}
fn inside(mut base:Color,tint:Color)->Color{
    if base[3]>0&&tint[3]>0{
        for k in 0..3{
            let v=u32::from(base[k])*u32::from(!tint[3])+u32::from(tint[k])*u32::from(tint[3]);
            base[k]=((v+32767)/65535) as u16;
        }
    }
    base
}
pub(super) fn execute(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let id=r.code;let [a,b,c,d]=[0,1,2,3].map(|i|r.value(i));
    let radius=|n:f64|if n==0.{0}else{(n*scale).round().max(1.) as usize};
    if id==97{return blur::smooth(src,[a*scale,b*scale],false,false,ctx)}
    if id>=98{return envelope(src,[radius(a),radius(b)],id==98,false,ctx)}
    let inset=matches!(id,93|94|96);
    let centered=matches!(id,92|93|95);
    let sigma=if centered{a*scale}else{c*scale};
    let alpha=if centered{b*0.01}else{d*0.01};
    let plane=if id==95{envelope(src,[radius(a);2],true,true,ctx)?}
        else{blur::smooth(src,[sigma;2],false,false,ctx)?};
    let [dx,dy]=if centered{[0.,0.]}else if id==96{
        let (s,k)=a.to_radians().sin_cos();[k*b*scale,s*b*scale]
    }else{[a*scale,b*scale]};
    let coverage=|x:f64,y:f64|{
        let at=|u:i64,v:i64|{
            if u<0||v<0||u>=src.size[0] as i64||v>=src.size[1] as i64{return 0.}
            let q=plane.pixel(u as u32,v as u32)[3];
            if inset{(!q) as f64}else{q as f64}
        };
        let i=x.floor() as i64;let j=y.floor() as i64;
        let du=x-i as f64;let dv=y-j as f64;
        let row=|j|at(i,j)*(1.-du)+at(i+1,j)*du;
        word((row(j)*(1.-dv)+row(j+1)*dv)*alpha)
    };
    let domain=if inset{Domain::Image}else{Domain::Halo((4.*sigma+dx.abs().max(dy.abs())).ceil() as u32+1)};
    src.map(domain,ctx,|x,y,p|{
        let xf=x as f64;let yf=y as f64;
        let shade=coverage(xf-dx,yf-dy);
        if id==96{
            let shadow=inside(p,colorize(r.bg,shade));
            inside(shadow,colorize(r.fg,coverage(xf+dx,yf+dy)))
        }else{
            let ink=colorize(r.fg,shade);
            if id==91{ink}else if inset{inside(p,ink)}else{blend(ink,p,65535,Blend::Normal)}
        }
    })
}
