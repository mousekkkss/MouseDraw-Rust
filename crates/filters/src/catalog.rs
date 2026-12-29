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
    FilterDef{code:18,key:"blur",family:"本地计算",group:"模糊与锐化",name:"高斯模糊",params:&[p!("半径",0.1,100,4,0.1)]},
    FilterDef{code:19,key:"box",family:"本地计算",group:"模糊与锐化",name:"方框模糊",params:&[p!("半径",1,100,8)]},
    FilterDef{code:20,key:"motion",family:"本地计算",group:"模糊与锐化",name:"动感模糊",params:&[p!("距离",1,160,26),p!("角度",-180,180,0)]},
    FilterDef{code:21,key:"zoom",family:"本地计算",group:"模糊与锐化",name:"径向缩放模糊",params:&[p!("强度",1,100,15),p!("中心X",0,100,50),p!("中心Y",0,100,50)]},
    FilterDef{code:22,key:"spin",family:"本地计算",group:"模糊与锐化",name:"旋转模糊",params:&[p!("角度",0.1,45,5,0.1)]},
    FilterDef{code:23,key:"surface",family:"本地计算",group:"模糊与锐化",name:"表面模糊",params:&[p!("半径",1,8,3),p!("阈值",1,128,28)]},
    FilterDef{code:24,key:"unsharp",family:"本地计算",group:"模糊与锐化",name:"USM 锐化",params:&[p!("数量",0,400,90),p!("半径",0.3,16,2,0.1),p!("阈值",0,100,2)]},
    FilterDef{code:25,key:"sharpen",family:"本地计算",group:"模糊与锐化",name:"锐化",params:&[p!("强度",0,100,50)]},
    FilterDef{code:26,key:"highpass",family:"本地计算",group:"模糊与锐化",name:"高反差保留",params:&[p!("半径",1,100,8)]},
    FilterDef{code:27,key:"denoise",family:"本地计算",group:"模糊与锐化",name:"中间值降噪",params:&[p!("半径",1,4,1)]},
    FilterDef{code:28,key:"dilate",family:"本地计算",group:"模糊与锐化",name:"最大值",params:&[p!("半径",1,10,2)]},
    FilterDef{code:29,key:"erode",family:"本地计算",group:"模糊与锐化",name:"最小值",params:&[p!("半径",1,10,2)]},
    FilterDef{code:30,key:"edge",family:"本地计算",group:"插画与风格",name:"查找边缘",params:&[p!("灵敏度",1,200,60)]},
    FilterDef{code:31,key:"sketch",family:"本地计算",group:"插画与风格",name:"铅笔素描",params:&[p!("半径",1,100,8)]},
    FilterDef{code:32,key:"emboss",family:"本地计算",group:"插画与风格",name:"浮雕",params:&[p!("深度",1,10,2),p!("角度",-180,180,0)]},
    FilterDef{code:33,key:"comic",family:"本地计算",group:"插画与风格",name:"漫画网点",params:&[p!("点距",3,48,12),p!("角度",-90,90,35),p!("对比度",0.2,2,1,0.1)]},
    FilterDef{code:34,key:"mosaic",family:"本地计算",group:"插画与风格",name:"马赛克",params:&[p!("块大小",2,128,16)]},
    FilterDef{code:35,key:"noise",family:"本地计算",group:"插画与风格",name:"添加杂色",params:&[p!("数量",0,100,12),p!("单色",0,1,1)]},
    FilterDef{code:36,key:"rgb",family:"本地计算",group:"插画与风格",name:"色差偏移",params:&[p!("距离",-40,40,5),p!("角度",-180,180,0)]},
    FilterDef{code:37,key:"vignette",family:"本地计算",group:"插画与风格",name:"暗角",params:&[p!("强度",0,100,50),p!("范围",0,100,52)]},
    FilterDef{code:38,key:"glow",family:"本地计算",group:"插画与风格",name:"柔光辉光",params:&[p!("不透明度",0,100,45),p!("半径",1,100,8),p!("亮度阈值",0,255,110)]},
    FilterDef{code:39,key:"bloom",family:"本地计算",group:"插画与风格",name:"梦幻柔焦",params:&[p!("强度",0,100,50),p!("半径",1,100,8)]},
    FilterDef{code:40,key:"halftone",family:"本地计算",group:"插画与风格",name:"彩色半调",params:&[p!("点距",2,40,8),p!("角度",-180,180,0)]},
    FilterDef{code:41,key:"grid",family:"本地计算",group:"插画与风格",name:"像素栅格",params:&[p!("间隔",2,100,10),p!("浓度",0,100,30)]},
    FilterDef{code:42,key:"line",family:"本地计算",group:"插画与风格",name:"提取线稿",params:&[p!("白场",1,255,244),p!("黑场",0,254,35)]},
    FilterDef{code:43,key:"matte",family:"本地计算",group:"插画与风格",name:"去除指定颜色",params:&[p!("容差",0,255,35),p!("过渡",1,128,18)]},
    FilterDef{code:44,key:"swirl",family:"本地计算",group:"扭曲与位移",name:"旋转扭曲",params:&[p!("角度",-720,720,100),p!("半径",1,140,85)]},
    FilterDef{code:45,key:"pinch",family:"本地计算",group:"扭曲与位移",name:"挤压 / 膨胀",params:&[p!("强度",-90,90,35)]},
    FilterDef{code:46,key:"wave",family:"本地计算",group:"扭曲与位移",name:"波浪",params:&[p!("振幅",0,100,12),p!("波长",4,300,70),p!("方向",0,1,0)]},
    FilterDef{code:47,key:"ripple",family:"本地计算",group:"扭曲与位移",name:"水波纹",params:&[p!("振幅",0,64,6),p!("波长",4,180,34)]},
    FilterDef{code:48,key:"offset",family:"本地计算",group:"扭曲与位移",name:"循环位移",params:&[p!("水平%",-100,100,50),p!("垂直%",-100,100,50)]},
    FilterDef{code:49,key:"mirror",family:"本地计算",group:"扭曲与位移",name:"镜像拼合",params:&[p!("镜像方向",0,3,0)]},
];
pub fn catalog()->&'static [FilterDef]{ TABLE }
pub fn definition(code:u16)->Option<&'static FilterDef>{
    TABLE.get(code.checked_sub(1)? as usize).filter(|d|d.code==code)
}
pub fn from_key(key:&str)->Option<&'static FilterDef>{TABLE.iter().find(|d|d.key==key)}
pub fn options(code:u16,slot:usize)->Option<&'static [&'static str]>{
    match (code,slot){
        (35,1)=>Some(&[]),
        (46,2)=>Some(&["横向","纵向"]),
        (49,0)=>Some(&["左侧映到右侧","右侧映到左侧","上侧映到下侧","下侧映到上侧"]),
        _=>None
    }
}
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
