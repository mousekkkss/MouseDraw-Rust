//! Combined color correction. All nine edits are evaluated before the
//! original alpha, layer selection, feather and stack opacity are applied.
use mousedraw_tone::{word,MAX};
use mousedraw_canvas::Color;
use serde::{Deserialize,Serialize};

#[derive(Clone,Copy,Debug,Default,Serialize,Deserialize,PartialEq)]
pub struct Grade{
    pub values:[f64;9],
}
impl Grade{
    pub const LABELS:[&'static str;9]=["亮度","对比度","曝光","伽马","饱和度","自然饱和度","温度","色调","色相"];
    pub fn validate(&self)->Result<(),String>{
        if self.values.iter().any(|v|!(-100.0..=100.).contains(v)){return Err("调色值超出允许范围".into());}
        Ok(())
    }
}
pub(crate) struct Shader{
    luminance:Option<Vec<f64>>,
    gain:f64,fade:f64,
    sin:f64,cos:f64,
    bias:[f64;3],
}
impl Shader{
    pub fn new(g:&Grade)->Self{
        let [l,c,e,gamma,sat,vibrance,temp,tint,hue]=g.values.map(|v|v*0.01);
        let (sin,cos)=(hue*std::f64::consts::PI).sin_cos();
        let luminance=([l,c,e,gamma].iter().any(|v|*v!=0.)).then(||{
            let power=(-2.*gamma).exp2();
            let contrast=if c<0.{1.+c}else{(1.+c)/(1.05-c)*1.05};
            let exposure=(4.*e).exp2();
            (0..=65535).map(|n|{
                let base=(n as f64/MAX*exposure).min(1.).powf(power);
                ((base-0.5)*contrast+0.5+l*0.6).clamp(0.,1.)*MAX
            }).collect()
        });
        let warmth=MAX*temp*0.23;
        let magenta=MAX*tint*0.17;
        Self{luminance,gain:1.+sat,fade:vibrance,sin,cos,
             bias:[warmth+magenta*0.5,-magenta,-warmth+magenta*0.5]}
    }
    #[inline]
    pub fn apply(&self,p:Color)->Color{
        if p[3]==0{return p;}
        let at=|k:usize|{
            let value=self.luminance.as_ref().map_or(p[k]as f64,|t|t[p[k]as usize]);
            value+self.bias[k]
        };
        let [r,g,b]=[at(0),at(1),at(2)];
        let l=0.2126*r+0.7152*g+0.0722*b;
        let delta=(r.max(g).max(b)-r.min(g).min(b)).min(MAX);
        let gain=self.gain*(1.+self.fade*(1.-delta/MAX));
        let cr=(r-l)*gain;
        let cb=(b-l)*gain;
        let red=cr*self.cos-cb*self.sin;
        let blue=cb*self.cos+cr*self.sin;
        let green=-(0.2126*red+0.0722*blue)/0.7152;
        [word(l+red),word(l+green),word(l+blue),p[3]]
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn identity_keeps_all_words_and_gray_axis(){
        let mut g=Grade::default();
        let neutral=Shader::new(&g);
        g.values[8]=42.;
        let hue=Shader::new(&g);
        for v in 0..=u16::MAX{
            let p=[v,!v,v.wrapping_mul(259),5783];
            assert_eq!(neutral.apply(p),p);
            let gray=[v,v,v,44];
            assert_eq!(hue.apply(gray),gray);
        }
    }
    #[test]
    fn nine_controls_change_color_and_preserve_alpha(){
        for k in 0..9{
            let mut g=Grade::default();
            g.values[k]=21.;
            g.validate().unwrap();
            let p=[12730,2739,25901,33761];
            let out=Shader::new(&g).apply(p);
            assert_ne!(out,p);
            assert_eq!(out[3],p[3]);
            g.values[k]=f64::NAN;assert!(g.validate().is_err());
        }
    }
}
