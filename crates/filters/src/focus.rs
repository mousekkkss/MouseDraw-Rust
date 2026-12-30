//! A compact, analytic focus mask. Radius is expressed relative to the short
//! side of the image. A preview and its full resolution result evaluate the
//! very same curve at pixel centers. No full-canvas bitmap is materialized.
use mousedraw_canvas::{Coord,mul};
use serde::{Deserialize,Serialize};

#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Focus {
    pub center:[f64;2],
    pub inner:f64,
    pub outer:f64,
    pub invert:bool,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub band:Option<f64>,
}
impl Default for Focus {
    fn default()->Self{
        Self{center:[0.5;2],inner:0.32,outer:0.54,invert:false,band:None}
    }
}
impl Focus{
    pub fn validate(self)->Result<(),String>{
        if !self.center.into_iter().all(|v|(0.0..=1.).contains(&v))
            ||!(0.0..=8.).contains(&self.inner)||!(self.inner..=8.).contains(&self.outer)
            ||self.band.is_some_and(|a| !a.is_finite()||a.abs()>std::f64::consts::TAU){
            return Err("焦点位置或渐变范围无效".into());
        }
        Ok(())
    }
    pub(crate) fn field(self,[w,h]:Coord)->Field{
        let size=w.min(h).max(1)as f64;
        Field{
            x:self.center[0]*w as f64-0.5,y:self.center[1]*h as f64-0.5,
            inner:self.inner*size,outer:self.outer*size,
            inverse:1./((self.outer-self.inner)*size).max(f64::EPSILON),
            axis:self.band.map(|angle|angle.sin_cos()),
            invert:self.invert,
        }
    }
}

#[derive(Clone,Copy)]
pub(crate) struct Field{
    x:f64,y:f64,inner:f64,outer:f64,inverse:f64,axis:Option<(f64,f64)>,invert:bool,
}
impl Field{
    #[inline]
    pub(crate) fn apply(self,x:u32,y:u32,coverage:u16)->u16{
        if coverage==0{return 0;}
        let dx=x as f64-self.x;let dy=y as f64-self.y;
        let distance=if let Some((s,c))=self.axis{(dy*c-dx*s).abs()}else{(dx*dx+dy*dy).sqrt()};
        let w=if distance<=self.inner{0}else if distance>=self.outer{65535}else{
            let t=(distance-self.inner)*self.inverse;
            (65535.*(t*t*(3.-2.*t))).round()as u16
        };
        mul(coverage,if self.invert{!w}else{w})
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn coverage_is_circular_in_non_square_images_and_respects_partial_masks(){
        let focus=Focus{inner:0.2,outer:0.4,..Default::default()};
        let a=focus.field([201,101]);
        let b=focus.field([603,303]);
        for x in 0..201{
            assert_eq!(a.apply(x,50,18765),b.apply(3*x+1,151,18765));
        }
        assert_eq!(a.apply(100,50,65535),0);
        assert_eq!(a.apply(145,50,194),194);
        assert_eq!(a.apply(130,50,65535),a.apply(100,80,65535));
        let t=a.apply(130,50,65535);
        assert!((30000..33000).contains(&t));
        let inside=Focus{invert:true,..focus}.field([201,101]);
        assert_eq!(inside.apply(130,50,65535),!t);
        let band=Focus{band:Some(0.),..focus}.field([201,101]);
        assert_eq!(band.apply(180,50,65535),0);
        assert_eq!(band.apply(180,98,65535),65535);
    }
    #[test]
    fn invalid_and_hard_edge_inputs_are_well_defined(){
        let f=Focus{inner:0.,outer:0.,..Default::default()};
        f.validate().unwrap();
        let a=f.field([7,7]);
        assert_eq!(a.apply(3,3,65535),0);
        assert_eq!(a.apply(4,3,65535),65535);
        for value in [f64::NAN,-0.1,10.,f64::INFINITY]{
            assert!(Focus{inner:value,..f}.validate().is_err());
            assert!(Focus{outer:value,..f}.validate().is_err());
            assert!(Focus{center:[value,0.5],..f}.validate().is_err());
        }
    }
}
