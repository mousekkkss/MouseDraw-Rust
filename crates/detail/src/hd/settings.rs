use super::*;

macro_rules! kinds {
    ($name:ident, $($variant:ident),+) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
        #[serde(rename_all="camelCase")]
        pub enum $name{$($variant),+}
    };
}
kinds!(Model,Anime,Faithful,Bold,Lite,None);
kinds!(Style,Smooth,Crisp,Ink,Soft,Custom);
kinds!(Stripe,Off,Light,Standard,Strong);
kinds!(Precision,Fast,Exact);
kinds!(Alpha,Protect,Smooth,Pixel);
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="camelCase")]
pub enum Size{
    Balanced,
    #[serde(rename="1")]X1,
    #[serde(rename="1.5")]X15,
    #[serde(rename="2")]X2,
    #[serde(rename="3")]X3,
    #[serde(rename="4")]X4,
    Long,Scale,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Engine{Lanczos,Cubic,Edge,Contour,RealEsrgan}
impl Engine{
    pub fn label(self)->&'static str{
        match self{
            Self::Edge=>"本机边缘引导",
            Self::Cubic=>"本机双三次",
            Self::Lanczos=>"本机 Lanczos 3",
            Self::Contour=>"本机轮廓重构",
            Self::RealEsrgan=>"本机 Real-ESRGAN 4× · GPU",
        }
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default,rename_all="camelCase")]
pub struct Settings{
    pub model:Model,pub style:Style,pub aa:u8,pub sharpen:u8,pub ink:u8,pub texture:i16,
    pub size:Size,pub scale:f64,pub long_side:u32,pub destripe:Stripe,
    pub precision:Precision,pub alpha:Alpha,pub color_fix:bool,pub line_width:i16,pub line_dark:u16,
}
impl Default for Settings{
    fn default()->Self{
        Self{model:Model::Faithful,style:Style::Smooth,aa:2,sharpen:20,ink:0,texture:0,
            size:Size::Balanced,scale:2.,long_side:4096,destripe:Stripe::Off,
            precision:Precision::Fast,alpha:Alpha::Protect,color_fix:true,line_width:0,line_dark:100}
    }
}
const STYLES:[(Style,[u8;3]);4]=[
    (Style::Smooth,[2,20,0]),(Style::Crisp,[1,60,10]),(Style::Ink,[2,30,55]),(Style::Soft,[3,0,0]),
];
impl Settings{
    pub fn apply_style(&mut self,style:Style){
        self.style=style;
        if let Some((_,values))=STYLES.iter().find(|(s,_)|*s==style){
            [self.aa,self.sharpen,self.ink]=*values;
        }
    }
    pub fn normalized(mut self)->Self{
        self.aa=self.aa.min(4);self.sharpen=self.sharpen.min(100);self.ink=self.ink.min(100);
        self.style=STYLES.iter().find(|(_,p)|*p==[self.aa,self.sharpen,self.ink])
            .map_or(Style::Custom,|(s,_)|*s);
        self.texture=self.texture.clamp(-100,100);
        self.line_width=self.line_width.clamp(-100,100);self.line_dark=self.line_dark.min(200);
        self.scale=if self.scale.is_finite(){(self.scale.clamp(1.,4.)*100.).round()/100.}else{2.};
        self.long_side=self.long_side.clamp(256,12288);
        self
    }
    pub fn from_value(v:&serde_json::Value)->Self{
        use serde_json::Value;
        let mut s=Self::default();
        let Some(map)=v.as_object()else{return s;};
        macro_rules! choice{
            ($field:ident,$name:literal)=>{
                if let Some(token)=map.get($name).filter(|v|v.is_string()||v.is_number()){
                    let raw=if token.is_number(){Value::String(token.to_string())}else{token.clone()};
                    if let Ok(value)=serde_json::from_value(raw){s.$field=value;}
                }
            };
        }
        choice!(model,"model");choice!(style,"style");choice!(size,"size");
        choice!(destripe,"destripe");choice!(precision,"precision");choice!(alpha,"alpha");
        s.apply_style(s.style);
        let get=|key:&str,default:f64|{
            let token=&v[key];
            token.as_f64().or_else(||token.as_str().filter(|v|v.len()<64)?.trim().parse().ok())
                .filter(|n|n.is_finite()).unwrap_or(default)
        };
        s.aa=get("aa",s.aa as f64).round()as u8;s.sharpen=get("sharpen",s.sharpen as f64).round()as u8;
        s.ink=get("ink",s.ink as f64).round()as u8;s.texture=get("texture",0.).round()as i16;
        s.scale=get("scale",2.);s.long_side=get("longSide",4096.).round()as u32;
        s.color_fix=v["colorFix"]!=false;
        s.line_width=get("lineWidth",0.).round()as i16;
        s.line_dark=get("lineDark",100.).round()as u16;
        s.normalized()
    }
}
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct Plan{
    pub size:[u32;2],
    pub scale:f64,
    pub limited:bool,
}
pub fn plan(size:[u32;2],settings:&Settings,tablet:bool)->Result<Plan>{
    let [w,h]=check(size)?;
    let s=settings.normalized();
    let long=w.max(h)as f64;
    let requested=match s.size{
        Size::Balanced=>if long<1024.{(2048./long).min(4.)}else{(4096./long).clamp(1.,2.)},
        Size::X1=>1.,Size::X15=>1.5,Size::X2=>2.,Size::X3=>3.,Size::X4=>4.,
        Size::Long=>s.long_side as f64/long,
        Size::Scale=>s.scale,
    };
    let ceiling=if tablet{16_777_216u32}else{40_000_000u32};
    let scale=requested.min(16384./long).min((ceiling as f64/(w as f64*h as f64)).sqrt());
    let mut size=size.map(|n|((n as f64*scale).round()as u32).max(1));
    if size[0]*size[1]>ceiling{
        let axis=usize::from(size[0]<size[1]);
        size[axis]=ceiling/size[1-axis];
    }
    Ok(Plan{size,scale,limited:scale+1e-8<requested})
}
