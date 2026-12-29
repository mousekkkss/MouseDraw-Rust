use super::*;
use std::io::{Cursor,SeekFrom};

// Nesting always writes through the same concrete type. The byte ceiling is
// enforced during encoding, including seeks back to patch section lengths.
struct Bounded{data:Cursor<Vec<u8>>,cap:usize}
impl Write for Bounded{
    fn write(&mut self,bytes:&[u8])->io::Result<usize>{
        let end=self.data.position().saturating_add(bytes.len() as u64);
        if end>self.cap as u64{return Err(io::Error::other(LIMIT));}
        let out=self.data.get_mut();
        if end as usize>out.capacity(){
            let target=(end as usize).max(out.capacity().saturating_mul(2)).max(4096).min(self.cap);
            out.try_reserve_exact(target-out.len()).map_err(|_|io::Error::other(LIMIT))?;
        }
        self.data.write(bytes)
    }
    fn flush(&mut self)->io::Result<()>{Ok(())}
}
impl Seek for Bounded{
    fn seek(&mut self,target:SeekFrom)->io::Result<u64>{
        let n=self.data.seek(target)?;
        if n>self.cap as u64{return Err(io::Error::other(LIMIT));}
        Ok(n)
    }
}
enum Data{Original(Arc<[u8]>),Generated(Vec<u8>)}
impl Data{
    fn bytes(&self)->&[u8]{match self{Self::Original(b)=>b,Self::Generated(b)=>b}}
}
struct Link{
    file:Vec<u8>,
    kind:[u8;4],
    data:Data,
    digest:String,
    dimensions:Coord,
}
struct Instance{
    token:String,
    id:String,
    digest:String,
    name:String,
    format:String,
    size:Coord,
    quad:[f64;8],
    reset:[f64;8],
    variant:i32,
    levels:u8,
}
impl Instance{
    fn parse(raw:&str)->Option<Self>{
        if raw.len()>4096{return None;}
        let v:Value=serde_json::from_str(raw).ok()?;
        let id=v["id"].as_str()?.to_owned();
        let digest=v["digest"].as_str()?;
        if digest.len()!=64||!digest.bytes().all(|c|c.is_ascii_hexdigit()){return None;}
        let size=size(serde_json::from_value(v["dimensions"].clone()).ok()?)?;
        let matrix=|key:&str|geometry::corners(size,serde_json::from_value(v[key].clone()).ok()?);
        let levels=u8::try_from(v["levels"].as_u64()?).ok()?;
        if !(1..=MAX_NEST).contains(&levels){return None;}
        let variant=if v["variant"].is_null(){-1}else{i32::try_from(v["variant"].as_u64()?).ok()?};
        Some(Self{token:uuid(&id)?,id,digest:digest.to_owned(),name:title(v["name"].as_str()?),
            format:v["format"].as_str()?.to_owned(),size,quad:matrix("matrix")?,reset:matrix("reset")?,variant,levels})
    }
    fn describe(&self,layer:u64,dpi:f32)->Vec<u8>{
        use Field::{Int,Real,Text,Object,List,Unit};
        let size=Object("Pnt ".into(),Fields::from([
            ("Wdth".into(),Real(self.size[0]as f64)),("Hght".into(),Real(self.size[1]as f64))
        ]));
        let token=Sha256::digest(format!("{}-{layer}",self.token).as_bytes());
        let instance=uuid(&format!("{token:x}")[..32]).expect("hex digest");
        let time=Object("null".into(),Fields::from([("numerator".into(),Int(0)),("denominator".into(),Int(600))]));
        let frame=|p:[f64;8]|List(p.into_iter().map(Real).collect());
        let mut fields=Fields::from([
            ("Idnt".into(),Text(self.token.clone())),("placed".into(),Text(instance)),
            ("PgNm".into(),Int(1)),("totalPages".into(),Int(1)),("frameCount".into(),Int(0)),
            ("duration".into(),time.clone()),("frameStep".into(),time),
            ("Annt".into(),Int(16)),("Type".into(),Int(2)),
            ("Trnf".into(),frame(self.quad)),("nonAffineTransform".into(),frame(self.quad)),
            ("warp".into(),geometry::identity_warp(self.size)),("Sz  ".into(),size),
            ("Rslt".into(),Unit(*b"#Rsl",f64::from(dpi))),
            ("mouseDrawReset".into(),frame(self.reset)),("mouseDrawSourceDepth".into(),Int(i32::from(self.levels))),
        ]);
        if self.variant>=0{
            fields.insert("comp".into(),Int(self.variant));
            fields.insert("compInfo".into(),Object("null".into(),Fields::from([
                ("compID".into(),Int(self.variant)),("originalCompID".into(),Int(-1))
            ])));
        }
        let mut out=b"soLD\0\0\0\x04".to_vec();
        descriptor::write(&mut out,"null",&fields);
        out.resize(out.len().next_multiple_of(4),0);out
    }
}
pub(crate) struct Export{
    depth:u8,
    entries:BTreeMap<String,Link>,
    remaining:usize,
    key:Option<[u8;4]>,
}
impl Export{
    pub(crate) fn new(doc:&Document,depth:u8)->Self{
        let global=extra::keys(doc.metadata.get(extra::TAGS));
        let key=[*b"lnk2",*b"lnk3",*b"lnkD"].into_iter()
            .find(|t|!global.iter().any(|label|extra::tag(label)==Some(*t)));
        Self{depth,entries:BTreeMap::new(),remaining:MAX_PAYLOAD,key}
    }
    fn prepare(&mut self,doc:&Document,i:&Instance,b:&mut Budget<'_>)->Res<()>{
        if let Some(previous)=self.entries.get(&i.token){
            if previous.digest!=i.digest||previous.dimensions!=i.size{return Err(INVALID.into());}
            return Ok(());
        }
        if self.entries.len()>=1024||self.key.is_none()||self.depth.saturating_add(i.levels)>MAX_NEST{
            return Err(LIMIT.into());
        }
        let raw=doc.assets.get(&format!("{PREFIX}{}",i.id)).ok_or(INVALID)?;
        if raw.len()>MAX_PAYLOAD||sha(raw,b.ctx)?!=i.digest{return Err(INVALID.into());}
        let available=self.remaining.checked_sub(1024).ok_or(LIMIT)?;
        let data=if raw.starts_with(mousedraw_mds::MAGIC)&&i.format=="mds"{
            // Never transplant the MDS envelope or open references from it.
            // Only a fresh layered PSB representing the current revision is written.
            let cap=b.free/4;
            if cap<1<<20{return Err(LIMIT.into());}
            let inner=mousedraw_mds::decode_with_limit(raw,cap*2,b.ctx)?;
            if inner.dimensions()!=i.size{return Err(INVALID.into());}
            let mut output=Bounded{data:Cursor::new(Vec::new()),cap:cap.min(available)};
            let warnings=write::save_at(&mut output,&inner,Format::Psb,cap,b.ctx,self.depth+1)?;
            for message in warnings{b.warn(&message);}
            let bytes=output.data.into_inner();
            b.claim(bytes.capacity())?;
            Data::Generated(bytes)
        }else{
            if raw.len()>available||format(raw).is_none_or(|(fmt,_)|fmt!=i.format)
                ||native_size(raw).is_some_and(|size|size!=i.size){return Err(INVALID.into());}
            Data::Original(raw.clone())
        };
        let (extension,kind)=format(data.bytes()).ok_or(INVALID)?;
        let mut file=Vec::new();
        binary::unicode(&format!("{}.{}\0",i.name,extension),&mut file)?;
        let used=data.bytes().len()+1024;
        b.claim(1024)?;
        self.remaining=self.remaining.checked_sub(used).ok_or(LIMIT)?;
        self.entries.insert(i.token.clone(),Link{file,kind,data,digest:i.digest.clone(),dimensions:i.size});
        Ok(())
    }
    pub(crate) fn layer(&mut self,doc:&Document,l:&Layer,tags:&mut Vec<String>,b:&mut Budget<'_>)->Res<Option<Vec<u8>>>{
        let Some(raw)=l.metadata.get(effect::SMART)else{return Ok(None);};
        if l.group||effect::text(l)||effect::adjustment(l)||effect::has_stack(l){
            b.warn(LEGACY);return Ok(None);
        }
        let Some(i)=Instance::parse(raw)else{b.warn(LEGACY);return Ok(None);};
        if self.prepare(doc,&i,b).is_err(){b.ctx.checkpoint()?;b.warn(LEGACY);return Ok(None);}
        let out=i.describe(l.id,doc.dpi);
        b.claim(out.capacity())?;
        tags.retain(|key|!matches!(extra::tag(key).as_ref(),Some(b"SoLd"|b"SoLE"|b"PlLd"|b"plLd")));
        Ok(Some(out))
    }
    pub(crate) fn write<W:Write+Seek>(&self,w:&mut Output<W>,h:Header,b:&mut Budget<'_>)->Res<()>{
        if self.entries.is_empty(){return Ok(());}
        let key=self.key.ok_or(BAD)?;
        w.put(b"8BIM")?;w.put(&key)?;
        w.section(h.long()&&long_tag(&key),4,|w|{
            for (id,link) in &self.entries{
                w.section(true,4,|w|{
                    w.put(b"liFD")?;w.u32(2)?;w.pascal(id,1)?;w.put(&link.file)?;
                    w.put(&link.kind)?;w.put(&[0;4])?;
                    let bytes=link.data.bytes();
                    w.size(bytes.len()as u64,true)?;w.u8(0)?;
                    for piece in bytes.chunks(256<<10){b.ctx.checkpoint()?;w.put(piece)?;}
                    Ok(())
                })?;
            }
            Ok(())
        })
    }
}
