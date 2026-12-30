use super::{Pixel,MAX,Cube};
use serde::{Serialize,Deserialize};
use std::sync::Arc;
pub type Rgb=[u16;3];
#[derive(Clone,Copy)]
pub struct Control{
    pub title:&'static str,pub low:f64,pub high:f64,pub start:f64,pub tick:f64
}
#[derive(Clone,Copy)]
pub struct Definition{
    pub command:u16,pub key:&'static str,pub name:&'static str,
    pub controls:&'static [Control],pub groups:&'static [&'static str]
}
macro_rules! field{
    ($name:literal)=>{field!($name,-100,100,0,1)};
    ($name:literal,$low:expr,$high:expr,$start:expr)=>{field!($name,$low,$high,$start,1)};
    ($name:literal,$low:expr,$high:expr,$start:expr,$step:expr)=>{
        Control{title:$name,low:$low as f64,high:$high as f64,start:$start as f64,tick:$step as f64}
    }
}
macro_rules! def{
    ($n:literal,$key:literal,$title:literal,[$($ctrl:expr),*],[$($group:literal),*])=>{
        Definition{command:$n,key:$key,name:$title,controls:&[$($ctrl),*],groups:&[$($group),*]}
    }
}
pub const DEFINITIONS:&[Definition]=&[
    def!(78,"levels","色阶",[field!("输入黑场",0,255.-1./257.,0,1./257.),field!("中间调",0.1,9.99,1,0.01),field!("输入白场",1./257.,255,255,1./257.),field!("输出黑场",0,255,0,1./257.),field!("输出白场",0,255,255,1./257.)],["RGB","红","绿","蓝"]),
    def!(79,"curves","曲线",[],["RGB","红","绿","蓝"]),
    def!(80,"hsl","色相 / 饱和度",[field!("色相",-180,180,0),field!("饱和度"),field!("明度")],[]),
    def!(81,"balance","色彩平衡",[field!("青色 → 红色"),field!("洋红 → 绿色"),field!("黄色 → 蓝色")],["阴影","中间调","高光"]),
    def!(82,"mono","黑白",[field!("红色",-200,300,40),field!("黄色",-200,300,60),field!("绿色",-200,300,40),field!("青色",-200,300,60),field!("蓝色",-200,300,20),field!("洋红",-200,300,80)],[]),
    def!(83,"invert","反相",[],[]),
    def!(84,"bc","亮度 / 对比度",[field!("亮度"),field!("对比度")],[]),
    def!(85,"expose","曝光度",[field!("曝光补偿",-5,5,0,0.05),field!("位移",-0.5,0.5,0,0.005),field!("伽马",0.1,4,1,0.01)],[]),
    def!(86,"vibrance","自然饱和度",[field!("自然饱和度"),field!("饱和度")],[]),
    def!(87,"photo","照片滤镜",[field!("浓度",0,100,30),field!("保留明度",0,1,1)],[]),
    def!(88,"mixer","通道混合器",[field!("红色",-200,200,0),field!("绿色",-200,200,0),field!("蓝色",-200,200,0),field!("常数")],["红","绿","蓝"]),
    def!(89,"lut","颜色查找",[],[]),
    def!(90,"poster","色调分离",[field!("色阶",2,255,6)],[]),
    def!(91,"threshold","阈值",[field!("黑白阈值",0,255,128,1./257.)],[]),
    def!(92,"map","渐变映射",[],[]),
    def!(93,"selective","可选颜色",[field!("青色"),field!("洋红"),field!("黄色"),field!("黑色")],["红色","黄色","绿色","青色","蓝色","洋红","白色","中性色","黑色"]),
    def!(94,"match","匹配颜色",[field!("明亮度",1,200,100),field!("颜色强度",1,200,100),field!("渐隐",0,100,0)],[]),
    def!(95,"replace","替换颜色",[field!("色相",-180,180,0),field!("饱和度"),field!("明度"),field!("颜色容差",0,200,40)],[]),
];
pub fn definition(command:u16)->Option<&'static Definition>{
    DEFINITIONS.get(command.checked_sub(78)? as usize)
}
#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Knot{pub input:u16,pub output:u16}
#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Band{
    pub angles:[f64;4],
    pub shift:[f64;3],
}
impl Band{
    pub fn new(i:usize)->Self{
        Self{angles:[-45.,-15.,15.,45.].map(|v|(v+60.*i as f64).rem_euclid(360.)),shift:[0.;3]}
    }
    pub fn weight(&self,hue:f64)->f64{
        let origin=self.angles[0];
        let relative=|n:f64|(n-origin).rem_euclid(360.);
        let [_,b,c,d]=self.angles.map(relative);
        let t=relative(hue);
        if t>d{0.}else if t<b{t/b}else if t<=c{1.}else{(d-t)/(d-c).max(1e-9)}
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Stop{pub at:u16,pub mid:u16,pub color:Rgb,pub opacity:u16}
impl Stop{
    pub fn new(at:u16,color:Rgb)->Self{Self{at,mid:32768,color,opacity:65535}}
}
#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Sample{pub color:Rgb,pub exclude:bool}
#[derive(Clone,Copy,Debug,Default,PartialEq,Serialize,Deserialize)]
pub struct Statistics{pub mean:[f64;3],pub spread:[f64;3]}
#[derive(Default)]
pub struct Samples{sum:[f64;3],sum_sq:[f64;3],total:f64}
impl Samples{
    pub fn add(&mut self,p:Pixel,coverage:u16){
        let weight=p[3] as f64*coverage as f64;
        if weight==0.{return}
        let y=super::luma(p)/257.;
        for (i,value) in [y,p[0] as f64/257.-y,p[2] as f64/257.-y].into_iter().enumerate(){
            self.sum[i]+=value*weight;self.sum_sq[i]+=value*value*weight;
        }
        self.total+=weight
    }
    pub fn finish(self)->Option<Statistics>{
        if self.total==0.{return None}
        let mean=self.sum.map(|q|q/self.total);
        let spread=std::array::from_fn(|i|(self.sum_sq[i]/self.total-mean[i]*mean[i]).max(0.).sqrt());
        Some(Statistics{mean,spread})
    }
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Adjustment{
    pub command:u16,
    pub values:Vec<f64>,
    pub curves:[Vec<Knot>;4],
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    pub alpha_curve:Vec<Knot>,
    pub fg:Rgb,pub bg:Rgb,
    pub bands:[Band;6],pub colorize:bool,pub toning:[f64;3],
    pub gray:[f64;4],pub monochrome:bool,pub preserve:bool,pub tint:bool,pub relative:bool,
    pub stops:Vec<Stop>,pub reverse:bool,pub dither:bool,
    pub source:Option<Statistics>,pub target:Option<Statistics>,pub neutralize:bool,
    pub samples:Vec<Sample>,pub replace:bool,
    pub cube:Option<Arc<Cube>>,
}
impl Adjustment{
    pub fn new(command:u16,front:[u8;3],back:[u8;3])->Result<Self,String>{
        let d=definition(command).ok_or("不支持此调整类型")?;
        let mut values=Vec::new();
        for group in 0..d.groups.len().max(1){
            for (i,p) in d.controls.iter().enumerate(){
                values.push(if command==88&&group==i{100.}else{p.start})
            }
        }
        let fg=if command==87{[236,138,36]}else{front}.map(|v|v as u16*257);
        let bg=back.map(|v|v as u16*257);
        Ok(Self{command,values,fg,bg,alpha_curve:vec![],curves:std::array::from_fn(|_|vec![Knot{input:0,output:0},Knot{input:65535,output:65535}]),
            bands:std::array::from_fn(Band::new),colorize:false,toning:[30.,25.,0.],
            gray:[40.,40.,20.,0.],monochrome:false,preserve:false,tint:false,relative:false,
            stops:vec![Stop::new(0,fg),Stop::new(65535,bg)],reverse:false,dither:false,
            source:None,target:None,neutralize:false,samples:vec![],replace:false,cube:None})
    }
    pub fn name(&self)->&'static str{definition(self.command).map_or("未知调整",|d|d.name)}
    pub fn validate(&self)->Result<(),String>{
        let d=definition(self.command).ok_or("调整类型无效")?;
        let finite=|v:&f64|v.is_finite()&&v.abs()<=MAX;
        if self.values.len()!=d.controls.len()*d.groups.len().max(1)
            ||self.values.iter().zip(d.controls.iter().cycle()).any(|(v,c)|!finite(v)||*v<c.low-1e-8||*v>c.high+1e-8)
            ||self.command!=79&&!self.alpha_curve.is_empty()
            ||self.curves.iter().chain(std::iter::once(&self.alpha_curve).filter(|v|!v.is_empty()))
                .any(|c|!(2..=256).contains(&c.len())||c.windows(2).any(|p|p[0].input>=p[1].input))
            ||self.samples.len()>32||!(2..=256).contains(&self.stops.len())
            ||self.stops.windows(2).any(|p|p[0].at>p[1].at)
            ||self.bands.iter().any(|b|!b.angles.iter().chain(&b.shift).all(finite))
            ||!self.gray.iter().chain(&self.toning).all(finite)
            ||self.source.iter().chain(&self.target).any(|s|!s.mean.iter().chain(&s.spread).all(finite)){
            return Err("调整参数无效或超出范围".into())
        }
        if self.command==78&&self.values.chunks_exact(5).any(|v|v[2]-v[0]<1./257.-1e-8){
            return Err("色阶白场必须高于黑场".into())
        }
        if let Some(c)=&self.cube{c.validate()?}
        Ok(())
    }
}
/// Piecewise monotone interpolation limits overshoot around local extrema.
pub fn curve(knots:&[Knot],at:f64)->f64{
    if knots.is_empty(){return at}
    let j=knots.partition_point(|p|(p.input as f64)<at);
    if j==0{return knots[0].output as f64}
    if j==knots.len(){return knots[j-1].output as f64}
    let a=knots[j-1];let b=knots[j];
    let span=(b.input as f64-a.input as f64).max(1.);
    let f=(at-a.input as f64)/span;
    if knots.len()==256{return a.output as f64*(1.-f)+b.output as f64*f}
    let slope=|p:Knot,q:Knot|(q.output as f64-p.output as f64)/(q.input as f64-p.input as f64).max(1.);
    let center=slope(a,b);
    let tangent=|v:f64|if v*center>0.{2.*v*center/(v+center)}else{0.};
    let t0=if j>1{tangent(slope(knots[j-2],a))}else{center};
    let t1=if j+1<knots.len(){tangent(slope(b,knots[j+1]))}else{center};
    let delta=b.output as f64-a.output as f64;
    a.output as f64+f*(span*t0+f*(3.*delta-span*(2.*t0+t1)+f*(span*(t0+t1)-2.*delta)))
}
