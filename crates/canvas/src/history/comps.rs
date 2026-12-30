//! Stable layer references and display properties. A comp shares the live
//! layer contents. Snapshots and undo are deliberately separate mechanisms.
use crate::{Blend,Layer,Document,LayerId,effect};
use serde::{Serialize,Deserialize};
use serde_json::{Value,json};
use std::{collections::{BTreeMap,BTreeSet},sync::Arc};

pub type Result<T>=std::result::Result<T,String>;
pub const MAX:usize=256;
const INVALID:&str="图层复合信息损坏，未更改现有工程";
const LARGE:&str="图层复合或扩展目录过大";
const GONE:&str="找不到图层复合，请重新选择";
const ROOT:&str="mds1.root";
const STATE:&str="mouseDrawRustV1";
const ROW:&str=effect::OLD_ROW;
mod identity;
pub use identity::{layer_key,layout_aliases};
pub(crate) use identity::{assign_copies,retire};

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Serialize,Deserialize)]
#[serde(default)]
pub struct Flags{
    pub visibility:bool,pub position:bool,pub appearance:bool,pub objects:bool,
}
impl Flags{
    pub const ALL:Self=Self{visibility:true,position:true,appearance:true,objects:true};
    pub fn any(self)->bool{self.visibility||self.position||self.appearance||self.objects}
}
#[derive(Clone,Copy,Default,Debug,PartialEq,Serialize,Deserialize)]
pub struct Point{pub x:f64,pub y:f64}
impl Point{
    pub fn valid(self)->bool{self.x.abs()<=1e7&&self.y.abs()<=1e7}
    pub fn shifted(self,x:f64,y:f64)->Self{Self{x:self.x+x,y:self.y+y}}
    fn map(self,[a,b,c,d]:[f64;4])->Self{Self{x:self.x*a+self.y*c,y:self.x*b+self.y*d}}
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(rename_all="camelCase",default)]
pub struct Look{
    pub opacity:f64,pub blend:String,
    #[serde(skip_serializing_if="Option::is_none")] pub fill:Option<f64>,
    #[serde(skip_serializing_if="Option::is_none")] pub clip:Option<bool>,
    #[serde(skip_serializing_if="Option::is_none")] pub mask:Option<bool>,
    #[serde(skip_serializing_if="Option::is_none")] pub density:Option<f64>,
    #[serde(skip_serializing_if="Option::is_none")] pub feather:Option<f64>,
    #[serde(skip_serializing_if="Option::is_none")] pub vector:Option<bool>,
    #[serde(skip_serializing_if="Option::is_none")] pub vector_density:Option<f64>,
    #[serde(skip_serializing_if="Option::is_none")] pub vector_feather:Option<f64>,
    #[serde(skip_serializing_if="Option::is_none")] pub style:Option<Value>,
}
impl Default for Look{
    fn default()->Self{
        Self{opacity:1.,blend:Blend::Normal.code().into(),fill:None,clip:None,mask:None,density:None,
            feather:None,vector:None,vector_density:None,vector_feather:None,style:None}
    }
}
#[derive(Clone,Debug,Default,PartialEq,Serialize,Deserialize)]
#[serde(rename_all="camelCase")]
pub struct Row{
    pub id:String,
    #[serde(skip_serializing_if="Option::is_none")] pub visible:Option<bool>,
    #[serde(skip_serializing_if="Option::is_none")] pub at:Option<Point>,
    #[serde(skip_serializing_if="Option::is_none")] pub mask_at:Option<Point>,
    #[serde(skip_serializing_if="Option::is_none")] pub look:Option<Look>,
    /// -1 means to show the source exactly as last saved.
    #[serde(skip_serializing_if="Option::is_none")] pub variant:Option<i32>,
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Comp{
    pub id:i32,pub name:String,
    #[serde(default)] pub comment:String,
    pub capture:Flags,pub rows:Vec<Row>,
}
#[derive(Clone,Debug,Default,PartialEq,Serialize,Deserialize)]
pub struct Book{
    #[serde(skip_serializing_if="Option::is_none")] pub active:Option<i32>,
    pub items:Vec<Comp>,
}
fn unpack(raw:Option<&Arc<str>>,max:usize)->Result<Value>{
    match raw{
        None=>Ok(json!({})),
        Some(raw)if raw.len()>max=>Err(LARGE.into()),
        Some(raw)=>serde_json::from_str::<Value>(raw).ok().filter(Value::is_object).ok_or_else(||INVALID.into()),
    }
}
fn pack(v:&Value,max:usize)->Result<Arc<str>>{
    let text=serde_json::to_string(v).map_err(|_|INVALID)?;
    if text.len()>max{return Err(LARGE.into());}
    Ok(text.into())
}
fn data(l:&Layer)->Result<Value>{unpack(l.metadata.get(ROW),8<<20)}
fn store(l:&mut Layer,raw:&Value)->Result<()>{
    l.metadata.insert(ROW.into(),pack(raw,8<<20)?);Ok(())
}
fn unit(n:u16)->f64{f64::from(n)/65535.}
fn channel(n:f64)->u16{(n.clamp(0.,1.)*65535.).round() as u16}
fn point(value:&Value)->Result<Option<Point>>{
    if value.is_null(){return Ok(None);}
    let p:Point=serde_json::from_value(value.clone()).map_err(|_|INVALID)?;
    if !p.valid(){return Err(INVALID.into());}
    Ok(Some(p))
}
pub fn origins(l:&Layer)->Result<[Point;2]>{
    let obj=data(l)?;
    Ok([point(&obj["compOrigin"])?.unwrap_or_default(),point(&obj["maskOrigin"])?.unwrap_or_default()])
}
pub fn set_origins(l:&mut Layer,at:[Point;2])->Result<()>{
    if !at.iter().all(|p|p.valid()){return Err("图层复合位移超出可记录范围".into());}
    let mut obj=data(l)?;
    obj["compOrigin"]=json!(at[0]);
    if l.mask.is_some(){obj["maskOrigin"]=json!(at[1]);}
    else{obj.as_object_mut().ok_or(INVALID)?.remove("maskOrigin");}
    store(l,&obj)
}
fn owner(obj:&Value)->Option<LayerId>{
    obj[STATE]["id"].as_str().and_then(|s|s.parse().ok())
}
/// An ordinary duplicate inherits metadata. Until it receives a new key, it
/// must never satisfy a reference to the original, even after its deletion.
pub fn references(doc:&Document)->Result<BTreeMap<String,LayerId>>{
    let mut keys=BTreeMap::<String,(bool,LayerId)>::new();
    for l in &doc.layers{
        let obj=data(l)?;
        let Some(id)=obj["id"].as_str().filter(|s|!s.is_empty())else{continue;};
        if id.len()>1024{return Err(INVALID.into());}
        let owner=owner(&obj);
        if owner.is_some_and(|source|source!=l.id){continue;}
        let priority=(owner.is_none(),l.id);
        let best=keys.entry(id.into()).or_insert(priority);
        *best=(*best).min(priority);
    }
    Ok(keys.into_iter().map(|(key,(_,id))|(key,id)).collect())
}
fn bind(doc:&mut Document,book:&Book)->Result<()>{
    let current=references(doc)?;
    let mut used=current.keys().cloned().collect::<BTreeSet<_>>();
    used.extend(book.items.iter().flat_map(|c|c.rows.iter().map(|r|r.id.clone())));
    identity::channels(doc,&mut used)?;
    for l in &mut doc.layers{
        let mut obj=data(l)?;
        if !obj[STATE].is_null()&&!obj[STATE].is_object(){return Err(INVALID.into());}
        if obj["id"].as_str().and_then(|id|current.get(id))!=Some(&l.id){
            obj["id"]=identity::fresh(&mut used,l.id).into();
        }else if owner(&obj)==Some(l.id){continue;}
        obj[STATE]["id"]=l.id.to_string().into();
        store(l,&obj)?;
    }
    Ok(())
}
fn row(l:&Layer,flags:Flags)->Result<Row>{
    let obj=data(l)?;
    let mut r=Row{id:obj["id"].as_str().ok_or(INVALID)?.into(),..Default::default()};
    if flags.visibility{r.visible=Some(l.visible);}
    if flags.position{
        r.at=Some(point(&obj["compOrigin"])?.unwrap_or_default());
        if l.mask.is_some(){r.mask_at=Some(point(&obj["maskOrigin"])?.unwrap_or_default());}
    }
    if flags.objects&&effect::smart(l){
        let smart=unpack(l.metadata.get(effect::SMART),64<<10)?;
        let index=smart["variant"].as_i64().or_else(||obj["smart"]["variant"].as_i64());
        r.variant=Some(i32::try_from(index.unwrap_or(-1)).map_err(|_|INVALID)?);
    }
    if flags.appearance{
        let mut look=Look{opacity:unit(l.opacity),blend:if l.group&&l.passthrough{"pass"}else{l.blend.code()}.into(),
            fill:Some(unit(l.fill_opacity)),clip:Some(l.clip),style:obj.get("style").filter(|v|!v.is_null()).cloned(),
            ..Default::default()};
        if l.mask.is_some(){
            look.mask=Some(l.mask_enabled);
            look.density=Some(unit(l.mask_density));
            look.feather=Some(l.mask_feather());
        }
        if !obj["vectorMask"].is_null(){
            look.vector=Some(obj["vectorMaskEnabled"]!=false);
            look.vector_density=Some(obj["vectorMaskDensity"].as_f64().unwrap_or(1.));
            look.vector_feather=Some(obj["vectorMaskFeather"].as_f64().unwrap_or_default());
        }
        r.look=Some(look);
    }
    Ok(r)
}
impl Look{
    fn validate(&self)->Result<()>{
        if self.blend.len()>80||[self.fill,Some(self.opacity),self.density,self.vector_density].into_iter()
            .flatten().any(|n|!(0.0..=1.).contains(&n))
            ||[self.feather,self.vector_feather].into_iter().flatten().any(|n|!(0.0..=512.).contains(&n))
            ||self.style.as_ref().is_some_and(|v|!v.is_object()||v.to_string().len()>1<<20){return Err(INVALID.into());}
        Ok(())
    }
    /// Vector coverage is rebuilt separately by the path renderer.
    pub fn apply(&self,l:&mut Layer)->Result<()>{
        self.validate()?;
        let mut obj=data(l)?;
        if let Some(style)=&self.style{obj["style"]=style.clone();}
        else{obj.as_object_mut().ok_or(INVALID)?.remove("style");}
        if l.mask.is_some()&&let Some(n)=self.feather{obj["maskFeather"]=n.into();}
        store(l,&obj)?;
        if l.mask.is_some()&&self.feather.is_some(){l.metadata.remove("psd.feather");}
        l.opacity=channel(self.opacity);
        l.passthrough=l.group&&self.blend=="pass";
        l.blend=Blend::from_code(&self.blend).unwrap_or_default();
        if let Some(n)=self.fill{l.fill_opacity=channel(n);}
        if let Some(on)=self.clip{l.clip=on;}
        if l.mask.is_some(){
            if let Some(n)=self.density{l.mask_density=channel(n);}
            if let Some(on)=self.mask{l.mask_enabled=on;}
        }
        Ok(())
    }
}

fn text(raw:&str,limit:usize)->String{raw.trim().chars().take(limit).collect()}
impl Comp{
    fn validate(&self)->Result<()>{
        if self.name.chars().count()>140||self.comment.chars().count()>750||!self.capture.any()
            ||self.rows.len()>1024{return Err(INVALID.into());}
        let mut seen=BTreeSet::new();
        for row in &self.rows{
            if row.id.is_empty()||row.id.len()>1024||!seen.insert(&row.id)
                ||row.variant.is_some_and(|v|v< -1)||[row.at,row.mask_at].into_iter().flatten().any(|v|!v.valid()){
                return Err(INVALID.into());
            }
            if let Some(look)=&row.look{look.validate()?;}
        }
        Ok(())
    }
    pub fn missing(&self,keys:&BTreeMap<String,LayerId>)->usize{
        self.rows.iter().filter(|r|!keys.contains_key(&r.id)).count()
    }
    pub fn capture(doc:&mut Document,book:&Book,id:i32,name:&str,comment:&str,capture:Flags)->Result<Self>{
        if !capture.any(){return Err("请至少选择一项要记录的图层属性".into());}
        let mut next=doc.clone();
        bind(&mut next,book)?;
        let name=if name.trim().is_empty(){"图层复合".into()}else{text(name,140)};
        let rows=next.layers.iter().map(|l|row(l,capture)).collect::<Result<Vec<_>>>()?;
        let item=Self{id,name,comment:text(comment,750),capture,rows};
        item.validate()?;
        *doc=next;
        Ok(item)
    }
}
impl Book{
    fn validate(&self)->Result<()>{
        if self.items.len()>MAX{return Err("每个工程最多保留 256 个图层复合".into());}
        let mut ids=BTreeSet::new();
        for comp in &self.items{
            if comp.id<0||!ids.insert(comp.id){return Err(INVALID.into());}
            comp.validate()?;
        }
        if self.active.is_some_and(|id|!ids.contains(&id)){return Err(INVALID.into());}
        Ok(())
    }
    pub fn load(doc:&Document)->Result<Self>{
        if !present(doc){return Ok(Self::default());}
        let mut root=unpack(doc.metadata.get(ROOT),32<<20)?;
        let Some(raw)=root.get_mut("extra").and_then(|e|e.get_mut("layerComps")).map(Value::take)else{
            return Ok(Self::default());
        };
        if raw.is_null(){return Ok(Self::default());}
        if raw["items"].as_array().is_none_or(|a|a.len()>MAX||a.iter().any(|c|
            c["rows"].as_array().is_none_or(|r|r.len()>1024))){return Err(INVALID.into());}
        let mut book:Book=serde_json::from_value(raw).map_err(|_|INVALID)?;
        book.active=book.active.filter(|id|book.items.iter().any(|v|v.id==*id));
        book.validate()?;
        Ok(book)
    }
    pub fn save(&self,doc:&mut Document)->Result<()>{
        self.validate()?;
        let mut root=unpack(doc.metadata.get(ROOT),32<<20)?;
        if root["extra"].is_null(){root["extra"]=json!({});}
        let extra=root["extra"].as_object_mut().ok_or(INVALID)?;
        if self.items.is_empty(){extra.remove("layerComps");}
        else{extra.insert("layerComps".into(),serde_json::to_value(self).map_err(|_|INVALID)?);}
        doc.metadata.insert(ROOT.into(),pack(&root,32<<20)?);
        Ok(())
    }
    pub fn index(&self,id:i32)->Result<usize>{
        self.items.iter().position(|c|c.id==id).ok_or_else(||GONE.into())
    }
    pub fn find(&self,id:i32)->Result<&Comp>{Ok(&self.items[self.index(id)?])}
    pub fn cycle(&self,forward:bool)->Result<i32>{
        let n=self.items.len();
        if n==0{return Err("请先新建图层复合".into());}
        let i=self.active.and_then(|id|self.index(id).ok());
        let j=if forward{i.map_or(0,|v|(v+1)%n)}else{i.map_or(n-1,|v|(v+n-1)%n)};
        Ok(self.items[j].id)
    }
    fn next(&self)->Result<i32>{
        if self.items.len()>=MAX{return Err("工程已达到 256 个图层复合的上限".into());}
        // Never reuse the first free small integer after a removal. A parent
        // smart object may still refer to the deleted child composition.
        use std::sync::atomic::{AtomicU32,Ordering};
        static NEXT:AtomicU32=AtomicU32::new(1);
        let now=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u32;
        loop{
            let id=((now.wrapping_add(NEXT.fetch_add(1,Ordering::Relaxed)))&0x7fff_ffff) as i32;
            if id>0&&self.index(id).is_err(){return Ok(id);}
        }
    }
    pub fn add(&mut self,doc:&mut Document,name:&str,comment:&str,flags:Flags)->Result<i32>{
        let id=self.next()?;
        let comp=Comp::capture(doc,self,id,name,comment,flags)?;
        self.items.push(comp);
        self.active=Some(id);
        Ok(id)
    }
    /// None refreshes every layer. An empty selection changes comp options,
    /// retaining all properties already recorded under both sets of flags.
    pub fn update(&mut self,doc:&mut Document,id:i32,name:&str,comment:&str,flags:Flags,selected:Option<&[LayerId]>)->Result<()>{
        let index=self.index(id)?;
        let mut next=Comp::capture(doc,self,id,name,comment,flags)?;
        if let Some(selection)=selected{
            let keys=references(doc)?;
            let old=&self.items[index];
            let prior=old.rows.iter().map(|v|(&v.id,v)).collect::<BTreeMap<_,_>>();
            for row in &mut next.rows{
                if keys.get(&row.id).is_some_and(|id|selection.contains(id)){continue;}
                let Some(v)=prior.get(&row.id)else{continue;};
                if flags.visibility&&old.capture.visibility{row.visible=v.visible;}
                if flags.position&&old.capture.position{row.at=v.at;row.mask_at=v.mask_at;}
                if flags.appearance&&old.capture.appearance{row.look.clone_from(&v.look);}
                if flags.objects&&old.capture.objects{row.variant=v.variant;}
            }
        }
        self.items[index]=next;
        Ok(())
    }
    pub fn duplicate(&mut self,id:i32)->Result<i32>{
        let index=self.index(id)?;
        let key=self.next()?;
        let mut copy=self.items[index].clone();
        copy.id=key;
        copy.name=format!("{} 副本",text(&copy.name,137));
        self.items.insert(index+1,copy);
        Ok(key)
    }
    pub fn remove(&mut self,id:i32)->Result<Option<i32>>{
        let index=self.index(id)?;
        self.items.remove(index);
        if self.active==Some(id){self.active=None;}
        Ok(self.items.get(index).or_else(||self.items.last()).map(|v|v.id))
    }
    pub fn reorder(&mut self,id:i32,to:usize)->Result<()>{
        let from=self.index(id)?;
        if to>=self.items.len(){return Err(GONE.into());}
        let c=self.items.remove(from);
        self.items.insert(to,c);
        Ok(())
    }
}
pub fn present(doc:&Document)->bool{
    doc.metadata.get(ROOT).is_some_and(|s|s.contains("\"layerComps\""))
}
/// Canvas-space changes only map displacement vectors. Offsetting the paper
/// under every layer by the same amount must not change comp differences.
pub fn remap(doc:&mut Document,matrix:[f64;4])->Result<()>{
    if !present(doc)||matrix==[1.,0.,0.,1.]{return Ok(());}
    let mut book=Book::load(doc)?;
    let [a,b,c,d]=matrix;
    let scale=(a*d-b*c).abs().sqrt();
    if !scale.is_finite(){return Err(INVALID.into());}
    for r in book.items.iter_mut().flat_map(|c|&mut c.rows){
        r.at=r.at.map(|p|p.map(matrix));
        r.mask_at=r.mask_at.map(|p|p.map(matrix));
        if let Some(look)=&mut r.look{
            let resize=|v:f64|(v*scale).clamp(0.,512.);
            look.feather=look.feather.map(resize);
            look.vector_feather=look.vector_feather.map(resize);
        }
    }
    let mut next=doc.clone();
    for l in &mut next.layers{
        if l.metadata.get(ROW).is_some_and(|s|s.contains("compOrigin")||s.contains("maskOrigin")){
            let points=origins(l)?.map(|p|p.map(matrix));
            set_origins(l,points)?;
        }
    }
    book.save(&mut next)?;
    *doc=next;
    Ok(())
}

pub const EDGE_PREFIX:&str="mousedraw.comp.edge.";
pub mod strips;
/// Exterior pixels are immutable, shared by ordinary layer copies. A stale
/// rectangle must not outlive the last layer that still references it.
pub fn prune(doc:&mut Document){
    if !doc.assets.range(EDGE_PREFIX.to_owned()..).next().is_some_and(|(k,_)|k.starts_with(EDGE_PREFIX)){return;}
    let mut used=BTreeSet::new();
    for layer in &mut doc.layers{
        if layer.mask.is_none(){layer.metadata.remove(&format!("{EDGE_PREFIX}mask"));}
        for (name,id) in &layer.metadata{
            if name.starts_with(EDGE_PREFIX)&&id.len()==66&&let Ok(hash)=serde_json::from_str::<String>(id){
                used.insert(format!("{EDGE_PREFIX}{hash}"));
            }
        }
    }
    doc.assets.retain(|k,_|!k.starts_with(EDGE_PREFIX)||used.contains(k));
}
#[cfg(test)]
mod tests{
    use super::*;
    use crate::{Depth,Editor,Tiles};
    fn doc()->Document{
        let mut d=Document::new(12,15,Depth::Sixteen).unwrap();
        d.metadata.insert(ROOT.into(),r#"{"extra":{"other":[1,5]}}"#.into());
        d.active_mut().metadata.insert(ROW.into(),r#"{"id":"origin","style":{"blur":2},"other":25}"#.into());
        d.active_mut().mask=Some(Tiles::default());
        d.active_mut().mask_density=357;
        d.active_mut().opacity=12001;
        d
    }
    #[test]
    fn book_options_refresh_only_selected_rows_and_preserve_unknown_directory_entries(){
        let mut d=doc();
        d.layers.push(Layer::empty(2,"上层"));
        let mut b=Book::default();
        assert!(b.add(&mut d,"","",Flags::default()).is_err());
        let key=b.add(&mut d,"清晨","说明",Flags::ALL).unwrap();
        let k2=b.duplicate(key).unwrap();
        b.reorder(k2,0).unwrap();
        assert_eq!(b.cycle(true).unwrap(),k2);
        assert_eq!(b.cycle(false).unwrap(),k2);
        for l in &mut d.layers{l.visible=false;l.opacity=177;}
        b.update(&mut d,key,"傍晚","说明",Flags::ALL,Some(&[2])).unwrap();
        let c=b.find(key).unwrap();
        assert_eq!(c.rows[0].visible,Some(true));
        assert_eq!(c.rows[1].visible,Some(false));
        let look=c.rows[0].look.as_ref().unwrap();
        look.apply(d.active_mut()).unwrap();
        assert_eq!(d.active_layer().opacity,12001);
        assert_eq!(d.active_layer().mask_density,357);
        assert_eq!(look.style.as_ref().unwrap()["blur"],2);
        assert_eq!(data(d.active_layer()).unwrap()["other"],25);
        b.save(&mut d).unwrap();
        let round=Book::load(&d).unwrap();
        assert_eq!(round.find(key).unwrap().rows[0].id,"origin");
        assert_eq!(unpack(d.metadata.get(ROOT),1024*1024).unwrap()["extra"]["other"][1],5);
        assert_eq!(b.remove(key).unwrap(),Some(k2));
        assert_eq!(b.active,None);
    }
    #[test]
    fn copied_or_recycled_layer_ids_do_not_hijack_an_existing_comp(){
        let mut d=doc();
        let mut b=Book::default();
        let k=b.add(&mut d,"A","",Flags::ALL).unwrap();
        let mut editor=Editor::new(d);
        editor.duplicate_layer().unwrap();
        let mut d=editor.snapshot().1;
        assert_eq!(references(&d).unwrap()["origin"],1);
        d.layers.remove(0);
        d.layers.push(Layer::empty(1,"替代"));
        let next=b.add(&mut d,"B","",Flags::ALL).unwrap();
        let keys=references(&d).unwrap();
        assert_eq!(b.find(k).unwrap().missing(&keys),1);
        assert_eq!(b.find(next).unwrap().missing(&keys),0);
    }
    #[test]
    fn relative_positions_use_only_the_linear_part_of_page_changes(){
        let mut d=doc();
        let mut b=Book::default();
        set_origins(d.active_mut(),[Point{x:4.,y:7.},Point{x:3.,y:-2.}]).unwrap();
        let k=b.add(&mut d,"布局","",Flags::ALL).unwrap();
        b.save(&mut d).unwrap();
        remap(&mut d,[0.,2.,-2.,0.]).unwrap();
        let target=origins(d.active_layer()).unwrap();
        assert_eq!(target,[Point{x:-14.,y:8.},Point{x:4.,y:6.}]);
        let a=Book::load(&d).unwrap();
        let row=&a.find(k).unwrap().rows[0];
        assert_eq!([row.at.unwrap(),row.mask_at.unwrap()],target);
        let mut invalid=a.clone();
        invalid.items.push(a.items[0].clone());
        assert!(invalid.save(&mut d).is_err());
        assert_eq!(Book::load(&d).unwrap().items.len(),1);
    }
    #[test]
    fn corrupt_origins_and_duplicate_references_are_rejected_before_mutation(){
        let mut d=doc();let mut b=Book::default();
        let k=b.add(&mut d,"A","",Flags::ALL).unwrap();
        b.save(&mut d).unwrap();
        let r=b.find(k).unwrap().rows[0].clone();
        b.items[0].rows.push(r);
        assert!(b.save(&mut d).is_err());
        assert!(set_origins(d.active_mut(),[Point{x:1e8,y:0.};2]).is_err());
        assert_eq!(Book::load(&d).unwrap().find(k).unwrap().rows.len(),1);
    }
}
