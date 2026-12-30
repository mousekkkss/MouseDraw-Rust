//! Neighbourhood operators use the global filter support. A tile only
//! publishes its core after all dependent filters have finished.
use super::*;

fn radii(sigma:f32)->[usize;3]{
    let variance=sigma*sigma;
    let small=(((1.+4.*variance).sqrt()-1.)*0.5).floor()as usize;
    let achieved=(small*(small+1))as f32;
    let delta=(variance-achieved)*1.5/(small+1)as f32;
    let larger=delta.round().clamp(0.,3.)as usize;
    std::array::from_fn(|i|small+usize::from(i<larger))
}
fn radius(scale:f64)->f32{(scale as f32*0.5).clamp(0.6,2.)}
fn support(s:&Settings,r:f32)->usize{
    let mut distance=0;
    if s.sharpen>0||s.texture!=0{distance=radii(r).into_iter().sum::<usize>().max(1);}
    if s.ink>0{distance=distance.max(radii(r*2.6).into_iter().sum());}
    if s.model==Model::Bold&&s.line_dark>0{
        distance=distance.max(2*(r*2.).round()as usize+(s.line_width.unsigned_abs()as f32*r*0.015).ceil()as usize);
    }
    distance
}
pub(super) fn halo(s:&Settings,scale:f64)->u32{support(s,radius(scale))as u32+2}

#[derive(Clone,Copy)]
enum Op{Blur,Min,Max}
fn axis(src:&[f32],dst:&mut[f32],width:usize,r:usize,vertical:bool,op:Op,ctx:&Context)->Result<()>{
    let height=src.len()/width;
    let (n,lines,dx,dy)=if vertical{(height,width,width,1)}else{(width,height,1,width)};
    let mut order=buffer(n,0usize)?;
    for j in 0..lines{
        pulse(ctx,j)?;
        let start=j*dy;
        let value=|i:usize|src[start+i*dx];
        if matches!(op,Op::Blur){
            let denom=(2*r+1)as f64;
            let mut sum=(r+1)as f64*value(0)as f64;
            for i in 1..=r{sum+=value(i.min(n-1))as f64;}
            for i in 0..n{
                dst[start+i*dx]=(sum/denom)as f32;
                sum+=value((i+1+r).min(n-1))as f64-value(i.saturating_sub(r))as f64;
            }
            continue;
        }
        let bigger=matches!(op,Op::Max);
        let (mut head,mut tail,mut next)=(0,0,0);
        for i in 0..n{
            let first=i.saturating_sub(r);
            while head<tail&&order[head]<first{head+=1;}
            while next<=(i+r).min(n-1){
                let current=value(next);
                while tail>head{
                    let last=value(order[tail-1]);
                    if (bigger&&last>current)||(!bigger&&last<current){break;}
                    tail-=1;
                }
                order[tail]=next;tail+=1;next+=1;
            }
            dst[start+i*dx]=value(order[head]);
        }
    }
    Ok(())
}
fn separable(source:&[f32],width:usize,steps:&[usize],op:Op,ctx:&Context)->Result<Vec<f32>>{
    let mut out=source.to_vec();
    let mut scratch=buffer(source.len(),0.)?;
    for &r in steps.iter().filter(|&&v|v!=0){
        axis(&out,&mut scratch,width,r,false,op,ctx)?;
        axis(&scratch,&mut out,width,r,true,op,ctx)?;
    }
    Ok(out)
}
pub(super) fn blur(src:&[f32],width:usize,sigma:f32,ctx:&Context)->Result<Vec<f32>>{
    separable(src,width,&radii(sigma),Op::Blur,ctx)
}
pub(super) fn erode(src:&[f32],width:usize,r:usize,ctx:&Context)->Result<Vec<f32>>{
    separable(src,width,&[r],Op::Min,ctx)
}
fn dilate(src:&[f32],width:usize,r:usize,ctx:&Context)->Result<Vec<f32>>{
    separable(src,width,&[r],Op::Max,ctx)
}

fn antialias(pixels:&mut [Rgba],y:&[f32],width:usize,amount:f32,ctx:&Context)->Result<()>{
    let height=y.len()/width;
    if width<3||height<3||amount<=0.{return Ok(());}
    let source=pixels.to_vec();
    for j in 1..height-1{
        pulse(ctx,j)?;
        for i in j*width+1..(j+1)*width-1{
            let dx=y[i+1]-y[i-1];let dy=y[i+width]-y[i-width];
            let gradient=dx.abs().max(dy.abs());
            let edge=ease(0.022,0.30,gradient);
            if edge==0.||source[i][3]<0.04{continue;}
            let straight=if dx.abs()>dy.abs(){width}else{1};
            let diagonal=if dx*dy>0.{width-1}else{width+1};
            let f=dx.abs().min(dy.abs())/gradient;
            let mut delta=[0.;3];
            for (step,weight) in [(straight,1.-f),(diagonal,f)]{
                let a=i-step;let b=i+step;
                let agreement=1.-ease(0.015,0.22,(y[a]-y[b]).abs());
                let visible=source[a][3].min(source[b][3]);
                let k=agreement*visible*weight;
                for c in 0..3{delta[c]+=((source[a][c]+source[b][c])*0.5-source[i][c])*k;}
            }
            for c in 0..3{pixels[i][c]=unit(source[i][c]+delta[c]*amount*edge);}
        }
    }
    Ok(())
}

fn lines(y:&[f32],width:usize,s:&Settings,r:f32,ctx:&Context)->Result<Vec<f32>>{
    let span=(2.*r).round()as usize;
    let closed=erode(&dilate(y,width,span,ctx)?,width,span,ctx)?;
    let mut dark=closed;
    for (a,&b) in dark.iter_mut().zip(y){
        let d=(*a-b).max(0.);
        *a=d*ease(0.008,0.085,d);
    }
    if s.line_width==0{return Ok(dark);}
    let radius=s.line_width.unsigned_abs()as f32*r*0.015;
    let op=if s.line_width>0{Op::Max}else{Op::Min};
    let mut lower=separable(&dark,width,&[radius.floor()as usize],op,ctx)?;
    if radius.fract()>0.{
        let upper=separable(&dark,width,&[radius.ceil()as usize],op,ctx)?;
        for (a,b) in lower.iter_mut().zip(upper){*a+=(b-*a)*radius.fract();}
    }
    Ok(lower)
}

pub(super) fn finish(
    pixels:&mut[Rgba],width:usize,s:&Settings,scale:f64,predicted:bool,ctx:&Context,
)->Result<()>{
    let smooth=!predicted&&!matches!(s.model,Model::Lite|Model::None)&&s.aa!=0;
    let r=radius(scale);
    let reach=support(s,r);
    if !smooth&&reach==0{return Ok(());}
    let mut gray=pixels.iter().copied().map(luma).collect::<Vec<_>>();
    if smooth{
        let k=if s.model==Model::Faithful{0.07}else{0.11};
        antialias(pixels,&gray,width,k*s.aa as f32,ctx)?;
        for (a,&p) in gray.iter_mut().zip(pixels.iter()){*a=luma(p);}
    }
    if reach==0{return Ok(());}
    let cover=if pixels.iter().any(|p|p[3]<1.){
        let alpha=pixels.iter().map(|p|p[3]).collect::<Vec<_>>();
        Some(erode(&alpha,width,reach,ctx)?)
    }else{None};
    let detail=if s.sharpen>0||s.texture!=0{
        Some((blur(&gray,width,r,ctx)?,erode(&gray,width,1,ctx)?,dilate(&gray,width,1,ctx)?))
    }else{None};
    let wide=if s.ink>0{Some(blur(&gray,width,2.6*r,ctx)?)}else{None};
    let contour=if s.model==Model::Bold&&s.line_dark!=0{Some(lines(&gray,width,s,r,ctx)?)}else{None};
    for (i,p) in pixels.iter_mut().enumerate(){
        if i%8192==0{ctx.checkpoint()?;}
        let weight=cover.as_ref().map_or(1.,|a|unit(a[i]*1.7));
        if p[3]==0.||weight==0.{continue;}
        let v=gray[i];
        let correction=detail.as_ref().map_or(0.,|(avg,min,max)|{
            let d=v-avg[i];
            let sharp=s.sharpen as f32*0.021*ease(0.003,0.022,d.abs());
            let grain=s.texture as f32*0.009*(1.-ease(0.068,0.235,d.abs()));
            (d*(sharp+grain)).clamp(min[i]-v,max[i]-v)
        })*weight;
        let mut dark=wide.as_ref().map_or(0.,|a|{
            let diff=(a[i]-v).max(0.);
            diff*ease(0.015,0.155,diff)*s.ink as f32*0.008
        });
        if let Some(d)=&contour{dark+=d[i]*s.line_dark as f32*0.006;}
        let gain=if v+correction>0.0005{unit(1.-weight*dark/(v+correction))}else{1.};
        for c in &mut p[..3]{*c=unit((*c+correction)*gain);}
    }
    Ok(())
}
