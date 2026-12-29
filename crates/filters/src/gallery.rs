//! Serializable blur-gallery controls. Pin positions are normalized against
//! each axis; ellipse and tilt widths use the shorter image dimension.
use serde::{Deserialize,Serialize};
pub const MAX_PINS:usize=32;
pub const MAX_PATHS:usize=16;
pub const MAX_NODES:usize=64;
const BAD:&str="模糊控制点、光圈或深度参数无效，已保留原图";
#[derive(Clone,Copy,PartialEq,Eq,Serialize,Deserialize,Debug,Default)]
#[serde(rename_all="lowercase")]
pub enum Mode{#[default] Field,Iris,Tilt,Path,Spin,Lens}
impl Mode{
    pub const GROUP:[Mode;5]=[Self::Field,Self::Iris,Self::Tilt,Self::Path,Self::Spin];
    pub fn command(code:u16)->Option<Self>{
        match code{348..=352=>Some(Self::GROUP[(code-348) as usize]),353=>Some(Self::Lens),_=>None}
    }
    pub fn name(self)->&'static str{
        match self{Self::Field=>"场景模糊",Self::Iris=>"光圈模糊",Self::Tilt=>"移轴模糊",Self::Path=>"路径模糊",Self::Spin=>"旋转模糊",Self::Lens=>"镜头模糊"}
    }
}
#[derive(Clone,Copy,PartialEq,Eq,Serialize,Deserialize,Debug,Default)]
#[serde(rename_all="lowercase")]
pub enum LensSource{#[default] None,Alpha,Selection,Mask,Channel,Luma}
#[derive(Clone,Copy,PartialEq,Eq,Serialize,Deserialize,Debug,Default)]
#[serde(rename_all="lowercase")]
pub enum NoiseType{Uniform,Gaussian,#[default] Grain}
#[derive(Clone,Copy,PartialEq,Eq,Serialize,Deserialize,Debug,Default)]
#[serde(rename_all="lowercase")]
pub enum Fidelity{#[default] Normal,High}
#[derive(Clone,Copy,PartialEq,Serialize,Deserialize,Debug)]
#[serde(default,rename_all="camelCase")]
pub struct Pin{
    pub x:f64,pub y:f64,pub enabled:bool,pub radius:f64,
    pub rx:f64,pub ry:f64,pub angle:f64,pub inner:f64,pub corners:f64,
    pub focus:f64,pub inner_corners:Option<[f64;4]>,
    pub upper:f64,pub lower:f64,pub upper_fade:f64,pub lower_fade:f64,
    pub spin:f64,pub pivot_x:f64,pub pivot_y:f64,
}
impl Default for Pin{
    fn default()->Self{
        Self{x:0.5,y:0.5,enabled:true,radius:15.,rx:0.34,ry:0.245,angle:0.,inner:0.61,corners:0.,focus:100.,
            inner_corners:None,upper:0.095,lower:0.095,upper_fade:0.18,lower_fade:0.18,spin:15.,pivot_x:0.5,pivot_y:0.5}
    }
}
fn between(x:f64,lo:f64,hi:f64)->bool{(lo..=hi).contains(&x)}
fn point(x:f64)->bool{between(x,-128.,128.)}
fn pct(x:f64)->bool{between(x,0.,100.)}
impl Pin{
    pub fn at(mode:Mode,[x,y]:[f64;2])->Self{
        let base=Self{x,y,pivot_x:x,pivot_y:y,..Self::default()};
        if mode==Mode::Spin{Self{rx:0.31,ry:0.31,inner:0.78,..base}}else{base}
    }
    fn valid(&self)->bool{
        [self.x,self.y,self.pivot_x,self.pivot_y].into_iter().all(point)&&
        [self.rx,self.ry,self.upper_fade,self.lower_fade].into_iter().all(|q|between(q,0.00002,128.))&&
        between(self.angle,-360.,360.)&&between(self.spin,0.,360.)&&between(self.radius,0.,1000.)&&
        pct(self.focus)&&pct(self.corners)&&between(self.upper,0.,128.)&&between(self.lower,0.,128.)&&
        between(self.inner,0.001,0.999)&&self.inner_corners.is_none_or(|v|v.into_iter().all(|k|between(k,0.001,0.999)))
    }
}
#[derive(Clone,Copy,PartialEq,Serialize,Deserialize,Debug)]
#[serde(default)]
pub struct MotionNode{pub x:f64,pub y:f64,pub corner:bool,pub length:f64,pub bend:f64}
impl Default for MotionNode{
    fn default()->Self{Self{x:0.5,y:0.5,corner:false,length:38.,bend:0.}}
}
impl MotionNode{
    pub fn at([x,y]:[f64;2])->Self{Self{x,y,..Self::default()}}
}
#[derive(Clone,PartialEq,Serialize,Deserialize,Debug)]
pub struct MotionPath{pub enabled:bool,pub points:Vec<MotionNode>}
impl MotionPath{
    pub fn between(a:[f64;2],b:[f64;2])->Self{Self{enabled:true,points:vec![MotionNode::at(a),MotionNode::at(b)]}}
    /// Hermite interpolation with independent corner flags. Width and height
    /// are also accepted in screen units to draw the same path in the editor.
    pub fn spline(&self,w:f64,h:f64)->Vec<MotionNode>{
        let points:Vec<_>=self.points.iter().map(|p|MotionNode{x:p.x*w,y:p.y*h,..*p}).collect();
        let Some(&first)=points.first()else{return Vec::new()};
        let mut out=vec![first];
        for (index,pair) in points.windows(2).enumerate(){
            let [a,b]=[pair[0],pair[1]];
            let previous=if a.corner{None}else{index.checked_sub(1).and_then(|i|points.get(i))};
            let next=if b.corner{None}else{points.get(index+2)};
            let parts=if points.len()==2{1}else{(((b.x-a.x).hypot(b.y-a.y)/25.).ceil() as usize).clamp(4,18)};
            for j in 1..=parts{
                let t=j as f64/parts as f64;
                let value=|read:fn(&MotionNode)->f64|{
                    let start=read(&a);let end=read(&b);let delta=end-start;
                    let ta=previous.map_or(delta,|p|0.5*(end-read(p)));
                    let tb=next.map_or(delta,|p|0.5*(read(p)-start));
                    start+t*(ta+t*(3.*delta-2.*ta-tb+t*(ta+tb-2.*delta)))
                };
                out.push(MotionNode{x:value(|p|p.x),y:value(|p|p.y),corner:j==parts&&b.corner,
                    length:a.length+(b.length-a.length)*t,bend:a.bend+(b.bend-a.bend)*t})
            }
        }
        out
    }
    fn valid(&self)->bool{
        (2..=MAX_NODES).contains(&self.points.len())&&self.points.iter().all(|p|
            point(p.x)&&point(p.y)&&between(p.length,0.,2000.)&&between(p.bend,-2000.,2000.))
    }
}
#[derive(Clone,Copy,PartialEq,Serialize,Deserialize,Debug)]
#[serde(default)]
pub struct NoiseSettings{pub amount:f64,pub size:f64,pub roughness:f64,pub color:f64,pub highlights:f64}
impl Default for NoiseSettings{
    fn default()->Self{Self{amount:8.,size:25.,roughness:50.,color:0.,highlights:20.}}
}
#[derive(Clone,PartialEq,Serialize,Deserialize,Debug)]
#[serde(default)]
pub struct Lens{
    pub depth:LensSource,pub name:String,pub channel:String,pub invert:bool,pub focus:f64,pub radius:f64,
    pub blades:u8,pub curvature:f64,pub rotation:f64,pub brightness:f64,pub threshold:f64,
}
impl Default for Lens{
    fn default()->Self{Self{depth:LensSource::None,name:String::new(),channel:String::new(),invert:false,
        focus:128.,radius:15.,blades:6,curvature:20.,rotation:0.,brightness:0.,threshold:224.}}
}
#[derive(Clone,PartialEq,Serialize,Deserialize,Debug)]
#[serde(default)]
pub struct Gallery{
    pub version:u8,pub width:u32,pub height:u32,pub mode:Mode,pub enabled:Vec<Mode>,pub quality:Fidelity,
    pub field:Vec<Pin>,pub iris:Vec<Pin>,pub tilt:Vec<Pin>,pub spin:Vec<Pin>,pub path:Vec<MotionPath>,
    pub distortion:f64,pub symmetric:bool,pub speed:f64,pub taper:f64,pub centered:bool,pub rear:bool,
    pub strobe:f64,pub flashes:u8,pub duration:f64,
    pub bokeh:bool,pub light:f64,pub color:f64,pub low:f64,pub high:f64,
    pub noise:bool,#[serde(rename="type")] pub noise_type:NoiseType,
    pub uniform:NoiseSettings,pub gaussian:NoiseSettings,pub grain:NoiseSettings,pub seed:u32,pub lens:Lens,
}
impl Default for Gallery{
    fn default()->Self{
        Self{version:1,width:1,height:1,mode:Mode::Field,enabled:vec![],quality:Fidelity::Normal,field:vec![],iris:vec![],tilt:vec![],spin:vec![],path:vec![],
            distortion:0.,symmetric:false,speed:100.,taper:0.,centered:true,rear:false,strobe:0.,flashes:4,duration:0.,
            bokeh:false,light:35.,color:35.,low:183.,high:255.,noise:false,noise_type:NoiseType::Grain,
            uniform:NoiseSettings::default(),gaussian:NoiseSettings::default(),grain:NoiseSettings::default(),seed:193,lens:Lens::default()}
    }
}
impl Gallery{
    pub fn new(mode:Mode,[width,height]:[u32;2])->Self{
        let mut g=Self{width,height,mode,..Self::default()};
        if mode==Mode::Lens{g.noise_type=NoiseType::Uniform}else{g.enabled.push(mode)}
        for m in [Mode::Field,Mode::Iris,Mode::Tilt,Mode::Spin]{
            g.pins_mut(m).unwrap().push(Pin::at(m,[0.5,0.5]))
        }
        g.path.push(MotionPath::between([0.33,0.5],[0.67,0.5]));
        g
    }
    pub fn pins(&self,m:Mode)->&[Pin]{
        match m{Mode::Field=>&self.field,Mode::Iris=>&self.iris,Mode::Tilt=>&self.tilt,Mode::Spin=>&self.spin,_=>&[]}
    }
    pub fn pins_mut(&mut self,m:Mode)->Option<&mut Vec<Pin>>{
        match m{Mode::Field=>Some(&mut self.field),Mode::Iris=>Some(&mut self.iris),Mode::Tilt=>Some(&mut self.tilt),Mode::Spin=>Some(&mut self.spin),_=>None}
    }
    pub fn noise_mut(&mut self)->&mut NoiseSettings{
        match self.noise_type{NoiseType::Uniform=>&mut self.uniform,NoiseType::Gaussian=>&mut self.gaussian,NoiseType::Grain=>&mut self.grain}
    }
    pub fn name(&self)->&'static str{
        match self.enabled.as_slice(){[m]=>m.name(),[]=>self.mode.name(),_=>"模糊画廊"}
    }
    pub fn needs_depth(&self)->bool{self.mode==Mode::Lens&&self.lens.depth!=LensSource::None}
    pub(crate) fn scale(&self,size:[u32;2])->f64{
        ((size[0] as f64/self.width as f64)*(size[1] as f64/self.height as f64)).sqrt()
    }
    pub fn validate(&self)->Result<(),String>{
        let l=&self.lens;
        if self.version!=1||!(1..=65536).contains(&self.width)||!(1..=65536).contains(&self.height)
            ||self.enabled.len()>5||self.mode==Mode::Lens&&!self.enabled.is_empty()
            ||self.enabled.iter().enumerate().any(|(i,m)|*m==Mode::Lens||self.enabled[..i].contains(m))
            ||self.path.len()>MAX_PATHS||self.path.iter().any(|q|!q.valid())
            ||Mode::GROUP.into_iter().any(|m|self.pins(m).len()>MAX_PINS||self.pins(m).iter().any(|p|!p.valid()))
            ||!between(self.distortion,-100.,100.)||!between(self.speed,0.,500.)||!between(self.duration,0.,360.)
            ||!(1..=32).contains(&self.flashes)||!between(self.low,0.,self.high)||!between(self.high,0.,255.)
            ||![self.taper,self.strobe,self.light,self.color,l.curvature,l.brightness].into_iter().all(pct)
            ||!between(l.focus,0.,255.)||!between(l.radius,0.,250.)||!between(l.rotation,-360.,360.)
            ||!(3..=12).contains(&l.blades)||!between(l.threshold,0.,255.)||l.name.len()>1024||l.channel.len()>1024
            ||[self.uniform,self.gaussian,self.grain].iter().any(|n|![n.amount,n.size,n.roughness,n.color,n.highlights].into_iter().all(pct))
        {return Err(BAD.into())}
        Ok(())
    }
}
