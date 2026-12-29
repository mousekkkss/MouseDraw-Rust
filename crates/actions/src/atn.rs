//! Bounded ATN v16 reader. Decode enough of descriptors to unambiguously
//! lower a small set of native operations. Aliases, paths and binary payloads
//! are skipped by length and cannot become application requests.
use super::{Result,Recipe,Set,Step,MAX_FILE,MAX_RECIPES,MAX_STEPS,COLORS,clean};
use serde_json::{Value,Map,json};

const BAD:&str="ATN 文件截断、字段无效或超过安全范围";
const UNSUPPORTED:&str="该动作集含 ATN 无法无损导出的步骤，请使用 .mdactions";
struct Input<'a>{bytes:&'a [u8],remaining:usize}
impl<'a> Input<'a>{
    fn take(&mut self,n:usize)->Result<&'a [u8]>{
        let (head,tail)=self.bytes.split_at_checked(n).ok_or(BAD)?;
        self.bytes=tail;Ok(head)
    }
    fn array<const N:usize>(&mut self)->Result<[u8;N]>{self.take(N)?.try_into().map_err(|_|BAD.into())}
    fn flag(&mut self)->Result<bool>{match self.take(1)?[0]{0=>Ok(false),1=>Ok(true),_=>Err(BAD.into())}}
    fn u16(&mut self)->Result<u16>{Ok(u16::from_be_bytes(self.array()?))}
    fn word(&mut self)->Result<u32>{Ok(u32::from_be_bytes(self.array()?))}
    fn count(&mut self,max:usize)->Result<usize>{
        let count=self.word()? as usize;
        if count>max{return Err(BAD.into());}
        Ok(count)
    }
    fn wide(&mut self)->Result<String>{
        let n=self.count(65536)?;
        let data=self.take(n*2)?;
        let raw:Vec<_>=data.chunks_exact(2).map(|p|u16::from_be_bytes([p[0],p[1]])).collect();
        Ok(String::from_utf16(&raw).map_err(|_|BAD)?.trim_end_matches('\0').into())
    }
    fn text(&mut self,id:bool)->Result<String>{
        let len=self.count(if id{2048}else{8192})?;
        let length=if id&&len==0{4}else{len};
        Ok(String::from_utf8_lossy(self.take(length)?).trim_end_matches('\0').into())
    }
    fn class(&mut self)->Result<String>{self.wide()?;self.text(true)}
    fn number(&mut self)->Result<f64>{
        let x=f64::from_be_bytes(self.array()?);
        if !x.is_finite(){return Err(BAD.into());}Ok(x)
    }
    fn reference(&mut self)->Result<Value>{
        let mut out=vec![];
        for _ in 0..self.count(512)?{
            let kind=self.array::<4>()?;
            let class=self.class()?;
            let value=match &kind{
                b"prop"=>json!(self.text(true)?),
                b"Enmr"=>{self.text(true)?;json!(self.text(true)?)}
                b"rele"=>json!(self.word()? as i32),b"Idnt"|b"indx"=>json!(self.word()?),
                b"name"=>json!(self.wide()?),b"Clss"=>Value::Null,
                _=>return Err(BAD.into())
            };
            out.push(json!({"class":class,"value":value}));
        }
        Ok(Value::Array(out))
    }
    fn atom(&mut self,depth:usize)->Result<Value>{
        if depth>24||self.remaining==0{return Err(BAD.into());}
        self.remaining-=1;
        let kind=self.array::<4>()?;
        Ok(match &kind{
            b"bool"=>json!(self.flag()?),b"long"=>json!(self.word()? as i32),
            b"comp"=>json!(i64::from_be_bytes(self.array()?)),b"doub"=>json!(self.number()?),
            b"TEXT"=>json!(self.wide()?),b"type"|b"GlbC"=>json!(self.class()?),
            b"enum"=>{self.text(true)?;json!(self.text(true)?)}
            b"UntF"=>{
                let units=String::from_utf8_lossy(self.take(4)?).into_owned();
                json!({"unit":units,"n":self.number()?})
            }
            b"Objc"|b"GlbO"=>self.descriptor(depth+1)?,
            b"obj "=>self.reference()?,
            b"VlLs"=>{
                let mut list=vec![];
                for _ in 0..self.count(65536)?{list.push(self.atom(depth+1)?);}
                Value::Array(list)
            }
            b"alis"|b"Pth "|b"tdta"=>{let n=self.count(MAX_FILE)?;self.take(n)?;Value::Null}
            b"ObAr"=>{
                self.word()?;self.class()?;
                for _ in 0..self.count(4096)?{
                    self.text(true)?;
                    if self.take(4)?!=b"UnFl"{return Err(BAD.into());}
                    self.take(4)?;
                    let n=self.count(262144)?;
                    self.take(n*8)?;
                }
                Value::Null
            }
            _=>return Err("ATN 包含长度未知的描述符，已停止解析".into()),
        })
    }
    fn descriptor(&mut self,depth:usize)->Result<Value>{
        self.class()?;
        let mut values=Map::new();
        for _ in 0..self.count(32768)?{
            let key=self.text(true)?;
            let value=self.atom(depth)?;
            if values.insert(key,value).is_some(){return Err("ATN 含有重复的参数键".into());}
        }
        Ok(Value::Object(values))
    }
    fn step(&mut self)->Result<Step>{
        self.flag()?;
        let enabled=self.flag()?;
        let ask=self.flag()?;
        self.take(1)?;
        let event=match self.take(4)?{
            b"long"=>String::from_utf8_lossy(self.take(4)?).into_owned(),
            b"TEXT"=>self.text(false)?,
            _=>return Err(BAD.into()),
        };
        let label=self.text(false)?;
        let props=match self.word()?{0=>Value::Null,u32::MAX=>self.descriptor(0)?,_=>return Err(BAD.into())};
        let op=translate(&event,&props).unwrap_or_else(||json!({"kind":"unsupported","event":clean(&event,"ATN",100)}));
        let mut step=Step::new(&clean(&label,event.trim(),120),op);
        step.enabled&=enabled;
        step.ask=ask&&step.available();
        Ok(step)
    }
}
pub(super) fn read(data:&[u8])->Result<Set>{
    let mut input=Input{bytes:data,remaining:196_608};
    if input.word()?!=16{return Err("只支持 ATN 版本 16".into());}
    let mut set=Set::new(&input.wide()?);
    input.flag()?;
    let mut budget=8192usize;
    for _ in 0..input.count(MAX_RECIPES)?{
        input.u16()?;input.flag()?;input.flag()?;
        let tag=input.u16()? as usize;
        let mut recipe=Recipe::new(&input.wide()?);
        recipe.color=COLORS.get(tag).copied().unwrap_or("").into();
        input.flag()?;
        let count=input.count(MAX_STEPS.min(budget))?;
        budget-=count;
        for _ in 0..count{recipe.steps.push(input.step()?);}
        set.items.push(recipe);
    }
    if !input.bytes.is_empty(){return Err(BAD.into());}
    Ok(set)
}
const SIMPLE:&[(&str,&str,&str)]=&[
    ("duplicate","Dplc","duplicate"),("remove","Dlt ","delete"),("viaCopy","CpTL","copyToLayer"),
    ("viaCut","CtTL","cutToLayer"),("flatten","FltI","flattenImage"),("inverse","Invs","inverse"),
    ("copy","copy","copyEvent"),("copyAll","CpyM","copyMerged"),("cut","cut ","cutEvent"),
    ("paste","past","paste"),("pasteInside","PstI","pasteInto"),("pasteOutside","PstO","pasteOutside"),
    ("clip","GrpL","groupEvent"),("release","Ungr","ungroupEvent"),("allLayers","selectAllLayers","selectAllLayers"),
    ("ungroup","ungroupLayersEvent","ungroupLayersEvent"),
];
fn prop<'a>(v:&'a Value,keys:&[&str])->&'a Value{
    keys.iter().find_map(|&k|v.get(k)).unwrap_or(&Value::Null)
}
fn number(value:&Value)->Option<f64>{value.as_f64().or_else(||value["n"].as_f64())}
fn translate(event:&str,p:&Value)->Option<Value>{
    let simple=|id:&str|Some(json!({"kind":"command","id":id}));
    let reference=&p["null"][0];
    let class=reference["class"].as_str().unwrap_or("");
    let target=reference["value"].as_str().unwrap_or("");
    if let Some(&(id,_,_))=SIMPLE.iter().find(|(_,a,b)|*a==event||*b==event){
        if matches!(id,"remove"|"duplicate")&&(!matches!(class,""|"Lyr "|"layer")||!matches!(target,""|"Trgt"|"targetEnum")){return None;}
        return simple(id)
    }
    let filter=|id:&str,values:Vec<f64>|Some(json!({"kind":"filter","output":"pixels","chain":[
        {"id":id,"values":values,"mask":"selection","enabled":true,"opacity":1,"blend":"source-over","fg":"#000000","bg":"#ffffff"}
    ]}));
    match event{
        "Stop"|"stop"=>Some(json!({"kind":"stop","text":clean(prop(p,&["Msge","message"]).as_str().unwrap_or(""),"暂停",640),
            "resume":prop(p,&["Cntn","continue"]).as_bool().unwrap_or(false)})),
        "MrgV"|"mergeVisible"|"MrgL"|"Mrg2"|"mergeLayersNew"|"mergeLayers"=>{
            let visible=matches!(event,"MrgV"|"mergeVisible");
            let stamp=prop(p,&["Dplc","duplicate"]).as_bool().unwrap_or(false);
            simple(match(visible,stamp){(true,true)=>"stamp",(true,false)=>"mergeVisible",(false,true)=>"stampSelected",_=>"merge"})
        }
        "Invr"|"invert"=>filter("invert",vec![]),
        "GsnB"|"gaussianBlur"=>filter("blur",vec![number(prop(p,&["Rds ","radius"]))?]),
        "Thrs"|"thresholdClassEvent"=>filter("threshold",vec![number(prop(p,&["Lvl ","level"]))?]),
        "Pstr"|"posterize"=>filter("poster",vec![number(prop(p,&["Lvls","levels"]))?]),
        "Dstt"|"desaturate"=>Some(json!({"kind":"auto","id":"desaturate"})),
        "Shw "|"show"|"Hd  "|"hide" if matches!(target,""|"Trgt"|"targetEnum")=>
            Some(json!({"kind":"layer","patch":{"visible":matches!(event,"show"|"Shw ")}})),
        "Flip"|"flip" if matches!(class,"Dcmn"|"document"|"")=>match prop(p,&["Axis","axis"]).as_str()?{
            "Hrzn"|"horizontal"=>simple("flipX"),"Vrtc"|"vertical"=>simple("flipY"),_=>None,
        },
        "Rtte"|"rotateEventEnum" if matches!(class,"Dcmn"|"document"|"")=>{
            let angle=number(prop(p,&["Angl","angle"]))?.rem_euclid(360.);
            if angle==90.{simple("right")}else if angle==270.{simple("left")}else if angle==180.{simple("half")}else{None}
        }
        "ImgS"|"imageSize"|"CnvS"|"canvasSize"=>{
            let x=prop(p,&["Wdth","width"]);let y=prop(p,&["Hght","height"]);
            let canvas=matches!(event,"CnvS"|"canvasSize");
            let mode=match x["unit"].as_str().unwrap_or("#Pxl"){
                "#Pxl"=>if canvas{"canvas"}else{"scale"},"#Prc" if !canvas=>"percent",_=>return None
            };
            if x["unit"]!=y["unit"]{return None;}
            Some(json!({"kind":"resize","mode":mode,"width":number(x)?,"height":number(y)?,"preserveDpi":true,
                "relative":prop(p,&["Rltv","relative"]).as_bool().unwrap_or(false)}))
        }
        "slct"|"select" if matches!(class,"Lyr "|"layer")=>match target{
            "Frnt"|"front"=>simple("top"),"Back"|"back"=>simple("bottom"),"Frwr"|"forwardEnum"=>simple("higher"),
            "Bckw"|"backwardEnum"=>simple("lower"),""|"Trgt"|"targetEnum"=>None,
            _=>Some(json!({"kind":"choose","names":[clean(target,"图层",120)]})),
        },
        "setd"|"set" if matches!(class,"Chnl"|"channel")&&matches!(target,"fsel"|"selection")=>match prop(p,&["T   ","to"]).as_str()?{
            "Al  "|"allEnum"=>simple("all"),"None"|"none"=>simple("none"),_=>None,
        },
        _=>None
    }
}

#[derive(Default)]
struct Out(Vec<u8>);
impl Out{
    fn word(&mut self,v:u32){self.0.extend(v.to_be_bytes());}
    fn wide(&mut self,v:&str){
        self.word(v.encode_utf16().count()as u32+1);
        for c in v.encode_utf16(){self.0.extend(c.to_be_bytes());}
        self.0.extend([0,0]);
    }
    fn text(&mut self,v:&str){self.word(v.len()as u32);self.0.extend_from_slice(v.as_bytes());}
    fn id(&mut self,v:&str){
        if v.len()==4{self.word(0);self.0.extend_from_slice(v.as_bytes());}
        else{self.text(v);}
    }
    fn class(&mut self,name:&str){self.wide("");self.id(name);}
    fn step(&mut self,s:&Step)->Result<()>{
        let v=&s.op;
        let kind=v["kind"].as_str().unwrap_or("");
        let id=v["id"].as_str().unwrap_or("");
        let mut desc=Out::default();
        let mut count=0;
        let event=match (kind,id){
            ("command","merge"|"mergeVisible"|"stamp"|"stampSelected")=>{
                if matches!(id,"stamp"|"stampSelected"){
                    desc.id("Dplc");desc.0.extend(b"bool");desc.0.push(1);count=1;
                }
                if matches!(id,"mergeVisible"|"stamp"){"MrgV"}else{"Mrg2"}
            }
            ("command",id)=>{
                if matches!(id,"duplicate"|"remove"){
                    desc.id("null");desc.0.extend(b"obj ");desc.word(1);desc.0.extend(b"Enmr");
                    desc.class("Lyr ");desc.id("Ordn");desc.id("Trgt");count=1;
                }
                SIMPLE.iter().find(|t|t.0==id).map(|t|t.1).ok_or(UNSUPPORTED)?
            }
            ("stop",_)=>{
                desc.id("Msge");desc.0.extend(b"TEXT");desc.wide(&clean(v["text"].as_str().unwrap_or(""),"暂停",640));
                desc.id("Cntn");desc.0.extend(b"bool");desc.0.push(u8::from(v["resume"]!=false));count=2;"Stop"
            }
            ("auto","desaturate")=>"Dstt",
            ("filter",_) if v["output"]=="pixels"&&v["chain"].as_array().is_some_and(|a|a.len()==1)=>{
                let item=&v["chain"][0];
                if item["enabled"]==false||item["opacity"].as_f64().unwrap_or(1.)!=1.||item["mask"]!="selection"||
                    !matches!(item["blend"].as_str(),None|Some("source-over")){return Err(UNSUPPORTED.into());}
                match item["id"].as_str(){
                    Some("invert")=>"Invr",
                    Some("blur")=>{
                        desc.id("Rds ");desc.0.extend(b"UntF#Pxl");
                        desc.0.extend(item["values"][0].as_f64().ok_or(UNSUPPORTED)?.to_be_bytes());count=1;"GsnB"
                    }
                    _=>return Err(UNSUPPORTED.into())
                }
            }
            _=>return Err(UNSUPPORTED.into())
        };
        self.0.extend([0,u8::from(s.enabled),u8::from(s.ask),0]);
        if event.len()==4{self.0.extend(b"long");self.0.extend_from_slice(event.as_bytes());}
        else{self.0.extend(b"TEXT");self.text(event);}
        self.text(&s.name);
        if count==0{self.word(0);}else{self.word(u32::MAX);self.class(event);self.word(count);self.0.append(&mut desc.0);}
        Ok(())
    }
}
pub(super) fn write(set:&Set)->Result<Vec<u8>>{
    let mut out=Out::default();
    if set.items.len()>MAX_RECIPES||set.items.iter().map(|a|a.steps.len()).sum::<usize>()>8192{return Err(BAD.into());}
    out.word(16);out.wide(&set.name);out.0.push(1);out.word(set.items.len()as u32);
    for recipe in &set.items{
        if recipe.steps.len()>MAX_STEPS{return Err(BAD.into());}
        let tag=COLORS.iter().position(|&c|c==recipe.color).unwrap_or(0)as u16;
        out.0.extend([0;4]);out.0.extend(tag.to_be_bytes());out.wide(&recipe.name);out.0.push(1);out.word(recipe.steps.len()as u32);
        for step in &recipe.steps{
            out.step(step)?;
            if out.0.len()>MAX_FILE{return Err(BAD.into());}
        }
    }
    Ok(out.0)
}
