//! Streaming separable reconstruction. The decoder is never rewound, even
//! when a magnified row contributes to many outputs. Retaining unnormalised
//! sums avoids rounding either alpha or colour between the two passes.
use super::*;
use crate::sampling::{Kernel,Sum};

pub(super) fn scratch(input:[u32;2],output:[u32;2])->usize{
    let raw=input[0] as usize*size_of::<Color>();
    if input==output{return raw;}
    raw+output[0] as usize*(size_of::<Kernel>()+size_of::<Color>()+3*size_of::<Sum>())
}

pub(super) fn stream(
    input:[u32;2],area:Area,ctx:&Context,mut read:impl FnMut(u32,&mut [Color])->Result<()>,
)->Result<Plane>{
    let [sw,sh]=input;
    let [w,h]=size_of_area(area)?;
    let mut source=buffer(sw as usize,CLEAR)?;
    let mut pixels=Tiles::default();
    if input==[w,h]{
        // The exact-size path includes the RGB of fully transparent pixels.
        for y in 0..h{
            tick(ctx,y)?;
            read(y,&mut source)?;
            pixels.blit([0,y],[w,1],&source,w);
        }
        ctx.checkpoint()?;
        return Ok(Plane{area,pixels});
    }

    let x_taps:Vec<_>=(0..w).map(|x|Kernel::new(0,sw,w,x)).collect();
    let mut rows=[buffer(w as usize,Sum::default())?,buffer(w as usize,Sum::default())?];
    let mut vertical=buffer(w as usize,Sum::default())?;
    let mut target=buffer(w as usize,CLEAR)?;
    let mut next=0;
    for y in 0..h{
        if h>sh{tick(ctx,y)?;}
        let ky=Kernel::new(0,sh,h,y);
        vertical.fill(Sum::default());
        for sy in ky.first..=ky.last{
            let line=&mut rows[(sy&1)as usize];
            if sy==next{
                tick(ctx,sy as u32)?;
                read(sy as u32,&mut source)?;
                for (&kx,out) in x_taps.iter().zip(line.iter_mut()){
                    let mut sum=Sum::default();
                    for sx in kx.first..=kx.last{
                        let p=source[sx as usize];
                        sum.add(p,u64::from(kx.weight(sx))*u64::from(p[3]));
                    }
                    *out=sum;
                }
                next+=1;
            }else if sy<next-2||sy>next{return Err(IMAGE.into());}
            let t=ky.weight(sy);
            for (v,h) in vertical.iter_mut().zip(line.iter()){v.add_row(h,t);}
        }
        for ((dst,sum),&kx) in target.iter_mut().zip(&vertical).zip(&x_taps){
            *dst=if kx.total==1&&ky.total==1{
                source[kx.first as usize]
            }else{
                sum.color(u64::from(kx.total*ky.total))
            };
        }
        pixels.blit([0,y],[w,1],&target,w);
    }
    if next!=sh as i32{return Err(IMAGE.into());}
    ctx.checkpoint()?;
    Ok(Plane{area,pixels})
}
