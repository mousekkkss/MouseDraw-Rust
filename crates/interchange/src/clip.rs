//! Read-only CLIP import. The only source of bytes is the caller's stream.
//! A project retains neither an output path nor a live database connection.
use super::{bitmap,flatten,safe_size,Context,Depth,Document,Imported,Layer,Mode,Result,Tiles,ORIGINAL_KEY};
use std::{collections::BTreeMap,io::{Cursor,Read,Seek,SeekFrom},sync::Arc};

mod blocks;
mod plan;
mod reference;
mod sqlite;
#[cfg(test)]
mod tests;

pub const SIGNATURE:&[u8;8]=b"CSFCHUNK";
pub const REPORT:&str="interchange.clip.v1";
pub const PREVIEW:&str="interchange.clip.preview";
const MIB:usize=1<<20;
const MOBILE:bool=cfg!(target_os="android");
const SOURCE_MAX:usize=if MOBILE{128*MIB}else{512*MIB};
const DATABASE_MAX:usize=if MOBILE{16*MIB}else{64*MIB};
const PREVIEW_MAX:usize=if MOBILE{36*MIB}else{128*MIB};
const LIMIT:&str="CLIP 展开量超过当前内存或读取上限。请提高可用内存或在原软件中另存分层 PSD。";
const BAD:&str="CLIP 容器不完整、已加密或版本不支持，请检查原件或另存 PSD";
const SNAPSHOT:&str="CLIP 没有可读取的静态 PNG 合成预览";
const IO:&str="读取 CLIP 时文件提前结束或无法定位，请检查原件";
type Key=[u8;40];
type Stream<'a,R>=std::io::BufReader<&'a mut R>;

#[derive(Clone,Copy)]
struct Blob{at:u64,len:usize}
struct Archive{
    length:usize,
    database:Blob,
    blocks:BTreeMap<Key,Blob>,
}
#[derive(Clone,Copy)]
struct Budget<'a>{
    left:usize,
    locations:usize,
    compressed:usize,
    raw:usize,
    ctx:&'a Context,
}
impl<'a> Budget<'a>{
    fn new(limit:usize,ctx:&'a Context)->Result<Self>{
        ctx.checkpoint()?;
        Ok(Self{
            left:limit.checked_sub(3*MIB).ok_or(LIMIT)?,
            locations:if MOBILE{12000}else{40000},
            compressed:SOURCE_MAX.saturating_mul(2),
            raw:if MOBILE{512*MIB}else{2048*MIB},
            ctx,
        })
    }
    fn claim(&mut self,bytes:usize)->Result<()>{
        self.left=self.left.checked_sub(bytes).ok_or(LIMIT)?;
        Ok(())
    }
    fn bytes(&mut self,src:&mut (impl Read+Seek),chunk:Blob)->Result<Vec<u8>>{
        self.claim(chunk.len)?;
        src.seek(SeekFrom::Start(chunk.at)).map_err(|_|IO)?;
        let mut out=Vec::new();
        out.try_reserve_exact(chunk.len).map_err(|_|LIMIT)?;
        let mut buf=[0;32768];
        while out.len()<chunk.len{
            self.ctx.checkpoint()?;
            let n=buf.len().min(chunk.len-out.len());
            src.read_exact(&mut buf[..n]).map_err(|_|IO)?;
            out.extend_from_slice(&buf[..n]);
        }
        Ok(out)
    }
}
fn valid_key(value:&[u8])->bool{
    value.len()==40&&value[..8].eq_ignore_ascii_case(b"extrnlid")&&value[8..].iter().all(u8::is_ascii_hexdigit)
}
fn number(raw:&[u8],at:usize)->Result<u64>{
    Ok(u64::from_be_bytes(raw.get(at..at+8).ok_or(BAD)?.try_into().map_err(|_|BAD)?))
}
impl Archive{
    fn read(src:&mut (impl Read+Seek),work:&mut Budget<'_>)->Result<Self>{
        let len=src.seek(SeekFrom::End(0)).map_err(|_|IO)?;
        if len>SOURCE_MAX as u64{return Err(LIMIT.into());}
        src.rewind().map_err(|_|IO)?;
        let mut h=[0;80];
        src.read_exact(&mut h).map_err(|_|BAD)?;
        if &h[..8]!=SIGNATURE||number(&h,8)?!=len||number(&h,16)?!=24||&h[24..32]!=b"CHNKHead"
            ||number(&h,32)?!=40||number(&h,40)?!=256||number(&h,56)?!=16{
            return Err(BAD.into());
        }
        let index=number(&h,48)?;
        let mut database=None;
        let mut blocks=BTreeMap::new();
        let mut at=80;
        while at+16<=len{
            work.ctx.checkpoint()?;
            src.seek(SeekFrom::Start(at)).map_err(|_|IO)?;
            let mut head=[0;16];
            src.read_exact(&mut head).map_err(|_|IO)?;
            let bytes=number(&head,8)?;
            if bytes>len-at-16{return Err(BAD.into());}
            let size=bytes as usize;
            match &head[..8]{
                b"CHNKExta" if database.is_none()=>{
                    if size<56||blocks.len()>=65536{return Err(BAD.into());}
                    work.claim(160)?;
                    let mut chunk=[0;56];
                    src.read_exact(&mut chunk).map_err(|_|IO)?;
                    let key:Key=chunk[8..48].try_into().map_err(|_|BAD)?;
                    if number(&chunk,0)?!=40||number(&chunk,48)?!=bytes-56||!valid_key(&key)
                        ||blocks.insert(key,Blob{at:at+72,len:size-56}).is_some(){return Err(BAD.into());}
                }
                b"CHNKSQLi" if database.is_none()&&at==index=>{
                    if !(512..=DATABASE_MAX).contains(&size){return Err(LIMIT.into());}
                    database=Some(Blob{at:at+16,len:size});
                }
                b"CHNKFoot" if size==0&&at+16==len=>{
                    return Ok(Self{length:len as usize,database:database.ok_or(BAD)?,blocks});
                }
                _=>return Err(BAD.into()),
            }
            at+=16+bytes;
        }
        Err(BAD.into())
    }
}

struct Prepared{
    canvas:plan::Canvas,
    picture:Option<Vec<u8>>,
    plan:Result<plan::Plan>,
    work_left:usize,
    notes:Vec<String>,
}
fn load<R:Read+Seek>(
    src:&mut Stream<'_,R>,archive:&Archive,mode:Mode,preview_only:bool,work:&mut Budget<'_>,
)->Result<Prepared>{
    // One database image and at most one overflow record. Release both
    // before allocating tile planes. Never open a database by a path.
    let bytes=work.bytes(src,archive.database)?;
    work.claim(bytes.len())?;
    let mut db=sqlite::Database::open(&bytes,work.ctx)?;
    let mut notes=vec![];
    let canvas=plan::Canvas::read(&mut db,&mut notes)?;
    let mut picture=None;
    if db.has("CanvasPreview"){
        let mut local=*work;
        let scanned=db.each("CanvasPreview",512,PREVIEW_MAX+MIB,|row|{
            if picture.is_some()||!canvas.belongs(row)?{return Ok(());}
            if let Some(raw)=row.bytes("ImageData")&&header(raw).is_ok(){
                local.claim(raw.len())?;
                picture=Some(raw.to_vec());
            }
            Ok(())
        });
        work.ctx.checkpoint()?;
        if scanned.is_ok(){*work=local;}else{picture=None;}
        if picture.is_none(){notes.push("文件中的合成预览不可用。".into());}
    }
    let mut plan_budget=*work;
    let plan=if preview_only||mode==Mode::Merged&&picture.is_some(){Err(SNAPSHOT.into())}
        else{plan::Plan::read(&mut db,&canvas,&mut plan_budget,&mut notes)};
    work.ctx.checkpoint()?;
    let release=2*bytes.len();
    work.left+=release;
    let work_left=plan_budget.left+release;
    Ok(Prepared{canvas,picture,plan,work_left,notes})
}

fn header(raw:&[u8])->Result<[u32;2]>{
    if !(45..=PREVIEW_MAX).contains(&raw.len())||!raw.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"){
        return Err(SNAPSHOT.into());
    }
    let n=|at:usize|->u32{u32::from_be_bytes([raw[at],raw[at+1],raw[at+2],raw[at+3]])};
    let size=[n(16),n(20)];
    safe_size(size)?;
    if u64::from(size[0])*u64::from(size[1])>if MOBILE{36_000_000}else{128_000_000}{return Err(LIMIT.into());}
    let mut at=8;
    for _ in 0..16384{
        if at+12>raw.len(){break;}
        let bytes=n(at) as usize;
        if bytes>raw.len()-at-12{return Err(SNAPSHOT.into());}
        let tag=&raw[at+4..at+8];
        at+=12+bytes;
        if tag==b"acTL"{return Err(SNAPSHOT.into());}
        if tag==b"IEND"{
            if at==raw.len()&&bytes==0{return Ok(size);}
            return Err(SNAPSHOT.into());
        }
    }
    Err(SNAPSHOT.into())
}
fn decode_preview(raw:&[u8],work:&mut Budget<'_>)->Result<Document>{
    let size=header(raw)?;
    let mut layer=Layer::empty(1,"CLIP 合成预览");
    let info=bitmap::decode(Cursor::new(raw),&mut layer,[0,0],None,&mut work.left,work.ctx,false)?;
    if info.size!=size||info.animated{return Err(SNAPSHOT.into());}
    let mut doc=Document::new(size[0],size[1],info.depth)?;
    doc.paper=None;
    doc.layers[0]=layer;
    Ok(doc)
}

/// Read and decode-check the embedded static PNG without interpreting layer
/// tables, following links, retaining the archive or changing the source.
pub fn preview<R:Read+Seek>(input:&mut R,budget:usize,ctx:&Context)->Result<Vec<u8>>{
    let mut source=std::io::BufReader::new(input);
    let mut work=Budget::new(budget,ctx)?;
    let archive=Archive::read(&mut source,&mut work)?;
    let prepared=load(&mut source,&archive,Mode::Merged,true,&mut work)?;
    let png=prepared.picture.ok_or(SNAPSHOT)?;
    decode_preview(&png,&mut work)?;
    Ok(png)
}

/// Build a new in-memory document. Mode::Merged uses the saved appearance
/// when present. Unsupported layer storage may fall back to that image only
/// with an explicit user-facing warning. Cancellation cannot trigger fallback.
pub fn open<R:Read+Seek>(input:&mut R,mode:Mode,budget:usize,ctx:&Context)->Result<Imported>{
    let mut src=std::io::BufReader::new(input);
    let mut work=Budget::new(budget,ctx)?;
    let archive=Archive::read(&mut src,&mut work)?;
    let archive_work=work;
    let mut prepared=load(&mut src,&archive,mode,false,&mut work)?;
    let mut checked=None;
    if mode==Mode::Merged&&let Some(raw)=prepared.picture.as_deref(){
        let mut validate=work;
        match decode_preview(raw,&mut validate){
            Ok(doc)=>{checked=Some(doc);work=validate;}
            Err(_)=>{
                // An intact PNG header is not proof of intact IDAT data.
                // Retry just the database and layer tree, not the image.
                ctx.checkpoint()?;
                drop(prepared);
                work=archive_work;
                prepared=load(&mut src,&archive,Mode::Layers,false,&mut work)?;
                if let Some(unused)=prepared.picture.take(){
                    work.left+=unused.len();
                    prepared.work_left+=unused.len();
                }
                prepared.notes.push("合成预览不可读，已改用完整图层合成。".into());
            }
        }
    }
    let Prepared{canvas,picture,plan,work_left,mut notes}=prepared;
    let mut layered=work;
    layered.left=work_left;
    let mut partial=false;
    let output=plan.and_then(|plan|plan.render(&mut src,&archive,&canvas,&mut layered,&mut notes))
        .and_then(|(mut doc,missing)|{
            if missing!=0{
                let raw=picture.as_deref().ok_or(reference::MISSING)?;
                reference::add(&mut doc,raw,missing,&mut layered,&mut notes)?;
                partial=true;
            }
            Ok(doc)
        });
    ctx.checkpoint()?;
    let (mut doc,kind)=match output{
        Ok(mut doc)=>{
            work=layered;
            if mode==Mode::Merged{
                let pixels=flatten(&doc,false,work.left,ctx)?;
                let n=pixels.len().saturating_mul(mousedraw_canvas::tiles::BYTES+512);
                if !doc.layers.iter().any(|v|v.pixels.same(&pixels)){work.claim(n)?;}
                let mut layer=Layer::empty(1,"CLIP 图层合成");
                layer.pixels=pixels;
                doc.layers=vec![layer];
                doc.active=1;
                (doc,"merged")
            }else{
                if !partial&&let Some(raw)=picture.as_deref(){
                    let mut verify=work;
                    if raw.len()<=work.left&&decode_preview(raw,&mut verify).is_ok(){
                        doc.assets.insert(PREVIEW.into(),Arc::from(raw));
                    }else{notes.push("合成预览损坏或超出剩余额度，未附加预览。".into());}
                }
                (doc,if partial{"partial"}else{"layers"})
            }
        }
        Err(reason)=>{
            let Some(raw)=picture.as_deref()else{
                return Err(format!("{reason}。没有可用的合成预览，请从原软件另存 PSD 或 PSB。"));
            };
            let mut doc=if let Some(doc)=checked{doc}else{decode_preview(raw,&mut work)?};
            if mode==Mode::Layers{notes.push(format!("{reason}。仅导入原文件的静态合成预览。"));}
            else{notes.push("已读取 CLIP 中保存的静态合成预览。".into());}
            if canvas.size!=doc.dimensions(){notes.push("预览尺寸不同，当前工程按实际预览像素建立。".into());}
            doc.dpi=canvas.dpi;
            (doc,"preview")
        }
    };
    ctx.checkpoint()?;
    drop(picture);
    let bytes=archive.length;
    let retained=bytes<=128*MIB&&bytes*2<=work.left;
    if retained{
        let raw=work.bytes(&mut src,Blob{at:0,len:bytes})?;
        doc.assets.insert(ORIGINAL_KEY.into(),raw.into());
    }else{
        notes.push("CLIP 原件超过内嵌额度。请单独保留源文件。".into());
    }
    notes.push("CLIP 仅供读取，请将编辑结果另存为 MDS 工程。".into());
    let report=serde_json::json!({"version":1,"mode":kind,"size":canvas.size,
        "layers":doc.layers.iter().filter(|l|!l.group).count(),"sourceEmbedded":retained,
        "groups":doc.layers.iter().filter(|l|l.group).count(),"masks":doc.layers.iter().filter(|l|l.mask.is_some()).count(),
        "warnings":notes});
    doc.metadata.insert(REPORT.into(),report.to_string().into());
    doc.validate()?;
    ctx.checkpoint()?;
    Ok(Imported{doc,warnings:notes})
}
