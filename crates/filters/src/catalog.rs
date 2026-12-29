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
    FilterDef{code:50,key:"opt-aperture",family:"镜头与光效",group:"景深与镜头",name:"光圈散景",params:&[p!("模糊半径",0.2,60,12,0.1),p!("光圈叶片",3,12,6),p!("角度",-180,180,0),p!("高光增强",0,200,50)]},
    FilterDef{code:51,key:"opt-iris",family:"镜头与光效",group:"景深与镜头",name:"光圈模糊",params:&[p!("模糊半径",0.2,60,12,0.1),p!("中心X",0,100,50,0.1),p!("中心Y",0,100,50,0.1),p!("清晰范围",0,80,17),p!("过渡宽度",1,80,27),p!("长宽比",0.2,5,1,0.05),p!("角度",-180,180,0),p!("高光增强",0,200,50)]},
    FilterDef{code:52,key:"opt-tilt",family:"镜头与光效",group:"景深与镜头",name:"移轴模糊",params:&[p!("模糊半径",0.2,60,12,0.1),p!("中心X",0,100,50,0.1),p!("中心Y",0,100,50,0.1),p!("清晰范围",0,80,17),p!("过渡宽度",1,80,27),p!("角度",-180,180,0),p!("高光增强",0,200,50)]},
    FilterDef{code:53,key:"opt-field",family:"镜头与光效",group:"景深与镜头",name:"场景模糊",params:&[p!("左上半径",0,60,1,0.5),p!("右上半径",0,60,18,0.5),p!("左下半径",0,60,5,0.5),p!("右下半径",0,60,12,0.5),p!("高光增强",0,200,50)]},
    FilterDef{code:54,key:"opt-path",family:"镜头与光效",group:"景深与镜头",name:"路径模糊",params:&[p!("轨迹长度",0.5,220,42,0.5),p!("角度",-180,180,0),p!("弯曲度",-100,100,26),p!("偏向",-100,100,0)]},
    FilterDef{code:55,key:"opt-barrel",family:"镜头与光效",group:"景深与镜头",name:"镜头畸变",params:&[p!("畸变",-65,90,24),p!("中心X",0,100,50,0.1),p!("中心Y",0,100,50,0.1),p!("缩放",40,250,103)]},
    FilterDef{code:56,key:"opt-fringe",family:"镜头与光效",group:"景深与镜头",name:"径向色散",params:&[p!("通道间距",-38,38,4,0.1),p!("中心X",0,100,50,0.1),p!("中心Y",0,100,50,0.1),p!("边缘增强",0,200,80)]},
    FilterDef{code:57,key:"opt-rays",family:"镜头与光效",group:"光源与氛围",name:"体积光束",params:&[p!("中心X",0,100,32,0.1),p!("中心Y",0,100,23,0.1),p!("强度",0,200,65),p!("扩散距离",2,95,54),p!("亮度阈值",0,100,70),p!("衰减",0,100,47)]},
    FilterDef{code:58,key:"opt-flare",family:"镜头与光效",group:"光源与氛围",name:"镜头光晕",params:&[p!("中心X",0,100,32,0.1),p!("中心Y",0,100,23,0.1),p!("强度",0,200,65),p!("光源半径",1,80,16),p!("鬼影",0,100,54),p!("冷暖",-100,100,37)]},
    FilterDef{code:59,key:"opt-starburst",family:"镜头与光效",group:"光源与氛围",name:"星芒",params:&[p!("星芒长度",2,145,35),p!("光束组数",2,6,4),p!("角度",-180,180,0),p!("亮度阈值",0,100,70),p!("强度",0,200,65)]},
    FilterDef{code:60,key:"opt-streak",family:"镜头与光效",group:"光源与氛围",name:"电影横向光斑",params:&[p!("长度",1,256,94),p!("角度",-180,180,0),p!("亮度阈值",0,100,70),p!("强度",0,200,65),p!("冷暖",-100,100,-38)]},
    FilterDef{code:61,key:"opt-halation",family:"镜头与光效",group:"光源与氛围",name:"胶片红晕",params:&[p!("光晕半径",1,48,9,0.5),p!("亮度阈值",0,100,70),p!("强度",0,200,65),p!("红色偏移",0,100,76)]},
    FilterDef{code:62,key:"opt-spotlight",family:"镜头与光效",group:"光源与氛围",name:"聚光照明",params:&[p!("中心X",0,100,50,0.1),p!("中心Y",0,100,50,0.1),p!("光照半径",2,160,56),p!("强度",0,200,65),p!("环境压暗",0,100,48),p!("冷暖",-100,100,25),p!("衰减",0,100,65)]},
    FilterDef{code:63,key:"gpu-gaussian",family:"GPUPixel",group:"GPUPixel · 模糊与细节",name:"高斯柔焦 · GPU",params:&[p!("模糊半径",0.3,16,3,0.1)]},
    FilterDef{code:64,key:"gpu-box_blur",family:"GPUPixel",group:"GPUPixel · 模糊与细节",name:"方框柔焦 · GPU",params:&[p!("取样半径",1,24,6)]},
    FilterDef{code:65,key:"gpu-emboss",family:"GPUPixel",group:"GPUPixel · 模糊与细节",name:"方向浮雕",params:&[p!("强度",0,4,1,0.05)]},
    FilterDef{code:66,key:"gpu-smooth_toon",family:"GPUPixel",group:"GPUPixel · 模糊与细节",name:"平滑卡通",params:&[p!("模糊半径",0.3,16,3,0.1),p!("轮廓阈值",0.01,2,0.24,0.01),p!("色阶",2,20,8),p!("像素间隔",0.2,5,1,0.1)]},
    FilterDef{code:67,key:"gpu-frosted",family:"GPUPixel",group:"GPUPixel · 模糊与细节",name:"磨砂背景",params:&[p!("模糊半径",0.3,16,7,0.1),p!("饱和度",0,3,1.45,0.05),p!("亮度压缩",-1,1,0.42,0.01)]},
    FilterDef{code:68,key:"gpu-box_high_pass",family:"GPUPixel",group:"GPUPixel · 模糊与细节",name:"方框高通",params:&[p!("取样半径",1,24,6),p!("差值增益",0.5,40,7,0.25)]},
    FilterDef{code:69,key:"gpu-exposure",family:"GPUPixel",group:"GPUPixel · 实时调色",name:"曝光",params:&[p!("曝光值",-5,5,0.62,0.01)]},
    FilterDef{code:70,key:"gpu-brightness",family:"GPUPixel",group:"GPUPixel · 实时调色",name:"明亮度",params:&[p!("调节",-1,1,0.13,0.01)]},
    FilterDef{code:71,key:"gpu-contrast",family:"GPUPixel",group:"GPUPixel · 实时调色",name:"对比增强",params:&[p!("倍数",0,4,1.35,0.01)]},
    FilterDef{code:72,key:"gpu-saturation",family:"GPUPixel",group:"GPUPixel · 实时调色",name:"色彩浓度",params:&[p!("饱和度",0,2,1.42,0.01)]},
    FilterDef{code:73,key:"gpu-hue",family:"GPUPixel",group:"GPUPixel · 实时调色",name:"色相旋转",params:&[p!("角度",-180,180,30)]},
    FilterDef{code:74,key:"gpu-white_balance",family:"GPUPixel",group:"GPUPixel · 实时调色",name:"冷暖平衡",params:&[p!("色温K",2500,11000,6000,50),p!("色调",-100,100,0)]},
    FilterDef{code:75,key:"gpu-rgb",family:"GPUPixel",group:"GPUPixel · 实时调色",name:"分色增益",params:&[p!("红通道",0,2,1.1,0.01),p!("绿通道",0,2,0.96,0.01),p!("蓝通道",0,2,0.85,0.01)]},
    FilterDef{code:76,key:"gpu-luminance_range",family:"GPUPixel",group:"GPUPixel · 实时调色",name:"压缩亮度范围",params:&[p!("压缩系数",-1,1,0.42,0.01)]},
    FilterDef{code:77,key:"gpu-grayscale",family:"GPUPixel",group:"GPUPixel · 实时调色",name:"灰度",params:&[]},
    FilterDef{code:78,key:"gpu-color_invert",family:"GPUPixel",group:"GPUPixel · 实时调色",name:"负片",params:&[]},
    FilterDef{code:79,key:"gpu-posterize",family:"GPUPixel",group:"GPUPixel · 实时调色",name:"色彩分阶",params:&[p!("颜色级数",2,64,8)]},
    FilterDef{code:80,key:"gpu-crosshatch",family:"GPUPixel",group:"GPUPixel · 实时效果",name:"交叉排线",params:&[p!("间距",3,120,14),p!("线宽",0.25,12,1.5,0.25)]},
    FilterDef{code:81,key:"gpu-halftone",family:"GPUPixel",group:"GPUPixel · 实时效果",name:"单色半调",params:&[p!("像素尺寸",1,120,12)]},
    FilterDef{code:82,key:"gpu-pixellation",family:"GPUPixel",group:"GPUPixel · 实时效果",name:"像素化",params:&[p!("像素尺寸",1,120,12)]},
    FilterDef{code:83,key:"gpu-glass_sphere",family:"GPUPixel",group:"GPUPixel · 实时效果",name:"玻璃球",params:&[p!("半径",0.02,0.8,0.38,0.01),p!("折射率",0.1,1,0.71,0.01),p!("中心X",0,1,0.5,0.01),p!("中心Y",0,1,0.5,0.01)]},
    FilterDef{code:84,key:"gpu-sphere_refraction",family:"GPUPixel",group:"GPUPixel · 实时效果",name:"球面折射",params:&[p!("半径",0.02,0.8,0.38,0.01),p!("折射率",0.1,1,0.71,0.01),p!("中心X",0,1,0.5,0.01),p!("中心Y",0,1,0.5,0.01)]},
    FilterDef{code:85,key:"gpu-toon",family:"GPUPixel",group:"GPUPixel · 实时效果",name:"卡通色块",params:&[p!("轮廓阈值",0.01,2,0.24,0.01),p!("色阶",2,20,8),p!("像素间隔",0.2,5,1,0.1)]},
    FilterDef{code:86,key:"gpu-sketch",family:"GPUPixel",group:"GPUPixel · 实时效果",name:"速写线稿",params:&[p!("边缘强度",0.1,5,1,0.05),p!("像素间隔",0.2,5,1,0.1)]},
    FilterDef{code:87,key:"gpu-sobel_edge_detection",family:"GPUPixel",group:"GPUPixel · 实时效果",name:"Sobel 轮廓",params:&[p!("边缘强度",0.1,5,1,0.05),p!("像素间隔",0.2,5,1,0.1)]},
    FilterDef{code:88,key:"gpu-bilateral",family:"GPUPixel",group:"GPUPixel · 实时效果",name:"双边柔化",params:&[p!("采样距离",0.2,12,2,0.1),p!("保边系数",0.1,25,4,0.1)]},
    FilterDef{code:89,key:"gpu-convolution3x3",family:"GPUPixel",group:"GPUPixel · 实时效果",name:"自定 3 × 3 卷积",params:&[p!("1行1列",-8,10,0,0.05),p!("1行2列",-8,10,-1,0.05),p!("1行3列",-8,10,0,0.05),p!("2行1列",-8,10,-1,0.05),p!("2行2列",-8,10,5,0.05),p!("2行3列",-8,10,-1,0.05),p!("3行1列",-8,10,0,0.05),p!("3行2列",-8,10,-1,0.05),p!("3行3列",-8,10,0,0.05)]},
    FilterDef{code:90,key:"sk-shadow",family:"Skia",group:"Skia · 图层样式",name:"投影",params:&[p!("水平偏移",-200,200,8),p!("垂直偏移",-200,200,12),p!("柔化半径",0.1,100,8,0.1),p!("浓度",0,100,72)]},
    FilterDef{code:91,key:"sk-shadowOnly",family:"Skia",group:"Skia · 图层样式",name:"仅投影",params:&[p!("水平偏移",-200,200,8),p!("垂直偏移",-200,200,12),p!("柔化半径",0.1,100,8,0.1),p!("浓度",0,100,72)]},
    FilterDef{code:92,key:"sk-outer",family:"Skia",group:"Skia · 图层样式",name:"外发光",params:&[p!("柔化半径",0.1,100,8,0.1),p!("浓度",0,100,72)]},
    FilterDef{code:93,key:"sk-inner",family:"Skia",group:"Skia · 图层样式",name:"内发光",params:&[p!("柔化半径",0.1,100,8,0.1),p!("浓度",0,100,72)]},
    FilterDef{code:94,key:"sk-inset",family:"Skia",group:"Skia · 图层样式",name:"内阴影",params:&[p!("水平偏移",-200,200,8),p!("垂直偏移",-200,200,12),p!("柔化半径",0.1,100,8,0.1),p!("浓度",0,100,72)]},
    FilterDef{code:95,key:"sk-stroke",family:"Skia",group:"Skia · 图层样式",name:"外描边",params:&[p!("宽度",1,60,4),p!("浓度",0,100,72)]},
    FilterDef{code:96,key:"sk-bevel",family:"Skia",group:"Skia · 图层样式",name:"斜面与浮雕",params:&[p!("方向",-180,180,45),p!("高度",1,45,5),p!("柔化半径",0.1,100,8,0.1),p!("浓度",0,100,72)]},
    FilterDef{code:97,key:"sk-blur",family:"Skia",group:"Skia · 图层样式",name:"分轴模糊",params:&[p!("水平半径",0,120,8,0.2),p!("垂直半径",0,120,1,0.2)]},
    FilterDef{code:98,key:"sk-expand",family:"Skia",group:"Skia · 图层样式",name:"扩展边缘",params:&[p!("水平半径",0,48,3),p!("垂直半径",0,48,3)]},
    FilterDef{code:99,key:"sk-shrink",family:"Skia",group:"Skia · 图层样式",name:"收缩边缘",params:&[p!("水平半径",0,48,3),p!("垂直半径",0,48,3)]},
    FilterDef{code:100,key:"oc1",family:"Ocular",group:"Ocular · 艺术画笔",name:"彩色铅笔",params:&[p!("线宽",1,24,4),p!("笔压",0,15,8),p!("纸张亮度",0,50,24)]},
    FilterDef{code:101,key:"oc2",family:"Ocular",group:"Ocular · 艺术画笔",name:"剪纸",params:&[p!("色阶",2,8,6),p!("边缘简化",0,10,4),p!("轮廓保真",1,3,2)]},
    FilterDef{code:102,key:"oc3",family:"Ocular",group:"Ocular · 艺术画笔",name:"干画笔",params:&[p!("笔触尺寸",0,10,2),p!("笔触细节",0,10,8),p!("纹理",1,3,1)]},
    FilterDef{code:103,key:"oc4",family:"Ocular",group:"Ocular · 艺术画笔",name:"壁画",params:&[p!("笔触尺寸",0,10,2),p!("笔触细节",0,10,8),p!("纹理",1,3,1)]},
    FilterDef{code:104,key:"oc5",family:"Ocular",group:"Ocular · 艺术画笔",name:"绘画涂抹",params:&[p!("笔触尺寸",1,50,7),p!("锐度",0,40,5),p!("笔尖",0,5,0)]},
    FilterDef{code:105,key:"oc6",family:"Ocular",group:"Ocular · 艺术画笔",name:"调色刀",params:&[p!("刀痕尺寸",1,50,25),p!("细节",1,3,3),p!("柔和度",0,10,1)]},
    FilterDef{code:106,key:"oc7",family:"Ocular",group:"Ocular · 艺术画笔",name:"塑料包装",params:&[p!("高光强度",0,20,15),p!("细节",1,15,9),p!("平滑度",1,15,7)]},
    FilterDef{code:107,key:"oc8",family:"Ocular",group:"Ocular · 艺术画笔",name:"海报边缘",params:&[p!("边缘厚度",0,10,2),p!("边缘强度",0,10,1),p!("海报化",0,6,2)]},
    FilterDef{code:108,key:"oc9",family:"Ocular",group:"Ocular · 艺术画笔",name:"粗糙蜡笔",params:&[p!("笔触长度",0,40,6),p!("笔触细节",1,20,4),p!("纹理",0,3,2),p!("纹理缩放",50,200,100),p!("浮雕高度",0,50,20),p!("光照方向",0,7,1),p!("反转纹理",0,1,0)]},
    FilterDef{code:109,key:"oc10",family:"Ocular",group:"Ocular · 艺术画笔",name:"水彩",params:&[p!("笔触细节",1,14,9),p!("阴影强度",0,10,1),p!("纸纹",1,3,1)]},
    FilterDef{code:110,key:"oc11",family:"Ocular",group:"Ocular · 艺术画笔",name:"底纹效果",params:&[p!("笔触尺寸",0,40,6),p!("纹理覆盖",0,40,16),p!("纹理",0,3,2),p!("纹理缩放",50,200,100),p!("浮雕高度",0,50,20),p!("光照方向",0,7,1),p!("反转纹理",0,1,0)]},
    FilterDef{code:111,key:"oc12",family:"Ocular",group:"Ocular · 艺术画笔",name:"海绵",params:&[p!("笔触尺寸",0,10,2),p!("清晰度",0,25,12),p!("平滑度",1,15,5)]},
    FilterDef{code:112,key:"oc20",family:"Ocular",group:"Ocular · 风格化",name:"油画",params:&[p!("半径",1,12,4),p!("色调级数",2,80,20)]},
    FilterDef{code:113,key:"oc21",family:"Ocular",group:"Ocular · 风格化",name:"磨砂玻璃",params:&[p!("半径",1,8,2),p!("偏移范围",1,16,4)]},
    FilterDef{code:114,key:"oc22",family:"Ocular",group:"Ocular · 风格化",name:"胶片颗粒",params:&[p!("强度",0,100,32),p!("柔和度",0,25,3,0.5)]},
    FilterDef{code:115,key:"oc23",family:"Ocular",group:"Ocular · 风格化",name:"浮雕边缘",params:&[p!("角度",-180,180,42),p!("位移",1,12,2)]},
    FilterDef{code:116,key:"oc24",family:"Ocular",group:"Ocular · 风格化",name:"桑原平滑",params:&[p!("半径",1,10,4)]},
    FilterDef{code:117,key:"oc25",family:"Ocular",group:"Ocular · 风格化",name:"人像辉光",params:&[p!("光晕类型",0,2,0),p!("光晕半径",1,100,8),p!("曝光增益",0,200,115),p!("强度",0,100,45)]},
    FilterDef{code:118,key:"oc26",family:"Ocular",group:"Ocular · 风格化",name:"玻璃砖",params:&[p!("旋转",-45,45,15),p!("砖块尺寸",2,200,42),p!("弯曲",-20,20,8),p!("采样质量",1,5,2)]},
    FilterDef{code:119,key:"oc27",family:"Ocular",group:"Ocular · 风格化",name:"大理石纹",params:&[p!("尺度",0.1,100,18,0.1),p!("湍流量",0,1,0.4,0.01),p!("采样质量",1,5,2),p!("随机种子",1,99999,137)]},
    FilterDef{code:120,key:"oc28",family:"Ocular",group:"Ocular · 风格化",name:"风",params:&[p!("风力类型",0,2,0),p!("从右侧吹入",0,1,0),p!("随机种子",1,99999,137)]},
    FilterDef{code:121,key:"oc29",family:"Ocular",group:"Ocular · 风格化",name:"凸出",params:&[p!("锥体",0,1,0),p!("块大小",2,255,24),p!("深度",1,255,16),p!("深度模式",0,1,1),p!("纯色正面",0,1,1),p!("隐藏残块",0,1,0),p!("随机种子",1,99999,137)]},
    FilterDef{code:122,key:"oc30",family:"Ocular",group:"Ocular · 风格化",name:"块状像素",params:&[p!("区块大小",2,128,16)]},
    FilterDef{code:123,key:"oc31",family:"Ocular",group:"Ocular · 风格化",name:"点彩",params:&[p!("单元尺寸",3,100,14)]},
    FilterDef{code:124,key:"oc32",family:"Ocular",group:"Ocular · 风格化",name:"彩色印刷网点",params:&[p!("最大半径",4,100,9),p!("网点密度",1,100,67),p!("青版角度",0,360,108),p!("品红版角度",0,360,162),p!("黄版角度",0,360,90)]},
    FilterDef{code:125,key:"oc33",family:"Ocular",group:"Ocular · 风格化",name:"碎片",params:&[]},
    FilterDef{code:126,key:"oc34",family:"Ocular",group:"Ocular · 风格化",name:"晶格化",params:&[p!("单元尺寸",3,160,20)]},
    FilterDef{code:127,key:"oc40",family:"Ocular",group:"Ocular · 几何扭曲",name:"挤压变形",params:&[p!("数量",-100,100,50)]},
    FilterDef{code:128,key:"oc41",family:"Ocular",group:"Ocular · 几何扭曲",name:"漩涡扭曲",params:&[p!("角度",-360,360,155)]},
    FilterDef{code:129,key:"oc42",family:"Ocular",group:"Ocular · 几何扭曲",name:"涟漪",params:&[p!("波长",1,200,56),p!("振幅",1,80,11),p!("中心X",0,1,0.5,0.01),p!("中心Y",0,1,0.5,0.01),p!("半径比例",1,100,80),p!("相位",0,360,0)]},
    FilterDef{code:130,key:"oc43",family:"Ocular",group:"Ocular · 几何扭曲",name:"球面化",params:&[p!("弯曲量",-100,100,60),p!("方向",0,2,0)]},
    FilterDef{code:131,key:"oc44",family:"Ocular",group:"Ocular · 几何扭曲",name:"极坐标",params:&[p!("转换方向",0,1,1)]},
    FilterDef{code:132,key:"oc45",family:"Ocular",group:"Ocular · 几何扭曲",name:"多重波浪",params:&[p!("发生器",1,15,3),p!("最大波长",4,320,64),p!("最大振幅",2,100,10),p!("波形",0,2,0),p!("随机种子",1,99999,137)]},
    FilterDef{code:133,key:"oc46",family:"Ocular",group:"Ocular · 几何扭曲",name:"万花筒",params:&[p!("镜面数",2,20,6),p!("旋转",0,360,20),p!("次级旋转",0,360,5),p!("中心X",0,1,0.5,0.01),p!("中心Y",0,1,0.5,0.01),p!("半径比例",1,100,100)]},
    FilterDef{code:134,key:"oc50",family:"Ocular",group:"Ocular · 轮廓检测",name:"Prewitt 边缘",params:&[]},
    FilterDef{code:135,key:"oc51",family:"Ocular",group:"Ocular · 轮廓检测",name:"Roberts 交叉边缘",params:&[]},
    FilterDef{code:136,key:"oc52",family:"Ocular",group:"Ocular · 轮廓检测",name:"拉普拉斯边缘",params:&[p!("高斯σ",0.25,4,1,0.05)]},
    FilterDef{code:137,key:"oc53",family:"Ocular",group:"Ocular · 轮廓检测",name:"Canny 边缘",params:&[p!("降噪核",0,1,0),p!("弱边阈值",0,255,40),p!("强边阈值",0,255,95)]},
    FilterDef{code:138,key:"oc54",family:"Ocular",group:"Ocular · 轮廓检测",name:"Sobel 边缘",params:&[]},
    FilterDef{code:139,key:"oc55",family:"Ocular",group:"Ocular · 轮廓检测",name:"梯度边缘",params:&[]},
    FilterDef{code:140,key:"oc56",family:"Ocular",group:"Ocular · 轮廓检测",name:"自动阈值",params:&[p!("阈值算法",0,12,6)]},
    FilterDef{code:141,key:"oc60",family:"Ocular",group:"Ocular · 模糊与修复",name:"方框柔化",params:&[p!("半径",1,50,4)]},
    FilterDef{code:142,key:"oc61",family:"Ocular",group:"Ocular · 模糊与修复",name:"高斯柔化",params:&[p!("标准差",0.2,80,2,0.1)]},
    FilterDef{code:143,key:"oc62",family:"Ocular",group:"Ocular · 模糊与修复",name:"指数模糊",params:&[p!("半径",1,100,8,0.5)]},
    FilterDef{code:144,key:"oc63",family:"Ocular",group:"Ocular · 模糊与修复",name:"运动轨迹",params:&[p!("距离",1,160,20),p!("角度",0,360,35)]},
    FilterDef{code:145,key:"oc64",family:"Ocular",group:"Ocular · 模糊与修复",name:"径向模糊",params:&[p!("强度",0,100,20),p!("中心X",0,100,50),p!("中心Y",0,100,50)]},
    FilterDef{code:146,key:"oc65",family:"Ocular",group:"Ocular · 模糊与修复",name:"缩放模糊",params:&[p!("采样半径",10,200,22),p!("模糊量",0.1,1,0.4,0.01),p!("中心X",0,100,50),p!("中心Y",0,100,50)]},
    FilterDef{code:147,key:"oc66",family:"Ocular",group:"Ocular · 模糊与修复",name:"均值模糊",params:&[p!("半径",1,36,6)]},
    FilterDef{code:148,key:"oc67",family:"Ocular",group:"Ocular · 模糊与修复",name:"中值平滑",params:&[p!("半径",1,7,2)]},
    FilterDef{code:149,key:"oc68",family:"Ocular",group:"Ocular · 模糊与修复",name:"表面平滑",params:&[p!("半径",1,20,5),p!("阈值",1,255,27)]},
    FilterDef{code:150,key:"oc69",family:"Ocular",group:"Ocular · 模糊与修复",name:"双边滤波",params:&[p!("空间系数",0.01,1,0.16,0.01),p!("色差系数",0.01,1,0.18,0.01)]},
    FilterDef{code:151,key:"oc70",family:"Ocular",group:"Ocular · 模糊与修复",name:"保边平滑 BEEPS",params:&[p!("光度标准差",1,255,47),p!("空间衰减",0.01,0.25,0.09,0.01),p!("范围核",0,1,0)]},
    FilterDef{code:152,key:"oc71",family:"Ocular",group:"Ocular · 模糊与修复",name:"反锐化蒙版",params:&[p!("半径",0.2,24,1.8,0.1),p!("数量",0,4,1,0.05),p!("阈值",0,100,3)]},
    FilterDef{code:153,key:"oc72",family:"Ocular",group:"Ocular · 模糊与修复",name:"细节锐化",params:&[p!("强度",0,10,1.3,0.1)]},
    FilterDef{code:154,key:"oc73",family:"Ocular",group:"Ocular · 模糊与修复",name:"肤质平滑",params:&[p!("平滑级别",1,100,36),p!("仅处理肤色",0,1,1)]},
    FilterDef{code:155,key:"oc74",family:"Ocular",group:"Ocular · 模糊与修复",name:"去斑",params:&[p!("窗口大小",3,11,5,2),p!("阈值",2,255,25)]},
    FilterDef{code:156,key:"oc75",family:"Ocular",group:"Ocular · 模糊与修复",name:"形态腐蚀",params:&[p!("半径",1,16,2)]},
    FilterDef{code:157,key:"oc76",family:"Ocular",group:"Ocular · 模糊与修复",name:"形态膨胀",params:&[p!("半径",1,16,2)]},
    FilterDef{code:158,key:"oc77",family:"Ocular",group:"Ocular · 模糊与修复",name:"最小邻域值",params:&[p!("半径",1,10,2)]},
    FilterDef{code:159,key:"oc78",family:"Ocular",group:"Ocular · 模糊与修复",name:"最大邻域值",params:&[p!("半径",1,10,2)]},
    FilterDef{code:160,key:"oc79",family:"Ocular",group:"Ocular · 模糊与修复",name:"高通滤波",params:&[p!("半径",1,24,4)]},
    FilterDef{code:161,key:"oc80",family:"Ocular",group:"Ocular · 模糊与修复",name:"骨架提取",params:&[p!("阈值",1,254,127)]},
];
pub fn catalog()->&'static [FilterDef]{ TABLE }
pub fn definition(code:u16)->Option<&'static FilterDef>{
    TABLE.get(code.checked_sub(1)? as usize).filter(|d|d.code==code)
}
pub fn from_key(key:&str)->Option<&'static FilterDef>{TABLE.iter().find(|d|d.key==key)}
pub fn options(code:u16,slot:usize)->Option<&'static [&'static str]>{
    match (code,slot){
        (137,0)=>Some(&["高斯 3 × 3","高斯 5 × 5"]),
        (140,0)=>Some(&["均值","Huang 模糊熵","极小值","双峰间值","百分位","迭代最佳","大津法 · Otsu","最大熵","矩保持","Kittler 最小误差","IsoData 迭代","Shanbhag 熵","Yen 熵"]),
        (151,2)=>Some(&["高斯","双曲正割"]),
        (154,1)=>Some(&[]),
        (104,2)=>Some(&["简单","浅色粗糙","深色粗糙","宽而锐利","宽而模糊","闪光"]),
        (108|110,2)=>Some(&["砖墙","粗麻布","画布","砂岩"]),
        (108|110,5)=>Some(&["上方","右上","右侧","右下","下方","左下","左侧","左上"]),
        (108|110,6)|(120,1)|(121,0|4|5)=>Some(&[]),
        (117,0)=>Some(&["经典 · 滤色","现代 · 叠加","柔和 · 柔光"]),
        (120,0)=>Some(&["风","大风","错移"]),
        (121,3)=>Some(&["随机","按亮度"]),
        (130,1)=>Some(&["全部方向","仅水平","仅垂直"]),
        (131,0)=>Some(&["极坐标转平面","平面转极坐标"]),
        (132,3)=>Some(&["正弦波","三角波","方波"]),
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
