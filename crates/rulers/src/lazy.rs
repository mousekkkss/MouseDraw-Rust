use super::*;
use crate::geometry::V;

#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Lazy{
    pub enabled:bool,
    /// Logical screen pixels, converted once at pen-down.
    pub radius:f32,
    pub rubber_band:bool,
}
impl Default for Lazy{
    fn default()->Self{Self{enabled:false,radius:50.,rubber_band:false}}
}
impl Lazy{
    pub fn valid(self)->bool{(1.0..=2048.).contains(&self.radius)}
    pub(super) fn follow(self,from:InkPoint,target:V,now:u64,pixel:f64,release:bool)->V{
        if !self.enabled{return target;}
        let tip=V::from(from);
        let d=target-tip;
        let length=d.len();
        if length<1e-8{return tip;}
        let r=f64::from(self.radius)*pixel;
        let hard=(1.-r/length).max(0.);
        // Elastic mode also moves inside the circle. Exponential response
        // is a function of physical time, not the number of packets. A lift
        // can move the leash but must not inject a final spring impulse.
        let t=if self.rubber_band&&!release{
            let elapsed=now.saturating_sub(from.time_us).min(100_000)as f64;
            let tau=10_000.+420.*f64::from(self.radius);
            hard.max(-(-elapsed/tau).exp_m1())
        }else{hard};
        tip+d*t
    }
}

/// Both positions and the radius here use document pixels. The pointer is
/// real hardware input, while tip stays on the chosen line or concentric arc.
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Cursor{
    pub pointer:Point,
    pub tip:Point,
    pub radius:f32,
    pub rubber_band:bool,
}
