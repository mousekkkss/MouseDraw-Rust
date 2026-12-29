//! Editable drafts and the non-destructive subset carried by a preset.
use super::*;
use serde::{Deserialize,Serialize};
use serde_json::Value;

mod fraction{
    use super::*;
    pub fn serialize<S:serde::Serializer>(v:&u16,s:S)->Result<S::Ok,S::Error>{s.serialize_f64(f64::from(*v)/65535.)}
    pub fn deserialize<'de,D:serde::Deserializer<'de>>(d:D)->Result<u16,D::Error>{
        let v=f64::deserialize(d)?;
        if !(0.0..=1.).contains(&v){return Err(serde::de::Error::custom("不透明度必须在 0 到 1 之间"))}
        Ok((v*65535.).round()as u16)
    }
}
fn read_style<'de,D:serde::Deserializer<'de>>(d:D)->Result<Style,D::Error>{
    Style::read(Value::deserialize(d)?).map_err(serde::de::Error::custom)
}

#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub(super) struct Draft{
    #[serde(deserialize_with="read_style")]pub style:Style,
    #[serde(with="fraction")]pub fill:u16,
    #[serde(with="fraction")]pub opacity:u16,
    #[serde(with="fx::blend_code")]pub blend:Blend,
}
impl Default for Draft{
    fn default()->Self{Self{style:Style::default(),fill:65535,opacity:65535,blend:Blend::Normal}}
}
impl Draft{
    pub fn read(l:&Layer)->Result<Self,String>{
        if l.locked{return Err("图层已锁定，请先解锁".into())}
        if canvas::effect::adjustment(l){return Err("调整图层请使用调整属性".into())}
        let style=canvas::style::read(l)?.unwrap_or_default();
        Ok(Self{style,fill:l.fill_opacity,opacity:l.opacity,blend:l.blend})
    }
    pub fn portion(&self,part:Part)->Self{
        match part{
            Part::Full=>self.clone(),
            Part::Effects=>Self::default().with_effects(&self.style),
            Part::Blend=>self.clone().with_effects(&Style::default()),
        }
    }
    fn with_effects(mut self,source:&Style)->Self{
        let s=&mut self.style;s.items=source.items.clone();s.enabled=source.enabled;
        s.angle=source.angle;s.altitude=source.altitude;s.effect_scale=source.effect_scale;
        s.backdrop_effects=source.backdrop_effects;self
    }
    pub fn combine(&self,entry:&Preset,stack:bool,link:bool)->Result<Self,String>{
        let other=&entry.draft;
        if entry.part==Part::Blend{return Ok((**other).clone().with_effects(&self.style))}
        if stack{
            let mut next=self.clone();let s=&mut next.style;
            if s.items.len()+other.style.items.len()>fx::MAX_EFFECTS{return Err("叠加后将超过每层 26 个效果的上限".into())}
            for item in other.style.items.iter().rev(){
                let mut p=item.clone();
                scale_step(&mut p,other.style.effect_scale/s.effect_scale,false);
                p.id=s.free_id();s.items.insert(0,p);
            }
            s.enabled=true;return Ok(next)
        }
        let mut next=if entry.part==Part::Effects{self.clone().with_effects(&other.style)}else{(**other).clone()};
        if link{next.style.angle=self.style.angle;next.style.altitude=self.style.altitude;}
        Ok(next)
    }
    pub fn install(&self,doc:&mut Document,id:u64,link:bool)->Result<(),String>{
        let l=doc.layer_mut(id).ok_or("找不到图层")?;
        if l.locked||canvas::effect::adjustment(l){return Err("此图层不可应用样式".into())}
        if self.blend!=l.blend&&l.group{l.passthrough=false;}
        l.opacity=self.opacity;l.fill_opacity=self.fill;l.blend=self.blend;
        let s=&self.style;
        canvas::style::set(l,(s!=&Style::default()).then_some(s))?;
        if link{
            let linked=doc.layers.iter().filter(|l|l.id!=id&&!l.locked&&!doc.ancestors(l.id).any(|p|p.locked))
                .map(|l|l.id).collect::<BTreeSet<_>>();
            for target in doc.layers.iter_mut().filter(|l|linked.contains(&l.id)){
                if let Ok(Some(mut style))=canvas::style::read(target)&&uses_light(&style)
                    &&(style.angle!=s.angle||style.altitude!=s.altitude){
                    style.angle=s.angle;style.altitude=s.altitude;
                    canvas::style::write(target,&style)?;
                }
            }
        }
        Ok(())
    }
}
pub(super) fn scale_step(step:&mut Step,scale:f64,preview:bool){
    step.size=(step.size*scale).clamp(0.,512.);
    step.distance=(step.distance*scale).clamp(0.,2048.);
    step.soften=(step.soften*scale).clamp(0.,64.);
    step.pattern_size=step.pattern_size.map(|v|(v*scale).clamp(1.,512.));
    if preview{
        if let Some(phase)=&mut step.phase{phase.x*=scale;phase.y*=scale;}
        if step.pattern_size.is_none()&&let Some(pattern)=&step.swatch{
            step.pattern_size=Some((pattern.width as f64*scale).clamp(1.,512.));
        }
    }
}
pub(super) fn uses_light(s:&Style)->bool{
    s.items.iter().any(|p|p.global&&matches!(p.kind,fx::Kind::DropShadow|fx::Kind::InnerShadow|fx::Kind::Bevel))
}

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="camelCase")]
pub(super) enum Part{#[default]Full,Effects,Blend}
impl Part{
    pub const ALL:[Self;3]=[Self::Full,Self::Effects,Self::Blend];
    pub fn label(self)->&'static str{match self{Self::Full=>"完整样式",Self::Effects=>"仅效果",Self::Blend=>"仅混合选项"}}
}
#[derive(Clone,Debug,Serialize,Deserialize)]
pub(super) struct Preset{
    #[serde(default)]pub id:String,
    pub name:String,
    #[serde(default)]pub folder:String,
    #[serde(default)]pub part:Part,
    pub draft:Arc<Draft>,
}
pub(super) const HOME:&str="我的样式";
pub(super) const BUILTIN:&str="内置样式";
pub(super) fn text(s:&str,limit:usize)->String{
    s.chars().filter(|c|!c.is_control()&&!matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(limit).collect::<String>().trim().to_owned()
}
pub(super) fn folder(s:&str)->String{
    let value=text(s,48);
    if value.is_empty()||value==BUILTIN{HOME.into()}else{value}
}
impl Preset{
    pub fn new(name:&str,draft:&Draft,part:Part)->Result<Self,String>{
        let name=text(name,64);if name.is_empty(){return Err("请填写样式名称".into())}
        Ok(Self{id:String::new(),name,folder:HOME.into(),part,draft:Arc::new(draft.portion(part))})
    }
    pub fn summary(&self)->String{
        let mut labels=vec![];
        for v in &self.draft.style.items{
            if !labels.contains(&v.kind.name()){labels.push(v.kind.name());}
        }
        if labels.is_empty(){"混合选项".into()}else{labels.join(" · ")}
    }
    pub fn stock(&self)->bool{self.id.starts_with("built.")}
    pub fn validate(&self)->Result<(),String>{
        if text(&self.name,64).is_empty(){return Err("预设缺少名称".into())}
        fx::Program::new(self.draft.style.clone())?;
        Ok(())
    }
}
#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(default)]
pub(super) struct Book{
    pub version:u32,pub revision:u64,pub serial:u64,
    pub rows:Vec<Preset>,pub favorites:BTreeSet<String>,pub defaults:BTreeMap<Kind,Step>,
}
impl Default for Book{
    fn default()->Self{Self{version:1,revision:0,serial:0,rows:vec![],favorites:BTreeSet::new(),defaults:BTreeMap::new()}}
}
impl Book{
    pub fn check(&self)->Result<(),String>{
        if self.version!=1||self.rows.len()>2048||self.favorites.len()>2080{return Err("本机样式库格式无效或超出容量".into())}
        let mut ids=BTreeSet::new();
        for row in &self.rows{
            if !row.id.starts_with("row.")||!ids.insert(&row.id)||row.id.len()>64{return Err("样式库中存在无效编号".into())}
            row.validate()?;
        }
        for (&kind,p)in &self.defaults{
            if p.kind!=kind{return Err("默认样式的类别不匹配".into())}
            p.validate()?;
        }
        Ok(())
    }
    pub fn add(&mut self,mut list:Vec<Preset>,target:&str)->Result<(),String>{
        if list.is_empty(){return Err("请至少选择一个样式".into())}
        if self.rows.len()+list.len()>2048{return Err("本机样式库最多可保存 2048 项".into())}
        let next=self.serial.checked_add(list.len()as u64).ok_or("样式编号超出范围")?;
        for (i,item) in list.iter_mut().enumerate(){
            item.id=format!("row.{}",self.serial+1+i as u64);
            item.folder=folder(target);
        }
        self.serial=next;
        list.append(&mut self.rows);self.rows=list;Ok(())
    }
    pub fn make_step(&self,kind:Kind)->Step{
        let mut step=self.defaults.get(&kind).cloned().unwrap_or_else(||Step::new(kind));step.enabled=true;step
    }
}

#[derive(Clone,Copy,Debug,PartialEq,Eq,Default)]
pub(super) enum Page{#[default]Blend,Presets,Item(usize)}
#[derive(Clone,Debug)]
pub(super) struct Edit{pub draft:Draft,pub page:Page,pub link:bool}
impl Edit{
    pub fn selected(&self)->Option<usize>{
        if let Page::Item(i)=self.page&&i<self.draft.style.items.len(){Some(i)}else{None}
    }
    pub fn insert(&mut self,mut step:Step,index:usize)->Result<(),String>{
        let s=&mut self.draft.style;
        if s.items.len()>=fx::MAX_EFFECTS{return Err("图层最多可添加 26 个效果".into())}
        let i=index.min(s.items.len());step.id=s.free_id();s.items.insert(i,step);s.enabled=true;self.page=Page::Item(i);
        Ok(())
    }
    pub fn reorder(&mut self,from:usize,to:usize){
        let list=&mut self.draft.style.items;
        if from>=list.len()||to>=list.len(){return}
        let item=list.remove(from);list.insert(to,item);self.page=Page::Item(to);
    }
    pub fn remove(&mut self){
        if let Some(i)=self.selected(){
            let items=&mut self.draft.style.items;items.remove(i);
            self.page=if items.is_empty(){Page::Blend}else{Page::Item(i.min(items.len()-1))};
        }
    }
}
pub(super) struct History{
    pub current:Edit,pub start:Edit,pub past:VecDeque<Edit>,pub future:Vec<Edit>,drag:Option<egui::Id>,
}
impl History{
    pub fn new(start:Edit)->Self{Self{current:start.clone(),start,past:VecDeque::new(),future:vec![],drag:None}}
    pub fn push(&mut self,edit:Edit,drag:Option<egui::Id>)->bool{
        if edit.draft==self.current.draft&&edit.link==self.current.link{self.current.page=edit.page;if drag.is_none(){self.drag=None}return false}
        let old=std::mem::replace(&mut self.current,edit);
        if drag.is_none()||drag!=self.drag{
            if self.past.len()>=56{self.past.pop_front();}
            self.past.push_back(old)
        }
        self.drag=drag;self.future.clear();true
    }
    pub fn travel(&mut self,forward:bool)->bool{
        self.drag=None;
        if forward{
            let Some(next)=self.future.pop()else{return false};
            self.past.push_back(std::mem::replace(&mut self.current,next));
        }else{
            let Some(next)=self.past.pop_back()else{return false};
            self.future.push(std::mem::replace(&mut self.current,next));
        }
        true
    }
}
