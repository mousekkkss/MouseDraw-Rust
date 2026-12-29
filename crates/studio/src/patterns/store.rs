//! The catalog is an MDS checkpoint with one independent sparse plane per
//! personal pattern. No user document or brush is ever attached to it.
use super::*;
use serde::{Serialize,Deserialize};
use mousedraw_mds as mds;

pub(super) const HOME:&str="我的图案";
pub(super) const BAD:&str="图案库受损，原有文件未改动";
pub(super) const LIMIT:&str="图案超过当前内存预算，请减少数量或缩小取样范围";
const INDEX:&str="mousedraw.local.patterns.v1";
const FIRST:u64=1024;
pub(super) fn clean(s:&str,limit:usize)->String{
    s.chars().filter(|c|!c.is_control()&&!matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(limit).collect::<String>().trim().to_string()
}
pub(super) fn valid([w,h]:[u32;2])->Result<(),String>{
    if w==0||h==0||w.max(h)>16384||w as u64*h as u64>16*1024*1024{
        return Err("图案单边应为 1 至 16,384 px，总面积不能超过 16,777,216 像素".into())
    }
    Ok(())
}
pub(super) fn cost([w,h]:[u32;2])->usize{
    (w.div_ceil(EDGE)as usize).saturating_mul(h.div_ceil(EDGE)as usize).saturating_mul(canvas::tiles::BYTES+512)
}
pub(super) fn resident(p:&Pattern)->usize{p.pixels.len().saturating_mul(canvas::tiles::BYTES+512)}
pub(super) fn builtin(id:u64)->bool{(1..=stock::NAMES.len()as u64).contains(&id)}
fn plane(id:u64)->String{format!("pattern.{id}")}
fn filename(folder:&Path)->Result<PathBuf,String>{
    if !folder.is_absolute(){return Err("没有可用的本机目录，可试用内置图案".into())}
    Ok(folder.join("patterns-v1.mdp"))
}
#[derive(Clone,Serialize,Deserialize)]
pub(super) struct Row{pub id:u64,pub folder:String,pub name:String,pub width:u32,pub height:u32}
#[derive(Clone,Serialize,Deserialize)]
pub(super) struct Index{
    version:u16,serial:u64,pub selected:u64,pub list:bool,pub folders:Vec<String>,
    pub rows:Vec<Row>,pub favorites:BTreeSet<u64>,
}
impl Default for Index{
    fn default()->Self{Self{version:1,serial:FIRST,selected:1,list:false,folders:vec![HOME.into()],rows:vec![],favorites:BTreeSet::new()}}
}
#[derive(Clone,Default)]
pub(super) struct Store{
    pub index:Index,pub tiles:Vec<Pattern>,stamp:Option<mds::Stamp>,
}
impl Store{
    pub fn load(path:&Path,budget:usize,ctx:&Worker)->Result<Self,String>{
        let file=filename(path)?;
        if !file.try_exists().map_err(|e|e.to_string())?{return Ok(Self::default())}
        let (mut doc,stamp)=mds::load_with_limit(file,budget,ctx)?;
        let raw=doc.metadata.get(INDEX).ok_or(BAD)?;
        if raw.len()>4<<20||doc.layers.len()!=1||!doc.active_layer().pixels.is_empty()
            ||!doc.assets.is_empty()||doc.selection.is_some(){return Err(BAD.into())}
        let index:Index=serde_json::from_str(raw).map_err(|_|BAD)?;
        let mut tiles=Vec::with_capacity(index.rows.len().min(2048));
        for row in &index.rows{
            ctx.checkpoint()?;
            let pixels=doc.planes.remove(&plane(row.id)).ok_or(BAD)?;
            tiles.push(Pattern{name:row.name.clone(),width:row.width,height:row.height,pixels});
        }
        if !doc.planes.is_empty(){return Err(BAD.into())}
        let stored=Self{index,tiles,stamp:Some(stamp)};
        stored.validate(budget)?;
        Ok(stored)
    }
    pub fn bytes(&self)->usize{self.tiles.iter().map(resident).sum()}
    fn validate(&self,budget:usize)->Result<(),String>{
        let i=&self.index;
        if i.version!=1||i.rows.len()>2048||i.rows.len()!=self.tiles.len()
            ||i.folders.first().is_none_or(|s|s!=HOME)||i.folders.len()>256||i.serial<FIRST||i.serial>=u64::MAX-1024{return Err(BAD.into())}
        let mut folders=BTreeSet::new();
        for label in &i.folders{
            if label.is_empty()||clean(label,48)!=*label||!folders.insert(label){return Err(BAD.into())}
        }
        let mut ids=BTreeSet::new();
        for (row,p)in i.rows.iter().zip(&self.tiles){
            valid([row.width,row.height])?;
            if row.id<FIRST||row.id>=i.serial||!ids.insert(row.id)||!folders.contains(&row.folder)
                ||row.name.is_empty()||row.name!=clean(&row.name,150)||row.name!=p.name
                ||p.width!=row.width||p.height!=row.height
                ||!p.pixels.within(p.width.div_ceil(EDGE),p.height.div_ceil(EDGE)){return Err(BAD.into())}
        }
        if i.favorites.iter().chain(std::iter::once(&i.selected)).any(|&id|!builtin(id)&&!ids.contains(&id)){
            return Err(BAD.into())
        }
        if self.bytes().saturating_add(8<<20)>budget{return Err(LIMIT.into())}
        Ok(())
    }
    pub fn save(mut self,path:&Path,budget:usize,compact:bool,ctx:&Worker)->Result<(Self,String),String>{
        self.validate(budget)?;
        let target=filename(path)?;
        std::fs::create_dir_all(path).map_err(|e|e.to_string())?;
        let mut doc=Document::new(16384,16384,canvas::Depth::Sixteen)?;
        let descriptor=serde_json::to_string(&self.index).map_err(|e|e.to_string())?;
        if descriptor.len()>4<<20{return Err("图案库索引过大".into())}
        doc.metadata.insert(INDEX.into(),descriptor.into());
        for (row,p)in self.index.rows.iter().zip(&self.tiles){doc.planes.insert(plane(row.id),p.pixels.clone());}
        let revision=self.stamp.as_ref().map_or(1,|s|s.revision.saturating_add(1));
        let saved=mds::checkpoint(&target,&doc,self.stamp.as_ref(),revision,ctx)?;
        let mut stamp=saved.stamp;let mut warning=String::new();
        if compact||stamp.len()>((self.bytes().saturating_mul(2)+16*1024*1024)as u64){
            match mds::compact(&target,&stamp,1,ctx){
                Ok(v)=>stamp=v.stamp,
                Err(_)=>warning="图案已保存，历史数据暂未压缩".into(),
            }
        }
        self.stamp=Some(stamp);
        Ok((self,warning))
    }
    pub fn group(&mut self,text:&str)->Result<String,String>{
        let name=clean(text,48);
        if name.is_empty(){return Err("请填写分组名称".into())}
        if !self.index.folders.contains(&name){
            if self.index.folders.len()>=256{return Err("本机最多保留 256 个分组".into())}
            self.index.folders.push(name.clone());
        }
        Ok(name)
    }
    pub fn change_group(&mut self,old:&str,new:Option<&str>)->Result<String,String>{
        if old==HOME{return Err("默认分组不可更名或解散".into())}
        let i=self.index.folders.iter().position(|f|f==old).ok_or("分组已不存在")?;
        let next=if let Some(raw)=new{
            let name=clean(raw,48);
            if name.is_empty()||self.index.folders.contains(&name){return Err("请填写未使用的分组名".into())}
            self.index.folders[i]=name.clone();name
        }else{self.index.folders.remove(i);HOME.to_string()};
        for row in &mut self.index.rows{if row.folder==old{row.folder=next.clone();}}
        Ok(next)
    }
    pub fn add(&mut self,items:Vec<Pattern>,target:&str)->Result<u64,String>{
        if items.is_empty(){return Err("请至少选择一个图案".into())}
        if self.tiles.len()+items.len()>2048{return Err("本机图案库最多保留 2048 个图案".into())}
        for p in &items{
            valid([p.width,p.height])?;
            if clean(&p.name,150).is_empty(){return Err("请填写图案名称".into())}
        }
        let target=self.group(target)?;
        let first=self.index.serial;
        let mut rows=Vec::with_capacity(items.len());let mut patterns=Vec::with_capacity(items.len());
        for mut p in items{
            let id=self.index.serial;self.index.serial=self.index.serial.checked_add(1).ok_or(BAD)?;
            p.name=clean(&p.name,150);
            rows.push(Row{id,name:p.name.clone(),folder:target.clone(),width:p.width,height:p.height});
            patterns.push(p);
        }
        rows.append(&mut self.index.rows);patterns.append(&mut self.tiles);
        self.index.rows=rows;self.tiles=patterns;Ok(first)
    }
    pub fn delete(&mut self,ids:&BTreeSet<u64>){
        for i in (0..self.index.rows.len()).rev(){
            let id=self.index.rows[i].id;
            if ids.contains(&id){self.index.rows.remove(i);self.tiles.remove(i);self.index.favorites.remove(&id);}
        }
        if !builtin(self.index.selected)&&ids.contains(&self.index.selected){self.index.selected=1;}
    }
    pub fn rename(&mut self,id:u64,new:&str)->Result<(),String>{
        let name=clean(new,150);
        if name.is_empty(){return Err("请填写图案名称".into())}
        let i=self.index.rows.iter().position(|p|p.id==id).ok_or("请选择本机图案")?;
        self.index.rows[i].name=name.clone();self.tiles[i].name=name;Ok(())
    }
    pub fn order(&mut self,moving:u64,anchor:u64,after:bool)->Result<(),String>{
        if moving==anchor{return Ok(())}
        let from=self.index.rows.iter().position(|p|p.id==moving).ok_or("请选择本机图案")?;
        let dest=self.index.rows.iter().position(|p|p.id==anchor).ok_or("只可在本机图案之间排序")?;
        let index=dest+usize::from(after)-usize::from(from<dest);
        let row=self.index.rows.remove(from);let tile=self.tiles.remove(from);
        self.index.rows.insert(index,row);self.tiles.insert(index,tile);
        Ok(())
    }
    pub fn get(&self,key:u64)->Option<Pattern>{
        if builtin(key){builtins().get((key-1)as usize).cloned()}
        else{self.index.rows.iter().position(|r|r.id==key).map(|i|self.tiles[i].clone())}
    }
    pub fn current(&self,current:Option<Pattern>)->u64{
        if let Some(p)=current{
            let same=|item:&Pattern|item.width==p.width&&item.height==p.height&&item.pixels.same(&p.pixels);
            if let Some(i)=builtins().iter().position(same){return i as u64+1}
            if let Some(i)=self.tiles.iter().position(same){return self.index.rows[i].id}
        }
        self.index.selected
    }
}
