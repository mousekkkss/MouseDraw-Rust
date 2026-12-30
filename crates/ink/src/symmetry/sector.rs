//! Optional symmetry cells partition the destination plane. Restricting
//! each arm's scanline clips the *whole footprint*, including sweeps and
//! asymmetric tips. No mask allocation or per-pixel trigonometry is needed.
use super::{Arm,Symmetry};
use std::f64::consts::{PI,TAU};

fn exact(v:f64)->f64{
    if v.abs()<1e-7{0.}else if v.abs()>1.-1e-14{v.signum()}else{v}
}
fn sweep(coverage:u16)->f64{TAU*f64::from(coverage)/10000.}

pub(super) fn arms(mode:Symmetry,angle:f32,out:&mut Vec<Arm>){
    let Symmetry::Fan{parts,coverage,mirror,..}=mode else{return;};
    let step=sweep(coverage)/f64::from(parts);
    for i in 0..parts{
        if i!=0{
            let turn=if coverage==10000{Arm::rotation(i,parts)}else{
                let (s,c)=(f64::from(i)*step).sin_cos();
                Arm::Turn{sin:exact(s),cos:exact(c)}
            };
            out.push(turn);
        }
        if mirror{
            // Reflect across the bisector of the original slice, then
            // rotate that reflection to this copy of the slice.
            let a=2.*f64::from(angle)+f64::from(i+1)*step;
            let (s,c)=a.sin_cos();
            let (sin,cos)=(exact(-s),exact(-c));
            out.push(if sin==0.{if cos>0.{Arm::X}else{Arm::Y}}else{Arm::Mirror{sin,cos}});
        }
    }
}

#[derive(Clone,Copy)]
struct Cut{
    nx:f64,ny:f64,
    positive:bool,
}
impl Cut{
    fn edge(angle:f64)->Self{
        let (sin,cos)=angle.sin_cos();
        Self{nx:exact(-sin),ny:exact(cos),positive:true}
    }
    fn other(self)->Self{Self{positive:!self.positive,..self}}
    /// Positive is >=0, its complement is <0. Adjacent sectors share the
    /// same coefficients and threshold, preventing both cracks and double flow.
    fn apply(self,cx:f64,y:f64,lo:&mut u32,hi:&mut u32){
        if self.nx==0.{
            if (self.ny*y>=0.)!=self.positive{*hi=*lo;}
            return;
        }
        let x=cx-self.ny*y/self.nx;
        let threshold=(if self.nx>0.{x.ceil()}else{x.floor()+1.})as u32;
        if (self.nx>0.)==self.positive{*lo=(*lo).max(threshold);}
        else{*hi=(*hi).min(threshold);}
    }
}
pub(crate) struct Crop{
    start:Cut,
    end:Option<Cut>,
    pivot:bool,
}
impl Crop{
    fn half(start:Cut)->Self{Self{start,end:None,pivot:false}}
    fn pair(start:Cut,end:Cut)->Self{Self{start,end:Some(end),pivot:false}}
    pub(crate) fn row(&self,x:u32,end:u32,y:u32,[cx,cy]:[f32;2])->(u32,u32){
        if x>=end{return (x,end);}
        let cx=f64::from(cx)-0.5;
        let y=f64::from(y)+0.5-f64::from(cy);
        let (mut lo,mut hi)=(x,end);
        self.start.apply(cx,y,&mut lo,&mut hi);
        if let Some(cut)=self.end{cut.apply(cx,y,&mut lo,&mut hi);}
        if self.pivot&&y==0.&&cx.fract()==0.&&cx>=x as f64&&cx<end as f64{
            let x=cx as u32;
            if lo>=hi{return (x,x+1);}
            return (lo.min(x),hi.max(x+1));
        }
        (lo,hi)
    }
}

pub(super) fn crops(mode:Symmetry,angle:f32)->Box<[Crop]>{
    use Symmetry::*;
    let a=f64::from(angle);
    match mode{
        ClippedX|ClippedY|ClippedXY=>{
            let x=Cut::edge(a-PI*0.5);
            let y=Cut::edge(a);
            match mode{
                ClippedX=>Box::new([Crop::half(x),Crop::half(x.other())]),
                ClippedY=>Box::new([Crop::half(y),Crop::half(y.other())]),
                _=>Box::new([Crop::pair(x,y),Crop::pair(x.other(),y),
                    Crop::pair(x,y.other()),Crop::pair(x.other(),y.other())]),
            }
        }
        Fan{coverage,clip:true,..}=>{
            let n=mode.count();
            let first=Cut::edge(a);
            if n==2&&coverage==10000{
                return Box::new([Crop::half(first),Crop::half(first.other())]);
            }
            let step=sweep(coverage)/f64::from(n);
            let mut sectors=Vec::with_capacity(n as usize);
            let mut start=first;
            for i in 0..n{
                let end=if i+1==n&&coverage==10000{first}else{Cut::edge(a+step*f64::from(i+1))};
                sectors.push(Crop{start,end:Some(end.other()),pivot:i==0});
                start=end;
            }
            sectors.into_boxed_slice()
        }
        _=>Box::default(),
    }
}
