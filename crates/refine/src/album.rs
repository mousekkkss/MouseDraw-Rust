//! Stable slots in the existing project attachment table. Released interior
//! slots retain no image data. The legacy exporter compacts these holes on
//! its own copy, without renumbering live documents or other attachments.
use super::*;
use guards::Work;

const PREFIX:&str="mds1.asset.";
const MAX_SLOTS:usize=2048;
const PART:usize=256<<10;
const MAX_REFS:usize=65536;
fn key(i:usize)->String{format!("{PREFIX}{i}")}
fn identity(data:&Bytes)->usize{data.as_ptr()as usize}
fn split(mut n:usize)->Vec<usize>{
    let mut parts=vec![];
    while n>0{
        let size=if n==PART+1{PART-1}else{n.min(PART)};
        parts.push(size);
        n-=size;
    }
    parts
}

#[derive(Clone)]
struct Picture{
    original:Bytes,
    safe:Bytes,
    info:ImageInfo,
}
#[derive(Clone,Default)]
pub(crate) struct Index{
    pictures:BTreeMap<usize,Picture>,
}
impl Index{
    pub fn is_empty(&self)->bool{self.pictures.is_empty()}
    pub fn matches(&self,doc:&Document)->bool{
        self.pictures.iter().all(|(&i,p)|doc.assets.get(&key(i)).is_some_and(|v|Arc::ptr_eq(v,&p.original)))
    }
    pub fn unique(&self,doc:&Document,root:&Value,w:&mut Work<'_>)->Result<()>{
        if self.pictures.is_empty(){return Ok(());}
        Self::external(doc,root,w,|i|{
            if self.pictures.contains_key(&i){return Err("精修图片与其他类型的附件共用同一编号，未替换".into());}
            Ok(())
        })
    }
    fn external(doc:&Document,root:&Value,w:&mut Work<'_>,mut visit:impl FnMut(usize)->Result<()>)->Result<()>{
        let mut check=|id:&Value|if id.is_null(){Ok(())}else{visit(index(id)?)};
        for p in ["/cropSource/data","/extra/colorManagement/assigned/attachment",
            "/extra/colorManagement/proof/target/attachment"]{
            if let Some(id)=root.pointer(p){check(id)?;}
        }
        if let Some(rows)=root.pointer("/referenceBoard/photos").and_then(Value::as_array){
            for row in rows{
                check(&row["data"])?;
                check(&row["thumb"])?;
            }
        }
        if let Some(fields)=root.get("margins").and_then(Value::as_object){
            for pieces in fields.values().filter_map(Value::as_array){
                for p in pieces{check(&p["attachment"])?;}
            }
        }
        if let Some(raw)=doc.metadata.get("mds1.patterns"){
            let patterns=w.parse(raw,192<<10)?;
            for id in patterns.as_object().ok_or(BAD)?.keys(){
                check(&Value::from(id.parse::<usize>().map_err(|_|BAD)?))?;
            }
        }
        for layer in &doc.layers{
            w.ctx.checkpoint()?;
            let Some(raw)=layer.metadata.get(ROW).filter(|s|s.contains("attachment")||s.contains("\\u"))else{continue;};
            let saved=w.left;
            let row=w.parse(raw,guards::ROOT_LIMIT)?;
            for p in ["/smart/attachment","/smart/develop/attachment","/gradient/fill/tile/attachment"]{
                if let Some(id)=row.pointer(p){check(id)?;}
            }
            w.left=saved;
        }
        Ok(())
    }
}
fn index(id:&Value)->Result<usize>{
    id.as_u64().filter(|&n|n<MAX_SLOTS as u64).map(|n|n as usize).ok_or_else(||MISSING.into())
}

pub(crate) struct Reader<'a>{
    doc:&'a Document,
    pub images:Index,
    total:usize,
    blocked:BTreeSet<usize>,
}
impl<'a> Reader<'a>{
    pub fn new(doc:&'a Document)->Self{Self{doc,images:Index::default(),total:0,blocked:BTreeSet::new()}}
    pub fn recovering(doc:&'a Document,root:&Value,w:&mut Work<'_>)->Result<Self>{
        let mut reader=Self::new(doc);
        Index::external(doc,root,w,|i|{reader.blocked.insert(i);Ok(())})?;
        w.claim(reader.blocked.len()*64)?;
        Ok(reader)
    }
    /// Missing MDS 2 assets are omitted by the block reader. Recreate
    /// only the holes left by the refinement catalog, never shift another
    /// tool's index or claim an attachment that belongs to two domains.
    pub fn references(&self,board:&Value)->BTreeSet<usize>{
        let mut refs=BTreeSet::new();
        let mut note=|v:&Value|{
            if let Ok(i)=index(v)&&!self.blocked.contains(&i){refs.insert(i);}
        };
        note(&board["source"]);note(&board["matte"]);
        for row in board["boxes"].as_array().into_iter().flatten(){
            for path in ["/mask/data","/displayMask/data","/lockArea/data","/lockImage/data","/link/data","/link/paint/data"]{
                if let Some(id)=row.pointer(path){note(id);}
            }
            for item in row["candidates"].as_array().into_iter().flatten(){note(&item["data"]);}
        }
        refs
    }
    pub fn restore_slots(&self,next:&mut Document,refs:BTreeSet<usize>,w:&mut Work<'_>)->Result<()>{
        if refs.is_empty(){return Ok(());}
        let mut count=0;
        for key in next.assets.keys().filter_map(|k|k.strip_prefix(PREFIX)){
            let i=key.parse::<usize>().map_err(|_|MISSING)?;
            if i>=MAX_SLOTS||i.to_string()!=key{return Err(MISSING.into());}
            count=count.max(i+1);
        }
        w.claim(128*(count+refs.len()))?;
        let mut lengths=Vec::with_capacity(count);
        let mut total=0usize;
        let old=if let Some(raw)=next.metadata.get(PARTS){
            if raw.len()>8<<20||raw.matches('[').count()>MAX_SLOTS+1||
                raw.matches(',').count()>MAX_REFS*4+MAX_SLOTS{return Err(BIG.into());}
            w.claim(raw.len()*5)?;
            serde_json::from_str::<Vec<Vec<usize>>>(raw).unwrap_or_default()
        }else{vec![]};
        for i in 0..count{
            let name=key(i);
            if refs.contains(&i)&&!self.images.pictures.contains_key(&i){
                next.assets.insert(name.clone(),Arc::from([]));
            }
            let n=next.assets.get(&name).ok_or(MISSING)?.len();
            if n==1||n>MAX_IMAGES-total{return Err(BIG.into());}
            total+=n;
            let prior=old.get(i).filter(|p|p.iter().all(|k|(2..=PART+1).contains(k))&&
                p.iter().map(|&n|n as u64).sum::<u64>()==n as u64);
            lengths.push(prior.cloned().unwrap_or_else(||split(n)));
        }
        while lengths.last().is_some_and(Vec::is_empty){
            lengths.pop();next.assets.remove(&key(lengths.len()));
        }
        if lengths.is_empty(){next.metadata.remove(PARTS);}
        else if lengths!=old{
            let parts=serde_json::to_string(&lengths).map_err(|_|BAD)?;
            w.claim(parts.len()*2)?;
            next.metadata.insert(PARTS.into(),parts.into());
        }
        Ok(())
    }
    pub fn fetch(&mut self,id:&Value,w:&mut Work<'_>)->Result<(Bytes,ImageInfo)>{
        w.ctx.checkpoint()?;
        let i=index(id)?;
        if self.blocked.contains(&i){return Err(MISSING.into());}
        let raw=self.doc.assets.get(&key(i)).ok_or(MISSING)?;
        if raw.len()>MAX_IMAGE||raw.len()>MAX_IMAGES-self.total{return Err(BIG.into());}
        self.total+=raw.len();
        if let Some(prior)=self.images.pictures.get(&i){return Ok((prior.safe.clone(),prior.info));}
        w.claim(256)?;
        let (info,safe)=raster::clean(raw,w)?;
        self.images.pictures.insert(i,Picture{original:raw.clone(),safe:safe.clone(),info});
        Ok((safe,info))
    }
}

struct Slots{
    bytes:Vec<Bytes>,
    lengths:Vec<Vec<usize>>,
    changed:bool,
}
impl Slots{
    fn load(doc:&Document,w:&mut Work<'_>)->Result<Self>{
        let count=doc.assets.keys().filter(|k|k.starts_with(PREFIX)).count();
        if count>MAX_SLOTS{return Err(BIG.into());}
        w.claim(128*count)?;
        let bytes=(0..count).map(|i|doc.assets.get(&key(i)).cloned().ok_or(MISSING))
            .collect::<std::result::Result<Vec<_>,_>>()?;
        let mut total=0usize;
        for data in &bytes{
            if data.len()==1||data.len()>MAX_IMAGES-total{return Err(BIG.into());}
            total+=data.len();
        }
        let raw=doc.metadata.get(PARTS);
        let lengths=if let Some(text)=raw{
            if text.len()>8<<20||text.matches('[').count()>MAX_SLOTS+1||text.matches(',').count()>MAX_REFS*4+MAX_SLOTS{
                return Err(MISSING.into());
            }
            w.claim(text.len()*4+count*128)?;
            let lengths:Vec<Vec<usize>>=serde_json::from_str(text).map_err(|_|MISSING)?;
            if lengths.len()!=count{return Err(MISSING.into());}
            let mut refs=0usize;
            for (i,parts) in lengths.iter().enumerate(){
                refs+=parts.len();
                if refs>MAX_REFS*4||parts.iter().any(|n|!(2..=PART+1).contains(n))||
                    parts.iter().map(|&n|n as u64).sum::<u64>()!=bytes[i].len()as u64{return Err(MISSING.into());}
            }
            lengths
        }else{
            bytes.iter().map(|v|split(v.len())).collect()
        };
        Ok(Self{bytes,lengths,changed:count!=0&&raw.is_none()})
    }
    fn set(&mut self,i:usize,data:Bytes){
        if i==self.bytes.len(){
            self.lengths.push(split(data.len()));self.bytes.push(data);
        }else{
            if Arc::ptr_eq(&data,&self.bytes[i]){return;}
            self.lengths[i]=split(data.len());self.bytes[i]=data;
        }
        self.changed=true;
    }
}
pub(crate) fn check_catalog(doc:&Document,w:&mut Work<'_>)->Result<()>{
    Slots::load(doc,w).map(|_|())
}

pub(crate) struct Writer{
    slots:Slots,
    original:usize,
    known:BTreeMap<usize,(usize,ImageInfo)>,
    free:BTreeSet<usize>,
    output:Index,
    total:usize,
}
impl Writer{
    pub fn new(doc:&Document,board:Option<&Board>,index:&Index,w:&mut Work<'_>)->Result<Self>{
        let slots=Slots::load(doc,w)?;
        let original=slots.bytes.len();
        let mut free=slots.bytes.iter().enumerate().filter_map(|(i,v)|v.is_empty().then_some(i)).collect::<BTreeSet<_>>();
        let mut retained=BTreeSet::new();
        if let Some(b)=board{
            let mut keep=|data:&Bytes|{retained.insert(identity(data));};
            for data in b.source.iter().chain(&b.matte){keep(data);}
            for frame in &b.boxes{
                for mask in [&frame.mask,&frame.display_mask,&frame.lock_area,&frame.lock_image].into_iter().flatten(){
                    keep(&mask.data);
                }
                if let Some(link)=&frame.link{
                    keep(&link.data);
                    if let Some(paint)=&link.paint{keep(&paint.data);}
                }
                for c in &frame.candidates{keep(&c.data);}
            }
        }
        let mut known=BTreeMap::new();
        for (&i,pic) in &index.pictures{
            let ptr=identity(&pic.safe);
            if retained.contains(&ptr)&&!known.contains_key(&ptr){known.insert(ptr,(i,pic.info));}
            else{free.insert(i);}
        }
        Ok(Self{slots,original,free,known,output:Index::default(),total:0})
    }
    pub fn add(&mut self,raw:&Bytes,w:&mut Work<'_>)->Result<(usize,ImageInfo)>{
        w.ctx.checkpoint()?;
        if raw.len()>MAX_IMAGE||raw.len()>MAX_IMAGES-self.total{return Err(BIG.into());}
        self.total+=raw.len();
        let ptr=identity(raw);
        let (i,info,bytes)=if let Some(&(i,info))=self.known.get(&ptr){
            if self.output.pictures.contains_key(&i){return Ok((i,info));}
            (i,info,raw.clone())
        }else{
            let i=self.free.pop_first().unwrap_or(self.slots.bytes.len());
            if i>=MAX_SLOTS{return Err(BIG.into());}
            let (info,bytes)=raster::clean(raw,w)?;
            self.known.insert(ptr,(i,info));
            (i,info,bytes)
        };
        w.claim(256)?;
        self.slots.set(i,bytes.clone());
        self.output.pictures.insert(i,Picture{original:bytes.clone(),safe:bytes,info});
        Ok((i,info))
    }
    pub fn finish(mut self,doc:&mut Document,w:&mut Work<'_>)->Result<Index>{
        for i in self.free{
            if !self.slots.bytes[i].is_empty(){self.slots.set(i,Arc::<[u8]>::from([]));}
        }
        if !self.slots.changed{return Ok(self.output);}
        while self.slots.bytes.last().is_some_and(|v|v.is_empty()){
            self.slots.bytes.pop();self.slots.lengths.pop();
        }
        let mut sum=0usize;
        for data in &self.slots.bytes{
            if data.len()>MAX_IMAGES-sum{return Err(BIG.into());}
            sum+=data.len();
        }
        for i in self.slots.bytes.len()..self.original{doc.assets.remove(&key(i));}
        for (i,data) in self.slots.bytes.into_iter().enumerate(){doc.assets.insert(key(i),data);}
        if self.slots.lengths.is_empty(){doc.metadata.remove(PARTS);}
        else{
            let raw=serde_json::to_string(&self.slots.lengths).map_err(|_|BAD)?;
            w.claim(raw.len()*2)?;
            doc.metadata.insert(PARTS.into(),raw.into());
        }
        Ok(self.output)
    }
}
