//! Stop interpolation in sRGB, linear sRGB and OKLab. The D50 Lab
//! conversion is only used for noise. Keep unclipped light through each
//! matrix and clamp on return to display RGB.
use super::{Method,Model,Noise};
type Triple=[f64;3];
fn mat(m:[Triple;3],v:Triple)->Triple{
    m.map(|row|row[0]*v[0]+row[1]*v[1]+row[2]*v[2])
}
fn inverse(v:f64)->f64{if v>0.04045{((v+0.055)/1.055).powf(2.4)}else{v/12.92}}
fn display(v:f64)->f64{if v>0.0031308{1.055*v.powf(1./2.4)-0.055}else{v*12.92}}
pub(super) fn forward(rgb:[u16;3],method:Method)->Triple{
    let c=rgb.map(|v|v as f64/65535.);
    match method{
        Method::Perceptual=>{
            let lms=mat([
                [0.4122214708,0.5363325363,0.0514459929],
                [0.2119034982,0.6806995451,0.1073969566],
                [0.0883024619,0.2817188376,0.6299787005],
            ],c.map(inverse));
            mat([
                [0.2104542553,0.7936177850,-0.0040720468],
                [1.9779984951,-2.4285922050,0.4505937099],
                [0.0259040371,0.7827717662,-0.8086757660]
            ],lms.map(f64::cbrt))
        }
        Method::Linear=>c.map(inverse),
        _=>c,
    }
}
pub(super) fn back(x:Triple,method:Method)->Triple{
    match method{
        Method::Perceptual=>{
            let q=mat([
                [1.,0.3963377774,0.2158037573],
                [1.,-0.1055613458,-0.0638541728],
                [1.,-0.0894841775,-1.2914855480]
            ],x);
            mat([
                [4.0767416621,-3.3077115913,0.2309699292],
                [-1.2684380046,2.6097574011,-0.3413193965],
                [-0.0041960863,-0.7034186147,1.7076147010]
            ],q.map(|v|v*v*v)).map(display)
        }
        Method::Linear=>x.map(display),
        _=>x,
    }
}
fn lab([l,a,b]:Triple)->Triple{
    let y=(l*100.+16.)/116.;
    let xyz=[y+(a*255.-128.)/500.,y,y-(b*255.-128.)/200.].map(|k|{
        if k>6./29.{k*k*k}else{(k-4./29.)*108./841.}
    });
    mat([
        [3.1338561,-1.6168667,-0.4906146],
        [-0.9787684,1.9161415,0.0334540],
        [0.0719453,-0.2289914,1.4052427],
    ],[xyz[0]*0.96422,xyz[1],xyz[2]*0.82521]).map(display)
}
fn hue([h,s,v]:Triple,hsl:bool)->Triple{
    let (chroma,min)=if hsl{
        let c=(1.-(2.*v-1.).abs())*s;
        (c,v-c*0.5)
    }else{(v*s,v-v*s)};
    [0.,4.,2.].map(|phase|(((h*6.+phase)%6.-3.).abs()-1.).clamp(0.,1.)*chroma+min)
}
/// Integer mapping is part of the on-disk seed convention. The inputs
/// are lattice coordinates so neither tile order nor thread count matter.
#[inline]
pub fn hash(i:u32,key:u32)->f64{
    let mut v=i.wrapping_add(1).wrapping_mul(0x9e3779b1)^key;
    v=(v^(v>>16)).wrapping_mul(0x7feb352d);
    v=(v^(v>>15)).wrapping_mul(0x846ca68b);
    f64::from(v^(v>>16))*(1./4294967296.)-0.5
}
/// Cache the nodes of each octave. Each table is at most 2049 points
/// wide, independent of canvas dimensions and zoom level.
pub(super)struct Texture{bands:Vec<Vec<[f64;4]>>}
impl Texture{
    pub fn new(n:&Noise)->Self{
        let count=2+(10.*n.roughness).round() as u32;
        let falloff=0.27+0.72*n.roughness;
        let variance=(0..count).map(|k|falloff.powi((2*k)as i32)).sum::<f64>();
        let mut strength=1./variance.sqrt();
        let bands=(0..count).map(|level|{
            let salt=n.seed as u32^(level+1).wrapping_mul(0x9e3779b9);
            let band=(0..=(1<<level)).map(|i|std::array::from_fn(|c|{
                let key=salt^(c as u32+11).wrapping_mul(0x27d4eb2d);
                strength*hash(i,key)
            })).collect();
            strength*=falloff;band
        }).collect();
        Self{bands}
    }
    pub fn value(&self,t:f64,c:usize)->f64{
        let mut out=0.5;
        for band in &self.bands{
            let x=t*(band.len()-1)as f64;
            let i=(x as usize).min(band.len()-2);
            let f=x-i as f64;
            out+=band[i][c]+(band[i+1][c]-band[i][c])*(f*f*(3.-2.*f));
        }
        out.clamp(0.,1.)
    }
    pub fn rgb(&self,t:f64,n:&Noise)->Triple{
        let components=std::array::from_fn(|c|n.min[c]+(n.max[c]-n.min[c])*self.value(t,c));
        let rgb=match n.model{
            Model::Lab=>lab(components),Model::Hsl|Model::Hsb=>hue(components,n.model==Model::Hsl),Model::Rgb=>components,
        }.map(|v|v.clamp(0.,1.));
        let [r,g,b]=rgb;
        let span=r.max(g).max(b)-r.min(g).min(b);
        if n.restrict&&span>174./255.{
            let y=r*0.2126+g*0.7152+b*0.0722;
            rgb.map(|v|y+(v-y)*(174./255.)/span)
        }else{rgb}
    }
}
