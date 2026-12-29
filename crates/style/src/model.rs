use super::*;
macro_rules! options{
    ($name:ident,$first:ident=>$title:literal $(,$kind:ident=>$label:literal)*)=>{
        #[derive(Clone,Copy,PartialEq,Eq,PartialOrd,Ord,Serialize,Deserialize,Debug,Default)]
        #[serde(rename_all="camelCase")]
        pub enum $name{#[default]$first,$($kind),*}
        impl $name{
            pub const ALL:&'static [Self]=&[Self::$first,$(Self::$kind),*];
            pub fn name(self)->&'static str{match self{Self::$first=>$title,$(Self::$kind=>$label),*}}
        }
    }
}
options!(Kind,Bevel=>"斜面和浮雕",Stroke=>"描边",InnerShadow=>"内阴影",InnerGlow=>"内发光",Satin=>"光泽",ColorOverlay=>"颜色叠加",GradientOverlay=>"渐变叠加",PatternOverlay=>"图案叠加",OuterGlow=>"外发光",DropShadow=>"投影",Watercolor=>"水彩边缘",Tone=>"网点",LayerColor=>"图层颜色",LineExtract=>"提取线稿",Expression=>"表现色");
options!(Contour,Linear=>"线性",Smooth=>"平滑",Cone=>"圆锥",Ring=>"环形",Steps=>"阶梯",Half=>"半圆",Shallow=>"浅弧",Deep=>"深弧");
options!(Gradient,Linear=>"线性",Radial=>"径向",Reflected=>"对称",Angle=>"角度",Diamond=>"菱形");
options!(Pattern,Dots=>"圆点",Stripe=>"线条",Square=>"方点",Ellipse=>"椭圆",Diamond=>"菱形",Star=>"星形",Heart=>"心形",Grid=>"格线",Check=>"棋盘格",Cross=>"交叉线",Paper=>"纸纹",Custom=>"自定义");
options!(Side,Outside=>"外部",Inside=>"内部",Center=>"居中");
options!(Paint,Solid=>"颜色",Gradient=>"渐变",Pattern=>"图案");
options!(Bevel,Inner=>"内斜面",Outer=>"外斜面",Emboss=>"浮雕",Pillow=>"枕状浮雕",Stroke=>"描边浮雕");
options!(Technique,Smooth=>"平滑",Hard=>"雕刻清晰",Soft=>"雕刻柔和");
options!(Source,Edge=>"边缘",Center=>"居中");
options!(ToneSource,Brightness=>"亮度",Fixed=>"固定",Alpha=>"透明度");
options!(Expression,Gray=>"灰度",Mono=>"黑白",Poster=>"色阶化");
options!(LineMode,Both=>"边缘与墨色",Edge=>"边缘",Ink=>"墨色");
options!(Knockout,None=>"无",Shallow=>"浅",Deep=>"深");
options!(Band,Gray=>"灰色",Red=>"红色",Green=>"绿色",Blue=>"蓝色");

pub mod blend_code{
    use super::*;
    pub fn serialize<S:serde::Serializer>(v:&Blend,s:S)->Result<S::Ok,S::Error>{s.serialize_str(v.code())}
    pub fn deserialize<'de,D:serde::Deserializer<'de>>(d:D)->Result<Blend,D::Error>{
        Blend::from_code(&String::deserialize(d)?).ok_or_else(||serde::de::Error::custom("未知混合模式"))
    }
}
pub type Range=[u8;4];
pub const OPEN:Range=[0,0,255,255];
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(default)]
pub struct Gate{pub source:Range,pub under:Range}
impl Default for Gate{fn default()->Self{Self{source:OPEN,under:OPEN}}}
impl Gate{pub fn active(&self)->bool{self.source!=OPEN||self.under!=OPEN}}
#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
pub struct Knot{pub x:f64,pub y:f64,#[serde(default="yes")]pub curved:bool}
#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize,Default)]
pub struct Phase{pub x:f64,pub y:f64}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Stop{
    pub at:f64,pub color:String,#[serde(default="one")]pub opacity:f64,
    #[serde(default,skip_serializing_if="Option::is_none")]pub rgb16:Option<[u16;3]>,
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default,rename_all="camelCase")]
pub struct Step{
    pub id:String,pub kind:Kind,pub enabled:bool,pub opacity:f64,
    #[serde(with="blend_code")]pub blend:Blend,
    pub color:String,pub color2:String,
    #[serde(skip_serializing_if="Option::is_none")]pub rgb16:Option<[u16;3]>,
    #[serde(skip_serializing_if="Option::is_none")]pub secondary16:Option<[u16;3]>,
    pub size:f64,pub distance:f64,pub angle:f64,pub global:bool,pub noise:f64,pub spread:f64,
    pub contour:Contour,pub invert:bool,pub source:Source,pub range:f64,
    #[serde(skip_serializing_if="Option::is_none")]pub curve:Option<Vec<Knot>>,
    pub shape_enabled:bool,pub profile:Contour,
    #[serde(skip_serializing_if="Option::is_none")]pub shape_curve:Option<Vec<Knot>>,
    pub shape_antialias:bool,pub jitter:f64,pub dither:bool,pub side:Side,pub paint:Paint,
    pub gradient:Gradient,pub pattern:Pattern,pub scale:f64,pub x:f64,pub y:f64,
    #[serde(skip_serializing_if="Option::is_none")]pub pattern_size:Option<f64>,
    pub align:bool,#[serde(skip_serializing_if="Option::is_none")]pub phase:Option<Phase>,
    pub bevel:Bevel,pub depth:f64,pub soften:f64,pub altitude:f64,pub highlight:f64,
    #[serde(with="blend_code")]pub light_blend:Blend,
    pub texture:f64,pub knockout:bool,pub density:f64,pub antialias:bool,
    pub relief:bool,pub texture_depth:f64,pub texture_invert:bool,pub smooth_normals:bool,
    pub technique:Technique,pub precise:bool,pub tone_source:ToneSource,pub transparent:bool,
    pub expression:Expression,pub line_mode:LineMode,pub levels:u16,
    #[serde(skip_serializing_if="Option::is_none")]pub stops:Option<Vec<Stop>>,
    #[serde(skip_serializing_if="Option::is_none")]pub ramp:Option<Arc<Value>>,
    #[serde(skip_serializing_if="Option::is_none")]pub swatch:Option<Arc<Swatch>>,
    #[serde(flatten)]pub extra:BTreeMap<String,Value>,
}
impl Default for Step{
    fn default()->Self{
        Self{id:"fx".into(),kind:Kind::ColorOverlay,enabled:true,opacity:1.,blend:Blend::Normal,color:"#161217".into(),color2:"#ffffff".into(),rgb16:None,secondary16:None,
            size:8.,distance:0.,angle:120.,global:false,noise:0.,spread:0.,contour:Contour::Linear,invert:false,source:Source::Edge,range:0.5,
            curve:None,shape_enabled:false,profile:Contour::Linear,shape_curve:None,shape_antialias:true,jitter:0.,dither:false,side:Side::Outside,
            paint:Paint::Solid,gradient:Gradient::Linear,pattern:Pattern::Dots,scale:1.,x:0.,y:0.,pattern_size:None,align:true,phase:None,
            bevel:Bevel::Inner,depth:1.,soften:0.,altitude:30.,highlight:0.85,light_blend:Blend::Screen,texture:0.,knockout:true,density:0.42,
            antialias:true,relief:false,texture_depth:1.,texture_invert:false,smooth_normals:false,technique:Technique::Smooth,precise:false,tone_source:ToneSource::Brightness,
            transparent:false,expression:Expression::Gray,line_mode:LineMode::Both,levels:4,stops:None,ramp:None,swatch:None,extra:Default::default()}
    }
}
impl Step{
    pub fn new(kind:Kind)->Self{
        let mut t=Self{kind,..Self::default()};
        let (color,size,opacity,blend)=match kind{
            Kind::Bevel=>{t.global=true;t.smooth_normals=true;("#332539",7.,0.55,Blend::Multiply)}
            Kind::Stroke=>("#ffffff",4.,1.,Blend::Normal),
            Kind::InnerShadow=>{t.global=true;t.distance=6.;("#201533",9.,0.52,Blend::Multiply)}
            Kind::InnerGlow=>("#ffecad",9.,0.78,Blend::Screen),
            Kind::Satin=>{t.angle=19.;t.contour=Contour::Cone;t.distance=10.;("#492948",13.,0.5,Blend::Multiply)}
            Kind::ColorOverlay=>("#bd2637",8.,1.,Blend::Normal),
            Kind::GradientOverlay=>{t.paint=Paint::Gradient;t.angle=90.;t.color2="#ffae76".into();("#332678",8.,1.,Blend::Normal)}
            Kind::PatternOverlay=>{t.paint=Paint::Pattern;t.angle=24.;t.color2="#41285f".into();("#f6de9d",18.,0.8,Blend::Normal)}
            Kind::OuterGlow=>{t.spread=0.12;("#ffce6c",14.,0.84,Blend::Screen)}
            Kind::DropShadow=>{t.global=true;t.distance=9.;("#2b1931",10.,0.48,Blend::Multiply)}
            Kind::Watercolor=>{t.noise=0.2;("#582231",5.,0.48,Blend::Multiply)}
            Kind::Tone=>{t.angle=45.;t.density=0.5;t.levels=0;("#222127",10.,1.,Blend::Normal)}
            Kind::LayerColor=>("#3b68df",8.,1.,Blend::Normal),
            Kind::LineExtract=>{t.depth=4.;t.density=0.18;t.range=0.12;t.transparent=true;("#121216",1.,1.,Blend::Normal)}
            Kind::Expression=>{t.density=0.5;("#000000",8.,1.,Blend::Normal)}
        };
        t.color=color.into();t.opacity=opacity;t.blend=blend;t.size=size;t
    }
    pub fn color_words(&self,secondary:bool)->[u16;3]{
        if secondary{words(&self.color2,self.secondary16)}else{words(&self.color,self.rgb16)}.unwrap_or([0;3])
    }
    pub fn set_color(&mut self,secondary:bool,rgb:[u16;3]){
        if secondary{self.color2=hex(rgb);self.secondary16=Some(rgb)}
        else{self.color=hex(rgb);self.rgb16=Some(rgb)}
    }
    pub fn active(&self)->bool{self.enabled&&(self.opacity>0.||self.kind==Kind::Bevel&&self.highlight>0.)}
    pub fn validate(&self)->Result<(),String>{
        if ![self.opacity,self.noise,self.spread,self.highlight,self.texture,self.density,self.jitter].into_iter().all(|x|(0.0..=1.).contains(&x))
            ||![self.x,self.y].into_iter().all(|x|(-2.0..=2.).contains(&x))
            ||!(0.0..=512.).contains(&self.size)||!(0.0..=2048.).contains(&self.distance)||!(-360.0..=360.).contains(&self.angle)
            ||!(0.0..=90.).contains(&self.altitude)||!(0.01..=10.).contains(&self.depth)||!(0.01..=1.).contains(&self.range)
            ||!(0.0..=64.).contains(&self.soften)||!(0.01..=20.).contains(&self.scale)
            ||self.pattern_size.is_some_and(|v|!(1.0..=512.).contains(&v))||self.levels>256
            ||self.phase.is_some_and(|v|!v.x.is_finite()||!v.y.is_finite()||v.x.abs()>65536.||v.y.abs()>65536.)
            ||!(-1000.0..=1000.).contains(&self.texture_depth)
            ||words(&self.color,None).is_none()||words(&self.color2,None).is_none(){return Err(LIMIT.into())}
        for points in [&self.curve,&self.shape_curve].into_iter().flatten(){
            if !(2..=32).contains(&points.len())||points.windows(2).any(|p|p[1].x<=p[0].x)
                ||points.iter().any(|p|!(0.0..=1.).contains(&p.x)||!(0.0..=1.).contains(&p.y)){return Err("等高线控制点无效".into())}
        }
        if let Some(stops)=&self.stops&&(!(2..=16).contains(&stops.len())||stops.iter().any(|s|{
            !(0.0..=1.).contains(&s.at)||!(0.0..=1.).contains(&s.opacity)||words(&s.color,None).is_none()
        })){return Err("渐变色标无效".into())}
        if let Some(v)=&self.swatch{v.check()?}
        Ok(())
    }
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default,rename_all="camelCase")]
pub struct Style{
    pub enabled:bool,pub angle:f64,pub altitude:f64,pub effect_scale:f64,
    pub channels:[bool;3],pub clipped_as_group:bool,
    #[serde(default="yes")]pub interior_as_group:bool,
    #[serde(default="no")]pub backdrop_effects:bool,
    pub transparency_shapes:bool,
    #[serde(default="yes")]pub mask_hides_effects:bool,
    #[serde(default="yes")]pub vector_hides_effects:bool,
    pub knockout:Knockout,
    pub blend_if:BTreeMap<Band,Gate>,
    pub items:Vec<Step>,
    #[serde(flatten)]pub extra:BTreeMap<String,Value>,
}
impl Default for Style{
    fn default()->Self{
        Self{enabled:true,angle:120.,altitude:30.,effect_scale:1.,channels:[true;3],clipped_as_group:true,interior_as_group:false,
            backdrop_effects:true,transparency_shapes:true,mask_hides_effects:false,vector_hides_effects:false,knockout:Knockout::None,
            blend_if:Band::ALL.iter().map(|k|(*k,Gate::default())).collect(),items:vec![],extra:Default::default()}
    }
}
impl Style{
    pub fn active(&self)->bool{
        self.enabled&&(self.items.iter().any(Step::active)||self.channels!=[true;3]||self.knockout!=Knockout::None||
            !self.clipped_as_group||self.blend_if.values().any(Gate::active))
    }
    pub fn validate(&self)->Result<(),String>{
        if self.items.len()>MAX_EFFECTS||!(0.01..=10.).contains(&self.effect_scale)||!(-360.0..=360.).contains(&self.angle)
            ||!(0.0..=90.).contains(&self.altitude){return Err(LIMIT.into())}
        for g in self.blend_if.values(){
            if !g.source.is_sorted()||!g.under.is_sorted(){return Err("混合范围的左右手柄交叉".into())}
        }
        for item in &self.items{item.validate()?;}
        Ok(())
    }
    pub fn free_id(&self)->String{
        let ids=self.items.iter().map(|v|v.id.as_str()).collect::<BTreeSet<_>>();
        free_id(&ids)
    }
    pub fn add(&mut self,kind:Kind)->Result<usize,String>{
        if self.items.len()>=MAX_EFFECTS{return Err("图层最多可使用 26 项样式".into())}
        let mut item=Step::new(kind);item.id=self.free_id();
        self.items.insert(0,item);self.enabled=true;Ok(0)
    }
    pub fn read(mut value:Value)->Result<Self,String>{
        let rows=value.get_mut("items").and_then(Value::as_array_mut).ok_or("样式缺少效果列表")?;
        if rows.len()>MAX_EFFECTS{return Err(LIMIT.into())}
        let mut ids=BTreeSet::<String>::new();
        for row in rows{
            let kind:Kind=serde_json::from_value(row["kind"].clone()).map_err(|_|"未知效果类型")?;
            let mut fallback=serde_json::to_value(Step::new(kind)).map_err(|_|LIMIT)?;
            let object=row.as_object_mut().ok_or(LIMIT)?;
            for (k,v)in std::mem::take(fallback.as_object_mut().unwrap()){object.entry(k).or_insert(v);}
            let id=object.get("id").and_then(Value::as_str).unwrap_or("");
            if !(1..=72).contains(&id.len())||!id.bytes().all(|v|v.is_ascii_alphanumeric()||v==b'-'||v==b'_')
                ||matches!(id,"blend"|"presets")||!ids.insert(id.to_owned()){
                let id=free_id(&ids.iter().map(String::as_str).collect());
                ids.insert(id.clone());object.insert("id".into(),id.into());
            }
        }
        let mut style:Self=serde_json::from_value(value).map_err(|e|format!("样式设置无效，{e}"))?;
        for band in Band::ALL{style.blend_if.entry(*band).or_default();}
        style.validate()?;Ok(style)
    }
    pub fn parse(bytes:&[u8])->Result<Self,String>{
        if bytes.len()>MAX_BYTES{return Err(LIMIT.into())}
        Self::read(serde_json::from_slice(bytes).map_err(|_|"样式数据无效")?)
    }
}
fn free_id(ids:&BTreeSet<&str>)->String{
    for n in 1..=ids.len()+1{
        let id=format!("effect_{n}");if !ids.contains(id.as_str()){return id}
    }
    unreachable!()
}
