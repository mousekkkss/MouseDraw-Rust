use super::{Result,atn,engine};
use serde::{Serialize,Deserialize};
use serde_json::{Value,json};
use std::{collections::HashSet,sync::{Arc,atomic::{AtomicU64,Ordering}}};

pub const MAX_SETS:usize=48;
pub const MAX_RECIPES:usize=256;
pub const MAX_STEPS:usize=300;
pub const MAX_FILE:usize=16<<20;
pub const MAX_INPUTS:usize=500;
pub const MAX_SAMPLES:usize=32_768;
pub const COLORS:[&str;9]=["","#cd4147","#e97d2b","#d6a72a","#2a996f","#238bc2","#8355c6","#c04893","#767d8e"];
pub const SPEEDS:[(u16,&str);4]=[(0,"连续"),(180,"逐步"),(750,"暂停 0.75 秒"),(1500,"暂停 1.5 秒")];

fn fresh()->String{
    static NEXT:AtomicU64=AtomicU64::new(0);
    let time=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("a{time:x}_{:x}",NEXT.fetch_add(1,Ordering::Relaxed))
}
pub fn clean(s:&str,default:&str,limit:usize)->String{
    let text:String=s.chars().take(limit).map(|c|if c.is_control()||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'){ ' ' }else{c}).collect();
    if text.trim().is_empty(){default.into()}else{text.trim().to_owned()}
}
pub fn valid_key(s:&str)->bool{
    let s=s.strip_prefix("Ctrl+").unwrap_or(s);
    let s=s.strip_prefix("Alt+").unwrap_or(s);
    let s=s.strip_prefix("Shift+").unwrap_or(s);
    s.strip_prefix('F').is_some_and(|n|!n.starts_with('0')&&n.as_bytes().iter().all(u8::is_ascii_digit)&&matches!(n.parse::<u8>(),Ok(1..=12)))
}
fn on()->bool{true}
#[derive(Clone,Serialize,Deserialize)]
pub struct Step{
    #[serde(default)] pub id:String,
    #[serde(default)] pub name:String,
    #[serde(default="on")] pub enabled:bool,
    #[serde(default)] pub ask:bool,
    pub op:Arc<Value>,
}
impl Step{
    pub fn new(name:&str,op:Value)->Self {
        Self{id:fresh(),name:clean(name,"步骤",120),enabled:engine::supports(&op),ask:false,op:Arc::new(op)}
    }
    pub fn command(name:&str,id:&str)->Self{Self::new(name,json!({"kind":"command","id":id}))}
    pub fn available(&self)->bool{engine::supports(&self.op)}
    pub fn clone_step(&self)->Self{Self{id:fresh(),..self.clone()}}
}
#[derive(Clone,Serialize,Deserialize)]
pub struct Recipe{
    #[serde(default)] pub id:String,
    #[serde(default)] pub name:String,
    #[serde(default)] pub key:String,
    #[serde(default)] pub color:String,
    pub steps:Vec<Step>,
}
impl Recipe{
    pub fn new(name:&str)->Self{Self{id:fresh(),name:clean(name,"新动作",120),key:String::new(),color:String::new(),steps:vec![]}}
    pub fn duplicate(&self)->Self{
        Self{steps:self.steps.iter().map(Step::clone_step).collect(),color:self.color.clone(),..Self::new(&format!("{} 副本",self.name))}
    }
}
#[derive(Clone,Serialize,Deserialize)]
pub struct Set{
    #[serde(default)] pub id:String,
    #[serde(default)] pub name:String,
    pub items:Vec<Recipe>,
}
impl Set{
    pub fn new(name:&str)->Self{Self{id:fresh(),name:clean(name,"动作集",120),items:vec![]}}
}
#[derive(Clone,Serialize,Deserialize)]
pub struct Book {
    pub version:u8,
    pub sets:Vec<Set>,
    #[serde(default)] pub set:String,
    #[serde(default)] pub selected:String,
    #[serde(default)] pub buttons:bool,
    #[serde(default)] pub tools:bool,
    #[serde(default)] pub pace:u16,
}
impl Default for Book{
    fn default()->Self{
        let mut set=Set::new("常用动作");
        let mut edge=Recipe::new("白色外轮廓");
        edge.color=COLORS[5].into();
        edge.steps=vec![
            Step::new("从透明度载入选区",json!({"kind":"selection","source":"layer","mode":"replace"})),
            Step::new("外描边",json!({"kind":"stroke","color":"#ffffff","opacity":1,"width":5,"side":"outside","layer":true})),
            Step::command("取消选择","none")
        ];
        let mut proof=Recipe::new("盖印并检查明度");
        proof.color=COLORS[4].into();
        proof.steps=vec![Step::command("盖印可见图层","stamp"),Step::new("去色",json!({"kind":"auto","id":"desaturate"}))];
        let mut small=Recipe::new("等比缩放到 1920 × 1080 内");
        small.color=COLORS[2].into();
        small.steps.push(Step::new("适合图像",json!({"kind":"resize","mode":"fit","width":1920,"height":1080,"preserveDpi":true})));
        set.items=vec![edge,proof,small];
        Book::one(set)
    }
}
fn unique(id:&mut String,ids:&mut HashSet<String>,copy:bool){
    if copy||!(2..=128).contains(&id.len())||!id.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-'||c==b'_')||!ids.insert(id.clone()){
        loop{*id=fresh();if ids.insert(id.clone()){break;}}
    }
}
// Bound DOM expansion separately from compressed mask and file byte limits.
fn guard(bytes:&[u8])->Result<()>{
    let mut quoted=false;
    let mut escaped=false;
    let mut depth=0usize;
    let mut tokens=0usize;
    for &b in bytes{
        if escaped{escaped=false;continue;}
        match b{
            b'\\' if quoted=>escaped=true,
            b'"'=>quoted=!quoted,
            b'['|b'{' if !quoted=>{depth+=1;tokens+=1;}
            b']'|b'}' if !quoted=>depth=depth.saturating_sub(1),
            b','|b':' if !quoted=>tokens+=1,
            _=>{}
        }
        if depth>48||tokens>1_200_000{return Err("动作结构过于复杂".into());}
    }
    Ok(())
}
impl Book{
    pub fn one(set:Set)->Self{
        Self{version:1,set:set.id.clone(),selected:set.items.first().map(|a|a.id.clone()).unwrap_or_default(),
            sets:vec![set],buttons:false,tools:false,pace:0}
    }
    pub fn index(&self)->usize{self.sets.iter().position(|s|s.id==self.set).unwrap_or(0)}
    pub fn current(&self)->&Set{&self.sets[self.index()]}
    pub fn current_mut(&mut self)->&mut Set{let i=self.index();&mut self.sets[i]}
    pub fn selected(&self)->Option<&Recipe>{self.current().items.iter().find(|a|a.id==self.selected)}
    pub fn selected_mut(&mut self)->Option<&mut Recipe>{
        let i=self.index();self.sets[i].items.iter_mut().find(|a|a.id==self.selected)
    }
    pub fn select(&mut self,set:usize,action:usize){
        if let Some(s)=self.sets.get(set){
            self.set=s.id.clone();
            self.selected=s.items.get(action).or_else(||s.items.first()).map(|a|a.id.clone()).unwrap_or_default();
        }
    }
    pub fn count(&self)->usize{self.sets.iter().map(|s|s.items.len()).sum()}
    pub fn append(&mut self,recipe:Recipe)->Result<()>{
        if self.count()>=MAX_RECIPES{return Err("最多容纳 256 个动作".into());}
        self.selected=recipe.id.clone();self.current_mut().items.push(recipe);Ok(())
    }
    pub fn merge(&mut self,mut imported:Book)->Result<()>{
        if self.sets.len()+imported.sets.len()>MAX_SETS||self.count()+imported.count()>MAX_RECIPES{
            return Err("导入后超过 48 个集或 256 个动作".into())
        }
        let start=self.sets.len();self.sets.append(&mut imported.sets);self.select(start,0);Ok(())
    }
    pub fn unsupported(&self)->usize{
        self.sets.iter().flat_map(|s|&s.items).flat_map(|a|&a.steps).filter(|s|!s.available()).count()
    }
    pub fn read(bytes:&[u8],external:bool)->Result<Self>{
        let bytes=bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        if bytes.len()>MAX_FILE||bytes.is_empty(){return Err("动作文件为空或超过 16 MiB".into());}
        let mut book=if bytes.starts_with(&16u32.to_be_bytes()){
            Book::one(atn::read(bytes)?)
        }else{
            guard(bytes)?;
            serde_json::from_slice::<Book>(bytes).map_err(|e|format!("动作文件格式错误，行 {} 列 {}",e.line(),e.column()))?
        };
        book.check()?;
        let mut ids=HashSet::new();
        let mut keys=HashSet::new();
        for set in &mut book.sets{
            unique(&mut set.id,&mut ids,external);
            set.name=clean(&set.name,"动作集",120);
            for recipe in &mut set.items{
                unique(&mut recipe.id,&mut ids,external);
                recipe.name=clean(&recipe.name,"新动作",120);
                if external||!valid_key(&recipe.key)||!keys.insert(recipe.key.clone()){recipe.key.clear();}
                if !recipe.color.starts_with('#')||recipe.color.len()!=7||!recipe.color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit){recipe.color.clear();}
                for step in &mut recipe.steps{
                    unique(&mut step.id,&mut ids,external);
                    step.name=clean(&step.name,"动作步骤",120);
                    step.enabled&=step.available();
                }
            }
        }
        if !SPEEDS.iter().any(|&(n,_)|n==book.pace){book.pace=0;}
        let sel=book.current().items.iter().position(|a|a.id==book.selected).unwrap_or(0);
        book.select(book.index(),sel);
        if external{book.tools=false;book.buttons=false;book.pace=0;}
        Ok(book)
    }
    fn check(&self)->Result<()>{
        if self.version!=1||self.sets.is_empty()||self.sets.len()>MAX_SETS||self.count()>MAX_RECIPES||
            self.sets.iter().flat_map(|s|&s.items).any(|a|a.steps.len()>MAX_STEPS){
            return Err("需要 v1 动作库，限 48 个动作集、256 个动作、每个动作 300 步".into())
        }
        Ok(())
    }
    pub fn encode(&self)->Result<Vec<u8>>{
        self.check()?;
        struct Limited(Vec<u8>);
        impl std::io::Write for Limited{
            fn write(&mut self,b:&[u8])->std::io::Result<usize>{
                if self.0.len()+b.len()>MAX_FILE{return Err(std::io::Error::other("动作库超过 16 MiB"));}
                self.0.extend_from_slice(b);Ok(b.len())
            }
            fn flush(&mut self)->std::io::Result<()>{Ok(())}
        }
        let mut out=Limited(Vec::new());
        serde_json::to_writer(&mut out,self).map_err(|_|"动作库超过 16 MiB，请减少步骤后再保存")?;
        guard(&out.0)?;
        Ok(out.0)
    }
}
