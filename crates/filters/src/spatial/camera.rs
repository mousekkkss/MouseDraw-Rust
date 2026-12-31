//! Camera development runs on straight, linearized channels. All halo
//! reads are from the unmodified source and weighted by alpha.
use super::*;
use crate::{Develop,Light};
use super::gallery::{decode,encode};

type Triple=[f64;3];

#[inline]
fn unit(v:f64)->f64{v.clamp(0.,1.)}
#[inline]
fn light([r,g,b]:Triple)->f64{0.2126*r+0.7152*g+0.0722*b}
#[inline]
fn linear(t:&[f32],p:Color)->Triple{[p[0],p[1],p[2]].map(|v|t[v as usize] as f64)}
#[inline]
fn bounds([r,g,b]:Triple)->[f64;2]{[r.min(g).min(b),r.max(g).max(b)]}

struct Lighting{
    values:Light,
    gains:Triple,
    tone:bool,
    color:bool,
}
impl Lighting{
    fn new(v:Light)->Self{
        let e=v.exposure;let t=v.temperature*0.01;let hue=v.tint*0.01;
        Self{values:v,gains:[e+t+0.5*hue,e-hue,e-t+0.5*hue].map(f64::exp2),
             tone:[v.shadows,v.highlights,v.whites,v.blacks,v.dehaze,v.contrast].iter().any(|q|*q!=0.),
             color:v.vibrance!=0.||v.saturation!=0.}
    }
    fn apply(&self,px:Triple,detail:[f64;2])->Triple{
        let v=&self.values;
        let texture=detail[0]*0.0092*v.texture+detail[1]*0.0076*v.clarity;
        let mut c:Triple=std::array::from_fn(|k|(px[k]+texture)*self.gains[k]);
        if self.tone{
            let y=unit(light(c));let dark=1.-y;
            let [low,peak]=bounds(c);
            let strength=v.contrast*if v.contrast>=0.{0.009}else{0.007};
            let mut gain=1.+0.0065*v.whites*unit(peak)+v.shadows*dark.powi(3)*if v.shadows>=0.{0.018}else{0.0089};
            let mut floor=0.00068*v.blacks*dark.powi(4)-0.18*strength;
            if v.highlights>=0.{
                gain*=1.+0.0065*v.highlights*y*(2.-y);
            }else if peak>0.24{
                let distance=peak-0.24;
                gain*=1.+0.01*v.highlights*distance*distance/(peak*(0.76+distance));
            }
            gain*=1.+strength;
            if v.dehaze>0.{
                let fog=0.0055*v.dehaze*low.clamp(0.,0.6);
                gain/=1.-fog;floor-=fog/(1.-fog);
            }else{
                gain*=1.+0.0038*v.dehaze;floor-=0.0032*v.dehaze;
            }
            c=c.map(|q|q*gain+floor)
        }
        if self.color{
            let [low,high]=bounds(c);let y=light(c);
            let power=(1.+0.01*v.saturation)*(1.+0.01*v.vibrance*(1.-unit((high-low)/(high.abs()+0.04))));
            c=c.map(|q|y+(q-y)*power)
        }
        c
    }
}

struct Neighbors{
    stride:usize,
    halo:usize,
    colors:Vec<[f64;4]>,
    sums:Vec<[f64;2]>,
}
impl Neighbors{
    fn new(src:Input<'_>,key:Coord,halo:usize,t:&[f32])->Self{
        let stride=SIDE+2*halo+1;
        let mut colors=vec![[0.;4];stride*stride];
        let mut sums=vec![[0.;2];stride*stride];
        let [left,top]=key.map(|v|(v*EDGE) as i64-halo as i64);
        let [w,h]=valid(src.size,key);
        for j in 0..h+2*halo{
            let y=top+j as i64;
            let mut row=[0.;2];
            for i in 0..w+2*halo{
                let x=left+i as i64;
                let idx=j*stride+i;
                if x>=0&&x<src.size[0] as i64&&y>=0&&y<src.size[1] as i64{
                    let p=src.at(x as u32,y as u32);
                    if p[3]!=0{
                        let c=linear(t,p);let a=p[3] as f64;
                        colors[idx]=[c[0],c[1],c[2],a];
                        row[0]+=a*light(c);row[1]+=a;
                    }
                }
                let above=sums[idx+1];
                sums[idx+stride+1]=[above[0]+row[0],above[1]+row[1]];
            }
        }
        Self{stride,halo,colors,sums}
    }
    fn offset(&self,i:usize,j:usize)->usize{(j+self.halo)*self.stride+i+self.halo}
    fn highpass(&self,idx:usize,r:usize,center:f64)->f64{
        if r==0{return 0.}
        let start=idx-r*(self.stride+1);
        let bottom=start+(2*r+1)*self.stride;
        let sum=|n:usize|self.sums[bottom+2*r+1][n]-self.sums[bottom][n]
            +self.sums[start][n]-self.sums[start+2*r+1][n];
        let w=sum(1);if w>0.{center-sum(0)/w}else{0.}
    }
    fn denoise(&self,center:usize,base:Triple,l:f64,v:f64,c:f64)->Triple{
        let width=(0.008+0.06*v.max(c)+0.025*unit(l)).powi(2);
        let mut mass=0.;let mut mean=[0.;3];
        for row in [center-self.stride,center,center+self.stride]{
            for i in row-1..=row+1{
                let [r,g,b,a]=self.colors[i];
                if a==0.{continue}
                let p=[r,g,b];
                let w=a*(if i==row||row==center{1.}else{0.72})/(width+(l-light(p)).powi(2));
                mass+=w;for k in 0..3{mean[k]+=p[k]*w}
            }
        }
        if mass==0.{return base}
        let mean=mean.map(|q|q/mass);let gain=(light(mean)-l)*(v-c);
        std::array::from_fn(|k|base[k]+(mean[k]-base[k])*c+gain)
    }
}

fn mixer(c:Triple,bands:&[[f64;3];8])->Triple{
    let [h,s,l]=color::to_hsl(c);
    if s==0.{return c}
    const ANCHOR:[f64;9]=[0.,30.,60.,120.,180.,240.,280.,320.,360.];
    let degrees=(360.*h).round();
    let k=ANCHOR[1..8].partition_point(|v|*v<degrees);
    let t=art::ease((degrees-ANCHOR[k])/(ANCHOR[k+1]-ANCHOR[k]));
    let [rotation,gain,lift]=[0,1,2].map(|i|(bands[k][i]*(1.-t)+bands[(k+1)%8][i]*t)*0.01);
    let range=s*l.min(1.-l)*2.;
    let amount=0.75*unit(8.*range)*lift*if lift>0.{1.-l}else{l};
    color::from_hsl([(h+rotation/8.).rem_euclid(1.),unit(s*(1.+gain)),l+amount])
}
struct Finish<'a>{
    settings:&'a Develop,
    table:&'static [f32],
    curve:Option<Vec<f64>>,
    mix:bool,
}
impl<'a> Finish<'a>{
    fn new(d:&'a Develop)->Self{
        let curve=(d.curve.first()!=Some(&[0.,0.])||d.curve.last()!=Some(&[1.,1.])||d.curve.iter().any(|p|p[0]!=p[1]))
            .then(||d.curve_samples(65536));
        Self{settings:d,curve,table:decode(),mix:d.mixer.iter().flatten().any(|q|*q!=0.)}
    }
    fn pixel(&self,mut c:Triple,p:Coord,size:Coord,a:u16)->Color{
        let d=self.settings;
        if self.curve.is_some()||self.mix{
            let mut gamma=c.map(|v|encode(unit(v)));
            if let Some(lut)=&self.curve{
                gamma=gamma.map(|v|lut[word(v*MAX) as usize])
            }
            if self.mix{gamma=mixer(gamma,&d.mixer)}
            if d.vignette==0.&&d.grain==0.{return rgb(gamma.map(|q|q*MAX),a)}
            c=gamma.map(|v|self.table[word(v*MAX) as usize] as f64)
        }
        let mut offset=0.;let mut gain=1.;
        if d.vignette!=0.{
            let [u,v]=[0,1].map(|k|(2.*p[k] as f64+1.)/size[k] as f64-1.);
            let mid=0.008+0.007*d.midpoint;
            let alpha=0.01*d.vignette*art::ease((0.5*(u*u+v*v)-mid)/(1.-mid));
            gain+=alpha;offset+=0.16*alpha.max(0.);
        }
        if d.grain!=0.{
            let hash=art::random(p[0] as i64,p[1] as i64,0x1568ae);
            offset+=(hash-0.5)*0.0014*d.grain*(0.22+unit(c[1]).sqrt())
        }
        rgb(c.map(|q|encode(unit(q*gain+offset))*MAX),a)
    }
}

pub(super) fn execute(src:Input<'_>,d:&Develop,scale:f64,ctx:&Context)->Result<Tiles,String>{
    if src.tex.is_empty()||d==&Develop::default(){return Ok(src.tex.clone())}
    let final_color=Finish::new(d);
    let global=Lighting::new(d.light);
    let local:Vec<_>=d.masks.iter().filter(|m|m.visible&&m.amount>0.&&m.light!=Light::default())
        .map(|m|(m,Lighting::new(m.light))).collect();
    let radius=|enabled:bool,r:f64|if enabled{(r*scale.min(1.)).ceil().max(1.) as usize}else{0};
    let texture=radius(d.light.texture!=0.||local.iter().any(|(m,_)|m.light.texture!=0.),2.);
    let clarity=radius(d.light.clarity!=0.||local.iter().any(|(m,_)|m.light.clarity!=0.),14.);
    let sharp=radius(d.sharpen!=0.,d.radius);
    let noise=d.noise*0.01;let chroma=d.chroma*0.01;
    let halo=texture.max(clarity).max(sharp).max(usize::from(noise>0.||chroma>0.));
    let mut out=Tiles::default();
    let mut base=vec![[0.;3];PIXELS];
    let mut detail=vec![[0.;2];PIXELS];
    let mut mix=vec![0.;if local.is_empty(){0}else{PIXELS}];let mut region=mix.clone();
    for (key,page) in src.tex.iter(){
        ctx.checkpoint()?;
        let [w,h]=valid(src.size,key);
        let [ox,oy]=key.map(|n|n*EDGE);
        let mut pixels=page.read_pixels().into_owned();
        let neighbors=(halo>0).then(||Neighbors::new(src,key,halo,final_color.table));
        for j in 0..h{
            if j&15==0{ctx.checkpoint()?}
            for i in 0..w{
                let k=j*SIDE+i;let p=pixels[k];
                if p[3]==0{continue}
                let mut c=linear(final_color.table,p);
                if let Some(n)=&neighbors{
                    let idx=n.offset(i,j);
                    let y=light(c);
                    if noise>0.||chroma>0.{c=n.denoise(idx,c,y,noise,chroma)}
                    if sharp!=0{
                        let contrast=n.highpass(idx,sharp,y);
                        let threshold=0.001*d.threshold;
                        let edge=if threshold==0.{1.}else{unit((contrast.abs()-0.2*threshold)/(threshold+1e-5))};
                        let cap=0.07+0.2*unit(y);
                        let delta=contrast*edge*0.01*d.sharpen*d.radius.min(1.)*(1.-0.75*noise);
                        c=c.map(|v|v+delta.clamp(-cap,cap));
                    }
                    detail[k]=[n.highpass(idx,texture,y),n.highpass(idx,clarity,y)];
                }
                base[k]=global.apply(c,detail[k])
            }
        }
        drop(neighbors);
        for (mask,adjustment) in &local{
            coverage::coverage(src,key,mask,&mut mix,&mut region,ctx)?;
            for k in 0..PIXELS{
                if mix[k]==0.||pixels[k][3]==0{continue}
                let v=adjustment.apply(base[k],detail[k]);
                for (dest,to) in base[k].iter_mut().zip(v){*dest+=mix[k]*(to-*dest)}
            }
        }
        for j in 0..h{for i in 0..w{
            let k=j*SIDE+i;
            let a=pixels[k][3];
            if a!=0{pixels[k]=final_color.pixel(base[k],[ox+i as u32,oy+j as u32],src.size,a)}
        }}
        if page.matches_pixels(&pixels){out.set(key,Some(page.clone()));}else{put(&mut out,key,pixels)}
    }
    Ok(out)
}
