//! Pixel-aligned, non-destructive artboards and slices. Coordinates always
//! refer to the source, including when the user is working at reduced zoom.
//! Keep the originals of unrecognized attributes across an ordinary edit.
use super::*;
use serde_json::{json,Value};
use mousedraw_paths::ROOT;
pub use mousedraw_canvas::history::comps::layer_key;
use mousedraw_canvas::history::comps::layout_aliases;
use crate::transform as tx;
mod grid;
pub mod frame;
#[cfg(test)]mod tests;
pub use grid::{Division,distribute,gaps};

pub type BoxPx=[i32;4]; // x, y, width, height
#[derive(Clone,Copy,PartialEq,Eq,Debug)]
pub enum Kind{Boards,Slices}
impl Kind{
    pub fn max_items(self)->usize{if self==Self::Boards{128}else{512}}
    pub fn noun(self)->&'static str{if self==Self::Boards{"画板"}else{"切片"}}
    pub fn title(self,n:usize)->String{match self{
        Self::Boards=>format!("画板 {}",n+1),Self::Slices=>format!("切片 {:02}",n+1),
    }}
}
#[derive(Clone,Debug,PartialEq)]
pub struct Item{
    pub id:String,pub name:String,pub area:BoxPx,pub background:Option<[u8;3]>,
    pub hidden:bool,pub bleed:i32,pub layers:Option<Vec<String>>,pub linked:Option<String>,
    pub format:String,pub quality:u8,pub scale:f32,pub alt:String,pub url:String,pub target:String,
    pub message:String,pub text:String,
    raw:Arc<Value>,
}
#[derive(Clone,Debug,PartialEq)]
pub struct Book{
    pub kind:Kind,pub items:Vec<Item>,pub visible:bool,pub automatic:bool,pub locked:bool,
}
fn valid_id(id:&str)->bool{
    !id.is_empty()&&id.len()<=96&&id.bytes().all(|c|c.is_ascii_alphanumeric()||matches!(c,b'_'|b'-'))
}
fn clean(s:&str,limit:usize)->String{
    s.trim().chars().take(limit).map(|v|if v.is_control(){' '}else{v}).collect()
}
fn root(d:&Document)->Result<Value>{
    let Some(v)=d.metadata.get(ROOT)else{return Ok(json!({}));};
    serde_json::from_str::<Value>(v).ok().filter(Value::is_object).ok_or("原工程的附加信息无法读取，未覆盖".into())
}
fn save_root(doc:&mut Document,r:Value)->Result<()>{
    let text=serde_json::to_string(&r).map_err(|_|"无法写入画板和切片")?;
    doc.metadata.insert(ROOT.into(),text.into());Ok(())
}
pub fn area([x,y,w,h]:BoxPx)->tx::Bounds{
    [x,y,x.saturating_add(w),y.saturating_add(h)].map(f64::from)
}
pub fn limit([x,y,w,h]:BoxPx,[a,b]:Coord)->BoxPx{
    let (a,b)=(a.max(1) as i32,b.max(1) as i32);
    let (w,h)=(w.clamp(1,a),h.clamp(1,b));[x.clamp(0,a-w),y.clamp(0,b-h),w,h]
}
pub fn intersect(bounds:tx::Bounds,[w,h]:Coord)->Option<BoxPx>{
    if !bounds.iter().all(|v|v.is_finite()){return None;}
    let [x,y,r,b]=bounds.map(|v|v.round() as i32);
    let (x,y,r,b)=(x.max(0),y.max(0),r.min(w as i32),b.min(h as i32));
    if x>=r||y>=b{None}else{Some([x,y,r-x,b-y])}
}
pub fn union(iter:impl IntoIterator<Item=BoxPx>)->Option<BoxPx>{
    let mut values=iter.into_iter();
    let [mut x,mut y,w,h]=values.next()?;
    let (mut r,mut b)=(x+w,y+h);
    for [a,c,w,h] in values{x=x.min(a);y=y.min(c);r=r.max(a+w);b=b.max(c+h);}
    Some([x,y,r-x,b-y])
}
fn read_box(v:&Value)->Option<BoxPx>{
    let get=|k:&str|v.get(k)?.as_f64().filter(|f|f.is_finite()).map(|v|v.round() as i32);
    let item=[get("x")?,get("y")?,get("w")?,get("h")?];
    (item[2]>0&&item[3]>0).then_some(item)
}
fn set_box(v:&mut Value,b:BoxPx){for (key,n) in ["x","y","w","h"].into_iter().zip(b){v[key]=json!(n);}}
impl Item{
    pub fn new(kind:Kind,n:usize,area:BoxPx)->Self{
        Self{id:String::new(),name:kind.title(n),area,background:None,hidden:false,bleed:0,layers:None,linked:None,
            format:"png".into(),quality:92,scale:1.,alt:String::new(),url:String::new(),target:String::new(),message:String::new(),
            text:String::new(),raw:Arc::new(json!({}))}
    }
    pub fn export_area(&self)->BoxPx{
        let [x,y,w,h]=self.area;let n=self.bleed.clamp(0,512);[x-n,y-n,w+2*n,h+2*n]
    }
    fn parse(kind:Kind,n:usize,raw:&Value,size:Coord)->Result<Self>{
        let bbox=read_box(raw).ok_or("工程中有无法解析的区域，未丢弃原始记录")?;
        let mut v=Self::new(kind,n,limit(bbox,size));
        v.raw=Arc::new(raw.clone());
        let text=|k:&str,n|clean(raw[k].as_str().unwrap_or(""),n);
        v.id=text("id",96);
        let name=text("name",116);if !name.is_empty(){v.name=name;}
        let color=text("background",8);
        if color.len()==7&&color.starts_with('#')&&let Ok(rgb)=u32::from_str_radix(&color[1..],16){
            v.background=Some([(rgb>>16) as u8,(rgb>>8) as u8,rgb as u8]);
        }
        if kind==Kind::Boards{
            v.hidden=raw["hidden"]==true;
            v.bleed=raw["bleed"].as_i64().unwrap_or(0).clamp(0,512) as i32;
            if let Some(ids)=raw.get("layerIds"){
                let list=ids.as_array().ok_or("画板图层列表损坏")?;
                if list.len()>MAX_LAYERS{return Err("画板图层数超过限制".into());}
                v.layers=Some(list.iter().filter_map(Value::as_str).filter(|s|valid_id(s)).map(str::to_owned).collect());
            }
        }else{
            v.linked=raw["layer"].as_str().filter(|s|valid_id(s)).map(str::to_owned);
            if let Some(s)=raw["format"].as_str(){v.format=clean(s,16);}
            v.scale=(raw["scale"].as_f64().unwrap_or(1.) as f32).clamp(0.05,8.);
            v.quality=raw["quality"].as_u64().unwrap_or(92).clamp(1,100) as u8;
            v.alt=text("alt",512);v.url=text("url",2048);v.target=text("target",64);
            v.message=text("message",512);v.text=text("text",1024);
        }
        Ok(v)
    }
    fn value(&self,kind:Kind)->Value{
        let mut v=(*self.raw).clone();
        set_box(&mut v,self.area);
        v["id"]=json!(self.id);
        v["name"]=json!(clean(&self.name,if kind==Kind::Boards{96}else{116}));
        v["background"]=json!(self.background.map(|[r,g,b]|format!("#{r:02x}{g:02x}{b:02x}")).unwrap_or_default());
        if kind==Kind::Boards{
            v["bleed"]=json!(self.bleed.clamp(0,512));v["hidden"]=json!(self.hidden);
            if let Some(ids)=&self.layers{v["layerIds"]=json!(ids);}
            else if let Some(m)=v.as_object_mut(){m.remove("layerIds");}
        }else{
            if let Some(k)=&self.linked{v["layer"]=json!(k);}
            else if let Some(m)=v.as_object_mut(){m.remove("layer");}
            v["format"]=json!(self.format);v["scale"]=json!(self.scale.clamp(0.05,8.));v["quality"]=json!(self.quality.clamp(1,100));
            v["alt"]=json!(clean(&self.alt,512));v["url"]=json!(clean(&self.url,2048));
            v["target"]=json!(clean(&self.target,64));v["text"]=json!(clean(&self.text,1024));v["message"]=json!(clean(&self.message,512));
        }
        v
    }
}
impl Book{
    pub fn empty(kind:Kind)->Self{Self{kind,items:vec![],visible:true,automatic:false,locked:false}}

    pub fn read(d:&Document,kind:Kind)->Result<Self>{
        let mut result=Self::from_root(&root(d)?,d.dimensions(),kind)?;
        let aliases=layout_aliases(d,result.items.iter().flat_map(|item|
            item.linked.iter().chain(item.layers.iter().flatten()).map(String::as_str)));
        if !aliases.is_empty(){
            for item in &mut result.items{
                for key in item.linked.iter_mut().chain(item.layers.iter_mut().flatten()){
                    if let Some(current)=aliases.get(key.as_str()){key.clone_from(current);}
                }
            }
        }
        Ok(result)
    }
    fn from_root(root:&Value,size:Coord,kind:Kind)->Result<Self>{
        let extra=&root["extra"];let mut book=Self::empty(kind);
        let raw=match kind{
            Kind::Boards=>{book.visible=extra["showArtboards"]!=false;&extra["artboards"]}
            Kind::Slices=>{
                let b=&extra["slices"];
                book.visible=b["visible"]!=false;book.automatic=b["automatic"]==true;book.locked=b["locked"]==true;
                &b["items"]
            }
        };
        if raw.is_null(){return Ok(book);}
        let list=raw.as_array().ok_or("无法读取区域列表")?;
        if list.len()>kind.max_items(){return Err(format!("最多支持 {} 个{}",kind.max_items(),kind.noun()));}
        for (i,row) in list.iter().enumerate(){
            book.push(Item::parse(kind,i,row,size)?)?;
        }
        Ok(book)
    }
    pub fn push(&mut self,mut v:Item)->Result<usize>{
        let n=self.items.len();
        if n>=self.kind.max_items(){return Err(format!("最多支持 {} 个{}",n,self.kind.noun()));}
        let taken=|key:&str|self.items.iter().any(|v|v.id==key);
        if !valid_id(&v.id)||taken(&v.id){
            let base=if self.kind==Kind::Boards{"board"}else{"slice"};
            let mut num=n+1;
            loop{v.id=format!("md-{base}-{num}");if !taken(&v.id){break;}num+=1;}
        }
        self.items.push(v);Ok(n)
    }
    pub fn save(&self,doc:&mut Document)->Result<()>{
        let mut root=root(doc)?;
        if root["extra"].is_null(){root["extra"]=json!({});}
        let extra=root["extra"].as_object_mut().ok_or("工程附加信息损坏")?;
        if self.items.len()>self.kind.max_items(){return Err("区域数量达到上限".into());}
        let mut seen=BTreeSet::new();
        for a in &self.items{
            if !valid_id(&a.id)||!seen.insert(&a.id)||clean(&a.name,116).is_empty()||limit(a.area,doc.dimensions())!=a.area{
                return Err(format!("请检查{}的名称或尺寸",self.kind.noun()));
            }
        }
        let out=Value::Array(self.items.iter().map(|v|v.value(self.kind)).collect());
        match self.kind{
            Kind::Boards=>{
                extra.insert("artboards".into(),out);
                extra.insert("showArtboards".into(),json!(self.visible));
            }
            Kind::Slices=>{
                let dest=extra.entry("slices").or_insert(json!({}));
                if !dest.is_object(){return Err("旧切片设置无效，未替换".into());}
                dest["items"]=out;dest["visible"]=json!(self.visible);
                dest["locked"]=json!(self.locked);dest["automatic"]=json!(self.automatic);
            }
        }
        save_root(doc,root)
    }
}
/// Whole-document transformations clip the original quadrilaterals. New
/// bounds are computed once, independently of whether helpers are visible.
pub fn transform(doc:&mut Document,into:Coord,map:impl Fn(tx::Pt)->tx::Pt)->Result<()>{
    let Some(source)=doc.metadata.get(ROOT)else{return Ok(());};
    if !source.contains("\"artboards\"")&&!source.contains("\"slices\""){return Ok(());}
    let mut r=root(doc)?;
    for field in ["/extra/artboards","/extra/slices/items"]{
        if let Some(items)=r.pointer_mut(field).and_then(Value::as_array_mut){
            items.retain_mut(|entry|{
                let Some(rect)=read_box(entry)else{return true;};
                let q=tx::rectangle(area(rect)).map(&map);
                let Some(next)=intersect(tx::bbox(q),into)else{return false;};
                set_box(entry,next);true
            });
        }
    }
    save_root(doc,r)
}

#[cfg(test)]
#[test]
fn saved_region_bindings_survive_first_comp_and_reopen_an_older_generated_key(){
    use mousedraw_canvas::history::comps::{Book as Comps,Flags};
    let mut d=Document::new(10,12,Depth::Eight).unwrap();
    let mut boards=Book::empty(Kind::Boards);
    let mut board=Item::new(Kind::Boards,0,[1,1,4,5]);
    let key=layer_key(d.active_layer());
    board.layers=Some(vec![key.clone()]);
    boards.push(board).unwrap();boards.save(&mut d).unwrap();
    let mut slices=Book::empty(Kind::Slices);
    let mut row=Item::new(Kind::Slices,0,[2,2,4,5]);
    row.linked=Some(key.clone());
    slices.push(row).unwrap();slices.save(&mut d).unwrap();
    let mut comps=Comps::default();
    comps.add(&mut d,"方案","",Flags::ALL).unwrap();
    assert_eq!(layer_key(d.active_layer()),key);
    d.active_mut().metadata.insert("mds1.row".into(),r#"{"id":"mdr-1","mouseDrawRustV1":{"id":"1"}}"#.into());
    let before=d.metadata[ROOT].clone();
    let old=Book::read(&d,Kind::Boards).unwrap();
    let slices=Book::read(&d,Kind::Slices).unwrap();
    assert_eq!(old.items[0].layers.as_ref().unwrap()[0],"mdr-1");
    assert_eq!(slices.items[0].linked.as_deref(),Some("mdr-1"));
    assert_eq!(d.metadata[ROOT],before);
    old.save(&mut d).unwrap();
    assert_eq!(root(&d).unwrap()["extra"]["artboards"][0]["layerIds"][0],"mdr-1");
}
