use super::Entry;
use crate::{Check,Result,settings::valid_id,stopped};
use serde_json::Value;
use std::collections::{HashMap,HashSet};

const MAX_RECORDS:usize=32_768;
const MANY:&str="模型目录包含的项目过多，请在 Rat 中缩小范围";
pub(crate) type Names=HashMap<(String,String),String>;

fn text(v:&Value)->&str{v.as_str().unwrap_or("")}
fn array(v:&Value)->&[Value]{v.as_array().map_or(&[],Vec::as_slice)}
fn populated(v:&Value)->bool{
    !v.is_null() && v.as_str()!=Some("") && v.as_array().is_none_or(|a|!a.is_empty())
}
fn clean(s:&str,n:usize)->String{
    if s.len()>2048||s.contains(":/")||s.contains('\\')||s.trim_start().starts_with('/')||s.to_ascii_lowercase().contains("data:"){
        return String::new()
    }
    s.trim().chars().filter(|c|!c.is_control()).take(n).collect()
}
fn relative(v:&Value)->String{
    let s=text(v);
    if s.len()>3072||s.contains("://")||s.contains(['?','#','%']){return String::new()}
    let s=s.replace('\\',"/");
    let lower=s.to_ascii_lowercase();
    if let Some(start)=lower.rfind("/models/"){s[start+8..].into()}
    else if lower.starts_with("models/"){s[7..].into()}
    else{s}
}

fn root(s:&str)->Option<&'static str>{
    Some(match s.to_ascii_lowercase().as_str(){
        "checkpoints"=>"checkpoint",
        "unet"|"diffusion_models"=>"unet",
        "clip"=>"clip",
        "text_encoders"=>"text_encoder",
        "vae"=>"vae",
        "loras"=>"lora",
        "upscale_models"=>"upscale_model",
        "embeddings"=>"embedding",
        "ipadapter"=>"ipadapter",
        "clip_vision"=>"clip_vision",
        _=>return None,
    })
}

struct Identity{
    id:String,
    raw:String,
    kind:&'static str,
    slot:String,
    source:String,
}
fn identity(row:&Value,is_lora:bool)->Option<Identity>{
    if !row.is_object()||row["type"]=="directory"{return None}
    let path=|keys:&[&str]|keys.iter().map(|&key|relative(&row[key])).find(|s|!s.is_empty());
    let full=path(&["fullPath","full_path"]).unwrap_or_default();
    let raw=path(&["relativePath","relative_path"]).or_else(||{
        if full.split_once('/').and_then(|(dir,_)|root(dir)).is_some(){Some(full)}
        else{path(&["path"]).or(Some(full))}
    })?;
    let (source,id,guess)=match raw.split_once('/'){
        Some((dir,id)) if root(dir).is_some()=>(dir,id,root(dir)?),
        _=>("",raw.as_str(),""),
    };
    if !valid_id(id)||!matches!(id.rsplit_once('.')?.1.to_ascii_lowercase().as_str(),"safetensors"|"ckpt"|"pt"|"pth"|"bin"){return None}
    let slot=if is_lora{"lora".into()}else if text(&row["kind"]).is_empty(){guess.into()}else{text(&row["kind"]).to_ascii_lowercase()};
    let kind=match slot.as_str(){
        "checkpoint"|"unet"|"diffusion_model"=>"model",
        "clip"|"text_encoder"=>"clip",
        "vae"=>"vae",
        "lora"=>"lora",
        "embedding"|"clip_vision"|"upscale_model"|"ipadapter"=>"aux",
        _=>return None,
    };
    let mut source=if source.is_empty(){clean(text(&row["sourceGroup"]),48)}else{source.into()};
    if source.is_empty(){source.clone_from(&slot)}
    Some(Identity{id:id.into(),source,kind,slot,raw})
}

struct Row<'a>{
    info:Identity,
    current:&'a Value,
    original:&'a Value,
    removed:bool,
}
impl Row<'_>{
    fn field(&self,key:&str)->&Value{
        for src in [self.current,self.original]{
            if populated(&src[key]){return &src[key]}
            for info in ["civitai","civitaiInfo","civitai_info"]{
                if populated(&src[info][key]){return &src[info][key]}
            }
        }
        &Value::Null
    }
    fn string(&self,key:&str,n:usize)->String{clean(text(self.field(key)),n)}
    fn list(&self,key:&str,n:usize)->Vec<String>{
        let mut out=Vec::new();
        for word in array(self.field(key)).iter().take(n*3){
            let s=clean(text(word),120);
            if !s.is_empty()&&!out.contains(&s){out.push(s)}
            if out.len()==n{break}
        }
        out
    }
    fn number(&self,keys:&[&str])->u64{
        keys.iter().filter_map(|key|{
            let v=self.field(key);
            v.as_u64().or_else(||text(v).parse().ok())
        }).find(|&n|n>0&&n<8_000_000_000_000_000).unwrap_or(0)
    }
    fn export(&self)->Option<(Entry,Option<String>)>{
        let i=&self.info;
        let file=i.id.rsplit('/').next()?.rsplit_once('.')?.0;
        let friendly=file.replace(['_','-']," ").split_whitespace().collect::<Vec<_>>().join(" ");
        let label=self.string("displayName",150);
        let model_name=self.string("modelName",150);
        let name=if label.is_empty() || (i.kind!="lora"&&populated(self.field("fullPath"))){
            clean(&friendly,150)
        }else if !model_name.is_empty() && (matches!(label.to_ascii_lowercase().as_str(),"model"|"checkpoint"|"lora"|"network"|"default"|"main"|"final"|"latest"|"version")
            ||label.trim_start_matches('v').chars().all(|c|c.is_ascii_digit()||c=='.')){
            model_name.clone()
        }else{label.clone()};
        let base=self.string("baseModel",60);
        let mut tags=vec![base.clone()];
        for key in ["compatibilityTags","families","supportedModels"]{tags.extend(self.list(key,16))}
        let (group,family,reason)=classify(i,&base,&tags.join(" ").to_ascii_lowercase())?;
        let image=["cachedPreviewUrl","previewStorageUrl","previewUrl"].into_iter()
            .map(|key|text(self.field(key))).find(|url|super::super::http::local_preview(url)).map(str::to_owned);
        let added=self.number(&["addedAt","lastModified","mtime"]);
        let entry=Entry{
            kind:i.kind.into(),id:i.id.clone(),slot:i.slot.clone(),source:i.source.clone(),
            alias:if name!=label{label}else{String::new()},name,model_name,base,
            group:group.into(),family,reason:reason.into(),preview:image.is_some(),
            words:self.list("trainedWords",32),supported:self.list("supportedModels",10),
            version:self.string("versionName",150),author:self.string("creator",90),branch:self.string("branch",28),
            model_type:self.string("modelType",54),on_demand:self.field("onDemandDownload")==true,
            bytes:self.number(&["sizeBytes","size"]),added:if added<100_000_000_000{added*1000}else{added},
        };
        Some((entry,image))
    }
}

fn exclusion(s:&str)->bool{
    let compact=s.replace(['.','-','_',' '],"");
    ["video","animatediff","minimaxh3","audio","melband","umt5"].iter().any(|s|compact.contains(s))
        || s.split(|c:char|!c.is_ascii_alphanumeric()).any(|word|matches!(word,"wan"|"ltx"|"rife"|"svi"|"i2v"|"t2v"|"v2v")
            ||word.starts_with("wan2")||word.starts_with("ltx2"))
}
fn xl_family(s:&str)->&'static str{
    if s.contains("noob")||s.contains("naixl"){"NoobAI"}
    else if s.contains("pdxl")||s.contains("pony"){"Pony"}
    else if s.contains("illustrious")||s.contains("wainsfw"){"Illustrious"}
    else{"SDXL"}
}
fn classify(i:&Identity,base:&str,tags:&str)->Option<(&'static str,String,&'static str)>{
    let id=i.id.to_ascii_lowercase();
    let folder=id.rsplit_once('/').map_or("",|v|v.0);
    let base_key=base.to_ascii_lowercase().replace(['_',' ','-'],"");
    let starts=|names:&[&str]|names.iter().any(|v|base_key.starts_with(v));
    if exclusion(folder){return None}
    if i.kind=="aux"{
        if exclusion(&id)&&i.slot!="upscale_model"{return None}
        let kind=match i.slot.as_str(){"ipadapter"=>"IP-Adapter","clip_vision"=>"CLIP Vision","upscale_model"=>"超分模型",_=>"Embedding"};
        return Some(("aux",kind.into(),"辅助资源不能用作静态图模型"))
    }
    if exclusion(tags)||(exclusion(&id)&&!starts(&["pony","illustrious","noobai","sdxl","anima"])){return None}
    let info=format!("{tags} {folder}");
    let info_clean=info.replace(['_','-',' '],"");
    if ["sd1.5","sd15","sd14","sd1.4"].iter().any(|s|info_clean.contains(s)){
        return Some(("other","SD 1.5".into(),"此版本不支持 SD 1.x 工作流"))
    }
    let image_id=id.replace(['_','-',' '],"");
    if (info_clean.contains("qwenimage")||image_id.contains("qwenimage"))&&!folder.split('/').any(|dir|dir=="anima"){
        let valid=match i.kind{
            "lora"=>true,
            "clip"=>image_id.contains("qwen3vl8b"),
            _=>id.contains("2.1")||id.contains("2_1")||id.contains("noctqa"),
        };
        return Some(if valid{("qwen","Qwen Image".into(),"")}else{("other","Qwen Image".into(),"需匹配 Qwen Image 2.1 组件")})
    }
    let anima=|s:&str|s.split(|c:char|!c.is_ascii_alphanumeric()).any(|v|v=="anima");
    if anima(&info)||(folder.is_empty()&&base.is_empty()&&anima(&id)){
        let reason=if i.slot=="checkpoint"{"请先在 Rat 中移至 Anima 模型目录"}else{""};
        return Some(("anima","Anima".into(),reason))
    }
    if matches!(i.kind,"model"|"lora")&&!base.is_empty()
        &&!starts(&["other","unknown","stablediffusion","sdxl","pony","pdxl","noob","illustrious"]){
        return Some(("other",base.into(),"暂无兼容的静态图工作流"))
    }
    if i.slot=="checkpoint" || (i.kind=="lora"&&["sdxl","stablediffusion","pony","pdxl","noob","illustrious"].iter().any(|s|info_clean.contains(s))){
        let family=xl_family(&base_key);
        return Some(("xl",if family=="SDXL"{xl_family(&format!("{tags} {id}"))}else{family}.into(),""))
    }
    Some(("other",if base.is_empty(){"未标注".into()}else{base.into()},"不适用于当前工作流"))
}

#[derive(Default,PartialEq)]
pub(crate) struct Scan{
    pub current:bool,
    pub items:Vec<Entry>,
    pub paths:Names,
    pub blocked:HashSet<String>,
}
impl Scan{
    pub fn allowed(&self,kind:&str,id:&str)->bool{
        let lower=id.to_lowercase();
        !self.blocked.contains(&format!("{kind}:{lower}"))
    }
}

pub(crate) fn collect(cache:&Value,models:&Value,loras:&Value,cancel:Check<'_>)->Result<Scan>{
    let live=cache["catalog"]["entries"].as_array().or_else(||cache["entries"].as_array());
    if live.is_none()&&(!models.is_array()||!loras.is_array()){
        return Err("暂时无法同步本机模型目录".into())
    }
    let mut scan=Scan{current:live.is_some(),..Default::default()};
    let mut removed=HashSet::new();
    for value in [cache,&cache["catalog"]]{
        for key in array(&value["deletedModelKeys"]){
            removed.insert(relative(key).to_lowercase());
        }
        for row in array(&value["deletedModelEntries"]){
            for key in ["relativePath","path","fullPath","key"]{
                if row[key].is_string(){removed.insert(relative(&row[key]).to_lowercase());}
            }
        }
        if removed.len()>MAX_RECORDS{return Err(MANY.into())}
    }
    let mut rows=HashMap::<String,Row>::new();
    let mut order=Vec::new();
    let mut visited=0usize;
    for (list,is_lora,current) in [(array(models),false,false),(array(loras),true,false),(live.map_or(&[][..],Vec::as_slice),false,true)]{
        if list.len()>MAX_RECORDS{return Err(MANY.into())}
        for row in list{
            visited+=1;
            if visited.is_multiple_of(128){stopped(cancel)?}
            let Some(info)=identity(row,is_lora)else{continue};
            let key=format!("{}:{}",info.kind,info.id.to_lowercase());
            if ["deleted","disabled","locked","accessDenied"].iter().any(|&s|row[s]==true)||row["allowed"]==false{
                rows.remove(&key);
                scan.blocked.insert(key);
                continue
            }
            if scan.blocked.contains(&key){continue}
            let deleted=!current&&[key.as_str(),&info.raw,&info.id,info.id.rsplit('/').next().unwrap_or_default()]
                .iter().any(|v|removed.contains(&v.to_lowercase()));
            if let Some(old)=rows.get_mut(&key){
                old.current=row;
                old.info=info;
                old.removed=deleted;
            }else{
                if order.len()>=MAX_RECORDS{return Err(MANY.into())}
                order.push(key.clone());
                rows.insert(key,Row{info,current:row,original:row,removed:deleted});
            }
        }
    }
    for (i,key) in order.into_iter().enumerate(){
        if i.is_multiple_of(128){stopped(cancel)?}
        if let Some(row)=rows.remove(&key){
            if row.removed{scan.blocked.insert(key);continue}
            if let Some((entry,path))=row.export(){
                if let Some(path)=path{scan.paths.insert((entry.kind.clone(),entry.id.clone()),path);}
                scan.items.push(entry);
            }else{scan.blocked.insert(key);}
        }
    }
    Ok(scan)
}
