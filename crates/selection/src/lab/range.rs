use super::*;
// CIE Lab from straight sRGB, D65.
pub(super) fn lab(c:Color)->[f32;3]{
    let linear=|n:u16|{
        let v=n as f32/65535.;
        if v<=0.04045{v/12.92}else{((v+0.055)/1.055).powf(2.4)}
    };
    let f=|u:f32|if u>0.008856452{u.cbrt()}else{u*7.787037+16./116.};
    let (r,g,b)=(linear(c[0]),linear(c[1]),linear(c[2]));
    let x=f((0.4124564*r+0.3575761*g+0.1804375*b)/0.95047);
    let y=f(0.2126729*r+0.7151522*g+0.072175*b);
    let z=f((0.0193339*r+0.119192*g+0.9503041*b)/1.08883);
    [116.*y-16.,500.*(x-y),200.*(y-z)]
}
pub(super) fn diff(a:[f32;3],b:[f32;3])->f32{
    ((a[0]-b[0]).powi(2)+(a[1]-b[1]).powi(2)+(a[2]-b[2]).powi(2)).sqrt()
}
fn hue(c:Color)->(f32,f32){
    let r=c[0] as f32;let g=c[1] as f32;let b=c[2] as f32;
    let peak=r.max(g).max(b);let spread=peak-r.min(g).min(b);
    if spread==0.{return (0.,0.);}
    let sector=if peak==r{(g-b)/spread}else if peak==g{2.+(b-r)/spread}else{4.+(r-g)/spread};
    ((sector*60.).rem_euclid(360.),spread/65535.)
}
fn tonal(p:Color,o:&Analysis)->u16{
    let a=p[3];
    let high=o.low.max(o.high);
    let low=o.low.min(o.high);
    let lum=luma(p) as f32/257.;
    let softness=(o.fuzz*0.6).max(0.001);
    let level=match o.tone{
        Tone::Transparent=>return !a,Tone::Opaque=>return a,
        Tone::Highlights=>smooth(high-softness,high,lum),
        Tone::Shadows=>smooth(low+softness,low,lum),
        Tone::Luma|Tone::Midtones=>smooth(low-softness,low,lum)*smooth(high+softness,high,lum),
        tone=>{
            let (h,chroma)=hue(p);
            let center:f32=match tone{Tone::Yellow=>60.,Tone::Green=>120.,Tone::Cyan=>180.,Tone::Blue=>240.,Tone::Magenta=>300.,Tone::Skin=>26.,_=>0.};
            let dist=180.-((h-center).rem_euclid(360.)-180.).abs();
            let reach=if tone==Tone::Skin{15.+o.fuzz*0.22}else{30.+o.fuzz*0.42};
            let hue_score=smooth(reach,reach*0.45,dist);
            let chroma_score=smooth(0.005,if tone==Tone::Skin{0.07}else{0.16},chroma);
            if tone==Tone::Skin{hue_score*chroma_score*smooth(18.,52.,lum)*smooth(1.,0.55,chroma)}
            else{hue_score*chroma_score}
        }
    };
    mul(a,coverage(level))
}
pub(super) fn field(d:&Document,o:&Analysis,w:Work<'_>)->Result<Selection>{
    let src=Reader::new(d,o.source)?;
    if o.tone==Tone::Sampled&&o.samples.iter().all(|s|s.negative){return Err("请先在画面中取样".into());}
    let samples:Vec<_>=o.samples.iter().map(|s|(*s,lab(s.color))).collect();
    let reach=(o.reach*(d.width as f32).hypot(d.height as f32)).max(1.);
    let local=o.tone==Tone::Sampled&&o.local;
    let score=|p:Color,x:u32,y:u32|{
        if o.tone!=Tone::Sampled{return tonal(p,o);}
        let pixel=if o.fuzz>0.{lab(p)}else{[0.;3]};
        let mut include=0f32;let mut exclude=0f32;
        for &(sample,reference) in &samples{
            let relevance=if local{
                let d=(x as f32+0.5-sample.point[0]).hypot(y as f32+0.5-sample.point[1]);
                smooth(reach,0.2*reach,d)
            }else{1.};
            if relevance==0.{continue;}
            let c=sample.color;
            let match_value=if o.fuzz==0.{
                if p==c||p[3]==0&&c[3]==0{1.}else{0.}
            }else if c[3]==0{smooth(o.fuzz,0.,p[3] as f32/257.)}
            else if p[3]==0{0.}
            else{smooth(o.fuzz*0.88,o.fuzz*0.16,diff(reference,pixel))};
            if sample.negative{exclude=exclude.max(match_value*relevance);}
            else{
                let alpha=if c[3]==0{1.}else{(p[3] as f32/c[3] as f32).min(1.)};
                include=include.max(match_value*relevance*alpha);
            }
        }
        coverage(include*(1.-exclude))
    };
    let base=if local{0}else{score(src.base(),0,0)};
    let mut mask=Selection::new(d.dimensions(),base);
    let mut page=|key:Coord|{
        w.check()?;
        let [width,height]=d.tile_size(key);
        let pixels=src.tile(key);
        let mut out=vec![base;PIXELS];
        for y in 0..height{
            for x in 0..width{
                let i=(y*EDGE+x) as usize;
                out[i]=score(pixels[i],key[0]*EDGE+x,key[1]*EDGE+y);
            }
        }
        w.write(&mut mask,key,out)
    };
    if local{
        for y in 0..d.height.div_ceil(EDGE){
            for x in 0..d.width.div_ceil(EDGE){
                if samples.iter().any(|(s,_)|!s.negative&&
                    (s.point[0]-(x*EDGE) as f32).abs()<=reach+EDGE as f32&&
                    (s.point[1]-(y*EDGE) as f32).abs()<=reach+EDGE as f32){page([x,y])?;}
            }
        }
    }else{for key in src.keys(w)?{page(key)?;}}
    Ok(mask)
}
