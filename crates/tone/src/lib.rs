//! Shared color math for live adjustments and destructive filters. Values and
//! histogram bins are full straight-alpha words, independent of display depth.
#![forbid(unsafe_code)]
mod model;
mod cube;
mod program;
mod legacy;
#[cfg(test)]
mod checks;
pub use model::*;
pub use cube::*;
pub use program::Program;
pub use legacy::legacy;
use serde::{Deserialize,Serialize};
pub type Pixel=[u16;4];
pub const MAX:f64=65535.;
pub const BINS:usize=65536;
pub fn word(c:f64)->u16{c.round().clamp(0.,MAX) as u16}
pub fn luma(c:Pixel)->f64{(299.*c[0] as f64+587.*c[1] as f64+114.*c[2] as f64)*0.001}

#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub enum Automatic { Tone, Contrast, Color, Desaturate }

pub struct Histogram {
    pub rgb:[Vec<u64>;3],
    pub total:u64,
}
impl Default for Histogram {
    fn default()->Self {Self{rgb:std::array::from_fn(|_|vec![0;BINS]), total:0}}
}
impl Histogram{
    /// Raw products retain very faint selected pixels. The maximum document
    /// has 2^32 pixels, so the largest legal sum is below u64::MAX.
    pub fn add(&mut self, pixel:Pixel,selected:u16){
        let weight=u64::from(pixel[3])*u64::from(selected);
        if weight==0{return}
        self.total+=weight;
        for (bins,x) in self.rgb.iter_mut().zip(pixel){bins[x as usize]+=weight}
    }
    pub fn levels(&self,mode:Automatic)->Result<Levels,String>{
        if self.total==0{return Err("选区中没有可调整的可见像素".into())}
        let tail=self.total.div_ceil(1000);
        let mut out=Levels::default();
        for (i,bins) in self.rgb.iter().enumerate(){
            let mut n=0;
            let low=bins.iter().position(|&v|{n+=v;n>=tail}).unwrap_or(0);
            n=0;
            let high=bins.iter().rposition(|&v|{n+=v;n>=tail}).unwrap_or(65535);
            if high>low||mode==Automatic::Contrast {
                out.black[i]=low as u16;
                out.white[i]=high as u16;
            }
            if mode==Automatic::Color&&high>low{
                let span=(high-low) as f64;
                let mean=bins.iter().enumerate().map(|(x,&n)|
                    n as f64*((x as f64-low as f64)/span).clamp(0.,1.)
                ).sum::<f64>()/self.total as f64;
                out.gamma[i]=(-mean.clamp(0.05,0.95).log2()).clamp(0.65,1.55);
            }
        }
        if mode==Automatic::Contrast {
            let lo=*out.black.iter().min().unwrap();
            let hi=*out.white.iter().max().unwrap();
            if hi<=lo{return Ok(Levels::default())}
            out.black=[lo;3];out.white=[hi;3];
        }
        Ok(out)
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Levels { pub black:[u16;3],pub white:[u16;3],pub gamma:[f64;3] }
impl Default for Levels{
    fn default()->Self {Self{black:[0;3],white:[u16::MAX;3],gamma:[1.;3]}}
}
impl Levels{
    pub fn apply(&self,mut p:Pixel)->Pixel{
        if p[3]==0{return p}
        for (i,v) in p[..3].iter_mut().enumerate(){
            let range=self.white[i].saturating_sub(self.black[i]);
            if range==0{continue}
            let t=(*v).saturating_sub(self.black[i]) as f64/range as f64;
            let mapped=if self.gamma[i]==1.{t}else{t.powf(1./self.gamma[i])};
            *v=word(mapped*MAX)
        }
        p
    }
}
pub fn desaturate(mut p:Pixel)->Pixel{
    if p[3]!=0 {
        let rgb=&p[..3];
        let gray=(*rgb.iter().max().unwrap() as u32+*rgb.iter().min().unwrap() as u32).div_ceil(2);
        p[..3].fill(gray as u16)
    }
    p
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn automatic_tone_never_bins_adjacent_words_together(){
        let mut h=Histogram::default();
        h.add([1041,2300,4,65535],65535); h.add([1042,2302,4,65535],65535);
        h.add([65535;4],0); h.add([0,1,2,0],65535);
        let levels=h.levels(Automatic::Tone).unwrap();
        assert_eq!(levels.apply([1041,2301,4,257]),[0,32768,4,257]);
        assert_eq!(levels.apply([1042,2302,4,1]),[65535,65535,4,1]);
        let contrast=h.levels(Automatic::Contrast).unwrap();
        assert_eq!(contrast.black,[4;3]);assert_eq!(contrast.white,[2302;3]);
        assert_eq!(h.total,2*65535_u64.pow(2));
    }
    #[test]
    fn sparse_highlights_are_clipped_by_weight_and_color_correction_is_bounded(){
        let mut h=Histogram::default();
        assert!(h.levels(Automatic::Tone).is_err());
        h.add([50;4],1);h.add([200,1000,2000,65535],65535);
        h.add([300,1010,2010,600],65535);
        let l=h.levels(Automatic::Color).unwrap();
        assert_eq!(l.black,[200,1000,2000]);assert_eq!(l.gamma,[1.55;3]);
        assert_eq!(desaturate([123,200,1000,1]),[562,562,562,1])
    }
}
