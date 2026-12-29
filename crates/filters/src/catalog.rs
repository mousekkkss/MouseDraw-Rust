use serde::{Deserialize,Serialize};

#[derive(Clone,Copy,Debug)]
pub struct Parameter {
    pub label:&'static str,
    pub low:f64,
    pub high:f64,
    pub initial:f64,
    pub quantum:f64,
}
#[derive(Clone,Copy,Debug)]
pub struct FilterDef{
    pub code:u16,
    pub key:&'static str,
    pub family:&'static str,
    pub group:&'static str,
    pub name:&'static str,
    pub params:&'static [Parameter],
}
macro_rules! p {
    ($label:literal,$lo:expr,$hi:expr,$value:expr) => {p!($label,$lo,$hi,$value,1)};
    ($label:literal,$lo:expr,$hi:expr,$value:expr,$step:expr) => {
        Parameter{label:$label,low:$lo as f64,high:$hi as f64,initial:$value as f64,quantum:$step as f64}
    }
}
static TABLE:&[FilterDef]=&[
    FilterDef{code:1,key:"bc",family:"本地计算",group:"色调调整",name:"亮度 / 对比度",params:&[p!("亮度",-100,100,0),p!("对比度",-100,100,0)]},
    FilterDef{code:2,key:"hsl",family:"本地计算",group:"色调调整",name:"色相 / 饱和度",params:&[p!("色相",-180,180,0),p!("饱和度",-100,100,0),p!("明度",-100,100,0)]},
    FilterDef{code:3,key:"levels",family:"本地计算",group:"色调调整",name:"色阶",params:&[p!("输入黑场",0,254,12),p!("中间调",0.1,4,1,0.01),p!("输入白场",1,255,244),p!("输出黑场",0,255,0),p!("输出白场",0,255,255)]},
    FilterDef{code:4,key:"curves",family:"本地计算",group:"色调调整",name:"曲线",params:&[p!("暗部",0,255,53),p!("中间调",0,255,128),p!("高光",0,255,204)]},
    FilterDef{code:5,key:"balance",family:"本地计算",group:"色调调整",name:"色彩平衡",params:&[p!("青色／红色",-100,100,0),p!("洋红／绿色",-100,100,0),p!("黄色／蓝色",-100,100,0)]},
    FilterDef{code:6,key:"expose",family:"本地计算",group:"色调调整",name:"曝光度",params:&[p!("曝光补偿",-5,5,0.4,0.05),p!("位移",-100,100,0),p!("伽马",0.1,4,1,0.01)]},
    FilterDef{code:7,key:"temp",family:"本地计算",group:"色调调整",name:"色温与色调",params:&[p!("冷／暖",-100,100,20),p!("绿／洋红",-100,100,0)]},
    FilterDef{code:8,key:"vibrance",family:"本地计算",group:"色调调整",name:"自然饱和度",params:&[p!("自然饱和度",-100,100,40),p!("饱和度",-100,100,0)]},
    FilterDef{code:9,key:"shadows",family:"本地计算",group:"色调调整",name:"阴影 / 高光",params:&[p!("提亮阴影",-100,100,35),p!("压低高光",-100,100,16)]},
    FilterDef{code:10,key:"mono",family:"本地计算",group:"色调调整",name:"黑白",params:&[p!("红色",-100,200,30),p!("绿色",-100,200,59),p!("蓝色",-100,200,11)]},
    FilterDef{code:11,key:"invert",family:"本地计算",group:"色调调整",name:"反相",params:&[]},
    FilterDef{code:12,key:"poster",family:"本地计算",group:"色调调整",name:"色调分离",params:&[p!("色阶数",2,32,5)]},
    FilterDef{code:13,key:"threshold",family:"本地计算",group:"色调调整",name:"阈值",params:&[p!("阈值",0,255,128)]},
    FilterDef{code:14,key:"map",family:"本地计算",group:"色调调整",name:"渐变映射",params:&[p!("混合量",0,100,100)]},
    FilterDef{code:15,key:"sepia",family:"本地计算",group:"色调调整",name:"怀旧棕褐",params:&[p!("强度",0,100,50)]},
    FilterDef{code:16,key:"auto",family:"本地计算",group:"色调调整",name:"自动对比度",params:&[]},
    FilterDef{code:17,key:"equal",family:"本地计算",group:"色调调整",name:"直方图均衡化",params:&[]},
];
pub fn catalog()->&'static [FilterDef]{ TABLE }
pub fn definition(code:u16)->Option<&'static FilterDef>{
    TABLE.get(code.checked_sub(1)? as usize).filter(|d|d.code==code)
}
pub fn from_key(key:&str)->Option<&'static FilterDef>{TABLE.iter().find(|d|d.key==key)}
pub fn options(_code:u16,_slot:usize)->Option<&'static [&'static str]>{None}
impl FilterDef{
    pub fn uses_color(&self)->bool{
        matches!(self.code,14|41..=43|90..=96|100|123|169|171|173|179)
    }
    pub fn defaults(&self,fg:[u8;3],bg:[u8;3])->Recipe{
        Recipe{code:self.code,values:self.params.iter().map(|x|x.initial).collect(),fg,bg}
    }
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Recipe{
    pub code:u16,pub values:Vec<f64>,pub fg:[u8;3],pub bg:[u8;3],
}
impl Recipe{
    pub fn validate(&self)->Result<(),String>{
        let d=definition(self.code).ok_or("该滤镜尚未支持，已保留原画")?;
        if d.params.len()!=self.values.len()||d.params.iter().zip(&self.values)
            .any(|(p,&v)| !v.is_finite()||v<p.low||v>p.high){
            return Err(format!("「{}」参数无效",d.name))
        }
        Ok(())
    }
    pub fn value(&self,i:usize)->f64{self.values.get(i).copied().unwrap_or(0.)}
}
