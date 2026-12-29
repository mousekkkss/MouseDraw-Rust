//! Multi-scale recovery and guided transmission. Keep only occupied pages
//! between passes. All convolution halos come from the unmodified image.
use super::*;
use super::edge::Index;
fn recover(src:Input<'_>,backlit:bool,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let index=Index::new(src);
    let mut correction=vec![0.;index.len];
    if backlit{
        let mut histogram=vec![0u64;65536];
        let (mut sum,mut square,mut count)=(0.,0.,0.);
        index.each(src,ctx,|_,_,_,p|{
            let y=luma(p)/MAX;
            histogram[word(y*MAX) as usize]+=1;
            sum+=y;square+=y*y;count+=1.;
        })?;
        if count==0.{return Ok(src.tex.clone())}
        let low=((color::quantile(&histogram,0.1,false)/257.-50.)*0.01).clamp(0.,1.);
        let deviation=(square/count-(sum/count).powi(2)).max(0.).sqrt()*255.;
        let power=((27.-2.*deviation)/7.).clamp(1.,3.);
        for radius in [5.,20.,120.]{
            blur::fields::<1>(src,radius*scale,false,ctx,|_,_,p,_|luma(p)/MAX,|x,y,p,[mean]|{
                let value=luma(p)/MAX;
                let target=(value.powf(0.25+0.75*low)+0.4*(1.-value)*(1.-low)+value.powf(2.-low))*0.5;
                let exponent=((255.*mean+1.)/(255.*value+1.)).powf(power);
                correction[index.pos(x,y)]+=target.powf(exponent)/3.;
            })?;
        }
    }else{
        let radius=1.+(src.size[0].max(src.size[1])/512) as f64;
        blur::fields::<1>(src,radius,true,ctx,|_,_,p,_|luma(p)/MAX,|x,y,p,[mean]|{
            let gamma=((255.*mean-127.)/128.).exp2();
            correction[index.pos(x,y)]=(luma(p)/MAX).powf(gamma)
        })?;
    }
    src.map(Domain::Image,ctx,|x,y,p|{
        let y0=luma(p)/MAX;
        if p[3]==0||y0<1e-12{return p}
        let q=correction[index.pos(x,y)];
        rgb(color::normalize(p).map(|c|if backlit{MAX*c*q/y0}
            else{0.5*MAX*(q*(c+y0)/(y0+1./MAX)+c-y0)}),p[3])
    })
}
fn retinex(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let index=Index::new(src);
    let mut signal=vec![[0f32;3];index.len];
    let n=r.value(2).round() as usize;
    let span=r.value(1);
    for i in 0..n{
        let sigma=if n==1{span*0.5}
            else if n==2{span*0.5*(i as f64+1.)}
            else{
                let t=i as f64/(n as f64-1.);
                match r.value(0).round() as u8{
                    1=>2.+(span-2.).powf(t),
                    2=>span-(span-2.).powf(1.-t),
                    _=>2.+(span-2.)*t
                }
            };
        blur::fields::<3>(src,sigma*scale,false,ctx,|_,_,p,c|p[c] as f64+257.,|x,y,p,base|{
            let s=&mut signal[index.pos(x,y)];
            for k in 0..3{
                let log=((p[k] as f64+257.)/base[k].max(257.)).ln();
                s[k]+=(log/n as f64) as f32
            }
        })?;
    }
    let (mut mean,mut m2,mut count)=(0.,0.,0.);
    index.each(src,ctx,|_,_,i,p|{
        let total=p[0] as f64+p[1] as f64+p[2] as f64+771.;
        for c in 0..3{
            let gain=(128.*(p[c] as f64+257.)/total).ln();
            signal[i][c]*=gain as f32;
            let sample=signal[i][c] as f64;
            count+=1.;
            let delta=sample-mean;
            mean+=delta/count;m2+=delta*(sample-mean);
        }
    })?;
    if count==0.||m2<=1e-16*count{return Ok(src.tex.clone())}
    let denom=2.*r.value(3)*(m2/count).sqrt()+1e-8;
    src.map(Domain::Image,ctx,|x,y,p|{
        if p[3]==0{return p}
        rgb(signal[index.pos(x,y)].map(|n|MAX*(0.5+(n as f64-mean)/denom)),p[3])
    })
}
fn dehaze(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    let radius=(r.value(0)*scale).round().max(1.) as u32;
    let window=(r.value(1)*scale).round().max(1.);
    let dark=rank::extrema_image(src,radius,false,ctx)?;
    let lowest=|x,y|{
        let p=dark.pixel(x,y);p[0].min(p[1]).min(p[2]) as usize
    };
    let index=Index::new(src);
    let mut histogram=vec![0;65536];
    index.each(src,ctx,|x,y,_,_|histogram[lowest(x,y)]+=1)?;
    let cutoff=color::quantile(&histogram,0.001,true) as usize;
    let mut air=0f64;
    index.each(src,ctx,|x,y,_,p|{
        if lowest(x,y)>=cutoff{air=air.max(luma(p)/MAX)}
    })?;
    air=air.min(r.value(2));
    if air<=1./MAX{return Ok(src.tex.clone())}
    let mut coefficients=vec![[0.;2];index.len];
    let transmission=|x,y|(1.-r.value(3)*lowest(x,y) as f64/(air*MAX)).clamp(0.,1.);
    blur::fields::<4>(src,window,true,ctx,|x,y,p,k|{
        let light=luma(p)/MAX;
        match k{0=>light,1=>light*light,2=>transmission(x,y),_=>light*transmission(x,y)}
    },|x,y,_,[mean,sq,t,cross]|{
        let slope=(cross-mean*t)/(r.value(4)+(sq-mean*mean).max(0.));
        coefficients[index.pos(x,y)]=[slope,t-slope*mean];
    })?;
    drop(dark);
    let mut refined=vec![0.;index.len];
    blur::fields::<2>(src,window,true,ctx,|x,y,_,k|coefficients[index.pos(x,y)][k],|x,y,p,[slope,bias]|{
        refined[index.pos(x,y)]=(slope*luma(p)/MAX+bias).clamp(r.value(5),1.);
    })?;
    drop(coefficients);
    src.map(Domain::Image,ctx,|x,y,p|{
        if p[3]==0{return p}
        let t=refined[index.pos(x,y)];
        rgb(color::normalize(p).map(|c|MAX*(air+(c-air)/t)),p[3])
    })
}
pub(super) fn execute(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    match r.code{
        174|183=>recover(src,r.code==183,scale,ctx),
        186=>retinex(src,r,scale,ctx),
        187=>dehaze(src,r,scale,ctx),
        _=>unreachable!()
    }
}
