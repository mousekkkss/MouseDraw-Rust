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
    placed_digest:String,
    dimensions:Coord,
}
#[derive(Clone)]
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
    fn describe(&self,layer:u64,dpi:f32,fx:Option<Field>)->Vec<u8>{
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
        if let Some(fx)=fx{fields.insert("filterFX".into(),fx);}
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
    fn original(&self,data:Arc<[u8]>,ctx:&Context)->Res<filters::Original>{
        let (fmt,_)=format(&data).ok_or(INVALID)?;
        if native_size(&data).is_some_and(|s|s!=self.size){return Err(INVALID.into());}
        let decode=|p:[f64;8]|geometry::placement(self.size,&Field::List(p.into_iter().map(Field::Real).collect())).ok_or(INVALID);
        let digest=sha(&data,ctx)?;
        let info=json!({"id":self.id,"name":self.name,"format":fmt,"dimensions":self.size,"digest":digest,
            "linked":false,"matrix":decode(self.quad)?,"reset":decode(self.reset)?,"levels":self.levels,
            "variant":(self.variant>=0).then_some(self.variant)});
        Ok(filters::Original{info:info.to_string().into(),key:format!("{PREFIX}{}",self.id),data})
    }
}
pub(super) fn original(doc:&Document,ctx:&Context)->Res<filters::Original>{
    let raw=doc.active_layer().metadata.get(effect::SMART).ok_or(INVALID)?;
    let i=Instance::parse(raw).ok_or(INVALID)?;
    let data=doc.assets.get(&format!("{PREFIX}{}",i.id)).ok_or(INVALID)?;
    if format(data).is_none_or(|(fmt,_)|fmt!=i.format)||sha(data,ctx)?!=i.digest{return Err(INVALID.into());}
    i.original(data.clone(),ctx)
}
#[derive(Default)]
pub(crate) struct Placement{pub native:Option<Vec<u8>>,pub exact:Option<Vec<u8>>}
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
        let placed_digest=match &data{Data::Generated(v)=>sha(v,b.ctx)?,Data::Original(_)=>i.digest.clone()};
        self.entries.insert(i.token.clone(),Link{file,kind,data,digest:i.digest.clone(),placed_digest,dimensions:i.size});
        Ok(())
    }
    fn raster_source(&mut self,doc:&Document,l:&Layer,pixels:&Tiles,b:&mut Budget<'_>)->Res<Instance>{
        if self.entries.len()>=1024||self.key.is_none()||self.depth>=MAX_NEST{return Err(LIMIT.into());}
        let cap=(b.free/3).min(self.remaining.saturating_sub(1024));
        if cap<1<<20{return Err(LIMIT.into());}
        let mut image=Document::new(doc.width,doc.height,doc.depth)?;
        image.paper=None;image.dpi=doc.dpi;
        image.active_mut().pixels=pixels.clone();
        image.active_mut().name="滤镜原图".into();
        if let Some(icc)=doc.assets.get(ICC_KEY){image.assets.insert(ICC_KEY.into(),icc.clone());}
        let mut output=Bounded{data:Cursor::new(Vec::new()),cap};
        write::save_at(&mut output,&image,Format::Psb,b.free/3,b.ctx,self.depth+1)?;
        let payload=output.data.into_inner();
        let digest=sha(&payload,b.ctx)?;
        let seed=format!("layer-{}-{digest}",l.id);
        let id=format!("{:x}",Sha256::digest(seed.as_bytes()))[..32].to_string();
        let token=uuid(&id).ok_or(INVALID)?;
        if self.entries.contains_key(&token)||doc.assets.contains_key(&format!("{PREFIX}{id}")){return Err(INVALID.into());}
        let size=doc.dimensions();
        let quad=geometry::corners(size,[1.,0.,0.,0.,1.,0.,0.,0.,1.]).ok_or(INVALID)?;
        let mut file=vec![];
        binary::unicode("Filter.psb\0",&mut file)?;
        b.claim(payload.capacity()+1024)?;
        self.remaining-=payload.len()+1024;
        self.entries.insert(token.clone(),Link{
            data:Data::Generated(payload),kind:*b"8BPB",file,digest:digest.clone(),placed_digest:digest.clone(),dimensions:size,
        });
        Ok(Instance{token,id,digest,name:"Filter".into(),format:"psb".into(),size,quad,reset:quad,variant:-1,levels:1})
    }
    fn filtered(&mut self,doc:&Document,l:&Layer,b:&mut Budget<'_>)->Res<Placement>{
        let stack=filters::load(doc,l,b)?;
        let source=if effect::smart(l){
            Some(Instance::parse(l.metadata.get(effect::SMART).ok_or(INVALID)?).ok_or(INVALID)?)
        }else{None};
        if let Some(fx)=filters::native(&stack,doc.dimensions()){
            let instance=match &source{
                Some(i)=>self.prepare(doc,i,b).map(|_|i.clone()),
                None=>self.raster_source(doc,l,&stack.base,b),
            };
            if let Ok(i)=instance{
                let entry=self.entries.get(&i.token).ok_or(INVALID)?;
                let data=i.describe(l.id,doc.dpi,Some(fx));
                b.claim(data.capacity())?;
                let token=filters::Binding{descriptor:&data,digest:&entry.placed_digest};
                let exact=filters::encode(doc,l,&stack,Some(token),None,b).ok();
                b.ctx.checkpoint()?;
                b.warn(filters::NATIVE);
                return Ok(Placement{native:Some(data),exact});
            }
            b.ctx.checkpoint()?;
        }
        // Unsupported effects are shown through the visible raster. A
        // separate, bounded capture keeps just this stack's editable data.
        let free=b.free;
        let backup=if let Some(i)=source{
            let mut local=Self::new(doc,self.depth);
            local.key=Some(*b"lnk2");
            local.prepare(doc,&i,b)?;
            let link=local.entries.remove(&i.token).ok_or(INVALID)?;
            let bytes=match link.data{Data::Original(raw)=>raw,Data::Generated(raw)=>raw.into()};
            Some(i.original(bytes,b.ctx)?)
        }else{None};
        let exact=filters::encode(doc,l,&stack,None,backup,b)?;
        b.free=free.saturating_sub(exact.capacity());b.warn(filters::CUSTOM);
        Ok(Placement{native:None,exact:Some(exact)})
    }
    pub(crate) fn layer(&mut self,doc:&Document,l:&Layer,tags:&mut Vec<String>,b:&mut Budget<'_>)->Res<Placement>{
        let stack=effect::has_stack(l);
        let raw=l.metadata.get(effect::SMART);
        if !stack&&raw.is_none(){return Ok(Placement::default());}
        tags.retain(|key|!matches!(extra::tag(key).as_ref(),Some(b"SoLd"|b"SoLE"|b"PlLd"|b"plLd"|b"mDfx")));
        if l.group||effect::text(l)||effect::adjustment(l){b.warn(LEGACY);return Ok(Placement::default());}
        if stack{
            let free=b.free;let count=self.entries.len();
            return match self.filtered(doc,l,b){
                Ok(p)=>Ok(p),
                Err(e)=>{
                    b.ctx.checkpoint()?;
                    if self.entries.len()!=count{return Err(e);}
                    b.free=free;b.warn(filters::PIXELS);Ok(Placement::default())
                }
            };
        }
        let Some(i)=raw.and_then(|s|Instance::parse(s))else{b.warn(LEGACY);return Ok(Placement::default());};
        if self.prepare(doc,&i,b).is_err(){b.ctx.checkpoint()?;b.warn(LEGACY);return Ok(Placement::default());}
        let out=i.describe(l.id,doc.dpi,None);
        b.claim(out.capacity())?;
        Ok(Placement{native:Some(out),exact:None})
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
