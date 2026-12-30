//! Foreground transfer and spill removal. The guide and the generated
//! image may have different resolutions but must describe the same region.
//! No foreground segmenter runs implicitly.
use super::*;
mod field;
mod grid;
mod trace;
mod subject;
pub use subject::subject;
#[cfg(test)]mod tests;
use grid::Inputs;
use field::Field;

type Rgb=[f32;3];
#[derive(Debug,Clone,Copy,Default,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="camelCase")]
pub enum Source{#[default]Auto,Alpha,Mask,Cutout,Subject}
#[derive(Debug,Clone,Copy,Default,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="camelCase")]
pub enum Outline{#[default]Auto,Source,Result}
#[derive(Debug,Clone,Copy,PartialEq,Serialize,Deserialize)]
#[serde(default,rename_all="camelCase")]
pub struct Options{
    pub enabled:bool,
    pub source:Source,
    pub outline:Outline,
    pub reach:f32,
    pub choke:f32,
    pub decontaminate:bool,
    pub colour_only:bool,
    pub strands:bool,
    pub holes:bool,
}
impl Default for Options{
    fn default()->Self{
        Self{enabled:true,source:Source::Auto,outline:Outline::Auto,reach:1.,choke:0.,
            decontaminate:true,colour_only:false,strands:true,holes:true}
    }
}
impl Options{
    pub fn normalized(mut self)->Self{
        self.reach=if self.reach.is_finite(){self.reach.clamp(0.35,2.5)}else{1.};
        self.choke=if self.choke.is_finite(){self.choke.clamp(0.,0.6)}else{0.};
        self
    }
    pub fn from_value(v:&serde_json::Value)->Self{
        let mut s=Self::default();
        if let Some(raw)=v["source"].as_str().filter(|s|s.len()<16){
            s.source=serde_json::from_value(raw.into()).unwrap_or_default();
        }
        if let Some(raw)=v["outline"].as_str().filter(|s|s.len()<16){
            s.outline=serde_json::from_value(raw.into()).unwrap_or_default();
        }
        s.enabled=v["enabled"].as_bool().unwrap_or(s.enabled);
        s.decontaminate=v["decontaminate"].as_bool().unwrap_or(s.decontaminate);
        s.colour_only=v["colourOnly"].as_bool().unwrap_or(s.colour_only);
        s.strands=v["strands"].as_bool().unwrap_or(s.strands);
        s.holes=v["holes"].as_bool().unwrap_or(s.holes);
        s.reach=v["reach"].as_f64().unwrap_or(1.)as f32;
        s.choke=v["choke"].as_f64().unwrap_or(0.)as f32;
        s.normalized()
    }
}

/// Explicit masks take priority over the optional local subject analysis.
/// An existing cutout includes its own edge colour as well as coverage.
#[derive(Default,Debug,Clone,Copy)]
pub struct References<'a>{
    pub mask:Option<&'a Plane>,
    pub cutout:Option<&'a Plane>,
    pub subject:Option<&'a Plane>,
}

/// For manually chosen mask images only. A meaningful alpha channel is
/// preserved even if it contains a single partially transparent pixel.
/// A completely opaque image is interpreted as a luminance mask.
pub fn coverage(image:&Plane,budget:usize,ctx:&Context)->Result<Plane>{
    ctx.checkpoint()?;
    let [width,height]=input(image)?;
    for y in 0..height{
        pulse(ctx,y as usize)?;
        let mut x=0;
        while x<width{
            let row=image.pixels.row(x,y,width);
            if row.iter().any(|p|p[3]!=65535){return Ok(image.clone());}
            x+=row.len()as u32;
        }
    }
    left(budget,plane_bytes([width,height]))?;
    let mut result=image.clone();
    for y in 0..height{
        pulse(ctx,y as usize)?;
        let mut x=0;
        while x<width{
            let row=result.pixels.row_mut(x,y,width);
            for p in row.iter_mut(){
                let [r,g,b,_]=p.map(u32::from);
                p[3]=((r*13933+g*46871+b*4732+32768)>>16)as u16;
            }
            x+=row.len()as u32;
        }
    }
    ctx.checkpoint()?;
    Ok(result)
}

pub fn render(
    original:&Plane,result:&Plane,refs:References<'_>,settings:&Options,depth:Depth,budget:usize,ctx:&Context,
)->Result<Plane>{
    render_progress(original,result,refs,settings,depth,budget,ctx,|_|{})
}
#[allow(clippy::too_many_arguments)]
pub fn render_progress(
    original:&Plane,result:&Plane,refs:References<'_>,settings:&Options,depth:Depth,budget:usize,ctx:&Context,
    mut report:impl FnMut(f32),
)->Result<Plane>{
    ctx.checkpoint()?;
    report(0.);
    let config=settings.normalized();
    input(original)?;input(result)?;
    if !config.enabled||config.colour_only&&!config.decontaminate{
        report(1.);ctx.checkpoint()?;return Ok(result.clone());
    }
    let generated=if config.source==Source::Subject&&refs.subject.is_none(){
        Some(subject(original,budget,ctx)?)
    }else{None};
    let portion=if generated.is_some(){0.27}else{0.};
    let budget=left(budget,generated.as_ref().map_or(0,|m|plane_bytes(m.size())))?;
    let refs=References{subject:refs.subject.or(generated.as_ref()),..refs};
    let mut job=Inputs::new(original,result,refs,config,budget,ctx)?;
    if job.no_change(){report(1.);ctx.checkpoint()?;return Ok(result.clone());}
    job.run(depth,None,&mut |p|report(portion+(1.-portion)*p))
}
pub fn apply_mask(
    original:&Plane,mask:&Plane,options:&Options,depth:Depth,budget:usize,ctx:&Context,
)->Result<Plane>{
    apply_mask_progress(original,mask,options,depth,budget,ctx,|_|{})
}
pub fn apply_mask_progress(
    original:&Plane,mask:&Plane,options:&Options,depth:Depth,budget:usize,ctx:&Context,report:impl FnMut(f32),
)->Result<Plane>{
    let options=Options{source:Source::Mask,..*options};
    let refs=References{mask:Some(mask),..Default::default()};
    render_progress(original,original,refs,&options,depth,budget,ctx,report)
}

#[inline]
fn rgb(p:Rgba)->Rgb{[p[0],p[1],p[2]]}
#[inline]
fn delta(a:Rgb,b:Rgb)->Rgb{[a[0]-b[0],a[1]-b[1],a[2]-b[2]]}
#[inline]
fn dot(a:Rgb,b:Rgb)->f32{a[0]*b[0]+a[1]*b[1]+a[2]*b[2]}
#[inline]
fn error(a:Rgb,b:Rgb)->f32{let d=delta(a,b);dot(d,d).sqrt()}
#[inline]
fn mix(a:Rgb,b:Rgb,t:f32)->Rgb{std::array::from_fn(|i|a[i]+t*(b[i]-a[i]))}

impl Inputs<'_>{
    fn run(&mut self,depth:Depth,tile:Option<[u32;2]>,report:&mut impl FnMut(f32))->Result<Plane>{
        let size=self.size;
        let reserve=plane_bytes(size);
        let scratch=left(self.budget,reserve)?;
        let field=if self.config.decontaminate||self.config.outline!=Outline::Source{
            Field::estimate(self,scratch)?
        }else{Field::default()};
        report(0.12);
        let scratch=left(scratch,field.bytes())?;
        let border=2*self.reach+4;
        let fits=|n:[u32;2]|{
            let x=(n[0]+2*border).min(size[0])as usize;
            let y=(n[1]+2*border).min(size[1])as usize;
            x.saturating_mul(y).saturating_mul(96).saturating_add(32<<10)<=scratch
        };
        let tile=if let Some(t)=tile.filter(|&t|fits(t)){t}else{
            [[384,192],[256,128],[128,96],[64,64],[32,16]].into_iter().find(|&t|fits(t)).ok_or(MEMORY)?
        };
        let mut out=Tiles::default();
        let mut count=0;
        for part in Rect::each(size,tile){
            self.ctx.checkpoint()?;
            let region=part.extend(border,size);
            trace::patch(self,&field,region,part,depth,&mut out)?;
            count+=part.w*part.h;
            report(0.12+0.88*count as f32/(size[0]*size[1])as f32);
        }
        self.ctx.checkpoint()?;
        Ok(Plane{area:self.area,pixels:out})
    }
}
