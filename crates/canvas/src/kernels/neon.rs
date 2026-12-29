use super::{Pixel,paper_scalar,mask_scalar};
use std::arch::aarch64::*;

#[target_feature(enable="neon")]
fn normalized(x:uint32x4_t)->uint16x4_t{
    let z=vaddq_u32(x,vdupq_n_u32(32768));
    vshrn_n_u32::<16>(vsraq_n_u32::<16>(z,z))
}
#[target_feature(enable="neon")]
pub(super) unsafe fn paper(pixels:&mut [Pixel],rgb:[u16;3]){
    let [r,g,b]=rgb;
    // SAFETY: arrays have exactly the four half-words loaded by vld1.
    let bg=unsafe{vld1_u16([r,g,b,0].as_ptr())};
    let opaque=unsafe{vld1_u16([0,0,0,65535].as_ptr())};
    let (blocks,tail)=pixels.as_chunks_mut::<2>();
    for block in blocks{
        let ptr=block.as_mut_ptr().cast::<u16>();
        // SAFETY: a pair of consecutive RGBA16 pixels fills eight lanes.
        let p=unsafe{vld1q_u16(ptr)};
        let low=vget_low_u16(p);
        let high=vget_high_u16(p);
        let a=vdup_lane_u16::<3>(low);
        let b=vdup_lane_u16::<3>(high);
        let lo=vmlal_u16(vmull_u16(low,a),bg,vmvn_u16(a));
        let hi=vmlal_u16(vmull_u16(high,b),bg,vmvn_u16(b));
        let color=vcombine_u16(normalized(lo),normalized(hi));
        // SAFETY: writes exactly the block read above.
        unsafe{vst1q_u16(ptr,vorrq_u16(color,vcombine_u16(opaque,opaque)))};
    }
    paper_scalar(tail,rgb);
}

#[target_feature(enable="neon")]
pub(super) unsafe fn mask(a:&[u16],b:&[u16],out:&mut[u16],masks:(u16,u16,u16)){
    let (ma,mb,mo)=masks;
    let (xs,xt)=a.as_chunks::<8>();
    let (ys,yt)=b.as_chunks::<8>();
    let (dst,tail)=out.as_chunks_mut::<8>();
    for ((x,y),z) in xs.iter().zip(ys).zip(dst){
        // SAFETY: two blocks of eight readable lanes, one exclusive destination.
        unsafe{
            let p=veorq_u16(vld1q_u16(x.as_ptr()),vdupq_n_u16(ma));
            let q=veorq_u16(vld1q_u16(y.as_ptr()),vdupq_n_u16(mb));
            let lo=vmull_u16(vget_low_u16(p),vget_low_u16(q));
            let hi=vmull_high_u16(p,q);
            let product=vcombine_u16(normalized(lo),normalized(hi));
            vst1q_u16(z.as_mut_ptr(),veorq_u16(product,vdupq_n_u16(mo)));
        }
    }
    mask_scalar(xt,yt,tail,masks);
}
#[target_feature(enable="neon")]
fn channel(s:uint16x8_t,d:uint16x8_t,a:uint16x8_t,b:uint16x8_t)->uint16x8_t{
    let lo=vmull_u16(vget_low_u16(s),vget_low_u16(a));
    let hi=vmull_high_u16(s,a);
    let lo=vmlal_u16(lo,vget_low_u16(d),vget_low_u16(b));
    let hi=vmlal_high_u16(hi,d,b);
    vcombine_u16(normalized(lo),normalized(hi))
}
#[target_feature(enable="neon")]
fn compose(front:uint16x8x4_t,r:uint16x8_t,g:uint16x8_t,b:uint16x8_t)->uint16x8x4_t{
    let a=front.3;
    let inv=vmvnq_u16(a);
    uint16x8x4_t(
        channel(front.0,r,a,inv),
        channel(front.1,g,a,inv),
        channel(front.2,b,a,inv),
        vdupq_n_u16(65535),
    )
}

#[target_feature(enable="neon")]
pub(super) unsafe fn paper_wide(pixels:&mut [Pixel],rgb:[u16;3]){
    let [r,g,b]=rgb.map(|v|vdupq_n_u16(v));
    let (blocks,tail)=pixels.as_chunks_mut::<8>();
    for tile in blocks{
        let ptr=tile.as_mut_ptr().cast::<u16>();
        // SAFETY: eight pixels hold all four interleaved 8-lane vectors.
        unsafe{let p=vld4q_u16(ptr);vst4q_u16(ptr,compose(p,r,g,b));}
    }
    // SAFETY: the short path accepts any remaining complete pixels.
    unsafe{paper(tail,rgb)};
}

#[target_feature(enable="neon")]
pub(super) unsafe fn over(dst:&mut [Pixel],src:&[Pixel]){
    let (blocks,tail)=dst.as_chunks_mut::<8>();
    let (fore,last)=src.as_chunks::<8>();
    for (d,s)in blocks.iter_mut().zip(fore){
        let ptr=d.as_mut_ptr().cast::<u16>();
        // SAFETY: the inputs cover exactly 32 u16 words each, the output is exclusive.
        unsafe{
            let p=vld4q_u16(s.as_ptr().cast());
            let bg=vld4q_u16(ptr);
            vst4q_u16(ptr,compose(p,bg.0,bg.1,bg.2));
        }
    }
    super::over_scalar(tail,last);
}
