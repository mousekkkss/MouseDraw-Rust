//! Restorative filters retain the original coverage. Guides ignore hidden
//! channels and use document coordinates across tile boundaries.
use super::*;
fn path(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let [a,b,c,d]=[0,1,2,3].map(|i|r.value(i));
    let line=r.code==144;let spin=r.code==145;
    let count=(if line{a*scale}else{a}).round() as usize;
    if count<=1{return Ok(src.tex.clone())}
    let [w,h]=src.size.map(f64::from);
    let [cx,cy]=if spin{[b,c]}else{[c,d]};
    let cx=cx*(w-1.)*0.01;let cy=cy*(h-1.)*0.01;
    let (s,k)=b.to_radians().sin_cos();
    let basis:Vec<_>=(0..count).map(|i|{
        let f=i as f64;
        if line{[-k*f,-s*f]}else{let (v,u)=(0.005*f).sin_cos();[u,v]}
    }).collect();
    let inv=2.*count as f64/w.hypot(h);
    src.map(Domain::Image,ctx,|x,y,p|{
        if p[3]==0{return p}
        let x=x as f64;let y=y as f64;let dx=x-cx;let dy=y-cy;
        let samples=if spin||line{count}else{((dx.hypot(dy)*inv) as usize).min(400)};
        if samples<=1{return p}
        let mut sum=Sum::default();sum.add(p,1.);
        for i in 1..samples{
            let (u,v,t)=if line{
                let [u,v]=basis[i];
                let a=x+u;let b=y+v;
                if a< -1e-9||b< -1e-9||a>w-1.+1e-9||b>h-1.+1e-9{break}
                (a,b,1.)
            }else if spin{
                let [u,v]=basis[i];(cx+u*dx-v*dy,cy+u*dy+v*dx,1.)
            }else{
                let t=i as f64/samples as f64;
                (x+b*dx*t,y+b*dy*t,1.-t)
            };
            src.gather(u,v,t,&mut sum)
        }
        let mut q=sum.result(p);q[3]=p[3];q
    })
}
fn sharpen(src:Input<'_>,strength:f64,ctx:&Context)->Result<Tiles,String>{
    src.map(Domain::Image,ctx,|x,y,p|{
        if p[3]==0||x==0||y==0||x+1>=src.size[0]||y+1>=src.size[1]{return p}
        let ring=[src.at(x-1,y),src.at(x+1,y),src.at(x,y-1),src.at(x,y+1)];
        rgb(std::array::from_fn(|k|{
            let a=p[k] as f64;
            a+strength/MAX*ring.iter().map(|q|(a-q[k] as f64)*q[3] as f64).sum::<f64>()
        }),p[3])
    })
}
fn soft(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let radius=r.value(0)*scale;
    let blurred=if r.code==143{blur::truncated(src,radius,ctx)?}
        else{blur::smooth(src,[radius;2],matches!(r.code,141|147),r.code!=147,ctx)?};
    let amount=r.value(1);let limit=r.value(2)*MAX*0.01;
    src.map(Domain::Image,ctx,|x,y,p|{
        if p[3]==0{return p}
        let mut q=blurred.pixel(x,y);q[3]=p[3];
        if !matches!(r.code,152|160){return q}
        let diff=[0,1,2].map(|k|p[k] as f64-q[k] as f64);
        if r.code==160{return rgb(diff.map(|v|32768.+v),p[3])}
        let intensity=(0.2126*diff[0]+0.7152*diff[1]+0.0722*diff[2]).abs();
        let gain=if intensity<limit{amount*(intensity/limit).powi(2)}else{amount};
        let blend=(amount*intensity/MAX).min(1.);
        rgb(std::array::from_fn(|k|{
            let u=p[k] as f64;
            u+((u+gain*diff[k]).clamp(0.,MAX)-u)*blend
        }),p[3])
    })
}
fn adaptive_median(src:Input<'_>,radius:i64,threshold:f64,ctx:&Context)->Result<Tiles,String>{
    let mut ring=Vec::with_capacity(((2*radius+1).pow(2)) as usize);
    src.map(Domain::Image,ctx,|x,y,mut p|{
        if p[3]==0{return p}
        let x=i64::from(x);let y=i64::from(y);
        for c in 0..3{
            let v=p[c];ring.clear();ring.push(v);
            let mut min=v;let mut max=v;
            for n in 1..=radius{
                for dy in -n..=n{
                    let step=if dy.abs()==n{1}else{(2*n) as usize};
                    for dx in (-n..=n).step_by(step){
                        let (i,j)=(x+dx,y+dy);
                        let q=if i<0||j<0||i>=i64::from(src.size[0])||j>=i64::from(src.size[1]){CLEAR}else{src.at(i as u32,j as u32)};
                        let u=if q[3]==0{v}else{q[c]};ring.push(u);min=min.min(u);max=max.max(u);
                    }
                }
                let mid=ring.len()/2;
                let m=*ring.select_nth_unstable(mid).1;
                if f64::from(m.abs_diff(v))<=threshold{break}
                if n==radius||m>min&&m<max{p[c]=m;break}
            }
        }
        p
    })
}
fn disk(src:Input<'_>,radius:i64,high:bool,ctx:&Context)->Result<Tiles,String>{
    let spans:Vec<_>=(-radius..=radius).map(|dy|{
        let w=((radius*radius-dy*dy) as f64).sqrt() as i64;(dy,w)
    }).collect();
    src.map(Domain::Image,ctx,|x,y,mut p|{
        if p[3]==0{return p}
        for &(dy,w) in &spans{
            let v=(y as i64+dy).clamp(0,i64::from(src.size[1])-1) as u32;
            let mut i=x.saturating_sub(w as u32);let end=(x+w as u32+1).min(src.size[0]);
            while i<end{
                let mut scratch=[[0;4];mousedraw_canvas::SIDE];
                let row=src.tex.scan_row(i,v,end,&mut scratch);
                for q in row{if q[3]!=0{for k in 0..3{p[k]=if high{p[k].max(q[k])}else{p[k].min(q[k])}}}}
                i+=row.len() as u32
            }
        }
        p
    })
}
pub(super) fn execute(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let a=r.value(0);let b=r.value(1);
    let radius=(a*scale).round().max(1.) as u32;
    match r.code{
        141..=143|147|152|160=>soft(src,r,scale,ctx),
        144..=146=>path(src,r,scale,ctx),
        148=>rank::median(src,radius,false,ctx),
        149=>rank::range(src,radius,b*257.,true,ctx),
        150|151=>guide::recursive(src,r,scale,ctx),
        153=>sharpen(src,a,ctx),
        154=>guide::skin(src,a,b>0.,scale,ctx),
        155=>adaptive_median(src,i64::from((radius/2).max(1)),b*257.,ctx),
        156|157=>rank::extrema_image(src,radius,r.code==157,ctx),
        158|159=>disk(src,i64::from(radius),r.code==159,ctx),
        161=>edge::skeleton(src,a*257.,ctx),
        _=>unreachable!()
    }
}
