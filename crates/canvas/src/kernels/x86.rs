use super::{Pixel,paper_scalar,mask_scalar};
use std::arch::x86_64::*;

// For x in 0..=65535², round(x / 65535) is exactly
// (z + (z >> 16)) >> 16, z = x + 32768. Even the largest sum fits u32.
#[target_feature(enable="sse2")]
fn norm128(x:__m128i)->__m128i{
    let z=_mm_add_epi32(x,_mm_set1_epi32(32768));
    _mm_srli_epi32::<16>(_mm_add_epi32(z,_mm_srli_epi32::<16>(z)))
}
#[target_feature(enable="sse2")]
fn pack128(lo:__m128i,hi:__m128i)->__m128i{
    // SSE2 has a signed pack. Bias before packing, then flip the sign bit.
    let mid=_mm_set1_epi32(32768);
    let p=_mm_packs_epi32(_mm_sub_epi32(norm128(lo),mid),_mm_sub_epi32(norm128(hi),mid));
    _mm_xor_si128(p,_mm_set1_epi16(i16::MIN))
}
#[target_feature(enable="sse2")]
fn product128(a:__m128i,b:__m128i)->(__m128i,__m128i){
    let lo=_mm_mullo_epi16(a,b);
    let hi=_mm_mulhi_epu16(a,b);
    (_mm_unpacklo_epi16(lo,hi),_mm_unpackhi_epi16(lo,hi))
}

#[target_feature(enable="sse2")]
pub(super) unsafe fn paper128(pixels:&mut [Pixel],rgb:[u16;3]){
    let [r,g,b]=rgb.map(|c|c as i16);
    let bg=_mm_setr_epi16(r,g,b,0,r,g,b,0);
    let opaque=_mm_setr_epi16(0,0,0,-1,0,0,0,-1);
    let (blocks,tail)=pixels.as_chunks_mut::<2>();
    for block in blocks{
        let ptr=block.as_mut_ptr().cast::<__m128i>();
        // SAFETY: each block is two consecutive [u16;4] pixels. Unaligned IO.
        let p=unsafe{_mm_loadu_si128(ptr)};
        let a=_mm_shufflehi_epi16::<255>(_mm_shufflelo_epi16::<255>(p));
        let (s,t)=product128(p,a);
        let (d,e)=product128(bg,_mm_xor_si128(a,_mm_set1_epi16(-1)));
        let mixed=pack128(_mm_add_epi32(s,d),_mm_add_epi32(t,e));
        // SAFETY: writes exactly the exclusive block read above.
        unsafe{_mm_storeu_si128(ptr,_mm_or_si128(mixed,opaque))};
    }
    paper_scalar(tail,rgb);
}

#[target_feature(enable="sse2")]
pub(super) unsafe fn mask128(a:&[u16],b:&[u16],out:&mut[u16],masks:(u16,u16,u16)){
    let (ma,mb,mo)=masks;
    let ma=_mm_set1_epi16(ma as i16);
    let mb=_mm_set1_epi16(mb as i16);
    let mo=_mm_set1_epi16(mo as i16);
    let (xs,xt)=a.as_chunks::<8>();
    let (ys,yt)=b.as_chunks::<8>();
    let (dst,tail)=out.as_chunks_mut::<8>();
    for ((x,y),z) in xs.iter().zip(ys).zip(dst){
        // SAFETY: each block is exactly eight u16 values and z is exclusive.
        unsafe{
            let p=_mm_xor_si128(_mm_loadu_si128(x.as_ptr().cast()),ma);
            let q=_mm_xor_si128(_mm_loadu_si128(y.as_ptr().cast()),mb);
            let (lo,hi)=product128(p,q);
            _mm_storeu_si128(z.as_mut_ptr().cast(),_mm_xor_si128(pack128(lo,hi),mo));
        }
    }
    mask_scalar(xt,yt,tail,masks);
}

#[target_feature(enable="avx2")]
fn norm256(x:__m256i)->__m256i{
    let z=_mm256_add_epi32(x,_mm256_set1_epi32(32768));
    _mm256_srli_epi32::<16>(_mm256_add_epi32(z,_mm256_srli_epi32::<16>(z)))
}
#[target_feature(enable="avx2")]
fn pack256(lo:__m256i,hi:__m256i)->__m256i{
    // packus and unpack both operate within each 128-bit half, so their
    // lane order cancels out. No cross-lane permutation is required.
    _mm256_packus_epi32(norm256(lo),norm256(hi))
}
#[target_feature(enable="avx2")]
fn product256(a:__m256i,b:__m256i)->(__m256i,__m256i){
    let lo=_mm256_mullo_epi16(a,b);
    let hi=_mm256_mulhi_epu16(a,b);
    (_mm256_unpacklo_epi16(lo,hi),_mm256_unpackhi_epi16(lo,hi))
}

#[target_feature(enable="avx2")]
pub(super) unsafe fn paper256(pixels:&mut [Pixel],rgb:[u16;3]){
    let [r,g,b]=rgb.map(|c|c as i16);
    let bg=_mm256_setr_epi16(r,g,b,0,r,g,b,0,r,g,b,0,r,g,b,0);
    let opaque=_mm256_setr_epi16(0,0,0,-1,0,0,0,-1,0,0,0,-1,0,0,0,-1);
    let (blocks,tail)=pixels.as_chunks_mut::<4>();
    for block in blocks{
        let ptr=block.as_mut_ptr().cast::<__m256i>();
        // SAFETY: four consecutive RGBA16 pixels fill 32 bytes.
        let p=unsafe{_mm256_loadu_si256(ptr)};
        let a=_mm256_shufflehi_epi16::<255>(_mm256_shufflelo_epi16::<255>(p));
        let (s,t)=product256(p,a);
        let (d,e)=product256(bg,_mm256_xor_si256(a,_mm256_set1_epi16(-1)));
        let mixed=pack256(_mm256_add_epi32(s,d),_mm256_add_epi32(t,e));
        // SAFETY: writes exactly the exclusive block read above.
        unsafe{_mm256_storeu_si256(ptr,_mm256_or_si256(mixed,opaque))};
    }
    paper_scalar(tail,rgb);
}

#[target_feature(enable="avx2")]
pub(super) unsafe fn mask256(a:&[u16],b:&[u16],out:&mut[u16],masks:(u16,u16,u16)){
    let (ma,mb,mo)=masks;
    let ma=_mm256_set1_epi16(ma as i16);
    let mb=_mm256_set1_epi16(mb as i16);
    let mo=_mm256_set1_epi16(mo as i16);
    let (xs,xt)=a.as_chunks::<16>();
    let (ys,yt)=b.as_chunks::<16>();
    let (dst,tail)=out.as_chunks_mut::<16>();
    for ((x,y),z) in xs.iter().zip(ys).zip(dst){
        // SAFETY: each block is exactly sixteen u16 values and z is exclusive.
        unsafe{
            let p=_mm256_xor_si256(_mm256_loadu_si256(x.as_ptr().cast()),ma);
            let q=_mm256_xor_si256(_mm256_loadu_si256(y.as_ptr().cast()),mb);
            let (lo,hi)=product256(p,q);
            _mm256_storeu_si256(z.as_mut_ptr().cast(),_mm256_xor_si256(pack256(lo,hi),mo));
        }
    }
    mask_scalar(xt,yt,tail,masks);
}
#[target_feature(enable="sse2")]
pub(super) unsafe fn over128(dst:&mut [Pixel],src:&[Pixel]){
    let opaque=_mm_setr_epi16(0,0,0,-1,0,0,0,-1);
    let (blocks,tail)=dst.as_chunks_mut::<2>();
    let (fore,last)=src.as_chunks::<2>();
    for (d,s)in blocks.iter_mut().zip(fore){
        let ptr=d.as_mut_ptr().cast::<__m128i>();
        // SAFETY: each span is a pair of RGBA16 pixels. Unaligned IO.
        unsafe{
            let p=_mm_loadu_si128(s.as_ptr().cast());
            let bg=_mm_loadu_si128(ptr);
            let a=_mm_shufflehi_epi16::<255>(_mm_shufflelo_epi16::<255>(p));
            let (u,v)=product128(p,a);
            let (x,y)=product128(bg,_mm_xor_si128(a,_mm_set1_epi16(-1)));
            let sum=pack128(_mm_add_epi32(u,x),_mm_add_epi32(v,y));
            _mm_storeu_si128(ptr,_mm_or_si128(sum,opaque));
        }
    }
    super::over_scalar(tail,last);
}

#[target_feature(enable="avx2")]
pub(super) unsafe fn over256(dst:&mut [Pixel],src:&[Pixel]){
    let opaque=_mm256_setr_epi16(0,0,0,-1,0,0,0,-1,0,0,0,-1,0,0,0,-1);
    let (blocks,tail)=dst.as_chunks_mut::<4>();
    let (fore,last)=src.as_chunks::<4>();
    for (d,s)in blocks.iter_mut().zip(fore){
        let ptr=d.as_mut_ptr().cast::<__m256i>();
        // SAFETY: four RGBA16 pixels in each unaliased slice.
        unsafe{
            let p=_mm256_loadu_si256(s.as_ptr().cast());
            let bg=_mm256_loadu_si256(ptr);
            let a=_mm256_shufflehi_epi16::<255>(_mm256_shufflelo_epi16::<255>(p));
            let (u,v)=product256(p,a);
            let (x,y)=product256(bg,_mm256_xor_si256(a,_mm256_set1_epi16(-1)));
            let sum=pack256(_mm256_add_epi32(u,x),_mm256_add_epi32(v,y));
            _mm256_storeu_si256(ptr,_mm256_or_si256(sum,opaque));
        }
    }
    super::over_scalar(tail,last);
}
