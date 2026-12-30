//! Select the exact pixels and parameters before asking for confirmation.
//! Keep the model, dimensions and source stable even if the user keeps painting.
use super::*;

pub const FIT_LIMIT:u32=1_048_576;
pub const MAX_PIXELS:u32=16_777_216;
pub const MAX_SIDE:u32=16_384;
pub const MODES:[Mode;4]=[Mode::Text,Mode::Image,Mode::Inpaint,Mode::Refine];

#[derive(Default,Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Mode { #[default] Text, Image, Inpaint, Refine }
impl Mode{
    pub fn key(self)->&'static str{match self{Self::Text=>"text",Self::Image=>"image",Self::Inpaint=>"inpaint",Self::Refine=>"refine"}}
    pub fn name(self)->&'static str{match self{
        Self::Text=>"文生图",Self::Image=>"图生图",Self::Inpaint=>"重绘",Self::Refine=>"分区精修"
    }}
}
#[derive(Default,Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Source { #[default] All, Layer, Picked }
impl Source{
    pub fn name(self)->&'static str{match self{Self::All=>"可见图层合成",Self::Layer=>"当前层原图",Self::Picked=>"指定图层"}}
}
#[derive(Default,Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Scope { #[default] Canvas, Selection, Rect }
impl Scope{
    pub fn name(self)->&'static str{match self{Self::Canvas=>"全画布",Self::Selection=>"当前选区",Self::Rect=>"自定矩形"}}
}
#[derive(Default,Debug,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Placement{#[default] Fit,Cover,Stretch,Actual}
impl Placement{
    pub fn name(self)->&'static str{match self{Self::Fit=>"适合",Self::Cover=>"填满",Self::Stretch=>"拉伸",Self::Actual=>"原尺寸"}}
}
#[derive(Default,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
pub struct Region{pub x:i32,pub y:i32,pub w:i32,pub h:i32}
impl Region{pub fn area(self)->Area{[self.x,self.y,self.w,self.h]}}
impl From<Area> for Region{fn from([x,y,w,h]:Area)->Self{Self{x,y,w,h}}}

#[derive(Clone,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Character{pub prompt:String,pub negative:String,pub x:f64,pub y:f64}
impl Default for Character{
    fn default()->Self{Self{prompt:String::new(),negative:String::new(),x:0.5,y:0.5}}
}
fn decimal<'de,D:serde::Deserializer<'de>>(d:D)->std::result::Result<String,D::Error>{
    match Value::deserialize(d)?{
        Value::Null=>Ok(String::new()),Value::String(s)=>Ok(s),
        Value::Number(n) if n.is_u64()=>Ok(n.to_string()),
        _=>Err(serde::de::Error::custom("随机种子无效")),
    }
}
/// Only portable image parameters. Unknown credentials, URLs and automatic
/// execution flags in imported JSON have no corresponding field here.
#[derive(Clone,PartialEq,Serialize,Deserialize)]
#[serde(default,rename_all="camelCase")]
pub struct Params{
    pub model:String,pub mode:Mode,pub prompt:String,pub negative:String,
    pub width:u32,pub height:u32,pub steps:u32,pub scale:f64,pub rescale:f64,
    pub sampler:String,pub schedule:String,
    #[serde(deserialize_with="decimal")]pub seed:String,
    #[serde(deserialize_with="decimal")]pub noise_seed:String,
    pub strength:f64,pub noise:f64,pub quality:bool,pub variety:bool,pub color_correct:bool,
    pub original:bool,pub white_base:bool,pub compact:bool,pub transparent:bool,
    pub smea:bool,#[serde(rename="dyn")]pub dynamic:bool,pub decrisper:bool,
    pub use_coords:bool,pub characters:Vec<Character>,
    pub source:Source,pub source_ids:Vec<String>,pub scope:Scope,pub padding:i32,
    pub input_box:Option<Region>,pub focused:bool,pub auto_fit:bool,pub placement:Placement,
    pub result_opacity:f64,pub result_blend:String,pub edge_fade:u32,pub preserve_alpha:bool,
    pub ordinary_layer:bool,pub ref_strength:f64,pub ref_type:String,pub fidelity:f64,
    pub text_target:String,pub text_box_id:String,pub text_fit:bool,pub text_box_words:bool,pub text_references:bool,
    #[serde(skip_serializing_if="Option::is_none")]
    pub rat:Option<rat::Settings>,
}
impl Default for Params{
    fn default()->Self{
        Self{
            model:"nai-diffusion-4-5-full".into(),mode:Mode::Text,prompt:String::new(),negative:String::new(),
            width:1216,height:832,steps:28,scale:5.,rescale:0.,
            sampler:"k_euler_ancestral".into(),schedule:"karras".into(),seed:String::new(),noise_seed:String::new(),
            strength:0.5,noise:0.,quality:false,variety:false,color_correct:true,original:true,
            white_base:false,compact:false,transparent:false,smea:false,dynamic:false,decrisper:false,
            use_coords:false,characters:vec![],source:Source::All,source_ids:vec![],scope:Scope::Canvas,
            padding:0,input_box:None,focused:false,auto_fit:true,placement:Placement::Fit,
            result_opacity:1.,result_blend:"source-over".into(),edge_fade:0,preserve_alpha:true,ordinary_layer:false,
            ref_strength:0.6,ref_type:"character&style".into(),fidelity:1.,text_target:"canvas".into(),
            text_box_id:String::new(),text_fit:true,text_box_words:true,text_references:false,rat:None
        }
    }
}
impl Params{
    pub fn size(&self)->[u32;2]{[self.width,self.height]}
    pub fn set_size(&mut self,[w,h]:[u32;2]){self.width=w;self.height=h;}
    pub fn needs_selection(&self)->bool{
        self.mode==Mode::Inpaint||self.mode==Mode::Image&&self.scope==Scope::Selection
    }
    pub fn from_value(v:&Value)->Result<Self>{
        if !v.is_object(){return Err("此记录没有可继承的参数".into());}
        let p:Self=serde_json::from_value(v.clone()).map_err(|_|"参数格式不兼容")?;
        p.check_bounds()?;
        Ok(p)
    }
    pub fn value(&self)->Result<Value>{
        self.check_bounds()?;
        serde_json::to_value(self).map_err(|_|"无法保存这组参数".into())
    }
    pub fn check_bounds(&self)->Result<()>{
        if self.characters.len()>12 ||self.source_ids.len()>2048 || self.source_ids.iter().any(|v|v.len()>160)
            ||[&self.prompt,&self.negative].into_iter().any(|v|v.len()>MAX_TEXT)
            ||[&self.seed,&self.noise_seed,&self.model,&self.ref_type,&self.schedule,&self.sampler,
                &self.result_blend,&self.text_target,&self.text_box_id].into_iter().any(|v|v.len()>192)
            ||self.characters.iter().any(|c|c.prompt.len()>MAX_TEXT||c.negative.len()>MAX_TEXT||
                !unit(c.x)||!unit(c.y))
            || !unit(self.result_opacity)|| !unit(self.strength)|| !unit(self.noise)|| !unit(self.rescale)
            ||!(0..=16384).contains(&self.padding)||self.edge_fade>16384
        {return Err("生成参数有误，请检查数值、角色数量与提示词长度".into());}
        if let Some(s)=&self.rat{s.check()?;}
        Ok(())
    }
    pub fn set_fit(&mut self,size:[u32;2]){self.set_size(fit(size,FIT_LIMIT));}
}
pub(crate) fn unit(n:f64)->bool{(0.0..=1.).contains(&n)}
pub fn seed(s:&str)->Result<Option<u32>>{
    let s=s.trim();
    if s.is_empty(){return Ok(None)}
    if s.len()<=10&&s.bytes().all(|v|v.is_ascii_digit())&&let Ok(n)=s.parse::<u32>(){return Ok(Some(n));}
    Err("种子须为 0 到 4294967295 之间的整数".into())
}
/// Search the two lattice heights closest to each possible width. Permit
/// a small ratio error to use more of the available pixel budget.
pub fn fit([width,height]:[u32;2],limit:u32)->[u32;2]{
    if width==0||height==0{return [64,64];}
    let cells=limit.clamp(4096,MAX_PIXELS)/4096;
    let ratio=f64::from(width)/f64::from(height);
    let mut closest=f64::INFINITY;
    let mut choices=Vec::with_capacity(512);
    for w in 1..=cells.min(256){
        let y=f64::from(w)/ratio;
        for h in [y.floor() as u32,y.ceil() as u32]{
            if !(1..=256).contains(&h)||w*h>cells{continue;}
            let diff=((f64::from(w)/f64::from(h))/ratio).ln().abs();
            closest=closest.min(diff);
            choices.push((w*h,diff,[w*64,h*64]));
        }
    }
    choices.into_iter().filter(|(_,e,_)|*e<=closest+0.03)
        .max_by(|a,b|a.0.cmp(&b.0).then_with(||b.1.total_cmp(&a.1)).then_with(||b.2[0].cmp(&a.2[0])))
        .map_or([64,64],|(_,_,s)|s)
}
pub fn merge(parts:&[&str])->String{
    let mut seen=BTreeSet::new();
    parts.iter().flat_map(|v|v.split(',')).map(str::trim)
        .filter(|t|!t.is_empty()&&seen.insert(t.to_lowercase())).collect::<Vec<_>>().join(", ")
}
pub fn inside([x,y,w,h]:Area,[a,b]:[u32;2])->bool{
    x>=0&&y>=0&&w>0&&h>0&&x.checked_add(w).is_some_and(|n|n as u32<=a)&&y.checked_add(h).is_some_and(|n|n as u32<=b)
}
pub fn padded(area:Area,size:[u32;2],border:i32)->Result<Area>{
    if !inside(area,size)||border<0||size.iter().any(|&n|n>i32::MAX as u32){return Err(SIZE_ERROR.into());}
    let [x,y,w,h]=area;
    let [a,b]=size;
    let l=x.saturating_sub(border).max(0);
    let t=y.saturating_sub(border).max(0);
    Ok([l,t,(x+w).saturating_add(border).min(a as i32)-l,(y+h).saturating_add(border).min(b as i32)-t])
}
pub fn grid(size:[u32;2],cols:u32,rows:u32,params:&Params)->Result<Vec<Frame>>{
    if cols==0||rows==0||cols>size[0]||rows>size[1]||cols.saturating_mul(rows)>128||size.iter().any(|&n|n>i32::MAX as u32){
        return Err("每个区域至少一个像素，网格最多 128 个区域".into());
    }
    let bound=|a:u32,k:u32,n:u32|(u64::from(a)*u64::from(k)/u64::from(n))as i32;
    let mut out=Vec::with_capacity((rows*cols)as usize);
    for y in 0..rows{
        for x in 0..cols{
            let a=bound(size[0],x,cols);let b=bound(size[1],y,rows);
            let mut f=Frame::new([a,b,bound(size[0],x+1,cols)-a,bound(size[1],y+1,rows)-b]);
            f.name=format!("区域 {}",out.len()+1);f.strength=params.strength;f.noise=params.noise;
            f.color=["#b7172d","#177a91","#844fbe","#c66d24","#18784d","#595bc5"][out.len()%6].into();
            out.push(f);
        }
    }
    Ok(out)
}

/// An immutable target and snapshot of drawing parameters. No authentication
/// material, source document or payload survives in a queued plan.
#[derive(Clone,Serialize,Deserialize)]
pub struct Plan{
    pub params:Params,pub seed:u32,pub noise_seed:u32,
    pub area:Option<Area>,pub canvas:[u32;2],pub region:Option<String>,
    pub selection:bool,pub frame_mask:bool,pub frame_fade:u32,
}
impl Plan{
    pub fn build(g:&Params,size:[u32;2],selection:Option<Area>,frame:Option<&Frame>,index:u32)->Result<Self>{
        if size.iter().any(|&n|n==0||n>i32::MAX as u32){return Err(SIZE_ERROR.into());}
        let mut p=g.clone();
        p.check_bounds()?;
        let full=[0,0,size[0]as i32,size[1]as i32];
        let region=p.mode==Mode::Refine||p.mode==Mode::Text&&p.text_target=="box";
        let mut frame_mask=false;
        let selected=p.needs_selection();
        if selected&&selection.is_none_or(|r|!inside(r,size)){
            return Err("请用选框、套索或选择笔建立有效选区".into());
        }
        let mut frame_fade=0;
        let (area,id)=if region{
            let f=frame.filter(|f|f.enabled).ok_or("请启用并选中一个精修框")?;
            let text=p.mode==Mode::Text;
            if text&&!p.text_box_id.is_empty()&&p.text_box_id!=f.id{return Err("原先的文生图目标已改变".into());}
            let r=padded(f.area,size,if text{0}else{f.overlap})?;
            if !text||p.text_fit{p.set_fit([r[2]as u32,r[3]as u32]);}
            if !text||p.text_box_words{
                let prev=if f.extra["useGlobalPrompt"]==false{""}else{&p.prompt};
                p.prompt=merge(&[prev,&f.prompt]);
                let neg=if f.extra["useGlobalNegative"]==false{""}else{&p.negative};
                p.negative=merge(&[neg,&f.negative]);
            }
            if f.extra["strengthOwn"].as_bool().unwrap_or(f.own){p.strength=f.strength;}
            if f.extra["noiseOwn"].as_bool().unwrap_or(f.own){p.noise=f.noise;}
            if let Some(s)=f.extra["model"].as_str().filter(|s|!s.is_empty()){p.model=s.to_owned();}
            if let Some(s)=f.extra["resultOpacity"].as_f64(){p.result_opacity=s;}
            match f.seed_mode.as_str(){
                "random"=>p.seed.clear(),
                "fixed" if f.seed.trim().is_empty()=>return Err("请填写精修框的固定种子".into()),
                "fixed"=>p.seed=f.seed.clone(),
                _=>{}
            }
            if f.extra["incrementSeed"]==true&&let Some(s)=seed(&p.seed)?{p.seed=s.wrapping_add(index).to_string();}
            if p.rat.is_some()&&let Some(v)=f.extra.get("rat").filter(|v|v.is_object()){
                p.rat=Some(serde_json::from_value(v.clone()).map_err(|_|"框内 Rat Image 参数无法读取")?);
            }
            frame_mask=!text&&f.extra["seamFix"]!=true&&f.mask.as_ref().is_some_and(|m|m.enabled)&&f.extra["maskInpaintLink"]!=false;
            if frame_mask{p.mode=Mode::Inpaint;}
            frame_fade=f.feather.clamp(0,16384)as u32;
            (Some(r),Some(f.id.clone()))
        }else{
            let local=match p.mode{
                Mode::Text=>None,
                Mode::Inpaint if p.focused=>Some(padded(selection.ok_or(SIZE_ERROR)?,size,p.padding)?),
                Mode::Image if p.scope==Scope::Selection=>Some(padded(selection.ok_or(SIZE_ERROR)?,size,p.padding)?),
                Mode::Image if p.scope==Scope::Rect=>Some(padded(p.input_box.ok_or("请框定图生图范围")?.area(),size,0)?),
                _=>Some(full)
            };
            if p.auto_fit&&let Some(r)=local.filter(|_|p.mode==Mode::Inpaint&&p.focused||p.mode==Mode::Image&&p.scope!=Scope::Canvas){
                p.set_fit([r[2]as u32,r[3]as u32]);
            }
            (local,None)
        };
        if p.quality{p.prompt=merge(&[&p.prompt,"masterpiece, best quality, very aesthetic"]);}
        if p.rat.is_none()&&novel::is_v5(&p.model){
            p.schedule="karras".into();
            if p.transparent{p.prompt=merge(&[&p.prompt,"transparent background"]);}
        }
        p.check_bounds()?;
        if p.rat.is_none(){novel::preflight(&p)?;}
        else if let Some(s)=&p.rat{s.preflight(p.width,p.height,if p.mode==Mode::Refine{"image"}else{p.mode.key()},&p.prompt)?;}
        let chosen=match seed(&p.seed)?{
            Some(n)=>n,None=>getrandom::u32().map_err(|_|"无法从系统读取随机数")?
        };
        let noise_seed=if p.mode==Mode::Text{chosen}else{seed(&p.noise_seed)?.unwrap_or(chosen)};
        Ok(Self{params:p,seed:chosen,noise_seed,area,canvas:size,region:id,selection:selected,frame_mask,frame_fade})
    }
    pub fn snapshot(&self)->Result<Value>{
        let mut v=self.params.value()?;
        v["seed"]=json!(self.seed.to_string());
        if self.params.mode!=Mode::Text{v["noiseSeed"]=json!(self.noise_seed.to_string());}
        Ok(v)
    }
    pub fn target(&self)->Area{self.area.unwrap_or([0,0,self.canvas[0]as i32,self.canvas[1]as i32])}
    pub fn uploads_source(&self)->bool{self.params.mode!=Mode::Text}
}
