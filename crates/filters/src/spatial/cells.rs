//! 16-bit stylization. Screen centres and cell boundaries are tied to the
//! image origin and do not repeat at page boundaries.
use super::*;
use super::art::{ease,random};
fn wind(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let mode=r.value(0).round() as u32;
    let sign=if r.value(1)>=0.5{-1}else{1};
    let seed=r.value(2) as u32;
    let extent=(if mode==1{40.}else{16.}*scale).round().max(1.) as i64;
    let gain=if mode==1{8.}else{4.};
    src.map(Domain::Image,ctx,|x,y,p|{
        if p[3]==0{return p}
        let x=x as i64;let y=y as i64;
        let mut strongest=0.;let mut best=p;
        if mode==2{
            let pitch=((8.+random(0,y,seed)*32.)*scale).max(1.);
            let k=(x as f64*sign as f64/pitch+random(1,y,seed)).floor() as i64;
            let shift=(random(k,y,seed^81).powi(2)*12.*scale) as i64;
            best=src.near(x-sign*shift,y);strongest=1.;
        }else{
            for step in 1..=extent{
                let u=x-sign*step;
                if u<0||u>=src.size[0] as i64{break}
                let len=(random(u,y,seed).powi(2)*extent as f64).max(1.);
                if len<step as f64{continue}
                let q=src.near(u,y);let left=src.near(u-sign,y);
                if q[3]==0||left[3]==0{continue}
                let contrast=((luma(q)-luma(left)).abs()*gain/MAX).min(1.);
                let weight=contrast*(1.-step as f64/(1.+len));
                if weight>strongest{strongest=weight;best=q}
            }
        }
        let ratio=strongest*(best[3] as f64/p[3] as f64).min(1.);
        rgb(std::array::from_fn(|i|p[i] as f64+(best[i] as f64-p[i] as f64)*ratio),p[3])
    })
}
fn press(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let pitch=(r.value(0)*scale).max(1.);
    let reach=pitch*std::f64::consts::FRAC_1_SQRT_2*r.value(1)*0.01;
    let basis=[2,3,4].map(|i|r.value(i).to_radians().sin_cos());
    src.map(Domain::Image,ctx,|x,y,p|{
        if p[3]==0{return p}
        let x=x as f64;let y=y as f64;
        rgb(std::array::from_fn(|i|{
            let (s,c)=basis[i];
            let u=c*x+s*y;let v=c*y-s*x;
            let mut ink=0f64;
            // The nearest grid point need not have the largest dot.
            for gy in ((v-reach)/pitch-0.5).ceil() as i64..=((v+reach)/pitch-0.5).floor() as i64{
                let b=(gy as f64+0.5)*pitch;
                for gx in ((u-reach)/pitch-0.5).ceil() as i64..=((u+reach)/pitch-0.5).floor() as i64{
                    let a=(gx as f64+0.5)*pitch;
                    let q=src.near((a*c-b*s+1e-10).floor() as i64,(a*s+b*c+1e-10).floor() as i64);
                    let rad=reach*(1.-(q[i] as f64/MAX).powi(2));
                    let weight=(rad-(a-u).hypot(b-v)).clamp(0.,1.);
                    ink=ink.max(weight*(q[3] as f64/p[3] as f64).min(1.))
                }
            }
            (1.-ink)*MAX
        }),p[3])
    })
}
fn pointillize(src:Input<'_>,n:u32,bg:[u8;3],ctx:&Context)->Result<Tiles,String>{
    let rad=(n as f64*0.65).floor().max(1.)+0.5;
    let [mx,my]=src.size.map(|v|(v-1)/n);
    src.map(Domain::Image,ctx,|x,y,p|{
        if p[3]==0{return p}
        let mut c=bg.map(|v|v as f64*257.);
        let i=x/n;let j=y/n;
        for gy in j.saturating_sub(1)..=(j+1).min(my){
            for gx in i.saturating_sub(1)..=(i+1).min(mx){
                let start=[gx*n,gy*n];
                let [cx,cy]=[0usize,1].map(|k|{
                    let size=(src.size[k]-start[k]).min(n);
                    start[k]+(random(gx as i64,gy as i64,372+k as u32)*size as f64) as u32
                });
                let d=(x as f64+0.5-cx as f64).hypot(y as f64+0.5-cy as f64);
                if d>=rad{continue}
                let q=src.at(cx,cy);
                let amount=(rad-d).min(1.)*(q[3] as f64/p[3] as f64).min(1.);
                for k in 0..3{c[k]+=(q[k] as f64-c[k])*amount}
            }
        }
        rgb(c,p[3])
    })
}
fn crystal(src:Input<'_>,n:u32,ctx:&Context)->Result<Tiles,String>{
    let cells=local::mosaic(src,n,ctx)?;
    let [mx,my]=src.size.map(|v|(v-1)/n);
    src.map(Domain::Halo(2*n),ctx,|x,y,p|{
        let i=x/n;let j=y/n;
        let mut first=(f64::INFINITY,CLEAR);let mut second=first;
        for gy in j.saturating_sub(1)..=(j+1).min(my){
            for gx in i.saturating_sub(1)..=(i+1).min(mx){
                let offset=|k|random(gx as i64,gy as i64,k)*n as f64;
                let dx=x as f64-(gx*n) as f64-offset(341);
                let dy=y as f64-(gy*n) as f64-offset(342);
                let d=dx*dx+dy*dy;
                if d>=second.0{continue}
                let cell=(d,cells.pixel(gx*n,gy*n));
                if d<first.0{second=first;first=cell}else{second=cell}
            }
        }
        if !second.0.is_finite()||first.0*121.<=second.0*81.{return first.1}
        let u=first.0.sqrt();let v=second.0.sqrt();
        let t=ease(10.*(u/(u+v)-0.45))*0.5;
        let mut sum=Sum::default();sum.add(first.1,1.-t);sum.add(second.1,t);sum.result(p)
    })
}
fn interval(p:f64,start:f64,side:f64,advance:f64)->(f64,f64){
    if advance.abs()<1e-10{return if p>=start&&p<start+side{(0.,1.)}else{(1.,0.)}}
    let u=(p-start)/advance;let v=(p-start-side)/advance;
    (u.min(v).max(0.),u.max(v).min(1.))
}
/// Intersect each line of sight with the two projected slabs of a cube.
/// Keep one floating-point depth buffer per page instead of one per image.
fn blocks(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let pyramid=r.value(0)>0.;
    let n=(r.value(1)*scale).round().max(1.) as u32;
    let power=r.value(2);
    let reach=if pyramid{0.}else{power*0.25*scale};
    let by_light=r.value(3)>0.;
    let solid=r.value(4)>0.;
    let whole=r.value(5)>0.;
    let seed=r.value(6) as u32;
    let [w,h]=src.size;
    let cells=local::mosaic(src,n,ctx)?;
    let side=n as f64;let half=side*0.5;
    let inv=2.*reach/(w as f64).hypot(h as f64).max(2.);
    let mut out=Tiles::default();
    let mut depths=vec![0.;PIXELS];
    for (key,page) in src.tex.iter(){
        ctx.checkpoint()?;
        let [x0,y0]=key.map(|t|t*EDGE);
        let x1=(x0+EDGE).min(w);let y1=(y0+EDGE).min(h);
        let mut pixels=page.read_pixels().into_owned();depths.fill(-1.);
        let pad=reach.ceil() as u32;
        for j in y0.saturating_sub(pad)/n..(y1+pad).min(h).div_ceil(n){
            if j&15==0{ctx.checkpoint()?}
            for i in x0.saturating_sub(pad)/n..(x1+pad).min(w).div_ceil(n){
                let sx=i*n;let sy=j*n;
                if whole&&(sx+n>w||sy+n>h){continue}
                let cell=cells.pixel(sx,sy);
                let center=[sx as f64+half,sy as f64+half];
                let base=[cell[0],cell[1],cell[2]].map(f64::from);
                let z=if by_light{luma(cell)/MAX}else{random(i as i64,j as i64,seed)};
                let dx=(center[0]-0.5*w as f64)*z*inv;
                let dy=(center[1]-0.5*h as f64)*z*inv;
                let gradient=2.*z*power/255.;
                let top=sy.saturating_sub((-dy).ceil() as u32).max(y0);
                let bottom=(sy+n+dy.ceil() as u32).min(y1);
                let left=sx.saturating_sub((-dx).ceil() as u32).max(x0);
                let right=(sx+n+dx.ceil() as u32).min(x1);
                for y in top..bottom{
                    let v=y as f64+0.5;
                    let (ya,yb)=interval(v,sy as f64,side,dy);
                    if ya>yb{continue}
                    for x in left..right{
                        let idx=(y-y0) as usize*SIDE+(x-x0) as usize;
                        let p=&mut pixels[idx];
                        if p[3]==0||depths[idx]>=z{continue}
                        let u=x as f64+0.5;
                        let (xa,xb)=interval(u,sx as f64,side,dx);
                        if xa.max(ya)>xb.min(yb){continue}
                        depths[idx]=z;
                        let shade=if pyramid{
                            let du=u-center[0];let dv=v-center[1];
                            let side=if du.abs()>dv.abs(){du}else{dv};
                            let diffuse=(std::f64::consts::FRAC_1_SQRT_2-0.5*gradient*side.signum()).max(0.);
                            0.35+0.9*diffuse/gradient.hypot(1.)
                        }else if xb<yb{
                            if dx>0.{0.85}else{0.55}
                        }else if yb<1.{
                            if dy>0.{0.95}else{0.45}
                        }else{
                            if !solid{
                                let sample=src.at(((u-dx) as u32).clamp(sx,(sx+n).min(w)-1),((v-dy) as u32).clamp(sy,(sy+n).min(h)-1));
                                if sample[3]!=0{p[..3].copy_from_slice(&sample[..3]);continue}
                            }
                            1.
                        };
                        *p=rgb(base.map(|v|v*shade),p[3])
                    }
                }
            }
        }
        put(&mut out,key,pixels)
    }
    Ok(out)
}
pub(super) fn execute(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let n=(r.value(0)*scale).round().max(1.) as u32;
    match r.code{
        120=>wind(src,r,scale,ctx),
        121=>blocks(src,r,scale,ctx),
        122=>{
            let blocks=local::mosaic(src,n,ctx)?;
            src.map(Domain::Image,ctx,|x,y,p|{
                if p[3]==0{return p}
                let mut c=blocks.pixel(x,y);c[3]=p[3];c
            })
        }
        123=>pointillize(src,n,r.bg,ctx),
        124=>press(src,r,scale,ctx),
        125=>{
            let shift=(4.*scale).round().max(1.) as i64;
            src.map(Domain::Image,ctx,|x,y,p|{
                if p[3]==0{return p}
                let mut s=Sum::default();
                for dy in [-shift,shift]{for dx in [-shift,shift]{s.add(src.near(x as i64+dx,y as i64+dy),1.)}}
                let mut q=s.result(p);q[3]=p[3];q
            })
        }
        126=>crystal(src,n,ctx),
        _=>unreachable!()
    }
}
