//! Work paths, named paths and the clipping path live in image resources.
//! A clipping path is selected by its short byte name even when the full
//! display name is supplied separately in the Unicode 'pths' tag.
use super::*;
use std::collections::{BTreeMap,BTreeSet};
use descriptor::{Field,Fields,Reader};
use path::{Book,Named,Clip};

const SKIP:&str="部分命名或工作路径损坏、过大或超出 PSD 坐标范围，已跳过，其他图层不受影响";
const CLIP:&str="剪切路径的名称不唯一、引用缺失或平滑度无效，已保留可用轮廓";
const PARTIAL:&str="部分路径精确参数已更改、损坏或超过容量，已使用标准 Photoshop 轮廓";
const PRECISE:usize=4<<20;
const NAMES:usize=1<<20;
const WIDE:&[u8;4]=b"pths";
const FINE:&[u8;4]=b"mDph";

#[derive(Default)]
pub(crate) struct Directory{
    rows:BTreeMap<u16,(Vec<u8>,Vec<u8>)>,
    positions:BTreeMap<u16,usize>,
    names:Vec<u8>,
    fine:Vec<u8>,
    bytes:usize,
}
pub(crate) fn resource(id:u16)->bool{matches!(id,1025|2000..=3000)}

fn short(used:&mut BTreeSet<String>,name:&str,index:usize)->String{
    if name.is_ascii()&&used.insert(name.to_owned()){return name.to_owned();}
    let mut n=index+1;
    loop{
        let candidate=format!("Path {n}");
        if used.insert(candidate.clone()){return candidate;}
        n+=1;
    }
}
fn outline(p:&Paths,size:[u32;2])->Option<Vec<u8>>{
    let mut v=p.clone();
    for c in &mut v.items{c.opacity=1.;}
    let mut raw=encode_records(&Mask::new(v),size,true,false)?;
    raw.drain(..8);
    Some(raw)
}
fn decode_outline(bytes:&[u8],size:[u32;2])->Option<Paths>{
    if bytes.is_empty()||bytes.len()>MAX||!bytes.len().is_multiple_of(BLOCK){return None;}
    let mut raw=vec![0,0,0,3,0,0,0,0];
    raw.extend_from_slice(bytes);
    let mut paths=decode_records(&raw,size,true)?.vector;
    for item in &mut paths.items{item.filled=item.closed;item.stroked=!item.closed;}
    Some(paths)
}
fn validate(book:&mut Book,work:&mut Option<Paths>)->Res<()>{
    book.validate()?;
    book.rest.clear();
    if let Some(clip)=&mut book.clip{clip.rest.clear();}
    for n in &mut book.items{n.rest.clear();object::clean(&mut n.vector)?;}
    if let Some(p)=work{object::clean(p)?;}
    Ok(())
}
fn unicode_names(raw:&[u8])->Option<Vec<String>>{
    if raw.is_empty(){return Some(Vec::new());}
    let (_,fields)=Reader::new(raw).descriptor()?;
    let Field::List(list)=fields.get("pathList")?else{return None;};
    if list.len()>path::MAX_PATHS{return None;}
    list.iter().map(|v|{
        let f=styles::record(v)?;
        let s=descriptor::get(f,"pathUnicodeName")?;
        Some(s.chars().filter(|c|!c.is_control()).take(120).collect())
    }).collect()
}
fn clipping(bytes:&[u8])->Option<(&[u8],f64)>{
    let (n,data)=bytes.split_first()?;
    let (name,mut tail)=data.split_at_checked(*n as usize)?;
    if tail.len()==7&&tail[0]==0{tail=&tail[1..];}
    let value=if tail.is_empty(){0.}else{
        let n=i32::from_be_bytes(tail.get(..4)?.try_into().ok()?);
        f64::from(n)/65536.
    };
    if !(value==0.||(0.19999..=100.).contains(&value)){return None;}
    Some((name,if value==0.{0.}else{value.max(0.2)}))
}

impl Directory{
    pub(crate) fn collect<R:Read+Seek>(&mut self,id:u16,name:Vec<u8>,r:&mut Input<R>,b:&mut Budget<'_>)->Res<()>{
        let n=usize::try_from(r.remaining()).map_err(|_|LIMIT)?;
        if (2000..=2998).contains(&id){
            // The Unicode descriptor uses table order, not sorted resource
            // IDs. A rejected record must still consume its name slot.
            let index=self.positions.len();
            self.positions.entry(id).or_insert(index);
        }
        let cap=if id==3000{PRECISE}else{MAX};
        if n>cap||n+1024>b.free/2||self.bytes+n>path::DIRECTORY_LIMIT||self.rows.contains_key(&id){
            b.preserve(SKIP);return Ok(());
        }
        b.claim(n+1024)?;
        self.bytes+=n;
        self.rows.insert(id,(name,r.bytes(n)?));
        Ok(())
    }
    pub(crate) fn collect_tag<R:Read+Seek>(&mut self,key:[u8;4],r:&mut Input<R>,b:&mut Budget<'_>)->Res<()>{
        let n=usize::try_from(r.remaining()).map_err(|_|LIMIT)?;
        let (slot,limit)=if &key==WIDE{(&mut self.names,NAMES)}else{(&mut self.fine,PRECISE)};
        if !slot.is_empty()||n>limit||n>b.free/2{b.preserve(PARTIAL);return Ok(());}
        b.claim(n)?;
        *slot=r.bytes(n)?;
        Ok(())
    }
    fn digest(&self,size:[u32;2],contents:&[u8])->[u8;32]{
        let mut h=Sha256::new();h.update(b"MDP1");
        for n in size{h.update(n.to_be_bytes());}
        h.update((self.rows.len()as u32).to_be_bytes());
        for (&id,(name,bytes)) in &self.rows{
            h.update(id.to_be_bytes());h.update([name.len()as u8]);h.update(name);
            h.update((bytes.len()as u32).to_be_bytes());h.update(bytes);
        }
        h.update((self.names.len()as u32).to_be_bytes());h.update(&self.names);
        h.update(contents);
        h.finalize().into()
    }
    fn exact(&self,size:[u32;2],b:&Budget<'_>)->Option<(Book,Option<Paths>)>{
        let raw=self.fine.strip_prefix(b"MDP1")?;
        let (hash,payload)=raw.split_at_checked(32)?;
        if raw.len().saturating_mul(24)>b.free||hash!=self.digest(size,payload){return None;}
        let (mut book,mut work)=serde_json::from_slice::<(Book,Option<Paths>)>(payload).ok()?;
        validate(&mut book,&mut work).ok()?;
        Some((book,work))
    }
    fn ordinary(&self,size:[u32;2],b:&mut Budget<'_>)->Res<(Book,Option<Paths>)>{
        let names=if self.names.len().saturating_mul(16)<b.free{unicode_names(&self.names)}else{None};
        let names=names.unwrap_or_else(||{b.warn(PARTIAL);Vec::new()});
        let clip=self.rows.get(&2999).and_then(|(_,bytes)|clipping(bytes));
        let controls=self.rows.get(&3000).and_then(|(_,raw)|{
            if raw.len().saturating_mul(32)>b.free/2{return None;}
            let (_,mut f)=Reader::presets(raw).descriptor()?;
            let Field::List(items)=f.remove("keyRootDescriptorList")?else{return None;};
            (items.len()<=path::MAX_PATHS).then_some(items)
        });
        if self.rows.contains_key(&3000)&&controls.is_none(){b.warn(PARTIAL);}
        let mut book=Book::default();
        let mut work=None;
        let mut chosen=Vec::new();
        let mut remaining=b.free/3;
        let mut index=0usize;
        for (&id,(alias,raw)) in &self.rows{
            if id>=2999{continue;}
            b.ctx.checkpoint()?;
            let pos=self.positions.get(&id).copied().unwrap_or(index);
            let label=names.get(pos);
            if id!=1025{index+=1;}
            let cost=raw.len().saturating_mul(42).saturating_add(4096);
            if cost>remaining{b.preserve(SKIP);continue;}
            let Some(mut vector)=decode_outline(raw,size)else{b.preserve(SKIP);continue;};
            remaining-=cost;
            if id==1025{work=Some(vector);continue;}
            if let Some(info)=controls.as_ref().and_then(|list|list.get(pos)).and_then(styles::record){
                origin::restore(&mut vector,info,size);
            }
            let name=label.cloned().unwrap_or_else(||String::from_utf8_lossy(alias).into_owned());
            let mut name:String=name.chars().filter(|c|!c.is_control()).take(120).collect();
            if name.trim().is_empty(){name=format!("路径 {index}");}
            let key=format!("path-{id}");
            if let Some((short,flatness))=clip&&alias.as_slice()==short{
                chosen.push(Clip{id:key.clone(),flatness,rest:Default::default()});
            }
            book.items.push(Named{id:key,name,vector,rest:Default::default()});
        }
        if chosen.len()==1{book.clip=chosen.pop();}
        else if self.rows.contains_key(&2999){b.preserve(CLIP);}
        Ok((book,work))
    }
    pub(crate) fn import(self,doc:&mut Document,b:&mut Budget<'_>)->Res<()>{
        let bytes=self.bytes+self.rows.len()*1024+self.names.len()+self.fine.len();
        self.install(doc,b)?;
        drop(self);
        b.free+=bytes;
        Ok(())
    }
    fn install(&self,doc:&mut Document,b:&mut Budget<'_>)->Res<()>{
        if self.rows.is_empty(){return Ok(());}
        let size=doc.dimensions();
        let (book,work)=if let Some(exact)=self.exact(size,b){exact}else{
            if !self.fine.is_empty(){b.warn(PARTIAL);}
            self.ordinary(size,b)?
        };
        let mut stage=Document::new(doc.width,doc.height,doc.depth)?;
        if let Some(root)=doc.metadata.get(path::ROOT){
            if root.len()>b.free/16{b.preserve(SKIP);return Ok(());}
            stage.metadata.insert(path::ROOT.into(),root.clone());
        }
        let result=(||->Res<()>{
            if !book.items.is_empty(){path::set_book(&mut stage,&book)?;}
            if work.is_some(){path::set_work(&mut stage,work.as_ref())?;}
            Ok(())
        })();
        if result.is_err(){b.preserve(SKIP);return Ok(());}
        if let Some(root)=stage.metadata.remove(path::ROOT){
            if root.len()>b.free/2{b.preserve(SKIP);return Ok(());}
            b.claim(root.len())?;
            doc.metadata.insert(path::ROOT.into(),root);
        }
        Ok(())
    }
}

impl Directory{
    pub(crate) fn plan(doc:&Document,b:&mut Budget<'_>)->Res<Self>{
        let mut dir=Self::default();
        let Some(input)=doc.metadata.get(path::ROOT)else{return Ok(dir);};
        if !input.contains("\"paths\"")&&!input.contains("\"workPath\""){return Ok(dir);}
        if input.len()>path::DIRECTORY_LIMIT||input.len().saturating_mul(16)>b.free{
            b.warn(SKIP);return Ok(dir);
        }
        let mut book=path::book(doc).unwrap_or_else(|_|{b.warn(SKIP);Book::default()});
        let mut work=path::work_path(doc).unwrap_or_else(|_|{b.warn(SKIP);None});
        if validate(&mut book,&mut work).is_err(){b.warn(SKIP);return Ok(dir);}
        let size=doc.dimensions();
        if let Some(p)=&work{
            if let Some(data)=outline(p,size){
                dir.rows.insert(1025,(vec![],data));
            }else{b.warn(SKIP);}
        }
        let mut used=BTreeSet::new();
        let mut names=Vec::with_capacity(book.items.len());
        let mut controls=Vec::new();
        let mut live=false;
        let can_store=book.items.iter().map(|i|i.vector.items.len()).sum::<usize>()<=2048;
        let mut clipping=None;
        for item in &book.items{
            b.ctx.checkpoint()?;
            let Some(data)=outline(&item.vector,size)else{b.warn(SKIP);continue;};
            let index=names.len();
            let name=short(&mut used,&item.name,index);
            if let Some(clip)=&book.clip&&clip.id==item.id{
                let mut link=vec![name.len()as u8];
                link.extend_from_slice(name.as_bytes());
                link.extend_from_slice(&((clip.flatness*65536.).round()as u32).to_be_bytes());
                let rule=match item.vector.items.first().map(|c|c.style.rule){
                    Some(path::Rule::Evenodd)=>1u16,Some(path::Rule::Nonzero)=>2,None=>0,
                };
                link.extend_from_slice(&rule.to_be_bytes());
                clipping=Some(link);
            }
            dir.rows.insert(2000+index as u16,(name.into_bytes(),data));
            if can_store{
                let info=origin::fields(&item.vector,f64::from(doc.dpi));
                live|=info.is_some();
                let fields=info.unwrap_or_else(||Fields::from([("keyDescriptorList".into(),Field::List(vec![]))]));
                controls.push(Field::Object("null".into(),fields));
            }
            let info=Fields::from([("pathUnicodeName".into(),Field::Text(item.name.clone()))]);
            names.push(Field::Object("pathInfoClass".into(),info));
        }
        if let Some(link)=clipping{dir.rows.insert(2999,(vec![],link));}
        else if book.clip.is_some(){b.warn(CLIP);}
        if live{
            let fields=Fields::from([("keyRootDescriptorList".into(),Field::List(controls))]);
            let mut raw=Vec::new();
            descriptor::write(&mut raw,"null",&fields);
            if raw.len()<=PRECISE&&raw.len().saturating_mul(32)<=b.free/2{dir.rows.insert(3000,(vec![],raw));}
            else{b.warn(PARTIAL);}
        }
        if !names.is_empty(){
            let fields=Fields::from([("pathList".into(),Field::List(names))]);
            descriptor::write(&mut dir.names,"pathsDataClass",&fields);
        }
        if dir.rows.is_empty(){return Ok(dir);}
        dir.bytes=dir.rows.values().map(|(n,v)|n.len()+v.len()+256).sum::<usize>()+dir.names.len();
        if dir.bytes>b.free/2{b.warn(SKIP);return Ok(Self::default());}
        b.claim(dir.bytes)?;
        if input.len()<=PRECISE&&let Ok(data)=serde_json::to_vec(&(&book,&work))
            &&data.len()+36<=PRECISE&&data.len().saturating_mul(24)<=b.free{
            b.claim(data.len()+36)?;
            let signature=dir.digest(size,&data);
            dir.fine.extend_from_slice(b"MDP1");
            dir.fine.extend_from_slice(&signature);
            dir.fine.extend_from_slice(&data);
        }else{b.warn(PARTIAL);}
        Ok(dir)
    }
    pub(crate) fn replaces(&self,id:u16)->bool{
        if id==1025{self.rows.contains_key(&1025)}
        else{resource(id)&&self.rows.range(2000..).next().is_some()}
    }
    pub(crate) fn resources<W:Write+Seek>(&self,w:&mut Output<W>)->Res<()>{
        for (&id,(name,data)) in &self.rows{
            w.put(b"8BIM")?;w.u16(id)?;
            w.u8(name.len()as u8)?;w.put(name)?;w.pad(1+name.len()as u64,2)?;
            w.size(data.len()as u64,false)?;w.put(data)?;w.pad(data.len()as u64,2)?;
        }
        Ok(())
    }
    pub(crate) fn tags<W:Write+Seek>(&self,w:&mut Output<W>,h:Header)->Res<()>{
        if !self.names.is_empty(){w.tag(WIDE,&self.names,h.long(),4)?;}
        if !self.fine.is_empty(){w.tag(FINE,&self.fine,h.long(),4)?;}
        Ok(())
    }
}
