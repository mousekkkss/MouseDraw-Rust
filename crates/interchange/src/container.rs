//! Bounded container inspection. TIFF page offsets are absolute; a virtual
//! single-IFD view lets the normal decoder read each page without copying the
//! input, mutating it or interpreting any embedded file name.
use super::*;
use std::{collections::BTreeSet,io};
mod frames;
mod precision;
mod separated;
pub(super) use frames::png as inspect_animation;
#[cfg(test)]
mod tests;

const TIFF:&str="TIFF 页目录损坏、重复或超出范围，未导入不完整的图像";
const PAGES:usize=128;
const PROFILE:usize=mousedraw_filters::icc::MAX_BYTES;

// Share the downstream decoder implementations between files and memory.
// The trait object sits below the existing buffers, so a scanline/IFD
// consumer still works with a concrete, buffered reader.
pub(super) trait ReadSeek: Read + Seek {}
impl<T: Read + Seek> ReadSeek for T {}

#[derive(Default,Clone,Copy)]
struct Page{
    first:Option<[u8;4]>,
    next:u64,
    skip_icc:bool,
    reduced:bool,
    inks:separated::Plan,
}

struct View<'a,R>{
    source:&'a mut R,
    position:u64,
    page:Page,
}
impl<R:Seek> Seek for View<'_,R>{
    fn seek(&mut self,p:SeekFrom)->io::Result<u64>{
        self.position=self.source.seek(p)?;
        Ok(self.position)
    }
}
impl<R:Read> Read for View<'_,R>{
    fn read(&mut self,dst:&mut [u8])->io::Result<usize>{
        let n=self.source.read(dst)?;
        if let Some(first)=self.page.first{
            let mut replace=|at:u64,value:[u8;4]|{
                if self.position<at+4 && self.position.saturating_add(n as u64)>at{
                    for (i,b) in value.into_iter().enumerate(){
                        if let Some(index)=(at+i as u64).checked_sub(self.position)
                            && index<n as u64{dst[index as usize]=b;}
                    }
                }
            };
            replace(4,first);
            replace(self.page.next,[0;4]);
        }
        self.position+=n as u64;
        Ok(n)
    }
}

fn pages(
    input:&mut (impl Read+Seek),tag:[u8;8],len:u64,budget:usize,mode:Mode,ctx:&Context
)->Result<Vec<Page>>{
    let little=tag[0]==b'I';
    let word=|b:&[u8]|{let v=[b[0],b[1]];if little{u16::from_le_bytes(v)}else{u16::from_be_bytes(v)}};
    let long=|b:&[u8]|{let v=[b[0],b[1],b[2],b[3]];if little{u32::from_le_bytes(v)}else{u32::from_be_bytes(v)}};
    let mut offset:[u8;4]=tag[4..8].try_into().map_err(|_|TIFF)?;
    let mut seen=BTreeSet::new();
    let mut out=Vec::new();
    let mut total=0usize;
    let mut work=(budget as u64).saturating_mul(2).min(512<<20);
    while offset!=[0;4]{
        ctx.checkpoint()?;
        let start=u64::from(long(&offset));
        if start<8||start+6>len||!seen.insert(start){return Err(TIFF.into());}
        if seen.len()>PAGES{return Err("TIFF 最多可同时导入 128 页，请先拆分文件".into());}
        input.seek(SeekFrom::Start(start)).map_err(err)?;
        let mut count=[0;2];
        input.read_exact(&mut count).map_err(err)?;
        let n=word(&count) as usize;
        total+=n;
        let next=start+2+n as u64*12;
        if !(1..=4096).contains(&n)||total>65536||next+4>len{return Err(TIFF.into());}
        let mut page=Page{first:Some(offset),next,..Default::default()};
        let mut size=[0;2];
        let mut profile=false;
        for index in 0..n {
            let mut e=[0;12];
            input.read_exact(&mut e).map_err(err)?;
            let id=word(&e);
            let kind=word(&e[2..]);
            let count=long(&e[4..]);
            let scalar=if count==1{match kind{3=>Some(u32::from(word(&e[8..]))),4=>Some(long(&e[8..])),_=>None}}else{None};
            page.inks.note(id,scalar,count,budget)?;
            if matches!(id,254|256|257){
                let v=match (kind,count){
                    (3,1)=>u32::from(word(&e[8..])),
                    (4,1)=>long(&e[8..]),
                    _=>return Err(TIFF.into())
                };
                if id==254{page.reduced=v&1!=0;}
                else {
                    let slot=&mut size[(id-256)as usize];
                    if *slot!=0||v==0{return Err(TIFF.into());}
                    *slot=v;
                }
            }
            if id==34675{
                if profile{return Err(TIFF.into());}
                profile=true;
                page.skip_icc=!matches!(kind,1|7)||count as usize>PROFILE;
                if !page.skip_icc{
                    let at=if count<=4{start+2+index as u64*12+8}else{u64::from(long(&e[8..]))};
                    if at+u64::from(count)>len{return Err(TIFF.into());}
                    page.inks.profile=Some((at,count as usize));
                }
            }
        }
        safe_size(size)?;
        if mode==Mode::Layers||out.is_empty(){
            work=work.checked_sub(u64::from(size[0])*u64::from(size[1])).ok_or(LIMIT)?;
        }
        input.read_exact(&mut offset).map_err(err)?;
        out.push(page);
    }
    if out.is_empty(){return Err(TIFF.into());}
    Ok(out)
}

// Walk the sub-block framing to the trailer. A second image descriptor
// alone does not prove the rest of the animation is present.
fn gif(input:&mut BufReader<impl Read+Seek>,len:u64,ctx:&Context)->Result<bool>{
    fn get<const N:usize>(r:&mut impl Read)->Result<[u8;N]>{
        let mut out=[0;N];
        r.read_exact(&mut out).map_err(|_|BAD)?;
        Ok(out)
    }
    fn table(r:&mut BufReader<impl Read+Seek>,flags:u8)->Result<()>{
        if flags&128!=0{r.seek_relative(6i64<<(flags&7)).map_err(err)?;}
        Ok(())
    }
    let header=get::<13>(input)?;
    table(input,header[10])?;
    let mut frames=0;
    let mut blocks=0usize;
    loop {
        let block=get::<1>(input)?[0];
        match block{
            0x3b if frames!=0=>return Ok(frames>1),
            0x21=>{get::<1>(input)?;}
            0x2c=>{
                let frame=get::<9>(input)?;
                if frame[4..6]==[0,0]||frame[6..8]==[0,0]{return Err(BAD.into());}
                frames+=1;
                table(input,frame[8])?;
                if !(1..=8).contains(&get::<1>(input)?[0]){return Err(BAD.into());}
            }
            _=>return Err(BAD.into()),
        }
        let mut bytes=false;
        loop{
            if blocks.is_multiple_of(1024){ctx.checkpoint()?;}
            blocks+=1;
            if blocks>1_048_576 || blocks as u64>len{return Err(LIMIT.into());}
            let count=get::<1>(input)?[0];
            if count==0{break;}
            bytes=true;
            input.seek_relative(i64::from(count)).map_err(err)?;
        }
        if block==0x2c&&!bytes{return Err(BAD.into());}
    }
}

fn other(input:&mut BufReader<impl Read+Seek>,tag:[u8;8],len:u64,ctx:&Context)->Result<(Page,bool)>{
    let mut page=Page::default();
    if tag.starts_with(b"GIF87a")||tag.starts_with(b"GIF89a"){
        return Ok((page,gif(input,len,ctx)?));
    }
    if !tag.starts_with(b"RIFF"){return Ok((page,false));}
    let end=u64::from(u32::from_le_bytes(tag[4..].try_into().map_err(|_|BAD)?))+8;
    let mut h=[0;12];input.read_exact(&mut h).map_err(err)?;
    if &h[8..]!=b"WEBP"||end>len||end<20{return Err(BAD.into());}
    let mut at=12;
    let mut animated=false;
    let mut started=false;
    let mut have_frame=false;
    let mut canvas=[0u32;2];
    let mut count=0usize;
    while at<end {
        if count.is_multiple_of(64){ctx.checkpoint()?;}
        count+=1;
        if count>65536||at+8>end{return Err(BAD.into());}
        let mut chunk=[0;8];
        input.read_exact(&mut chunk).map_err(err)?;
        let n=u64::from(u32::from_le_bytes(chunk[4..].try_into().map_err(|_|BAD)?));
        let begin=at+8;
        at+=8+n+(n&1);
        if at>end{return Err(BAD.into());}
        match &chunk[..4]{
            b"VP8X"=>{
                if n!=10||count!=1{return Err(BAD.into());}
                let mut flags=[0;10];input.read_exact(&mut flags).map_err(err)?;
                animated=flags[0]&2!=0;
                canvas=[1+frames::small(&flags,4),1+frames::small(&flags,7)];
                safe_size(canvas)?;
            }
            b"ANIM"=>{
                if !animated||started||n!=6{return Err(BAD.into());}
                started=true;
            }
            b"ANMF"=>{
                if !started{return Err(BAD.into());}
                frames::webp(input,begin,n,canvas,ctx)?;
                have_frame=true;
            }
            b"ICCP"=>page.skip_icc|=n>PROFILE as u64,
            _=>{}
        }
        input.seek(SeekFrom::Start(at)).map_err(err)?;
    }
    if animated&&!have_frame{return Err(BAD.into());}
    Ok((page,animated))
}

fn preserve(
    source:&mut (impl Read+Seek),size:u64,free:usize,doc:&mut Document,
    warnings:&mut Vec<String>,ctx:&Context
)->Result<()>{
    if size>128<<20||size.saturating_mul(2)>free as u64{
        warnings.push("原始文件超过内嵌额度，已保留导入的像素。请另行保留源文件。".into());
        return Ok(());
    }
    source.rewind().map_err(err)?;
    let n=size as usize;
    let mut data=Vec::new();
    data.try_reserve_exact(n).map_err(|_|LIMIT)?;
    let mut buf=[0u8;16384];
    while data.len()<n{
        ctx.checkpoint()?;
        let take=(n-data.len()).min(buf.len());
        source.read_exact(&mut buf[..take]).map_err(err)?;
        data.extend_from_slice(&buf[..take]);
    }
    doc.assets.insert(ORIGINAL_KEY.into(),data.into());
    for layer in &mut doc.layers {
        layer.metadata.insert("interchange.source".into(),serde_json::json!(ORIGINAL_KEY).to_string().into());
    }
    Ok(())
}

pub(super) fn open(
    input:&mut dyn ReadSeek,tag:[u8;8],size:u64,mode:Mode,budget:usize,ctx:&Context
)->Result<Imported>{
    let mut input=BufReader::new(input);
    let (list,mut animation)=if tag.starts_with(b"II*\0")||tag.starts_with(b"MM\0*"){
        (pages(&mut input,tag,size,budget,mode,ctx)?,false)
    }else if tag.starts_with(b"II+\0")||tag.starts_with(b"MM\0+"){
        return Err("暂不支持 BigTIFF，请先另存为普通 TIFF".into());
    }else{
        let (page,animated)=other(&mut input,tag,size,ctx)?;
        (vec![page],animated)
    };
    let n=if mode==Mode::Merged{1}else{list.len()};
    let mut free=budget.checked_sub(n*4096+65536).ok_or(LIMIT)?;
    let mut doc=Document::new(1,1,Depth::Eight)?;
    doc.paper=None;
    doc.dpi=72.;
    doc.layers.clear();
    let mut warnings=vec![];
    let mut original=animation||list.len()>1;
    let mut profiles=false;
    let mut source_profile=None;
    let mut stored=std::collections::BTreeMap::<[u8;32],String>::new();
    let mut different=false;
    let mut scope=precision::Scope::new(size);
    for (i,&page) in list.iter().take(n).enumerate(){
        ctx.checkpoint()?;
        input.rewind().map_err(err)?;
        let view=View{source:&mut input,position:0,page};
        let id=i as u64+1;
        let mut layer=Layer::empty(id,"原图");
        let info=if page.inks.active(){
            separated::decode(BufReader::new(view),&mut layer,page,&mut free,ctx)?
        }else if page.first.is_some()&&page.inks.raster(){
            precision::decode(BufReader::new(view),&mut layer,page,&mut scope,&mut free,ctx,&mut warnings)?
        }else{
            bitmap::decode(BufReader::new(view),&mut layer,[0,0],None,&mut free,ctx,page.skip_icc)?
        };
        layer.visible=i==0;
        let [w,h]=info.size;
        if i==0{doc.dpi=info.dpi.unwrap_or(72.);}
        else if [doc.width,doc.height]!=info.size{different=true;}
        doc.width=doc.width.max(w);
        doc.height=doc.height.max(h);
        if info.depth==Depth::Sixteen{doc.depth=Depth::Sixteen;}
        if list.len()>1 {
            layer.name=if page.reduced{format!("缩略页 {id}")}else{format!("第 {id} 页")};
            layer.metadata.insert("interchange.tiff.page".into(),serde_json::json!({
                "page":id,"pages":list.len(),"width":w,"height":h,"dpi":info.dpi,"reduced":page.reduced,
            }).to_string().into());
        }
        if let Some(message)=info.profile_note{
            if !warnings.iter().any(|w|w==message){warnings.push(message.into());}
            original=true;
        }
        use sha2::Digest;
        let hash=info.icc.as_ref().filter(|_|n>1).map(|p|<[u8;32]>::from(sha2::Sha256::digest(p.as_ref())));
        if i==0{source_profile=hash;}else if hash!=source_profile{profiles=true;}
        if let Some(profile)=info.icc{
            let key=if let Some(existing)=hash.and_then(|h|stored.get(&h))
                && doc.assets.get(existing).is_some_and(|v|v.as_ref()==profile.as_ref()){
                free+=profile.len();
                existing.clone()
            }else{
                let key=if i==0&&info.profile_note.is_none(){ICC_KEY.to_string()}else{format!("interchange.profile.{id}")};
                if let Some(h)=hash{stored.insert(h,key.clone());}
                doc.assets.insert(key.clone(),profile);
                key
            };
            if key!=ICC_KEY{
                layer.metadata.insert("interchange.profile".into(),serde_json::json!(&key).to_string().into());
            }
        }
        original|=info.native||info.animated;
        animation|=info.animated;
        doc.layers.push(layer);
    }
    if list.len()>1{
        warnings.push(if mode==Mode::Merged{
            format!("多页 TIFF 共 {} 页，合成图模式仅导入第一页",list.len())
        }else{format!("TIFF 已导入 {n} 页。仅第一页可见，可在图层面板切换页面。")});
        if different{warnings.push("页面大小不同，已按左上角对齐并采用最大宽度和高度。".into());}
        if profiles{warnings.push("各页 ICC 配置不同，工作空间以第一页为准。请核对其他页面的颜色。".into());}
    }
    if animation{warnings.push("已导入动画的静态画面，未导入动画时间轴。".into());}
    if original{preserve(&mut input,size,free,&mut doc,&mut warnings,ctx)?;}
    doc.active=n as u64+1;
    doc.layers.push(Layer::empty(doc.active,"图层 1"));
    doc.validate()?;
    Ok(Imported{doc,warnings})
}
