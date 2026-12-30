use super::{LocalImages,Result,Recipe,Step,MAX_STEPS};
use mousedraw_canvas::{Blend,Color,Document,Editor,Layer,Selection,Tiles,rgba16,tiles::BYTES};
use mousedraw_edits::{self as edits,Pass,Work};
use mousedraw_workset::Context;
use serde_json::Value;
use std::sync::Arc;

mod layers;
mod masks;
mod imaging;
mod gradient;
mod ink;
pub use masks::store_mask;

#[derive(Clone,Copy)]
pub struct Colors{pub fg:Color,pub bg:Color}
impl Default for Colors{
    fn default()->Self{Self{fg:[0,0,0,65535],bg:[65535;4]}}
}

#[derive(Debug,Clone,Copy,PartialEq,Eq)]
pub enum Pause{Prompt,Delay,Complete}

/// The source snapshot is never mutated. History belongs to the caller and
/// receives a single entry only after a successful, still-current result.
pub struct Playback{
    source:Document,
    doc:Document,
    recipe:Recipe,
    index:usize,
    end:usize,
    rows:Vec<u64>,
    clip:Option<edits::Clipboard>,
    previous:Option<Selection>,
    colors:Colors,
    ran:bool,
    images:LocalImages,
}

pub fn run(doc:Document,recipe:Recipe,colors:Colors,budget:usize,ctx:&Context)->Result<Document>{
    run_with_images(doc,recipe,colors,budget,ctx,&mut LocalImages::default())
}

pub(crate) fn run_with_images(doc:Document,recipe:Recipe,colors:Colors,budget:usize,
    ctx:&Context,images:&mut LocalImages)->Result<Document>{
    let mut p=Playback::new(doc,recipe,colors,0,false)?;
    p.set_images(std::mem::take(images));
    let result=p.advance(ctx,budget,false,false,true);
    *images=std::mem::take(&mut p.images);
    result?;
    p.finish()
}

impl Playback{
    pub fn new(doc:Document,recipe:Recipe,colors:Colors,start:usize,single:bool)->Result<Self>{
        doc.validate()?;
        if recipe.steps.len()>MAX_STEPS||start>=recipe.steps.len(){return Err("请选择包含可执行步骤的动作".into());}
        let end=if single{start+1}else{recipe.steps.len()};
        let rows=vec![doc.active];
        Ok(Self{source:doc.clone(),doc,recipe,index:start,end,rows,clip:None,previous:None,colors,ran:false,images:LocalImages::default()})
    }
    pub fn set_images(&mut self,images:LocalImages){self.images=images;}
    pub fn set_rows(&mut self,ids:&[u64]){
        if ids.contains(&self.doc.active)&&ids.len()<=self.doc.layers.len(){
            self.rows=self.doc.layers.iter().filter(|l|ids.contains(&l.id)).map(|l|l.id).collect();
        }
    }
    pub fn rows(&self)->&[u64]{&self.rows}
    pub fn step(&self)->Option<&Step>{self.recipe.steps.get(self.index)}
    pub fn step_mut(&mut self)->Option<&mut Step>{self.recipe.steps.get_mut(self.index)}
    pub fn position(&self)->(usize,usize){(self.index,self.end)}
    pub fn preview(&self)->&Document{&self.doc}
    pub fn finish(self)->Result<Document>{
        if self.index!=self.end||!self.ran{return Err("没有完成可执行的步骤".into());}
        self.doc.validate()?;
        Ok(self.doc)
    }
    fn retained(&self)->usize{
        // Arc-backed pages shared with the original consume no job allocation.
        let mut bytes=self.clip.as_ref().map_or(0,|c|c.pixels.len()*BYTES);
        bytes=bytes.saturating_add(self.previous.as_ref().map_or(0,Selection::bytes));
        if let Some(s)=&self.doc.selection&&self.source.selection.as_ref().is_none_or(|o|!o.same(s)){
            bytes=bytes.saturating_add(s.bytes());
        }
        for (key,value) in &self.doc.assets{
            if self.source.assets.get(key).is_none_or(|old|!Arc::ptr_eq(old,value)){
                bytes=bytes.saturating_add(value.len());
            }
        }
        for (key,value) in &self.doc.metadata{
            if self.source.metadata.get(key).is_none_or(|old|!Arc::ptr_eq(old,value)){
                bytes=bytes.saturating_add(value.len());
            }
        }
        let charge=|cur:&Tiles,old:Option<&Tiles>|{
            let count=cur.iter().filter(|(key,t)|!old.and_then(|o|o.tile(*key)).is_some_and(|p|Arc::ptr_eq(p,t))).count();
            count.saturating_mul(BYTES+96)
        };
        for l in &self.doc.layers{
            let old=self.source.layer(l.id);
            for (key,value) in &l.metadata{
                if old.and_then(|o|o.metadata.get(key)).is_none_or(|prior|!Arc::ptr_eq(prior,value)){
                    bytes=bytes.saturating_add(value.len());
                }
            }
            bytes=bytes.saturating_add(charge(&l.pixels,old.map(|o|&o.pixels)));
            if let Some(t)=&l.mask{bytes=bytes.saturating_add(charge(t,old.and_then(|o|o.mask.as_ref())));}
        }
        for (key,t) in &self.doc.planes{bytes=bytes.saturating_add(charge(t,self.source.planes.get(key)));}
        bytes
    }
    /// A prompt never holds a worker. Resume with confirm=true only for the
    /// currently displayed step. Batch skips prompts and uses stored values.
    pub fn advance(&mut self,ctx:&Context,budget:usize,paced:bool,mut confirm:bool,batch:bool)->Result<Pause>{
        while self.index<self.end{
            ctx.checkpoint()?;
            let step=&self.recipe.steps[self.index];
            if !step.enabled{self.index+=1;continue;}
            let op=step.op.clone();
            let stop=field(&op,"kind")=="stop";
            if !batch&&!confirm&&(step.ask||stop){return Ok(Pause::Prompt);}
            confirm=false;
            if stop{
                if !flag(&op,"resume",true){
                    if batch{return Err(format!("步骤 {} 要求手动停止",self.index+1));}
                    self.index=self.end;break;
                }
            }else{
                let allowed=budget.checked_sub(self.retained()).ok_or("动作的累计更改超出本次内存预算")?;
                let label=step.name.clone();
                if let Err(reason)=self.apply(&op,ctx,allowed){
                    return Err(format!("第 {} 步「{}」未完成，{}",self.index+1,label,reason));
                }
                self.doc.validate()?;
                if self.retained()>budget{return Err("动作的累计更改超出本次内存预算".into());}
                self.ran=true;
            }
            self.index+=1;
            if paced&&self.index<self.end{return Ok(Pause::Delay);}
        }
        ctx.checkpoint()?;
        if !self.ran{return Err("动作中没有可执行步骤".into());}
        Ok(Pause::Complete)
    }
    fn apply(&mut self,op:&Value,ctx:&Context,budget:usize)->Result<()>{
        if !supports(op){return Err("该操作尚不受支持".into());}
        let mut work=Work::new(ctx,budget);
        let active=self.doc.active;
        let old=self.doc.selection.clone();
        match field(op,"kind"){
            "command"=>self.simple(field(op,"id"),ctx,&mut work)?,
            "choose"|"layer"|"new"|"group"=>self.layers(op,&mut work)?,
            "selection"|"saveSelection"|"region"|"moveSelection"|"modify"|"stroke"|"match"=>self.selection(op,ctx,budget)?,
            "fill"=>{
                let pass=Pass{opacity:unit(op,"opacity")?,blend:blend(op)?,preserve_alpha:flag(op,"preserve",false),..Pass::solid(color(op)?)};
                if flag(op,"layer",false){edits::insert_layer(&mut self.doc,Layer::empty(0,"填充"))?;}
                edits::fill(&mut self.doc,pass,&mut work)?;
            }
            "auto"|"tone"|"filter"|"resize"|"crop"|"trim"|"matrix"|"transform"|"depth"|"scaleContent"=>imaging::apply(&mut self.doc,op,self.colors,&self.rows,ctx,budget)?,
            "paint"|"paintLocal"=>ink::paint(&mut self.doc,op,ctx,budget,&mut self.images)?,
            "gradient"=>gradient::replay(&mut self.doc,op,&mut work)?,
            "bucket"=>{
                use serde::Deserialize;
                let mut request=edits::bucket::Request::deserialize(&op["request"]).map_err(|_|"油漆桶参数版本不兼容")?;
                request.retarget(self.doc.dimensions())?;
                edits::bucket::fill(&mut self.doc,&request,&self.rows,&mut work)?;
            }
            _=>return Err("未知动作类型".into()),
        }
        if self.doc.dimensions()!=old.as_ref().map_or(self.doc.dimensions(),Selection::size){
            self.previous=None;
        }else if let Some(old)=old&&self.doc.selection.as_ref().is_none_or(|s|!s.same(&old)){
            self.previous=Some(old);
        }
        if self.doc.active!=active&&field(op,"kind")!="choose"{self.rows=vec![self.doc.active];}
        self.rows.retain(|id|self.doc.layer(*id).is_some());
        if self.rows.is_empty(){self.rows.push(self.doc.active);}
        Ok(())
    }
}

fn editor(doc:&mut Document,f:impl FnOnce(&mut Editor)->Result<()>)->Result<()>{
    let mut edit=Editor::new(doc.clone());
    edit.set_history_limit(0,1);
    f(&mut edit)?;
    *doc=edit.doc().clone();
    Ok(())
}

fn field<'a>(v:&'a Value,key:&str)->&'a str{v[key].as_str().unwrap_or("")}
fn flag(v:&Value,key:&str,default:bool)->bool{v[key].as_bool().unwrap_or(default)}
fn num(v:&Value,key:&str,min:f64,max:f64)->Result<f64>{
    v[key].as_f64().filter(|n|n.is_finite()&&(min..=max).contains(n)).ok_or_else(||format!("参数 {key} 超出范围"))
}
fn unit(v:&Value,key:&str)->Result<u16>{
    if v[key].is_null(){return Ok(65535);}
    Ok((num(v,key,0.,1.)?*65535.).round() as u16)
}
fn hex(v:&str)->Result<Color>{
    let code=v.strip_prefix('#').filter(|s|s.len()==6).ok_or("颜色格式无效")?;
    let n=u32::from_str_radix(code,16).map_err(|_|"颜色格式无效")?;
    Ok(rgba16([(n>>16)as u8,(n>>8)as u8,n as u8,255]))
}
fn color(v:&Value)->Result<Color>{
    if !v["rgba16"].is_null(){
        return serde_json::from_value(v["rgba16"].clone()).map_err(|_|"16 位颜色无效".into())
    }
    hex(field(v,"color"))
}
fn blend(v:&Value)->Result<Blend>{
    if v["blend"].is_null(){return Ok(Blend::Normal);}
    Blend::from_code(field(v,"blend")).ok_or_else(||"不支持的混合模式".into())
}
fn target(d:&Document,t:&Value)->Result<u64>{
    if !field(t,"name").is_empty(){
        let name=field(t,"name");
        let mut matches=d.layers.iter().rev().filter(|l|l.name==name&&l.group==flag(t,"group",false));
        let id=matches.next().ok_or("未找到指定名称的图层")?.id;
        if flag(t,"unique",false)&&matches.next().is_some(){return Err("存在同名图层，请先重命名".into());}
        return Ok(id);
    }
    let offset=t["offset"].as_i64().unwrap_or(0);
    let i=d.active_index().ok_or("活动图层无效")?;
    let k=(i as i64).checked_add(offset).and_then(|n|usize::try_from(n).ok()).ok_or("图层偏移超出范围")?;
    d.layers.get(k).map(|l|l.id).ok_or_else(||"图层偏移超出范围".into())
}
pub(crate) fn supports(v:&Value)->bool{
    match field(v,"kind"){
        "command"=>matches!(field(v,"id"),
            "duplicate"|"viaCopy"|"viaCut"|"remove"|"merge"|"mergeVisible"|"stamp"|"stampSelected"|"flatten"|"link"|"linked"|"ungroup"|"allLayers"|
            "higher"|"lower"|"top"|"bottom"|"moveUp"|"moveDown"|"front"|"back"|"bake"|"mergeStack"|"releaseStack"|"clip"|"release"|
            "maskAdd"|"maskHide"|"maskApply"|"maskDelete"|"maskToggle"|"maskInvert"|"maskLuma"|"useMask"|"useLayer"|
            "all"|"none"|"inverse"|"reselect"|"clear"|"clearLayer"|"clearOutside"|"foreground"|"background"|"collapseGroups"|"expandGroups"|
            "cropSelection"|"flipX"|"flipY"|"left"|"right"|"half"|"copy"|"copyAll"|"cut"|"paste"|"pasteInside"|"pasteOutside"),
        "layer"|"new"=>["text","gradient","vector"].iter().all(|k|v[*k].is_null())&&v["patch"].as_object().is_some_and(|p|p.keys().all(|k|matches!(k.as_str(),
            "name"|"opacity"|"fillOpacity"|"visible"|"locked"|"positionLock"|"pixelLock"|"alphaLock"|"clip"|"maskLinked"|"maskEnabled"|"maskDensity"|"maskFeather"|"blend"|"collapsed"|"adjustment"|"colorTag"|"tag"))),
        "paint"|"paintLocal"=>ink::supports(v),
        "crop"=>matches!(field(v,"mode"),"crop"|"canvas"|"straighten"|"perspective"),
        "bucket"=>v["request"]["points"].as_array().is_some_and(|a|(1..=edits::bucket::MAX_POINTS).contains(&a.len())),
        "stop"|"choose"|"group"|"auto"|"tone"|"filter"|"selection"|"saveSelection"|"region"|"modify"|"match"|"moveSelection"|
        "fill"|"stroke"|"resize"|"matrix"|"transform"|"trim"|"depth"|"scaleContent"|"gradient"=>true,
        _=>false,
    }
}
