//! MDS 1 and MDS 2 share a single directory of auxiliary planes. Only the
//! named channel row is changed, preserving unknown fields on round trips.
use super::*;
use mousedraw_canvas::{Color,Document,Tile,Tiles};
use serde_json::{Value,json};
use std::{collections::BTreeSet,sync::Arc};

const ROOT:&str="mds1.root";
const BAD:&str="附加通道目录不完整，原内容已保留";
const MISSING:&str="找不到指定通道";
const LIMIT:usize=128;
const DIRECTORY_BYTES:usize=16<<20;

#[derive(Clone,Copy,Debug,PartialEq,Eq,Default)]
pub enum Display{#[default] Masked,Selected,Spot}
#[derive(Clone,Debug,PartialEq)]
pub struct Channel {
    pub id:String,
    pub plane:usize,
    pub name:String,
    pub display:Display,
    pub color:[u8;3],
    pub opacity:f32,
    pub selection_layer:bool,
}
impl Channel{
    pub fn new(name:impl Into<String>)->Self{
        Self{id:String::new(),plane:0,name:name.into(),display:Display::Masked,color:[255,25,58],opacity:0.5,selection_layer:false}
    }
    pub fn selection_layer(name:impl Into<String>)->Self{
        Self{selection_layer:true,color:[34,184,112],display:Display::Selected,..Self::new(name)}
    }
    pub fn key(&self)->String{key(self.plane)}
    fn write(&self,row:&mut Value)->Result<()>{
        let name=self.name.trim();
        if name.is_empty()||name.chars().count()>256 || name.chars().any(char::is_control){
            return Err("通道名称请使用 1 至 256 个可见字符".into());
        }
        if !self.opacity.is_finite() || !(0.0..=1.0).contains(&self.opacity){return Err(INVALID.into());}
        if self.selection_layer&&self.display==Display::Spot{return Err("请先将专色复制为普通 Alpha 通道".into());}
        let display=if self.selection_layer{Display::Selected}else{self.display};
        let [r,g,b]=self.color;
        row["name"]=json!(name);
        row["id"]=json!(self.id);
        row["mask"]=json!(self.plane);
        row["display"]=json!(match display{Display::Masked=>"masked",Display::Selected=>"selected",Display::Spot=>"spot"});
        row["color"]=json!(format!("#{r:02x}{g:02x}{b:02x}"));
        row["opacity"]=json!(self.opacity);
        row["selectionLayer"]=json!(self.selection_layer);
        Ok(())
    }
    fn parse(row:&Value)->Result<Self>{
        let name=row["name"].as_str().ok_or(BAD)?;
        let mut out=Self::new(name);
        out.id=row["id"].as_str().filter(|s|!s.is_empty()).ok_or(BAD)?.to_owned();
        out.plane=row["mask"].as_u64().and_then(|n|n.try_into().ok()).ok_or(BAD)?;
        out.selection_layer=row["selectionLayer"]==true&&row["display"]!="spot";
        out.display=match row["display"].as_str(){
            Some("spot")=>Display::Spot,
            Some("selected")=>Display::Selected,
            _ if out.selection_layer=>Display::Selected,
            _=>Display::Masked,
        };
        if let Some(rgb)=row["color"].as_str().and_then(|s|s.strip_prefix('#')).filter(|s|s.len()==6&&s.bytes().all(|b|b.is_ascii_hexdigit()))
            .and_then(|s|u32::from_str_radix(s,16).ok()){
            out.color=[(rgb>>16) as u8,(rgb>>8) as u8,rgb as u8];
        }
        out.opacity=row["opacity"].as_f64().unwrap_or(0.5).clamp(0.,1.) as f32;
        Ok(out)
    }
}
fn key(i:usize)->String{format!("mds1.plane.{i}")}
struct Directory {root:Value,rows:Vec<Value>}
impl Directory{
    fn load(d:&Document)->Result<Self>{
        let mut root=match d.metadata.get(ROOT) {
            Some(s) if s.len()<=DIRECTORY_BYTES=>serde_json::from_str::<Value>(s).map_err(|_|BAD)?,
            Some(_)=>return Err(BAD.into()),
            None=>json!({}),
        };
        let rows=match root.as_object_mut().ok_or(BAD)?.remove("channels"){
            Some(Value::Array(v)) if v.len()<=LIMIT=>v,
            Some(Value::Null)|None=>Vec::new(),
            _=>return Err(BAD.into()),
        };
        let mut ids=BTreeSet::new();
        let mut planes=BTreeSet::new();
        for row in &rows{
            let c=Channel::parse(row)?;
            if !d.planes.contains_key(&c.key()) || !ids.insert(c.id) || !planes.insert(c.plane){
                return Err(BAD.into());
            }
        }
        Ok(Self{root,rows})
    }
    fn index(&self,id:&str)->Result<usize>{
        self.rows.iter().position(|v|v["id"]==id).ok_or_else(||MISSING.into())
    }
    fn save(mut self,d:&mut Document)->Result<()>{
        self.root["channels"]=Value::Array(self.rows);
        let text=self.root.to_string();
        if text.len()>DIRECTORY_BYTES{return Err("工程扩展目录过大".into());}
        d.metadata.insert(ROOT.into(),Arc::from(text));
        Ok(())
    }
}
pub fn channels(d:&Document)->Result<Vec<Channel>>{
    Directory::load(d)?.rows.iter().map(Channel::parse).collect()
}
fn fresh(d:&Document,dir:&Directory)->(usize,String){
    // Native imports use indices below 1024. The legacy writer remaps
    // these temporary indices to adjacent plane numbers at save time.
    let mut plane=65536;
    while d.planes.contains_key(&key(plane)){plane+=1;}
    let mut ids:BTreeSet<String>=dir.rows.iter().filter_map(|row|row["id"].as_str().map(str::to_owned)).collect();
    for row in &d.layers{
        if let Some(raw)=row.metadata.get("mds1.row")
            && let Ok(v)=serde_json::from_str::<Value>(raw)
            && let Some(id)=v["id"].as_str(){ids.insert(id.to_owned());}
    }
    let mut suffix=plane;
    loop{
        let id=format!("aux-{suffix}");
        if !ids.contains(&id){return (plane,id);}
        suffix+=1;
    }
}
pub fn add_channel(d:&mut Document,mut c:Channel,pixels:Tiles)->Result<Channel>{
    let mut dir=Directory::load(d)?;
    if dir.rows.len()>=LIMIT{return Err("工程最多可以包含 128 个附加通道".into());}
    if !pixels.within(d.width.div_ceil(EDGE),d.height.div_ceil(EDGE)){return Err(BAD.into());}
    (c.plane,c.id)=fresh(d,&dir);
    c.name=c.name.trim().to_owned();
    if c.selection_layer && c.display!=Display::Spot{c.display=Display::Selected;}
    let mut row=json!({});
    c.write(&mut row)?;
    dir.rows.push(row);
    dir.save(d)?;
    d.planes.insert(c.key(),pixels);
    Ok(c)
}
pub fn patch_channel(d:&mut Document,c:&Channel)->Result<()>{
    let mut dir=Directory::load(d)?;
    let i=dir.index(&c.id)?;
    if dir.rows[i]["mask"]!=c.plane{return Err(BAD.into());}
    c.write(&mut dir.rows[i])?;
    dir.save(d)
}
pub fn set_pixels(d:&mut Document,id:&str,pixels:Tiles)->Result<()>{
    let dir=Directory::load(d)?;
    let i=dir.index(id)?;
    let c=Channel::parse(&dir.rows[i])?;
    if !pixels.within(d.width.div_ceil(EDGE),d.height.div_ceil(EDGE)){return Err(BAD.into());}
    d.planes.insert(c.key(),pixels);
    Ok(())
}
pub fn move_channel(d:&mut Document,id:&str,position:usize)->Result<()>{
    let mut dir=Directory::load(d)?;
    let i=dir.index(id)?;
    let row=dir.rows.remove(i);
    dir.rows.insert(position.min(dir.rows.len()),row);
    dir.save(d)
}
pub fn remove_channel(d:&mut Document,id:&str)->Result<()>{
    let mut dir=Directory::load(d)?;
    let i=dir.index(id)?;
    let c=Channel::parse(&dir.rows[i])?;
    dir.rows.remove(i);
    dir.save(d)?;
    d.planes.remove(&c.key());
    Ok(())
}
pub fn channel_tiles(mask:&Selection,work:Work<'_>)->Result<Tiles>{
    valid_size(mask.size())?;
    let [w,h]=mask.size();
    let mut out=Tiles::default();
    let mut bytes=0;
    let mut write=|key:Coord,page:Option<&[u16]>|->Result<()>{
        work.check()?;
        let width=(w-key[0]*EDGE).min(EDGE) as usize;
        let height=(h-key[1]*EDGE).min(EDGE) as usize;
        if page.is_some_and(|v|v.chunks_exact(SIDE).take(height).all(|row|row[..width].iter().all(|a|*a==0))){return Ok(());}
        bytes+=tiles::BYTES;
        work.reserve(bytes)?;
        let mut pixels=vec![[0;4];PIXELS];
        for y in 0..height{
            for x in 0..width{
                let i=y*SIDE+x;
                let a=page.map_or(mask.base(),|p|p[i]);
                if a!=0 { pixels[i]=[FULL,FULL,FULL,a]; }
            }
        }
        out.set(key,Some(Arc::new(Tile::from_pixels(pixels).unwrap())));
        Ok(())
    };
    if mask.base()==0{
        for (key,page) in mask.iter(){write(key,Some(page))?;}
    }else{
        for y in 0..h.div_ceil(EDGE){for x in 0..w.div_ceil(EDGE){
            write([x,y],mask.page([x,y]))?;
        }}
    }
    Ok(out)
}
/// Merge brush marks into one or more RGB components, preserving alpha
/// and all other words (including the hidden color of transparent pixels).
pub fn restrict(original:Color,mut result:Color,bits:u8)->Color{
    for i in 0..3{if bits&(1<<i)==0{result[i]=original[i];}}
    result[3]=original[3];
    result
}
/// A grayscale brush's color is its destination mask value, independent
/// from its opacity. Selection coverage modulates only the interpolation.
pub fn paint_value(from:u16,target:u16,opacity:u16)->u16{
    let t=opacity as u64;
    ((from as u64*(65535-t)+target as u64*t+32767)/65535) as u16
}
