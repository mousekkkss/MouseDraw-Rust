//! A small, analytic, repeatable RGBA16 sample. Periodic interpolation at
//! every octave means the texture also tiles continuously when rotated.
use super::*;
use mousedraw_canvas::Tiles;

fn value(x:u32,y:u32,seed:u32)->f64{
    let mut n=x.wrapping_mul(0x2c1b3c6d)^y.wrapping_mul(0x297a2d39)^seed;
    n=(n^(n>>16)).wrapping_mul(0x85ebca6b);
    n=(n^(n>>13)).wrapping_mul(0xc2b2ae35);
    (n^(n>>16))as f64/u32::MAX as f64
}
fn noise(x:f64,y:f64,size:u32)->f64{
    let u=x*size as f64;let v=y*size as f64;
    let a=(u.floor()as i64).rem_euclid(i64::from(size))as u32;
    let b=(v.floor()as i64).rem_euclid(i64::from(size))as u32;
    let smooth=|t:f64|t*t*t*(10.+t*(-15.+6.*t));
    let s=smooth(u-u.floor());
    let t=smooth(v-v.floor());
    let seed=size.wrapping_mul(0xa501c3d7);
    let row=|k|value(a,k,seed)*(1.-s)+value((a+1)%size,k,seed)*s;
    row(b)*(1.-t)+row((b+1)%size)*t
}
pub(super) fn sample(x:f64,y:f64)->[u16;4]{
    let mut sum=0.;
    let mut gain=1.;
    let mut total=0.;
    for n in [3,6,12,24,48]{
        sum+=noise(x,y,n)*gain;total+=gain;gain*=0.53;
    }
    let t=((sum/total-0.23)*1.95).clamp(0.,1.);
    let t=t*t*(3.-2.*t);
    let channel=|lo:f64,hi:f64|((lo+(hi-lo)*t)*65535.).round()as u16;
    [channel(0.18,0.99),channel(0.42,0.96),channel(0.72,0.995),65535]
}
pub(super) fn cloud()->Arc<Pattern>{
    static CLOUD:OnceLock<Arc<Pattern>>=OnceLock::new();
    CLOUD.get_or_init(||{
        let mut pixels=Tiles::default();
        const N:u32=96;
        for y in 0..N{
            let row=pixels.row_mut(0,y,N);
            for (x,p) in row.iter_mut().enumerate(){
                *p=sample((x as f64+0.5)/N as f64,(y as f64+0.5)/N as f64);
            }
        }
        Arc::new(Pattern{name:"积云".into(),width:N,height:N,pixels})
    }).clone()
}
