use super::*;

pub fn yes()->bool{true}
fn half()->f64{0.5}
type Range=[f64;3];
#[derive(Debug,Default,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Method{Perceptual,Linear,#[default]Classic,Smooth}
#[derive(Debug,Default,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Model{#[default]Rgb,Hsb,Lab,Hsl}
#[derive(Debug,Default,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Type{#[default]Solid,Noise}
#[derive(Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Link{Fg,Bg}
#[derive(Debug,Clone,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Noise{
    pub model:Model,pub seed:i64,pub roughness:f64,pub min:Range,pub max:Range,pub restrict:bool,pub alpha:bool,
}
impl Default for Noise{
    fn default()->Self{Self{model:Model::Rgb,seed:12851,roughness:0.48,min:[0.;3],max:[1.;3],restrict:true,alpha:false}}
}

#[derive(Debug,Clone,PartialEq,Serialize,Deserialize)]
pub struct Stop{
    pub at:f64,#[serde(default="half")]pub mid:f64,
    #[serde(default,skip_serializing_if="Vec::is_empty")]pub curve:Vec<Point>,
}
#[derive(Debug,Clone,PartialEq,Serialize,Deserialize)]
pub struct Ink{
    #[serde(flatten)]pub stop:Stop,
    pub color:String,
    #[serde(skip_serializing_if="Option::is_none")]pub link:Option<Link>,
    #[serde(skip_serializing_if="Option::is_none")]pub rgb16:Option<[u16;3]>,
}
#[derive(Debug,Clone,PartialEq,Serialize,Deserialize)]
pub struct Opacity{
    #[serde(flatten)]pub stop:Stop,pub opacity:f64,
}
#[derive(Debug,Clone,PartialEq,Serialize,Deserialize)]
pub struct Ramp{
    #[serde(default)] pub name:String,
    #[serde(default,rename="type")]pub style:Type,
    #[serde(default)]pub method:Method,
    #[serde(default)]pub smoothness:f64,
    pub colors:Vec<Ink>,pub opacity:Vec<Opacity>,
    #[serde(default="yes")]pub transparency:bool,
    #[serde(default)]pub noise:Noise,
}

pub fn hex(rgb:[u16;3])->String{
    let [r,g,b]=rgb.map(|w|(w as u32+128)/257);
    format!("#{r:02x}{g:02x}{b:02x}")
}
pub fn words(color:&str,high:Option<[u16;3]>)->Result<[u16;3]>{
    if color.len()!=7||!color.starts_with('#')||!color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit){return Err("渐变色应为六位十六进制颜色".into());}
    if let Some(rgb)=high&&hex(rgb).eq_ignore_ascii_case(color){return Ok(rgb)}
    let v=u32::from_str_radix(&color[1..],16).map_err(|_|"渐变色格式错误")?;
    Ok([v>>16,v>>8,v].map(|x|(x&255)as u16*257))
}
fn unit(v:f64)->f64{v.clamp(0.,1.)}
impl Ink{
    pub fn new(at:f64,rgb:[u16;3])->Self{Self{stop:Stop::new(at),color:hex(rgb),link:None,rgb16:Some(rgb)}}
    pub fn value(&self)->[u16;3]{words(&self.color,self.rgb16).unwrap_or_default()}
    pub fn set(&mut self,rgb:[u16;3]){self.color=hex(rgb);self.link=None;self.rgb16=Some(rgb);}
}
impl Opacity{
    pub fn new(at:f64,opacity:f64)->Self{Self{stop:Stop::new(at),opacity}}
}
impl Stop{
    pub fn new(at:f64)->Self{Self{at,mid:0.5,curve:Vec::new()}}
    fn validate(&mut self)->Result<()>{
        if !self.at.is_finite()||!self.mid.is_finite()||self.curve.len()>24||self.curve.iter().any(|p|!p.check()){return Err("渐变控制点无效".into());}
        self.at=unit(self.at);self.mid=self.mid.clamp(0.01,0.99);
        self.curve.retain(|p|p.x>0.&&p.x<1.);
        self.curve.sort_by(|a,b|a.x.total_cmp(&b.x));
        for p in &mut self.curve{p.y=unit(p.y)}
        Ok(())
    }
    fn weight(&self,x:f64,to:f64,k:f64)->f64{
        if x<=self.at||to<=self.at{return 0.;}
        let u=unit((x-self.at)/(to-self.at));
        let m=self.mid;
        let v=if u<m{u*(0.5/m)}else{1.-(1.-u)*(0.5/(1.-m))};
        let value=v+k*v*(1.-v)*(2.*v-1.);
        if self.curve.is_empty(){return value;}
        let mut start=Point::default();
        for &end in &self.curve{
            if value<end.x{return start.y+(end.y-start.y)*(value-start.x)/(end.x-start.x);}
            start=end;
        }
        start.y+(1.-start.y)*(value-start.x)/(1.-start.x)
    }
}
impl Default for Ramp{
    fn default()->Self{Self::pair([0;3],[FULL;3])}
}
impl Ramp{
    pub fn pair(a:[u16;3],b:[u16;3])->Self{
        Self{name:"黑白".into(),style:Type::Solid,method:Method::Classic,smoothness:0.,colors:vec![Ink::new(0.,a),Ink::new(1.,b)],
            opacity:vec![Opacity::new(0.,1.),Opacity::new(1.,1.)],transparency:true,noise:Noise::default()}
    }
    pub fn linked(fade:bool)->Self{
        let mut ramp=Self::default();
        ramp.colors[0].link=Some(Link::Fg);
        ramp.colors[1].link=Some(if fade{Link::Fg}else{Link::Bg});
        ramp.name=if fade{"前景到透明"}else{"前景到背景"}.into();
        if fade{ramp.opacity[1].opacity=0.;}
        ramp
    }
    pub fn resolve(&mut self,fg:[u16;3],bg:[u16;3]){
        for c in &mut self.colors{
            if let Some(link)=c.link{c.set(if link==Link::Fg{fg}else{bg})}
        }
    }
    pub fn validate(&mut self)->Result<()>{
        let n=&mut self.noise;
        if !(1..=256).contains(&self.colors.len())||!(1..=256).contains(&self.opacity.len())
            ||!self.smoothness.is_finite()||!n.roughness.is_finite(){
            return Err("渐变颜色及不透明度色标应各有 1 至 256 个".into());
        }
        self.name=self.name.trim().chars().filter(|v|!v.is_control()).take(96).collect();
        if self.name.is_empty(){self.name="自定义渐变".into();}
        self.smoothness=unit(self.smoothness);n.roughness=unit(n.roughness);
        n.seed=i64::from(n.seed as u32);
        for (lo,hi) in n.min.iter_mut().zip(&mut n.max){
            if !lo.is_finite()||!hi.is_finite(){return Err("杂色控制区间无效".into())}
            *lo=unit(*lo);*hi=unit(*hi);if *lo>*hi{std::mem::swap(lo,hi);}
        }
        for c in &mut self.colors{
            c.stop.validate()?;
            let rgb=words(&c.color,c.rgb16)?;
            c.rgb16=if c.link.is_none(){Some(rgb)}else{None};
        }
        for c in &mut self.opacity{
            c.stop.validate()?;
            if !c.opacity.is_finite(){return Err("渐变不透明度无效".into());}
            c.opacity=unit(c.opacity);
        }
        self.colors.sort_by(|a,b|a.stop.at.total_cmp(&b.stop.at));
        self.opacity.sort_by(|a,b|a.stop.at.total_cmp(&b.stop.at));
        Ok(())
    }
    pub fn sampler(&self)->Result<Sampler>{
        let mut r=self.clone();r.validate()?;
        let channels=r.colors.iter().map(|c|space::forward(c.value(),r.method)).collect();
        let texture=if r.style==Type::Noise{Some(space::Texture::new(&r.noise))}else{None};
        Ok(Sampler{r,channels,texture})
    }
}
pub struct Sampler{
    r:Ramp,channels:Vec<Range>,texture:Option<space::Texture>
}
fn fraction<T>(s:&[T],x:f64,k:f64,key:impl Fn(&T)->&Stop)->(usize,usize,f64){
    let next=s.partition_point(|v|key(v).at<=x);
    let i=next.saturating_sub(1);
    if next==0||next==s.len(){return(i,i,0.);}
    (i,next,key(&s[i]).weight(x,key(&s[next]).at,k))
}
impl Sampler{
    pub fn ramp(&self)->&Ramp{&self.r}
    pub fn color(&self,t:f64)->Color{self.sample(t).map(|v|(v*65535.+1e-8).round() as u16)}
    pub fn sample(&self,t:f64)->[f64;4]{
        let t=unit(t);let r=&self.r;
        let mut a=if r.transparency{
            let (i,j,w)=fraction(&r.opacity,t,0.,|v|&v.stop);
            r.opacity[i].opacity*(1.-w)+r.opacity[j].opacity*w
        }else{1.};
        let rgb=if let Some(tex)=&self.texture{
            if r.transparency&&r.noise.alpha{a*=tex.value(t,3);}
            tex.rgb(t,&r.noise)
        }else{
            let k=if r.method==Method::Smooth{1.}else{r.smoothness};
            let (i,j,w)=fraction(&r.colors,t,k,|v|&v.stop);
            if w==0.||i==j{r.colors[i].value().map(|v|v as f64/65535.)}
            else{
                let mixed=std::array::from_fn(|c|self.channels[i][c]*(1.-w)+self.channels[j][c]*w);
                space::back(mixed,r.method)
            }
        };
        [unit(rgb[0]),unit(rgb[1]),unit(rgb[2]),unit(a)]
    }
}
