use super::*;
use std::f64::consts::TAU;

/// Jump to the absolute scanline position of the legacy noise stream. Tiles
/// can be scheduled independently without changing phase at their boundaries.
fn advance(mut seed:u32,mut n:u64)->u32{
    let (mut slope,mut offset)=(1_664_525u32,1_013_904_223u32);
    while n!=0{
        if n&1==1{seed=seed.wrapping_mul(slope).wrapping_add(offset)}
        offset=offset.wrapping_mul(slope.wrapping_add(1));
        slope=slope.wrapping_mul(slope);
        n>>=1;
    }
    seed
}
fn noise(src:Input<'_>,amount:f64,mono:bool,ctx:&Context)->Result<Tiles,String>{
    let mut state=735287u32;
    let mut next=0u64;
    src.map(Domain::Image,ctx,|x,y,mut p|{
        if p[3]==0{return p}
        let position=(y as u64*src.size[0] as u64+x as u64)*if mono{1}else{3};
        if next!=position{state=advance(735287,position)}
        let mut draw=||{
            state=state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state as f64/4294967296.-0.5)*655.35*amount
        };
        let offset=draw();
        for (i,v) in p[..3].iter_mut().enumerate(){
            *v=word(*v as f64+if i==0||mono{offset}else{draw()})
        }
        next=position+if mono{1}else{3};p
    })
}
pub(super) fn mosaic(src:Input<'_>,length:u32,ctx:&Context)->Result<Tiles,String>{
    let n=length.max(1);
    if n==1{return Ok(src.tex.clone())}
    let mut previous=[u32::MAX;2];let mut value=CLEAR;
    // Compute each touched cell once, including partial cells on either edge.
    let mut cache=std::collections::BTreeMap::new();
    let mut band=u32::MAX;
    src.map(Domain::Halo(n),ctx,|x,y,_|{
        let key=[x/n*n,y/n*n];
        if previous==key{return value}
        previous=key;
        if y/EDGE!=band{band=y/EDGE;cache.clear()}
        if let Some(v)=cache.get(&key){value=*v;return value}
        let [left,top]=key;
        let mut sum=Sum::default();
        for j in top..(top+n).min(src.size[1]){
            let mut i=left;
            while i<(left+n).min(src.size[0]){
                let mut scratch=[[0;4];mousedraw_canvas::SIDE];
                let line=src.tex.scan_row(i,j,(left+n).min(src.size[0]),&mut scratch);
                for &p in line{sum.add(p,1.)}
                i+=line.len() as u32;
            }
        }
        value=sum.result(src.at(left,top));
        cache.insert(key,value);value
    })
}
fn trajectory(src:Input<'_>,id:u16,a:f64,b:f64,c:f64,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let count=((a.ceil() as usize+5)|1).min(161);
    let [w,h]=src.size.map(f64::from);
    let [cx,cy]=if id==21{[w*b*0.01-0.5,h*c*0.01-0.5]}else{src.center()};
    let (sin,cos)=b.to_radians().sin_cos();
    let basis:Vec<_>=(0..count).map(|v|{
        let f=v as f64/(count-1) as f64;
        match id{
            20=>[1.,0.,cos*a*(0.5-f)*scale,sin*a*(0.5-f)*scale],
            21=>[1./(1.+a*f*0.01),0.,0.,0.],
            _=>{let (s,k)=((f-0.5)*a.to_radians()).sin_cos();[k,s,0.,0.]}
        }
    }).collect();
    let domain=if id==20{Domain::Halo((a*scale*0.5).ceil() as u32+1)}else{Domain::Full};
    src.map(domain,ctx,|x,y,p|{
        let dx=x as f64-cx;let dy=y as f64-cy;let mut sum=Sum::default();
        for &[co,si,u,v] in &basis{
            src.gather(cx+dx*co+dy*si+u,cy+dy*co-dx*si+v,1.,&mut sum);
        }
        sum.result(p)
    })
}
fn sharpen(src:Input<'_>,code:u16,a:f64,b:f64,c:f64,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let softened=if code==25{None}else{
        let radius=if code==24{b}else{a};
        Some(blur::smooth(src,[radius*scale;2],false,true,ctx)?)
    };
    src.map(Domain::Image,ctx,|x,y,mut p|{
        if p[3]==0{return p}
        if let Some(t)=&softened{
            let q=t.pixel(x,y);
            if code==31{return gray(luma(p)*MAX/(luma(q)+0.4*257.),p[3])}
            for k in 0..3{
                let diff=p[k] as f64-q[k] as f64;
                if code==26{p[k]=word(32768.+diff)}
                else if diff.abs()>=257.*c{p[k]=word(p[k] as f64+diff*a*0.01)}
            }
        }else{
            let (x,y)=(x as i64,y as i64);
            let neighbors=[src.near(x-1,y),src.near(x+1,y),src.near(x,y-1),src.near(x,y+1)];
            for k in 0..3{
                let delta=neighbors.iter().filter(|q|q[3]>0).map(|q|p[k] as f64-q[k] as f64).sum::<f64>();
                p[k]=word(p[k] as f64+delta*a*0.01)
            }
        }
        p
    })
}
fn glow(src:Input<'_>,screen:bool,alpha:f64,radius:f64,cut:f64,ctx:&Context)->Result<Tiles,String>{
    let lit=if screen{
        src.map(Domain::Image,ctx,|_,_,mut p|{
            let k=((luma(p)/257.-cut)/(255.-cut).max(1.)).clamp(0.,1.);
            p[3]=word(p[3] as f64*k);p
        })?
    }else{src.tex.clone()};
    let t=blur::smooth(Input{tex:&lit,size:src.size},[radius;2],false,true,ctx)?;
    let rule=if screen{Blend::Screen}else{Blend::SoftLight};
    let opacity=word(alpha*655.35);
    let mut keys=src.pages(Domain::Image);keys.extend(t.iter().map(|(k,_)|k));
    src.map_set(keys,ctx,|x,y,p|blend(p,t.pixel(x,y),opacity,rule))
}
pub(super) fn execute(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let code=r.code;
    let [a,b,c]=[0,1,2].map(|i|r.value(i));
    let pixels=|v:f64|(v*scale).round().max(1.) as u32;
    match code{
        18|19=>return blur::smooth(src,[if code==19{pixels(a) as f64}else{a*scale};2],code==19,true,ctx),
        20..=22=>return trajectory(src,code,a,b,c,scale,ctx),
        23=>return rank::range(src,pixels(a),b*257.,false,ctx),
        24..=26|31=>return sharpen(src,code,a,b,c,scale,ctx),
        27=>return rank::median(src,pixels(a),true,ctx),
        28|29=>return rank::extrema_image(src,pixels(a),code==28,ctx),
        34=>return mosaic(src,pixels(a),ctx),
        35=>return noise(src,a,b!=0.,ctx),
        38|39=>return glow(src,code==38,a,b*scale,c,ctx),
        44..=49=>return warp(src,code,a,b,c,scale,ctx),
        _=>{}
    }
    let fg=r.fg.map(|v|v as f64*257.);
    let [cx,cy]=src.center();
    let [w,h]=src.size.map(f64::from);
    let (sine,cosine)=b.to_radians().sin_cos();
    let spacing=pixels(a);
    let distance=(a*scale).max(2.);
    src.map(Domain::Image,ctx,|ix,iy,mut p|{
        if p[3]==0{return p}
        let x=ix as f64;let y=iy as f64;
        let light=luma(p);
        match code{
            30=>{
                let i=ix as i64;let j=iy as i64;
                let dx=luma(src.near(i-1,j))-luma(src.near(i+1,j));
                let dy=luma(src.near(i,j-1))-luma(src.near(i,j+1));
                gray(MAX-dx.hypot(dy)*a/35.,p[3])
            }
            32=>gray(128.*257.+(light-luma(src.read(x-a*cosine,y-a*sine)))*1.5,p[3]),
            33=>gray(dot(x,y,distance,b,(light-32896.)*c+32896.),p[3]),
            36=>{
                for (k,f) in [(0,1.),(2,-1.)]{
                    let q=src.read(x+f*a*scale*cosine,y+f*a*scale*sine);if q[3]!=0{p[k]=q[k]}
                }
                p
            }
            37=>{
                let t=(((x-cx)/w).hypot((y-cy)/h)-0.005*b)/(0.71-b*0.005);
                let gain=1.-a*0.01*t.clamp(0.,1.);
                rgb(std::array::from_fn(|i|p[i] as f64*gain),p[3])
            }
            40=>rgb(std::array::from_fn(|k|dot(x,y,distance,b+15.+30.*k as f64,p[k] as f64)),p[3]),
            41=>{
                let n=i32::from(ix%spacing==0)+i32::from(iy%spacing==0);
                let v=(1.-b*0.01).powi(n);
                rgb(std::array::from_fn(|k|fg[k]+v*(p[k] as f64-fg[k])),p[3])
            }
            42=>rgb(fg,word(p[3] as f64*((a-light/257.)/(a-b).max(1.)).clamp(0.,1.))),
            43=>{
                let square=(0..3).map(|i|(p[i] as f64-fg[i]).powi(2)).sum::<f64>();
                p[3]=word(p[3] as f64*(((square/3.).sqrt()/257.-a)/b).clamp(0.,1.));p
            }
            _=>unreachable!()
        }
    })
}
fn warp(src:Input<'_>,code:u16,a:f64,b:f64,c:f64,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let [w,h]=src.size;
    let [cx,cy]=src.center();
    let length=(b*scale).round().max(1.);
    let left=(w as f64*(1.+a*0.01)).round() as u32%w;
    let down=(h as f64*(1.+b*0.01)).round() as u32%h;
    src.map(Domain::Full,ctx,|ix,iy,p|{
        let x=ix as f64;let y=iy as f64;
        let dx=x-cx;let dy=y-cy;
        match code{
            48=>src.at((ix+w-left)%w,(iy+h-down)%h),
            49=>match a.round() as i32{
                0 if dx>0.=>src.at(w-1-ix,iy),1 if dx<0.=>src.at(w-1-ix,iy),
                2 if dy>0.=>src.at(ix,h-1-iy),3 if dy<0.=>src.at(ix,h-1-iy),_=>p
            },
            46=>if c==0.{src.sample(x+a*scale*(TAU*y/length).sin(),y)}
                else{src.sample(x,y+a*scale*(TAU*x/length).sin())},
            _=>{
                let radius=dx.hypot(dy);
                let f=2.*radius/w.min(h) as f64;
                if code==44{
                    let turn=-a.to_radians()*(1.-100.*f/b).max(0.).powi(2);
                    let (sin,cos)=turn.sin_cos();
                    src.sample(cx+dx*cos-dy*sin,cy+dx*sin+dy*cos)
                }else{
                    let factor=if code==45{a*0.01*(1.-f.min(1.)).powi(2)}
                        else{a*scale*(radius*TAU/length).sin()/radius.max(1.)};
                    src.sample(x+dx*factor,y+dy*factor)
                }
            }
        }
    })
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn noise_stream_can_skip_a_missing_page(){
        let mut seed=735287u32;
        for i in 0..1300{
            assert_eq!(seed,advance(735287,i));
            seed=seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        }
    }
}
