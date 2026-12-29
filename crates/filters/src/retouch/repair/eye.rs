//! Local flash correction. Score connected reflections, then affect only
//! the closest plausible pupil. Neutral highlights in red mode are untouched.
use super::*;
use std::collections::VecDeque;

fn curve(low:f32,high:f32,x:f32)->f32{
    let t=((x-low)/(high-low)).clamp(0.,1.);
    t*t*(3.-2.*t)
}
fn flare(p:Color,white:bool)->f32{
    if p[3]==0{return 0.}
    let [r,g,b]=[0,1,2].map(|c|p[c]as f32/65535.);
    if white{
        let saturation=r.max(g).max(b)-r.min(g).min(b);
        curve(0.44,0.78,0.2126*r+0.7152*g+0.0722*b)*(1.-curve(0.16,0.39,saturation))
    }else{
        let red=r-g.max(b);
        curve(0.052,0.33,red)*curve(0.19,0.48,red/(r+0.015))*curve(0.1,0.32,r)
    }
}
pub(super) fn correct(w:&Window,o:Repair,ctx:&Context)->Result<Vec<Color>,String>{
    let n=w.image.len();
    let likelihood:Vec<_>=w.image.iter().map(|&p|flare(p,o.white_eye)).collect();
    let mut labels=vec![0u32;n];
    let mut queue=VecDeque::new();
    let mut highest=0.;let mut choice=None;
    let limit=(w.w.min(w.h)as f32*0.44).max(1.);
    for index in 0..n{
        if index&4095==0{ctx.checkpoint()?}
        if labels[index]!=0||likelihood[index]<0.15{continue}
        let id=index as u32+1;labels[index]=id;queue.push_back(index);
        let (mut sx,mut sy,mut total,mut count,mut peak)=(0.,0.,0.,0usize,0f32);
        let (mut left,mut top,mut right,mut bottom)=(w.w as i32,w.h as i32,0,0);
        while let Some(i)=queue.pop_front(){
            count+=1;if count&4095==0{ctx.checkpoint()?}
            let [x,y]=w.xy(i);let a=likelihood[i];peak=peak.max(a);total+=a;
            sx+=a*(x as f32+0.5);sy+=a*(y as f32+0.5);
            left=left.min(x);right=right.max(x);top=top.min(y);bottom=bottom.max(y);
            for v in y-1..=y+1{for u in x-1..=x+1{
                if let Some(k)=w.index(u,v)&&labels[k]==0&&likelihood[k]>=0.15{
                    labels[k]=id;queue.push_back(k);
                }
            }}
        }
        let (dx,dy)=((right-left+1)as f32,(bottom-top+1)as f32);
        let aspect=dx.min(dy)/dx.max(dy);
        if aspect<0.27||count as f32>n as f32*0.94||peak<0.55{continue}
        let cx=sx/total;let cy=sy/total;
        let distance=(cx-w.w as f32*0.5).hypot(cy-w.h as f32*0.5);
        if distance>limit{continue}
        let compact=(count as f32/(dx*dy*0.75)).min(1.);
        let score=total.sqrt()*aspect*compact/(1.+(distance/(limit*0.33).max(2.)).powi(2));
        if score>highest{
            highest=score;let r=((dx+dy)*0.25).max((count as f32/std::f32::consts::PI).sqrt());
            choice=Some((id,cx,cy,r));
        }
    }
    let (id,cx,cy,r)=choice.ok_or("未找到合适的反光区域，请缩小范围或更换反光类型")?;
    let radius=r*(0.56+o.pupil.min(100)as f32*0.012);
    let brightness=1.-o.darken.min(100)as f64*if o.white_eye{0.0096}else{0.0089};
    let mut result=vec![CLEAR;n];
    for (i,&v) in labels.iter().enumerate(){
        if v!=id{continue}
        let [x,y]=w.xy(i);
        let d=(x as f32+0.5-cx).hypot(y as f32+0.5-cy);
        let f=curve(0.12,0.72,likelihood[i])*(1.-curve((radius-0.9).max(0.),radius+0.65,d));
        let p=w.image[i];
        let y=if o.white_eye{0.2126*p[0]as f64+0.7152*p[1]as f64+0.0722*p[2]as f64}else{0.56*p[1]as f64+0.44*p[2]as f64};
        let c=word(y*brightness);
        result[i]=[c,c,c,word(MAX*f as f64)];
    }
    Ok(result)
}
