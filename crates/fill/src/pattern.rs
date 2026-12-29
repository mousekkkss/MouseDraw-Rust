use super::*;
#[derive(Debug,Default,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Direction{#[default]Both,Horizontal,Vertical}
#[derive(Debug,Default,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Repeat{#[default]Repeat,Reverse,Flip,Single}
#[derive(Debug,Default,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Tint{#[default]Original,Gray,Ink,Stencil,Impression}

/// Either an external preset's compressed bytes or an MDS attachment
/// number. A newly selected asset lives in memory until the layer commits.
#[derive(Debug,Clone,PartialEq,Serialize,Deserialize)]
pub struct Swatch{
    pub version:u8,pub id:String,pub name:String,
    pub width:u32,pub height:u32,
    #[serde(skip_serializing_if="Option::is_none")]pub depth:Option<u8>,
    #[serde(skip_serializing_if="Option::is_none")]pub attachment:Option<usize>,
    #[serde(skip_serializing_if="Option::is_none")]pub data:Option<String>,
}
impl Swatch{
    pub fn new(name:String,size:Coord)->Self{Self{version:1,id:String::new(),name,width:size[0],height:size[1],depth:Some(16),attachment:None,data:None}}
    pub fn size(&self)->Coord{[self.width,self.height]}
    pub(super) fn area(&self)->Result<usize>{
        let area=self.width as u64*self.height as u64;
        if self.version!=1||self.width.max(self.height)>16384||area==0||area>16*1024*1024
            ||self.depth.is_some_and(|v|v!=16)||self.data.as_ref().is_some_and(|s|s.len()>archive::Size::of(self).limit().div_ceil(3)*4)
            ||self.attachment.is_some_and(|id|id>=2048)||self.data.is_some()&&self.attachment.is_some(){
            return Err("图案尺寸或附件参数无效".into())
        }
        Ok(area as usize)
    }
}
fn default_tint()->String{"#252433".into()}
#[derive(Debug,Clone,PartialEq,Serialize,Deserialize)]
pub struct Pattern{
    pub tile:Swatch,
    #[serde(default)]pub mode:Repeat,
    #[serde(default)]pub direction:Direction,
    #[serde(default)]pub colors:Tint,
    #[serde(default="default_tint")]pub tint:String,
    #[serde(default="yes")]pub smooth:bool,
    #[serde(default="yes")]pub linked:bool,
}
impl Pattern{
    pub fn new(tile:Swatch)->Self{
        Self{tile,mode:Repeat::Repeat,direction:Direction::Both,colors:Tint::Original,tint:default_tint(),smooth:true,linked:true}
    }
    pub(super) fn validate(&mut self)->Result<()>{
        self.tile.area()?;
        self.tile.name=self.tile.name.trim().chars().filter(|c|!c.is_control()).take(96).collect();
        if self.tile.name.is_empty(){self.tile.name="图案".into();}
        if self.tile.id.len()>96||!self.tile.id.bytes().all(|c|c.is_ascii_alphanumeric()||b"_.-".contains(&c)){self.tile.id.clear();}
        words(&self.tint,None)?;Ok(())
    }
}
#[derive(Default)]
struct Weighted{ink:[f64;3],hidden:[f64;3],a:f64,total:f64}
impl Weighted{
    fn add(&mut self,c:Color,f:f64){
        let a=c[3] as f64*f;
        self.a+=a;self.total+=f;
        for (i,v) in c[..3].iter().enumerate(){
            self.ink[i]+=*v as f64*a;
            self.hidden[i]+=*v as f64*f;
        }
    }
    fn color(&self)->Color{
        if self.total<=0.{return CLEAR}
        let [r,g,b]=if self.a>0.{self.ink.map(|k|(k/self.a).round()as u16)}else{self.hidden.map(|k|(k/self.total).round()as u16)};
        [r,g,b,(self.a/self.total).round()as u16]
    }
}
struct Image{width:i64,height:i64,data:Vec<Color>}
impl Image{
    fn from(tile:&Swatch,src:&Tiles,w:&mut Work<'_>)->Result<Self>{
        let area=tile.area()?;w.reserve(area*8)?;
        let mut data=Vec::with_capacity(area);
        for y in 0..tile.height{
            if y%64==0{w.checkpoint()?;}
            for x in (0..tile.width).step_by(SIDE){data.extend_from_slice(src.row(x,y,tile.width));}
        }
        Ok(Self{width:tile.width as i64,height:tile.height as i64,data})
    }
    fn index(&self,x:i64,y:i64)->usize{(x.rem_euclid(self.width)+y.rem_euclid(self.height)*self.width)as usize}
    fn reduce(self,size:[i64;2],w:&mut Work<'_>)->Result<Self>{
        let [width,height]=size;
        if self.width==width&&self.height==height{return Ok(self);}
        w.reserve((width*height)as usize*8)?;
        let mut data=Vec::with_capacity((width*height)as usize);
        // Integer boundaries in units of one destination denominator
        // preserve the exact coverage of odd and asymmetric footprints.
        for y in 0..height{
            if y%16==0{w.checkpoint()?;}
            let (t,b)=(y*self.height,(y+1)*self.height);
            for x in 0..width{
                let (l,r)=(x*self.width,(x+1)*self.width);
                let mut acc=Weighted::default();
                for row in t/height..=(b-1)/height{
                    if row%128==0&&x==0{w.checkpoint()?;}
                    let dy=b.min((row+1)*height)-t.max(row*height);
                    for col in l/width..=(r-1)/width{
                        let dx=r.min((col+1)*width)-l.max(col*width);
                        acc.add(self.data[(row*self.width+col)as usize],(dx*dy)as f64);
                    }
                }
                data.push(acc.color());
            }
        }
        Ok(Self{width,height,data})
    }
    fn recolor(mut self,fill:&Pattern,w:&mut Work<'_>)->Result<Self>{
        if fill.colors==Tint::Original{return Ok(self);}
        if fill.colors==Tint::Impression{
            let scale=(512./self.width.max(self.height)as f64).min(1.);
            let target=[self.width,self.height].map(|v|(v as f64*scale).round().max(1.)as i64);
            self=self.reduce(target,w)?;
            self.stipple(w)?;return Ok(self)
        }
        let rgb=words(&fill.tint,None)?;
        for (i,p) in self.data.iter_mut().enumerate(){
            if i%65536==0{w.checkpoint()?;}
            let gray=(54*p[0] as u32+183*p[1] as u32+19*p[2] as u32+128)/256;
            if fill.colors==Tint::Gray{p[..3].fill(gray as u16);}
            else{
                if fill.colors==Tint::Ink{p[3]=mul(p[3],!(gray as u16));}
                p[..3].copy_from_slice(&rgb);
            }
        }
        Ok(self)
    }
    fn stipple(&mut self,w:&mut Work<'_>)->Result<()>{
        w.reserve(self.data.len()*8)?;
        let reference=self.data.clone();
        let mut seed=27131u32;
        let mut unit=||{seed=seed.wrapping_mul(1664525).wrapping_add(1013904223);seed as f64/4294967296.};
        let rate=(self.width.min(self.height)as f64/70.).max(2.);
        let count=(2.*self.data.len()as f64/(rate*rate)).ceil()as usize;
        for stamp in 0..count{
            if stamp%2048==0{w.checkpoint()?;}
            let x=(self.width as f64*unit()) as i64;
            let y=(self.height as f64*unit()) as i64;
            let color=reference[self.index(x,y)];
            if color[3]==0{continue;}
            let lum=|a,b|{
                let [r,g,b,a]=reference[self.index(x+a,y+b)].map(f64::from);
                (2.*r+7.*g+b)*a/655350.
            };
            let dx=lum(1,0)-lum(-1,0);let dy=lum(0,1)-lum(0,-1);
            let angle=if dx.abs()+dy.abs()<771.{-0.6}else{(-dx).atan2(dy)};
            let (s,c)=(angle+(unit()-0.5)*0.6).sin_cos();
            let size=rate*(0.6+unit());let radius=size.ceil()as i64;
            let offset=(unit()-0.5)*4883.;
            let ink=color.map(|v|(v as f64+offset).round().clamp(0.,65535.));
            for j in -radius..=radius{
                for i in -radius..=radius{
                    let d=(i as f64*c+j as f64*s).hypot((j as f64*c-i as f64*s)/0.35);
                    let amount=0.8*(size+0.5-d).clamp(0.,1.);
                    if amount==0.{continue;}
                    let idx=self.index(x+i,y+j);
                    for (v,&k) in self.data[idx][..3].iter_mut().zip(&ink){
                        *v=((*v as f64)*(1.-amount)+k*amount).round()as u16;
                    }
                }
            }
        }
        Ok(())
    }
}
pub(super)struct TileField{image:Image,map:Basis,mode:Repeat,dir:Direction,smooth:bool}
impl TileField{
    pub(super)fn new(spec:&Spec,fill:&Pattern,src:&Tiles,footprint:f64,w:&mut Work<'_>)->Result<Self>{
        let map=spec.basis()?;
        let image=Image::from(&fill.tile,src,w)?.recolor(fill,w)?;
        let target=|n:i64,source:u32,s:[f64;2]|{
            if !fill.smooth{return n;}
            let amount=source as f64*s[0].hypot(s[1])*footprint;
            let factor=2f64.powi(amount.max(1.).log2().floor()as i32);
            (source as f64/factor).round().clamp(1.,n as f64)as i64
        };
        let size=[target(image.width,fill.tile.width,map.du),target(image.height,fill.tile.height,map.dv)];
        let image=image.reduce(size,w)?;
        Ok(Self{image,map,mode:fill.mode,dir:fill.direction,smooth:fill.smooth})
    }
    #[inline]
    fn cell(&self,x:i64,y:i64)->Color{
        let img=&self.image;
        let col=x.div_euclid(img.width);let row=y.div_euclid(img.height);
        if (col!=0&&(self.mode==Repeat::Single||self.dir==Direction::Vertical))
            ||(row!=0&&(self.mode==Repeat::Single||self.dir==Direction::Horizontal)){return CLEAR;}
        let mut a=x.rem_euclid(img.width);let mut b=y.rem_euclid(img.height);
        let rotated=self.mode==Repeat::Reverse&&(col^row)&1!=0;
        if rotated||self.mode==Repeat::Flip&&col&1!=0{a=img.width-1-a;}
        if rotated||self.mode==Repeat::Flip&&row&1!=0{b=img.height-1-b;}
        img.data[(a+img.width*b)as usize]
    }
    pub(super) fn sample(&self,p:Point)->Color{
        let [u,v]=self.map.uv(p);
        let offset=if self.smooth{0.5}else{0.};
        // An exact input pixel centre can miss the integer by one ULP
        // after normalising an odd tile size. Exclude that spurious tap,
        // including its hidden RGB on a disabled repeat axis.
        let aligned=|x:f64|{
            let nearest=x.round();
            if (x-nearest).abs()<=(8.*f64::EPSILON*x.abs().max(1.)).min(1e-8){nearest}else{x}
        };
        let x=aligned(u*self.image.width as f64-offset);let y=aligned(v*self.image.height as f64-offset);
        if x.abs()>9e15||y.abs()>9e15{return CLEAR;}
        let i=x.floor()as i64;let j=y.floor()as i64;
        let a=self.cell(i,j);
        if !self.smooth{return a;}
        let f=x-i as f64;let g=y-j as f64;
        if f==0.&&g==0.{return a;}
        let mut acc=Weighted::default();
        acc.add(a,(1.-f)*(1.-g));
        if f>0.{acc.add(self.cell(i+1,j),f*(1.-g));}
        if g>0.{acc.add(self.cell(i,j+1),g*(1.-f));}
        if f*g>0.{acc.add(self.cell(i+1,j+1),f*g);}
        acc.color()
    }
}
