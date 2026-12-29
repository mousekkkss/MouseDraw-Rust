use super::*;

type Sums=[f64;9];
fn add(a:&mut Sums,b:&Sums){for (x,y) in a.iter_mut().zip(b){*x+=*y;}}
fn values(p:Color,alpha:u16)->Sums{
    let mut words=[0.;9];
    let a=alpha as f64/65535.;
    words[8]=a;
    for i in 0..4{words[i]=p[i] as f64*a;words[4+i]=p[i] as f64*(1.-a);}
    words
}
fn estimate(p:Color,alpha:u16,n:usize,stats:Sums,o:&Analysis)->u16{
    let fg=stats[8];let bg=n as f64-fg;
    if fg<1e-6||bg<1e-6{return alpha;}
    let mut dot=0.;let mut norm=0.;
    for i in 0..4{
        let background=stats[4+i]/bg;
        let diff=stats[i]/fg-background;
        dot+=(p[i] as f64-background)*diff;
        norm+=diff*diff;
    }
    let prior=alpha as f64/65535.;
    let projection=(dot/norm.max(1.)).clamp(0.,1.);
    let confidence=norm/(norm+if o.detail{1600f64.powi(2)}else{5200f64.powi(2)});
    let matte=projection*confidence+(1.-confidence)*if o.smart{prior}else{fg/(fg+bg)};
    let result=word(65535.*matte);
    if matches!(o.kind,Kind::Subject|Kind::Sky|Kind::Focus){result.min(p[3])}else{result}
}

pub(super) fn refine(d:&Document,o:&Analysis,old:&Selection,edge:&Selection,work:Work<'_>)->Result<Selection>{
    let src=Reader::new(d,o.source)?;
    let radius=if o.radius==0.{6}else{o.radius.round().max(1.) as u32};
    let mut dst=old.clone();
    let by_hand=o.radius==0.;
    let [width,height]=old.size();
    let mut held=0;
    for cy in 0..height.div_ceil(EDGE){
        for cx in 0..width.div_ceil(EDGE){
            work.check()?;
            let key=[cx,cy];
            if by_hand&&edge.page(key).is_none(){continue;}
            let [nw,nh]=d.tile_size(key);
            let x0=(cx*EDGE).saturating_sub(radius);let y0=(cy*EDGE).saturating_sub(radius);
            let x1=(cx*EDGE+nw+radius).min(width);let y1=(cy*EDGE+nh+radius).min(height);
            if !(y0/EDGE..y1.div_ceil(EDGE)).any(|j|
                (x0/EDGE..x1.div_ceil(EDGE)).any(|i|old.page([i,j]).is_some())){continue;}
            let pitch=(x1-x0) as usize+1;
            let rows=(y1-y0) as usize+1;
            work.reserve(held+pitch*rows*(size_of::<Sums>()+8)+tiles::BYTES+PAGE_BYTES)?;
            let mut input=vec![CLEAR;pitch*rows];
            for j in y0/EDGE..y1.div_ceil(EDGE){for i in x0/EDGE..x1.div_ceil(EDGE){
                let page=src.tile([i,j]);
                let x=(i*EDGE).max(x0);
                let n=(((i+1)*EDGE).min(x1)-x) as usize;
                for y in (j*EDGE).max(y0)..((j+1)*EDGE).min(y1){
                    let offset=(y-y0) as usize*pitch+(x-x0) as usize;
                    let src=tiles::offset(x,y);
                    input[offset..offset+n].copy_from_slice(&page[src..src+n]);
                }
            }}
            let mut integral=vec![[0.;9];pitch*rows];
            let mut minimum=FULL;let mut maximum=0;
            for y in 0..rows-1{
                let mut row=[0.;9];
                for x in 0..pitch-1{
                    let i=y*pitch+x;
                    let a=old.value(x0+x as u32,y0+y as u32);
                    minimum=minimum.min(a);maximum=maximum.max(a);
                    add(&mut row,&values(input[i],a));
                    let mut cell=integral[i+1];add(&mut cell,&row);integral[i+pitch+1]=cell;
                }
            }
            if minimum==maximum{continue;}
            let mut page=old.page(key).map_or_else(||vec![old.base();PIXELS],<[u16]>::to_vec);
            let mut changed=false;
            for y in cy*EDGE..cy*EDGE+nh{
                for x in cx*EDGE..cx*EDGE+nw{
                    let k=tiles::offset(x,y);
                    let weight=if by_hand{edge.value(x,y)}else{FULL};
                    if weight==0{continue;}
                    let t=(y.saturating_sub(radius).max(y0)-y0) as usize;
                    let b=((y+radius+1).min(y1)-y0) as usize;
                    let l=(x.saturating_sub(radius).max(x0)-x0) as usize;
                    let r=((x+radius+1).min(x1)-x0) as usize;
                    let sum=std::array::from_fn(|i|integral[b*pitch+r][i]-integral[b*pitch+l][i]-integral[t*pitch+r][i]+integral[t*pitch+l][i]);
                    let original=input[(y-y0) as usize*pitch+(x-x0) as usize];
                    let result=estimate(original,page[k],(b-t)*(r-l),sum,o);
                    let v=paint_value(page[k],result,weight);
                    if v!=page[k]{page[k]=v;changed=true;}
                }
            }
            if changed{held+=PAGE_BYTES;dst.set_page(key,page)?;}
        }
    }
    Ok(dst)
}
pub(super) fn clean(src:Reader<'_>,mask:&Selection,at:Coord,p:Color,amount:f32)->Color{
    let mut best=mask.value(at[0],at[1]);
    let mut candidate=p;
    for step in [1,2,4,8]{
        for delta in [[-step,0],[step,0],[0,-step],[0,step],[-step,-step],[-step,step],[step,step],[step,-step]]{
            let x=(at[0] as i32+delta[0]) as u32;let y=(at[1] as i32+delta[1]) as u32;
            let a=mask.value(x,y);
            if a>best{
                let q=src.sample([x,y]);
                if q[3]>0{best=a;candidate=q;}
            }
        }
        if best>=64224{break;}
    }
    let weight=coverage(amount*(1.-mask.value(at[0],at[1]) as f32/65535.));
    let mut out=p;
    for i in 0..3{out[i]=paint_value(p[i],candidate[i],weight);}
    out
}
