//! Exact word colours, gradients and periodic stamps. Pattern images are
//! self-contained and bounded. Optional 16-bit words must match their preview.
use super::*;
use base64::{Engine,engine::general_purpose::STANDARD};
use mousedraw_ramp::{Ramp,Sampler};
use std::f64::consts::TAU;

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Swatch{
    pub width:u32,pub height:u32,pub rgba:String,
    #[serde(default,skip_serializing_if="Option::is_none")]pub rgba16:Option<String>,
}
impl Swatch{
    pub fn new(width:u32,height:u32,pixels:&[Color])->Result<Self,String>{
        if !(1..=192).contains(&width)||!(1..=192).contains(&height)||pixels.len()!=width as usize*height as usize{return Err(LIMIT.into())}
        let mut small=Vec::with_capacity(pixels.len()*4);
        let mut full=Vec::with_capacity(pixels.len()*8);
        for &v in pixels.iter().flatten(){small.push(((v as u32+128)/257)as u8);full.extend_from_slice(&v.to_le_bytes());}
        Ok(Self{width,height,rgba:STANDARD.encode(small),rgba16:Some(STANDARD.encode(full))})
    }
    pub(super) fn check(&self)->Result<(),String>{
        if !(1..=192).contains(&self.width)||!(1..=192).contains(&self.height){return Err(LIMIT.into())}
        let n=self.width as usize*self.height as usize*4;
        if self.rgba.len()!=n.div_ceil(3)*4||self.rgba16.as_ref().is_some_and(|s|s.len()>(n*2).div_ceil(3)*4){return Err(LIMIT.into())}
        Ok(())
    }
    pub fn pixels(&self)->Result<Vec<Color>,String>{
        self.check()?;
        let count=self.width as usize*self.height as usize;
        let low=STANDARD.decode(self.rgba.as_bytes()).map_err(|_|"图案编码损坏")?;
        if low.len()!=count*4{return Err(LIMIT.into())}
        if let Some(raw)=&self.rgba16&&let Ok(data)=STANDARD.decode(raw.as_bytes())&&data.len()==count*8{
            let words=data.chunks_exact(2).map(|s|u16::from_le_bytes([s[0],s[1]])).collect::<Vec<_>>();
            if words.iter().zip(&low).all(|(&v,&b)|(v as u32+128)/257==b as u32){
                return Ok(words.chunks_exact(4).map(|v|[v[0],v[1],v[2],v[3]]).collect())
            }
        }
        Ok(low.chunks_exact(4).map(|p|[p[0],p[1],p[2],p[3]].map(|v|v as u16*257)).collect())
    }
}
pub(super) fn noise(x:i32,y:i32)->f64{
    let mut k=(x as u32).wrapping_mul(0x9e37_79b9)^(y as u32).rotate_left(15)^0x36ca_27a5;
    k=(k^(k>>16)).wrapping_mul(0x7feb_352d);
    k=(k^(k>>15)).wrapping_mul(0x846c_a68b);
    (k^(k>>16))as f64/u32::MAX as f64
}
pub(super) fn mix(a:Color,b:Color,t:f64)->Color{
    std::array::from_fn(|i|word(a[i]as f64+(b[i]as f64-a[i]as f64)*unit(t)))
}
pub(super) struct Pigment{
    pub primary:Color,pub secondary:Color,
    pattern:Vec<Color>,ramp:Option<Sampler>,angle:(f64,f64),
}
impl Pigment{
    pub fn build(p:&Step)->Result<Self,String>{
        let a=p.color_words(false);let b=p.color_words(true);
        let pattern=if let Some(t)=&p.swatch{t.pixels()?}else{vec![]};
        let ramp=if p.paint==Paint::Gradient||p.kind==Kind::GradientOverlay{
            let mut r=Ramp::pair(a,b);
            if let Some(raw)=&p.ramp{
                r=serde_json::from_value((**raw).clone()).map_err(|_|"图层样式的渐变数据无效")?;
            }else if let Some(stops)=&p.stops{
                r.colors.clear();r.opacity.clear();
                for (i,s) in stops.iter().enumerate(){
                    let high=s.rgb16.or(if i==0{p.rgb16}else if i==stops.len()-1{p.secondary16}else{None});
                    r.colors.push(mousedraw_ramp::Ink::new(s.at,words(&s.color,high).ok_or(LIMIT)?));
                    r.opacity.push(mousedraw_ramp::Opacity::new(s.at,s.opacity));
                }
            }
            Some(r.sampler()?)
        }else{None};
        Ok(Self{primary:white(a),secondary:white(b),pattern,ramp,angle:p.angle.to_radians().sin_cos()})
    }
    fn custom(&self,sw:&Swatch,x:f64,y:f64,soft:bool)->Color{
        let (x,y)=(x.rem_euclid(sw.width as f64),y.rem_euclid(sw.height as f64));
        let sample=|u:i32,v:i32|{
            let x=u.rem_euclid(sw.width as i32)as usize;
            let y=v.rem_euclid(sw.height as i32)as usize;
            self.pattern[y*sw.width as usize+x]
        };
        if !soft{return sample(x.floor()as i32,y.floor()as i32)}
        let (u,v)=(x-0.5,y-0.5);let (i,j)=(u.floor()as i32,v.floor()as i32);
        let (dx,dy)=(u-u.floor(),v-v.floor());
        let mut s=[0.;4];
        for (k,y)in [1.-dy,dy].into_iter().enumerate(){for (l,x) in [1.-dx,dx].into_iter().enumerate(){
            let p=sample(i+l as i32,j+k as i32);let w=p[3]as f64*x*y;
            for c in 0..3{s[c]+=w*p[c]as f64}s[3]+=w;
        }}
        if s[3]<0.5{return CLEAR}
        [word(s[0]/s[3]),word(s[1]/s[3]),word(s[2]/s[3]),word(s[3])]
    }
    pub fn pattern(&self,p:&Step,x:f64,y:f64,frame:Rect,density:f64)->Color{
        let phase=p.phase.unwrap_or_default();
        let u=x-frame.x as f64-phase.x-p.x*frame.width as f64;
        let v=y-frame.y as f64-phase.y-p.y*frame.height as f64;
        let (s,c)=self.angle;
        let (a,b)=(u*c-v*s,u*s+v*c);
        let pitch=(p.pattern_size.unwrap_or(p.size)*p.scale).max(0.05);
        if (p.pattern==Pattern::Custom||p.kind==Kind::Bevel&&p.relief)&&let Some(tile)=&p.swatch{
            let ratio=tile.width as f64/(p.pattern_size.unwrap_or(tile.width as f64)*p.scale).max(0.05);
            return self.custom(tile,a*ratio,b*ratio,p.antialias)
        }
        let (u,v)=(a/pitch,b/pitch);
        let (x,y)=(u.rem_euclid(1.)-0.5,v.rem_euclid(1.)-0.5);let (h,k)=(x.abs(),y.abs());
        let distance=match p.pattern{
            Pattern::Dots|Pattern::Custom=>std::f64::consts::PI*(h*h+k*k),
            Pattern::Ellipse=>std::f64::consts::PI*(1.75*h*h+0.57*k*k),
            Pattern::Stripe=>k*2.,
            Pattern::Square=>4.*h.max(k).powi(2),
            Pattern::Diamond=>2.*(h+k).powi(2),
            Pattern::Check=>if ((u.floor()as i64)^(v.floor()as i64))&1==0{0.}else{1.},
            Pattern::Grid=>1.-4.*h.max(k).powi(2),
            Pattern::Cross=>1.-(1.-2.*h.min(k)).powi(2),
            Pattern::Star=>x.hypot(y)*(2.4-0.75*(5.*x.atan2(-y)).cos()),
            Pattern::Heart=>{
                let z=x*2.4;let y=-y*2.4;
                (z*z+(y-0.55*z.abs().powf(0.65)).powi(2))*0.71
            }
            Pattern::Paper=>noise(a.floor()as i32,b.floor()as i32),
        };
        let opacity=if density<=0.{0.}else if density>=1.{1.}
            else if p.antialias{unit(0.5+(density-distance)*pitch*0.5)}
            else if distance<=density{1.}else{0.};
        if p.transparent{let mut color=self.primary;color[3]=alpha(opacity);color}
        else{mix(self.secondary,self.primary,opacity)}
    }
    pub fn radial(&self,p:&Step,t:f64,jitter:f64)->Color{
        let Some(ramp)=&self.ramp else{return self.primary};
        let u=if p.invert{1.-t}else{t};
        ramp.color(unit(u+jitter*p.jitter))
    }
    pub fn at(&self,p:&Step,x:f64,y:f64,frame:Rect)->Color{
        if p.paint==Paint::Pattern||p.kind==Kind::PatternOverlay{return self.pattern(p,x,y,frame,p.density)}
        let Some(ramp)=&self.ramp else{return self.primary};
        let (w,h)=(frame.width.max(1)as f64,frame.height.max(1)as f64);
        let (s,c)=self.angle;
        let u=x-frame.x as f64-(0.5+p.x)*w;
        let v=y-frame.y as f64-(0.5+p.y)*h;
        let radius=((w*c.abs()+h*s.abs())*p.scale*0.5).max(0.005);
        let a=(u*c-v*s)/radius;let b=(u*s+v*c)/radius;
        let mut t=match p.gradient{
            Gradient::Linear=>(1.+a)*0.5,Gradient::Angle=>b.atan2(a).rem_euclid(TAU)/TAU,
            Gradient::Radial=>a.hypot(b),Gradient::Reflected=>a.abs(),Gradient::Diamond=>a.abs()+b.abs(),
        };
        if p.invert{t=1.-t}
        if p.dither{t+=(noise(x as i32,y as i32)-0.5)/65535.}
        ramp.color(unit(t))
    }
}

/// Untransformed pattern cell for interchange. A checkerboard needs two
/// repeats in each direction. Live position, opacity, angle and scale remain
/// separate style properties in the descriptor.
pub fn pattern_tile(step:&Step)->Result<Swatch,String>{
    step.validate()?;
    if (step.pattern==Pattern::Custom||step.kind==Kind::Bevel&&step.relief)&&let Some(tile)=&step.swatch{
        tile.pixels()?;
        return Ok((**tile).clone())
    }
    let mut p=step.clone();
    let repeat=if p.pattern==Pattern::Check{2}else{1};
    let cell=(p.pattern_size.unwrap_or(p.size).round()as u32).clamp(1,192/repeat);
    let side=cell*repeat;
    p.angle=0.;p.scale=1.;p.x=0.;p.y=0.;p.phase=None;p.pattern_size=Some(cell as f64);
    let ink=Pigment::build(&p)?;
    let rect=Rect::new(0,0,side,side);
    let mut pixels=Vec::with_capacity(rect.len());
    for y in 0..side{for x in 0..side{
        pixels.push(ink.pattern(&p,x as f64+0.5,y as f64+0.5,rect,p.density));
    }}
    Swatch::new(side,side,&pixels)
}
