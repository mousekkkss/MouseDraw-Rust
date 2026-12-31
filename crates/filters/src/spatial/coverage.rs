//! Per-tile development masks. Coverage from one stroke is a maximum over
//! its tapered segments. Flow is applied once even at high sample rates.
use super::*;
use super::art::ease;
use crate::{LocalMask,LocalShape,LocalOp,LocalPart};
fn paint(src:Input<'_>,key:Coord,part:&LocalPart,dst:&mut [f64],ctx:&Context)->Result<(),String>{
    dst.fill(0.);
    let [w,h]=src.size.map(f64::from);
    let [ox,oy]=key.map(|v|(v*EDGE) as f64+0.5);
    let [width,height]=valid(src.size,key);
    let mut scratch=vec![0f64;PIXELS];let mut touched=Vec::new();
    for path in &part.strokes{
        ctx.checkpoint()?;
        if path.flow==0.{continue}
        let radius=path.radius*w.min(h);
        for (k,&[x1,y1,p1]) in path.points.iter().enumerate(){
            if k&255==255{ctx.checkpoint()?}
            let [x0,y0,p0]=path.points[k.saturating_sub(1)];
            let start=[x0*w-ox,y0*h-oy];let end=[x1*w-ox,y1*h-oy];
            let [dx,dy]=[end[0]-start[0],end[1]-start[1]];
            let size=radius*p0.max(p1)+0.5;
            let x0=(start[0].min(end[0])-size).floor() as usize;
            let y0=(start[1].min(end[1])-size).floor() as usize;
            let x1=((start[0].max(end[0])+size).ceil() as usize).min(width);
            let y1=((start[1].max(end[1])+size).ceil() as usize).min(height);
            if x0>=x1||y0>=y1{continue}
            let length=dx*dx+dy*dy;
            for y in y0..y1{for x in x0..x1{
                let u=x as f64-start[0];let v=y as f64-start[1];
                let t=if length>1e-8{((dx*u+dy*v)/length).clamp(0.,1.)}else{1.};
                let r=radius*(p0+(p1-p0)*t);
                if r<=0.{continue}
                let d=(u-dx*t).hypot(v-dy*t);
                if d>=r+0.5{continue}
                let alpha=path.flow*ease((r+0.5-d)/(1.+path.softness*(r-0.5).max(0.)));
                let i=y*SIDE+x;
                if alpha>scratch[i]{
                    if scratch[i]==0.{touched.push(i)}
                    scratch[i]=alpha
                }
            }}
        }
        for i in touched.drain(..){
            let a=scratch[i];scratch[i]=0.;
            dst[i]=dst[i]*(1.-a)+if path.erase{0.}else{a}
        }
    }
    Ok(())
}
fn region(src:Input<'_>,key:Coord,part:&LocalPart,dst:&mut [f64],ctx:&Context)->Result<(),String>{
    if part.shape==LocalShape::Brush{return paint(src,key,part,dst,ctx)}
    let [w,h]=src.size.map(f64::from);
    let dx=(part.u-part.x)*w;let dy=(part.v-part.y)*h;
    let length=(dx*dx+dy*dy).max(0.01);
    let softness=part.softness.max(1./dx.abs().min(dy.abs()).max(2.));
    let [ox,oy]=key.map(|v|v*EDGE);
    let [width,height]=valid(src.size,key);
    let target=part.sample.map(|v|v as f64/255.);
    let range=part.range.max(1./MAX);let fade=(range*part.softness).max(1./MAX);
    let lut=gallery::decode();
    for y in 0..height{for x in 0..width{
        let px=ox+x as u32;let py=oy+y as u32;
        let u=px as f64+0.5-w*part.x;let v=py as f64+0.5-h*part.y;
        dst[y*SIDE+x]=match part.shape{
            LocalShape::Linear=>(1.-(u*dx+v*dy)/length).clamp(0.,1.),
            LocalShape::Radial=>ease((1.-(u/dx.abs().max(0.5)).hypot(v/dy.abs().max(0.5)))/softness),
            LocalShape::Luma=>{
                let p=src.at(px,py);
                let [r,g,b]=[p[0],p[1],p[2]].map(|v|lut[v as usize] as f64);
                let value=gallery::encode(0.2126*r+0.7152*g+0.0722*b);
                let distance=(part.low-value).max(value-part.high);
                if distance<=0.{1.}else if part.softness>0.{1.-ease(2.*distance/part.softness)}else{0.}
            }
            LocalShape::Color=>{
                let p=src.at(px,py);
                let [red,green,blue]=[0,1,2].map(|k|(p[k] as f64/MAX-target[k]).powi(2));
                let distance=(0.30*red+0.48*green+0.22*blue).sqrt();
                ease((range-distance)/fade)
            }
            LocalShape::Brush=>unreachable!()
        }
    }}
    Ok(())
}
pub(super) fn coverage(src:Input<'_>,key:Coord,mask:&LocalMask,mix:&mut [f64],scratch:&mut [f64],ctx:&Context)->Result<(),String>{
    mix.fill(0.);
    for (i,part) in mask.parts.iter().enumerate(){
        ctx.checkpoint()?;
        region(src,key,part,scratch,ctx)?;
        for (dst,&value) in mix.iter_mut().zip(scratch.iter()){
            let v=if part.invert{1.-value}else{value};
            *dst=if i==0{v}else{match part.op{LocalOp::Add=>dst.max(v),LocalOp::Subtract=>*dst*(1.-v),LocalOp::Intersect=>*dst*v}}
        }
    }
    for v in mix{*v=(if mask.invert{1.-*v}else{*v})*mask.amount}
    Ok(())
}
pub(crate) fn overlay(source:&Tiles,current:&Tiles,size:Coord,mask:&LocalMask,ctx:&Context)->Result<Tiles,String>{
    let src=Input{tex:source,size};
    let input=Input{tex:current,size};
    let mut out=Tiles::default();let mut mix=vec![0.;PIXELS];let mut temp=mix.clone();
    for key in input.pages(Domain::Image){
        coverage(src,key,mask,&mut mix,&mut temp,ctx)?;
        let Some(page)=current.tile(key)else{continue};
        let mut pixels=page.read_pixels().into_owned();
        for (p,a) in pixels.iter_mut().zip(&mix){
            if p[3]==0{continue}
            let weight=0.55*a;
            *p=rgb(std::array::from_fn(|k|(1.-weight)*p[k] as f64+weight*[MAX,5900.,18700.][k]),p[3]);
        }
        put(&mut out,key,pixels)
    }
    Ok(out)
}
