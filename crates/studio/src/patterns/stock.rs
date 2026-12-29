//! Periodic geometric and paper samples are generated independently.
//! Display names and categories follow the pattern picker.
use super::*;
use std::f64::consts::PI;
pub(super) const DECOR:&str="装饰";
pub(super) const FABRIC:&str="织物";
pub(super) const PAPER:&str="纸张";
pub(super) const DOTS:&str="线与网点";
pub(super) const NAMES:[(&str,&str,u32,u32);15]=[
    ("星芒",DECOR,64,64),("青海波",DECOR,68,40),("菱格",DECOR,40,56),
    ("莓红格纹",FABRIC,32,32),("青灰亚麻",FABRIC,24,24),("米色纸纹",PAPER,128,128),
    ("飞白颗粒",PAPER,128,128),("方格纸",PAPER,80,80),
    ("浅网点",DOTS,28,28),("中网点",DOTS,28,28),("密网点",DOTS,28,28),
    ("排线",DOTS,10,10),("交叉排线",DOTS,17,17),("横线",DOTS,12,12),("点阵",DOTS,9,9),
];
fn tint(rgb:[u8;3],light:f64,coverage:f64)->Color{
    let [r,g,b]=rgb.map(|v|((v as f64+light).clamp(0.,255.)*257.).round()as u16);
    [r,g,b,(coverage.clamp(0.,1.)*65535.).round()as u16]
}
fn ring(t:f64,span:f64)->f64{(t+span*0.5).rem_euclid(span)-span*0.5}
fn random(x:u32,y:u32,seed:u32)->f64{
    let mut a=(x.wrapping_mul(0x947cafb9)^y.wrapping_mul(0x69d17e4f)).wrapping_add(seed);
    a^=a>>16;a=a.wrapping_mul(0x7feb352d);a^=a>>15;a=a.wrapping_mul(0x846ca68b);
    (a^(a>>16))as f64/u32::MAX as f64
}
fn color(index:usize,x:f64,y:f64)->Color{
    let ink=[41,37,56];
    let grain=||random(x as u32,y as u32,0x6cf15e9d)-0.5;
    let edge=|distance:f64|(0.5-distance).clamp(0.,1.);
    match index{
        0=>{
            let mut a:f64=0.;
            for (u,v,r)in [(13.,18.,11.),(41.,51.,7.),(52.,14.,3.)]{
                let dx=ring(x-u,64.).abs()/r;let dy=ring(y-v,64.).abs()/(r*1.35);
                a=a.max(edge(((dx.sqrt()+dy.sqrt()).powi(2)-1.)*r*0.55));
            }
            tint([252,207,104],0.,a)
        }
        1=>{
            let mut t:f64=0.;
            for row in 0..2{
                let dx=ring(x-row as f64*17.,34.);
                let dy=(row as f64*20.+9.-y).rem_euclid(40.);
                if dy<26.{
                    let d=dx.hypot(dy);
                    if d<=25.{t=t.max(edge(ring(d-1.5,5.7).abs()-0.82));}
                }
            }
            let a=tint([42,85,104],0.,1.);
            canvas::blend(a,tint([245,221,162],0.,t),65535,canvas::Blend::Normal)
        }
        2=>{
            let d=(x-20.).abs()/20.+(y-28.).abs()/28.;
            let key=if d<0.17{[224,133,77]}else if d<0.79{[39,71,99]}else if d<0.84{[207,162,110]}
                else if d<0.95{[32,66,89]}else{[245,222,188]};
            tint(key,0.,1.)
        }
        3=>{
            let mut c=tint([255,231,208],0.,1.);
            for z in [x,y]{
                let shade=if z<15.{0.54}else if (z-22.).abs()<0.9{0.83}else{0.};
                c=canvas::blend(c,tint([157,33,63],0.,shade),65535,canvas::Blend::Normal)
            }
            c
        }
        4=>{
            let a=(x*PI/2.).cos();let b=(y*PI/2.).cos();tint([61,87,104],(a+b)*9.+(a*b)*8.+grain()*12.,1.)
        }
        5=>tint([241,230,206],grain()*18.+(random(x as u32/2,y as u32/2,13)-0.5)*8.,1.),
        6=>tint([36,34,45],0.,(grain()+0.5).powi(3)*0.72),
        7=>{
            let d=ring(x,16.).abs().min(ring(y,16.).abs());
            let strength=if ring(x,80.).abs().min(ring(y,80.).abs())<0.65{0.68}else{0.28};
            canvas::blend(tint([245,237,216],0.,1.),tint([109,143,162],0.,edge(d-0.78)*strength),65535,canvas::Blend::Normal)
        }
        8..=10=>{
            let d=ring(x-7.,14.).hypot(ring(y-7.,14.));
            tint(ink,0.,edge(d-[2.2,4.1,6.05][index-8]))
        }
        11=>tint(ink,0.,edge(ring(x-y,10.).abs()/2f64.sqrt()-0.74)),
        12=>tint(ink,0.,edge(ring(x-y,17.).abs().min(ring(x+y,17.).abs())/2f64.sqrt()-0.66)),
        13=>tint(ink,0.,edge((y-5.).abs()-0.9)),
        _=>tint(ink,0.,edge((x-4.).abs().max((y-4.).abs())-2.)),
    }
}
pub(crate) fn builtins()->Arc<Vec<Pattern>>{
    static TILES:std::sync::OnceLock<Arc<Vec<Pattern>>>=std::sync::OnceLock::new();
    TILES.get_or_init(||Arc::new(NAMES.into_iter().enumerate().map(|(i,(name,_,w,h))|{
        let mut pixels=Tiles::default();
        for y in 0..h{
            let row=pixels.row_mut(0,y,w);
            for (x,p)in row.iter_mut().enumerate(){*p=color(i,x as f64+0.5,y as f64+0.5)}
        }
        Pattern{name:name.into(),width:w,height:h,pixels}
    }).collect())).clone()
}
