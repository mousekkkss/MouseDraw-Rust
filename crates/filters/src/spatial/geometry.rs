//! Inverse maps sample the source at fractional coordinates. All transforms
//! use image dimensions, including when the caller has selected a small mask.
use super::*;
use super::art::{ease,noise,random};
use std::f64::consts::{PI,TAU,FRAC_PI_2};

fn triangle(t:f64)->f64{0.5-(t.rem_euclid(1.)-0.5).abs()}
fn turbulence(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let [a,b,c,d]=[0,1,2,3].map(|i|r.value(i));
    let glass=r.code==118;
    let count=1+3*((if glass{d}else{c}).round() as usize-1);
    let [w,h]=src.size.map(f64::from);
    let [cx,cy]=[w*0.5,h*0.5];
    let (s,k)=a.to_radians().sin_cos();
    let period=(b*scale).max(0.01);
    let amplitude=c*c.abs()*0.1*scale;
    let freq=(w.min(h)*a*0.01).max(0.001);
    let bend=|q:f64|amplitude*(PI*q/period).tan().clamp(-20.,20.);
    let taps:Vec<_>=(0..count).map(|i|{
        if count==1{[0.,0.]}else{
            let d=(i as f64/(count-1) as f64).sqrt()*0.5;
            let (t,v)=(i as f64*2.399963229728653).sin_cos();[v*d,t*d]
        }
    }).collect();
    if glass&&amplitude==0.{return Ok(src.tex.clone())}
    src.map(Domain::Full,ctx,|x,y,p|{
        let mut sum=Sum::default();
        for [dx,dy] in &taps{
            let u=x as f64+dx;let v=y as f64+dy;
            let (sx,sy)=if glass{
                let h=bend(k*(u-cx)-s*(v-cy));let t=bend(s*(u-cx)+k*(v-cy));
                (u+k*h+s*t,v-s*h+k*t)
            }else{
                let seed=d as u32;
                let n=noise(u/freq,v/freq,seed)*0.75+0.25*noise(2.*u/freq,2.*v/freq,seed^85);
                let (ux,uy)=(TAU*b*n).sin_cos();
                (u-freq*ux,v+freq*uy)
            };
            src.gather(sx,sy,1.,&mut sum)
        }
        sum.result(p)
    })
}
fn wave_table(len:u32,r:&Recipe,axis:i64,scale:f64)->Vec<f64>{
    let seed=r.value(4) as u32;
    let n=r.value(0).round() as i64;
    let mut out=vec![0.;len as usize];
    for i in 0..n{
        let f=TAU/(3.+(r.value(1)-3.)*random(i,1,seed))/scale;
        let v=(1.+(r.value(2)-1.)*random(i,2,seed))*scale/(n as f64);
        let phase=random(i,axis,seed)*TAU;
        for (j,q) in out.iter_mut().enumerate(){
            let angle=phase+f*j as f64;
            *q+=v*match r.value(3).round() as u32{
                0=>angle.sin(),1=>triangle(angle/TAU)*4.-1.,
                _=>if angle.rem_euclid(TAU)<PI{1.}else{-1.}
            };
        }
    }
    out
}
fn deform(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let [a,b,c,d,e,f]=[0,1,2,3,4,5].map(|i|r.value(i));
    let [w,h]=src.size.map(f64::from);
    let [cx,cy]=src.center();
    let [cx0,cy0,limit]=match r.code{
        129=>[c*(w-1.),d*(h-1.),(10.*scale).max(cx.max(cy))*e/100.],
        133=>[d*(w-1.),e*(h-1.),w.hypot(h)*f/200.],
        _=>[cx,cy,cx.min(cy)]
    };
    if r.code==132{
        let by_y=wave_table(src.size[1],r,3,scale);
        let by_x=wave_table(src.size[0],r,4,scale);
        return src.map(Domain::Full,ctx,|x,y,_|src.sample(x as f64+by_y[y as usize],y as f64+by_x[x as usize]))
    }
    if matches!(r.code,127|128|130)&&a==0.{return Ok(src.tex.clone())}
    let exponent=if a>0.{1./(1.+a*0.01)-1.}else{-a*0.01};
    src.map(Domain::Full,ctx,|x,y,p|{
        let x=x as f64;let y=y as f64;
        let dx=x-cx0;let dy=y-cy0;
        let length=dx.hypot(dy);
        let [u,v]=match r.code{
            127..=129 if length>=limit||length==0.=>return p,
            127=>{
                let k=(length/limit).powf(exponent);
                [cx0+k*dx,cy0+k*dy]
            }
            128=>{
                let (s,k)=(-a.to_radians()*(1.-length/limit)).sin_cos();
                [cx0+k*dx-s*dy,cy0+s*dx+k*dy]
            }
            129=>{
                let falloff=1.-ease((length/limit-0.9)*10.);
                let k=(TAU*length/(a*scale)+f.to_radians()).sin()*b*scale*falloff/length;
                [x+dx*k,y+dy*k]
            }
            130=>{
                let ix=dx/cx.max(0.5);let iy=dy/cy.max(0.5);
                let mode=b.round() as usize;
                let t=match mode{1=>ix.abs(),2=>iy.abs(),_=>ix.hypot(iy)};
                if t>=1.||t==0.{return p}
                let distorted=if a>0.{t.asin()/FRAC_PI_2}else{(t*FRAC_PI_2).sin()};
                let delta=(distorted/t-1.)*a.abs()*0.01;
                [if mode==2{x}else{x+dx*delta},if mode==1{y}else{y+dy*delta}]
            }
            131 if a>=0.5=>{
                let phase=(dy.atan2(dx)/TAU+0.25).rem_euclid(1.);
                [w*(1.-phase),2.*length*(h-1.)/h]
            }
            131=>{
                let (s,k)=(-TAU*x/w-FRAC_PI_2).sin_cos();
                let r=y*h/(h-1.).max(1.)*0.5;
                [cx+k*r,cy+s*r]
            }
            133=>{
                let step=TAU/a;
                let angle=triangle((dy.atan2(dx)-(b+c).to_radians())/step)*step;
                let period=limit/angle.cos().max(1e-12);
                let rad=triangle(length/period)*period;
                let (s,k)=(angle+b.to_radians()).sin_cos();
                [cx0+rad*k,cy0+rad*s]
            }
            _=>unreachable!()
        };
        src.sample(u,v)
    })
}
pub(super) fn execute(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    match r.code{
        118|119=>turbulence(src,r,scale,ctx),
        120..=126=>cells::execute(src,r,scale,ctx),
        127..=133=>deform(src,r,scale,ctx),
        _=>unreachable!()
    }
}
