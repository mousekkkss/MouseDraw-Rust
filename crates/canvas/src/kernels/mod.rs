//! Tile arithmetic on RGBA16 straight pixels and A16 selection pages.
//! The scalar path defines the rounding rule. The explicit vector paths
//! specialize fully opaque backdrops and UNORM16 mask products.
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(target_arch="aarch64")]
mod neon;
#[cfg(target_arch="x86_64")]
mod x86;
#[cfg(test)]
mod tests;

pub type Pixel=[u16;4];

#[derive(Clone,Copy,PartialEq,Eq,Debug)]
pub enum Coverage { Union, Subtract, Intersect }

impl Coverage {
    // Union = !mul(!a, !b). The divisor is odd, so rounding is symmetric.
    #[inline]
    fn masks(self)->(u16,u16,u16) {
        match self {
            Self::Union=>(u16::MAX,u16::MAX,u16::MAX),
            Self::Subtract=>(0,u16::MAX,0),
            Self::Intersect=>(0,0,0),
        }
    }
}

#[derive(Clone,Copy,PartialEq,Eq,Debug)]
pub enum Engine {
    #[cfg_attr(all(target_arch="x86_64",not(test)),allow(dead_code))]
    Portable,
    #[cfg(target_arch="x86_64")]
    Sse2,
    #[cfg(target_arch="x86_64")]
    Avx2,
    #[cfg(target_arch="aarch64")]
    Neon,
    #[cfg(target_arch="aarch64")]
    NeonWide,
}
impl Engine {
    #[inline]
    pub fn native()->Self{
        #[cfg(target_arch="x86_64")]
        {
            if std::is_x86_feature_detected!("avx2"){return Self::Avx2;}
            Self::Sse2
        }
        #[cfg(target_arch="aarch64")]
        {
            if std::arch::is_aarch64_feature_detected!("neon"){return Self::NeonWide;}
            Self::Portable
        }
        #[cfg(not(any(target_arch="aarch64",target_arch="x86_64")))]
        {Self::Portable}
    }
    /// Blend straight RGB over an opaque background. The background has
    /// exactly three channels, so a caller cannot accidentally drop alpha.
    #[inline]
    pub fn paper(self,pixels:&mut [Pixel],rgb:[u16;3]){
        match self {
            #[cfg(target_arch="x86_64")]
            Self::Avx2 if std::is_x86_feature_detected!("avx2")=>{
                // SAFETY: CPU feature checked. All loads and stores use complete chunks.
                unsafe{x86::paper256(pixels,rgb)}
            }
            #[cfg(target_arch="x86_64")]
            Self::Sse2=>{
                // SAFETY: SSE2 is part of the x86-64 baseline.
                unsafe{x86::paper128(pixels,rgb)}
            }
            #[cfg(target_arch="aarch64")]
            Self::Neon if std::arch::is_aarch64_feature_detected!("neon")=>{
                // SAFETY: CPU feature checked. No alignment beyond u16 is required.
                unsafe{neon::paper(pixels,rgb)}
            }
            #[cfg(target_arch="aarch64")]
            Self::NeonWide if std::arch::is_aarch64_feature_detected!("neon")=>{
                // SAFETY: CPU support checked and the function handles its own remainder.
                unsafe{neon::paper_wide(pixels,rgb)}
            }
            _=>paper_scalar(pixels,rgb),
        }
    }
    /// One straight RGBA16 span at full layer opacity over an already
    /// opaque RGB image. The caller proves opacity when selecting this path.
    #[inline]
    pub fn over(self,dst:&mut [Pixel],src:&[Pixel]){
        assert_eq!(dst.len(),src.len());
        debug_assert!(dst.iter().all(|p|p[3]==65535));
        match self{
            #[cfg(target_arch="x86_64")]
            Self::Avx2 if std::is_x86_feature_detected!("avx2")=>{
                // SAFETY: feature guarded, equal spans with no aliasing.
                unsafe{x86::over256(dst,src)}
            }
            #[cfg(target_arch="x86_64")]
            Self::Sse2=>{
                // SAFETY: SSE2 is baseline, lengths checked above.
                unsafe{x86::over128(dst,src)}
            }
            #[cfg(target_arch="aarch64")]
            Self::Neon|Self::NeonWide if std::arch::is_aarch64_feature_detected!("neon")=>{
                // SAFETY: NEON feature detected, independent spans of equal length.
                unsafe{neon::over(dst,src)}
            }
            _=>over_scalar(dst,src)
        }
    }
    /// Combine two equal-length, immutable coverage planes into a third.
    #[inline]
    pub fn coverage(self,a:&[u16],b:&[u16],out:&mut [u16],op:Coverage){
        assert_eq!(a.len(),out.len());
        assert_eq!(b.len(),out.len());
        let masks=op.masks();
        match self {
            #[cfg(target_arch="x86_64")]
            Self::Avx2 if std::is_x86_feature_detected!("avx2")=>{
                // SAFETY: feature checked and all spans have the same extent.
                unsafe{x86::mask256(a,b,out,masks)}
            }
            #[cfg(target_arch="x86_64")]
            Self::Sse2=>{
                // SAFETY: x86-64 baseline, with equal-length spans checked above.
                unsafe{x86::mask128(a,b,out,masks)}
            }
            #[cfg(target_arch="aarch64")]
            Self::Neon|Self::NeonWide if std::arch::is_aarch64_feature_detected!("neon")=>{
                // SAFETY: feature checked and all spans have the same extent.
                unsafe{neon::mask(a,b,out,masks)}
            }
            _=>mask_scalar(a,b,out,masks),
        }
    }
}

#[inline]
fn normalized(x:u32)->u16 { ((x+32767)/65535) as u16 }

fn paper_scalar(pixels:&mut [Pixel],rgb:[u16;3]){
    for p in pixels{
        let a=u32::from(p[3]);
        for c in 0..3{
            p[c]=normalized(u32::from(p[c])*a+u32::from(rgb[c])*(65535-a));
        }
        p[3]=65535;
    }
}
fn over_scalar(dst:&mut [Pixel],src:&[Pixel]){
    for (d,s) in dst.iter_mut().zip(src){
        let a=u32::from(s[3]);
        for c in 0..3{
            d[c]=normalized(u32::from(s[c])*a+u32::from(d[c])*(65535-a));
        }
    }
}
fn mask_scalar(a:&[u16],b:&[u16],out:&mut [u16],(ma,mb,mo):(u16,u16,u16)){
    for ((&x,&y),z) in a.iter().zip(b).zip(out){
        *z=normalized(u32::from(x^ma)*u32::from(y^mb))^mo;
    }
}
