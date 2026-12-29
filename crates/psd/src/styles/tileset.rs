//! Bounded Photoshop pattern table shared by PSD, PSB and ASL.
use super::*;
use std::{io::Cursor,collections::BTreeMap};
use sha2::{Digest,Sha256};
use mousedraw_style::Swatch;
const INVALID:&str="图案的通道、尺寸或标识无效";
const BIG:&str="图案超出当前容量，已保留图层的现有像素";
const MAX:usize=160<<20;
const NAME:&str="MouseDraw";

pub(crate) struct Tile{pub pixels:Tiles,pub size:[u32;2]}
impl Tile{
    pub fn sample(&self,b:&mut Budget<'_>)->Res<Arc<Swatch>>{
        let [w,h]=self.size;
        let ratio=(192./f64::from(w.max(h))).min(1.);
        let [width,height]=[w,h].map(|n|(f64::from(n)*ratio).round().max(1.)as u32);
        let mut data=Vec::with_capacity((width*height)as usize);
        b.claim(data.capacity()*24+256)?;
        if ratio<1.{b.warn("样式内嵌图案已缩小至 192 像素以内，保留原始平铺周期");}
        for y in 0..height{
            b.ctx.checkpoint()?;
            for x in 0..width{
                let at=|i:u32,src:u32,dst:u32|((i*2+1)*src/(dst*2)).min(src-1);
                data.push(self.pixels.pixel(at(x,w,width),at(y,h,height)));
            }
        }
        Ok(Arc::new(Swatch::new(width,height,&data)?))
    }
}

#[derive(Default)]
pub(crate) struct Pool{
    tiles:BTreeMap<String,Tile>,
    names:BTreeMap<String,Option<String>>,
    pub data:Vec<u8>,
    known:BTreeMap<String,String>,
    signatures:BTreeMap<String,[u8;32]>,
    pub partial:bool,
}
pub(super) struct Carry{
    available:usize,
    used:std::collections::BTreeSet<[u8;32]>,
}
impl Carry{
    // Untouched global pattern blocks may be retained for an opaque style
    // or cmls record. Re-exporting must not grow the table on every save.
    pub fn append_original<W:Write+Seek>(&mut self,w:&mut Output<W>,mut raw:&[u8],b:&mut Budget<'_>)->Res<()>{
        const PARTIAL:&str="部分旧图案记录损坏或超过容量，已保留新图案和可用的旧记录，请同时保存 MDS 正本";
        let mut count=0;
        while !raw.is_empty(){
            b.ctx.checkpoint()?;
            if raw.len()<4&&raw.iter().all(|v|*v==0){break;}
            if raw.len()<4||count>=512{b.warn(PARTIAL);break;}
            count+=1;
            let len=u32::from_be_bytes(raw[..4].try_into().map_err(|_|INVALID)?)as usize;
            if len==0||len>raw.len()-4||len>MAX{b.warn(PARTIAL);break;}
            let data=&raw[4..4+len];
            let mut h=Sha256::new();
            for chunk in data.chunks(1<<20){b.ctx.checkpoint()?;h.update(chunk);}
            let signature:[u8;32]=h.finalize().into();
            let used=4+len.next_multiple_of(4);
            if !self.used.contains(&signature){
                if self.used.len()>=512||used>self.available{b.warn(PARTIAL);}
                else{
                    self.available-=used;
                    self.used.insert(signature);
                    w.put(&raw[..4+len])?;w.pad(len as u64,4)?;
                }
            }
            raw=&raw[used.min(raw.len())..];
        }
        Ok(())
    }
}
impl Pool{
    pub fn by_id(&self,id:&str)->Option<&Tile>{self.tiles.get(id)}
    pub(super) fn carry(&self)->Carry{
        Carry{available:MAX.saturating_sub(self.data.len()),used:self.signatures.values().copied().collect()}
    }
    pub fn signature(&self,id:&str)->Option<&[u8;32]>{self.signatures.get(id)}
    pub fn collect(&mut self,raw:&[u8],b:&mut Budget<'_>)->Res<()>{
        if raw.len()>MAX{return Err(BIG.into());}
        let mut offset=0usize;
        let mut count=0;
        while raw.len().saturating_sub(offset)>=4{
            count+=1;
            if count>512||self.tiles.len()>=512{return Err(BIG.into());}
            b.ctx.checkpoint()?;
            let len=u32::from_be_bytes(raw[offset..offset+4].try_into().map_err(|_|INVALID)?)as usize;
            offset+=4;
            if len==0||len>raw.len()-offset{return Err(INVALID.into());}
            let start=b.free;
            let mut r=Input::new(Cursor::new(&raw[offset..offset+len]))?;
            let parsed=decode(&mut r,b);
            match parsed{
                Ok((name,id,tile)) if !self.tiles.contains_key(&id)=>{
                    b.claim(name.len()+id.len()+256)?;
                    self.signatures.insert(id.clone(),Sha256::digest(&raw[offset..offset+len]).into());
                    self.names.entry(name).and_modify(|v|*v=None).or_insert(Some(id.clone()));
                    self.tiles.insert(id,tile);
                }
                _=>{b.ctx.checkpoint()?;b.free=start;self.partial=true;b.warn("跳过了无法读取、过大或标识重复的图案");}
            }
            offset+=len;
            if offset<raw.len(){offset+=(4-len%4)%4;}
        }
        if offset>raw.len()||raw[offset..].iter().any(|n|*n!=0){return Err(INVALID.into());}
        Ok(())
    }
    pub fn find(&self,field:&Field)->Option<&Tile>{
        let v=record(field)?;
        let id=if let Some(id)=descriptor::get(v,"Idnt"){id}
            else{self.names.get(descriptor::get(v,"Nm  ")?)?.as_deref()?};
        self.tiles.get(id)
    }
    pub fn swatch(&mut self,tile:&Swatch,b:&mut Budget<'_>)->Res<Field>{
        let pixels=tile.pixels()?;
        self.insert([tile.width,tile.height],|y,out|{
            let base=(y*tile.width)as usize;
            out.copy_from_slice(&pixels[base..base+tile.width as usize]);
        },None,b)
    }
    pub fn add(&mut self,size:[u32;2],pixels:&Tiles,external:Option<(&str,&str)>,b:&mut Budget<'_>)->Res<Field>{
        self.insert(size,|y,out|{
            for x in (0..size[0]).step_by(tiles::SIDE){
                let row=pixels.row(x,y,size[0]);
                out[x as usize..x as usize+row.len()].copy_from_slice(row);
            }
        },external,b)
    }
    pub fn insert(&mut self,size:[u32;2],row:impl Fn(u32,&mut [Color]),external:Option<(&str,&str)>,b:&mut Budget<'_>)->Res<Field>{
        let [w,h]=size;
        let cells=(w as usize).saturating_mul(h as usize);
        let limit=if external.is_some(){512<<20}else{MAX};
        if w==0||h==0||w.max(h)>16384||cells>16*1024*1024{return Err(BIG.into());}
        b.charge((cells as u64)*8)?;
        let mut hash=Sha256::new();
        if external.is_some(){hash.update((self.known.len() as u32).to_be_bytes());}
        hash.update(w.to_be_bytes());hash.update(h.to_be_bytes());
        let mut alpha=false;let mut precise=false;
        let scratch=(w as usize*24+131072).max(512<<10);
        if scratch>b.free{return Err(BIG.into());}
        let mut values=vec![[0;4];w as usize];
        let mut words=vec![0;w as usize*8];
        for y in 0..h{
            b.ctx.checkpoint()?;
            row(y,&mut values);
            for (&p,bytes) in values.iter().zip(words.chunks_exact_mut(8)){
                alpha|=p[3]!=65535;
                for (n,pair) in p.into_iter().zip(bytes.chunks_exact_mut(2)){
                    pair.copy_from_slice(&n.to_be_bytes());precise|=!n.is_multiple_of(257);
                }
            }
            hash.update(&words);
        }
        drop(words);
        let key=format!("{:x}",hash.finalize());
        if let Some(id)=self.known.get(&key){return Ok(reference(id));}
        let bytes=if precise{2}else{1};
        let needed=(3+usize::from(alpha))*bytes*cells+1024;
        if needed+self.data.len()>limit||self.known.len()>=512{return Err(BIG.into());}
        let (name,hint)=external.unwrap_or((NAME,""));
        let id=if hint.len()==36&&hint.bytes().enumerate().all(|(i,c)|
                if matches!(i,8|13|18|23){c==b'-'}else{c.is_ascii_hexdigit()})
                &&!self.known.values().any(|v|v.eq_ignore_ascii_case(hint)){hint.to_owned()}
            else{format!("{}-{}-{}-{}-{}",&key[..8],&key[8..12],&key[12..16],&key[16..20],&key[20..32])};
        let offset=self.data.len();
        let target=offset+needed;
        if target>self.data.capacity(){
            let free=self.data.capacity().saturating_add(b.free-scratch);
            if target>free{return Err(BIG.into());}
            let next=target.max((self.data.capacity()*2).min(free).min(limit));
            b.claim(next-self.data.capacity())?;
            self.data.try_reserve_exact(next-offset).map_err(|_|BIG)?;
        }
        let result=(||->Res<()>{
            let mut cursor=Cursor::new(&mut self.data);
            cursor.set_position(offset as u64);
            let mut wtr=Output{inner:std::io::BufWriter::with_capacity(65536,cursor)};
            let edges=Bounds{x:0,y:0,w,h};
            let mut title=Vec::new();binary::unicode(&format!("{}\0",clean(name)),&mut title)?;
            let mut body=|r:&mut Output<_>|->Res<()>{
                r.u32(1)?;r.u32(3)?;r.u16(h as u16)?;r.u16(w as u16)?;
                r.put(&title)?;r.pascal(&id,1)?;r.u32(3)?;
                r.section(false,1,|r|{
                    r.bounds(edges)?;r.u32(24)?;
                    let mut scan=vec![0;w as usize*bytes];
                    for c in 0..26{
                        if c>2&&!(c==25&&alpha){r.u32(0)?;continue;}
                        let channel=c.min(3);
                        r.u32(1)?;
                        r.section(false,1,|r|{
                            r.u32((bytes*8)as u32)?;r.bounds(edges)?;r.u16((bytes*8)as u16)?;
                            channel_rows(r,h,&mut scan,b,|y,line|{
                                row(y,&mut values);
                                for (x,p) in values.iter().enumerate(){channels::put(line,x,bytes,p[channel]);}
                            })
                        })?;
                    }
                    Ok(())
                })
            };
            if external.is_some(){body(&mut wtr)?;}else{wtr.section(false,4,body)?;}
            wtr.inner.flush()?;
            Ok(())
        })();
        if let Err(e)=result{self.data.truncate(offset);return Err(e);}
        if external.is_none(){
            let raw=&self.data[offset..];
            let size=u32::from_be_bytes(raw[..4].try_into().map_err(|_|INVALID)?)as usize;
            let record=raw.get(4..4+size).ok_or(INVALID)?;
            self.signatures.insert(id.clone(),Sha256::digest(record).into());
        }
        self.known.insert(key,id.clone());
        Ok(reference(&id))
    }
}
fn channel_rows<W:Write+Seek>(w:&mut Output<W>,height:u32,scan:&mut [u8],b:&Budget<'_>,mut fill:impl FnMut(u32,&mut [u8]))->Res<()>{
    let total=height as usize*scan.len();
    if total>=4096&&scan.len()>=16{
        let mut encoded=Vec::new();
        let mut lengths=vec![0;height as usize*2];
        let mut used=lengths.len();
        let start=w.pos()?;
        w.u8(1)?;w.put(&lengths)?;
        let mut complete=true;
        for y in 0..height{
            b.ctx.checkpoint()?;
            fill(y,scan);channels::pack(scan,&mut encoded);
            used+=encoded.len();
            if used>=total||encoded.len()>65535{complete=false;break;}
            let i=y as usize*2;
            lengths[i..i+2].copy_from_slice(&(encoded.len()as u16).to_be_bytes());
            w.put(&encoded)?;
        }
        if complete{
            let end=w.pos()?;
            w.goto(start+1)?;w.put(&lengths)?;w.goto(end)?;
            return Ok(());
        }
        // Never write an RLE candidate longer than the raw plane. Reusing
        // its start is safe even on cursors without a truncate operation.
        w.goto(start)?;
    }
    w.u8(0)?;
    for y in 0..height{
        b.ctx.checkpoint()?;
        fill(y,scan);w.put(scan)?;
    }
    Ok(())
}
fn reference(id:&str)->Field{
    Field::Object("Ptrn".into(),Fields::from([("Idnt".into(),Field::Text(id.into())),("Nm  ".into(),Field::Text(NAME.into()))]))
}
pub(crate) fn decode<R:Read+Seek>(r:&mut Input<R>,b:&mut Budget<'_>)->Res<(String,String,Tile)>{
    if r.u32()?!=1{return Err(INVALID.into());}
    let mode=r.u32()?;
    let count=match mode{
        3|9=>3,4=>4,0..=2|7|8=>1,_=>return Err(INVALID.into()),
    };
    match mode{
        4=>b.warn("CMYK 图案已按各墨色比例近似转换为 RGB，请核对印刷颜色"),
        7=>b.warn("多通道图案使用第一通道作为灰度"),
        8=>b.warn("双色调图案已按灰度读取"),
        9=>b.warn("Lab 图案已按 D50 白点转换到 sRGB"),
        _=>{}
    }
    r.skip(4)?;
    let title=r.unicode()?;let id=r.pascal(1)?;
    let palette=if mode==2{Some(r.array::<768>()?)}else{None};
    if r.u32()?!=3&&(mode!=2||r.u32()?!=3){return Err(INVALID.into());}
    let n=u64::from(r.u32()?);
    let tile=r.section(n,1,|r|{
        let outer=r.bounds()?;
        if outer.empty()||outer.w.max(outer.h)>16384||u64::from(outer.w)*u64::from(outer.h)>16*1024*1024{return Err(INVALID.into());}
        let width=outer.w;let height=outer.h;
        let required=u64::from(width.div_ceil(tiles::EDGE))*u64::from(height.div_ceil(tiles::EDGE))*(tiles::BYTES+512)as u64;
        if required+(1<<20)>b.free as u64{return Err(BIG.into());}
        let layers=r.u32()?;
        if layers>64{return Err(INVALID.into());}
        let mut pixels=Tiles::default();
        let mut color=0;let mut alpha=false;
        for i in 0..layers+2{
            match r.u32()?{0=>continue,1=>{},_=>return Err(INVALID.into())}
            let length=u64::from(r.u32()?);
            if length==0{continue;}
            let coverage=i==layers+1||color==count&&mode!=7;
            let index=if coverage{3}else{color};
            r.section(length,1,|r|{
                if coverage&&alpha||!coverage&&color>=count{return Ok(());}
                let declared=r.u32()?;let mut rect=r.bounds()?;
                rect.x=rect.x.checked_sub(outer.x).ok_or(INVALID)?;
                rect.y=rect.y.checked_sub(outer.y).ok_or(INVALID)?;
                if rect.x<0||rect.y<0||rect.x as u64+u64::from(rect.w)>u64::from(width)
                    ||rect.y as u64+u64::from(rect.h)>u64::from(height){return Err(INVALID.into());}
                let depth=r.u16()?;
                let bits=if depth==0{declared}else{u32::from(depth)};
                let depth=match bits{
                    1|8=>Depth::Eight,16|32=>Depth::Sixteen,_=>return Err(INVALID.into()),
                };
                let compression=u16::from(r.u8()?);
                let header=Header{format:Format::Psd,width,height,depth,channels:4,grayscale:false};
                let mut plane=channels::Plane{pixels:&mut pixels,channel:index,blank:0,rect,head:header};
                if rect.empty(){return Ok(());}
                match bits{
                    1|32=>special_data(r,&mut plane,bits,compression,b)?,
                    _=>channels::decode_data(r,header,rect,1,compression,b,|_,y,row,b|plane.apply(y,Some(row),b))?,
                }
                if r.remaining()>3{return Err(INVALID.into());}
                if !coverage&&mode==4&&color==3{
                    // CMYK writes white as 65535. Consume the K plane in
                    // place before the optional alpha plane is loaded.
                    for y in 0..height{
                        if y%32==0{b.ctx.checkpoint()?;}
                        for x in (0..width).step_by(tiles::SIDE){
                            if pixels.tile(tiles::coord(x,y)).is_none(){continue;}
                            for p in pixels.row_mut(x,y,width){
                                let k=p[3];p[3]=0;
                                for n in &mut p[..3]{*n=mousedraw_canvas::mul(*n,k);}
                            }
                        }
                    }
                }
                if coverage{alpha=true;}else{color+=1;}
                Ok(())
            })?;
        }
        if color!=count{return Err(INVALID.into());}
        if !alpha||count==1||mode==9{
            for y in 0..height{
                if y%32==0{b.ctx.checkpoint()?;}
                let mut x=0;
                while x<width{
                    if pixels.tile(tiles::coord(x,y)).is_none(){b.claim(tiles::BYTES+512)?;}
                    let row=pixels.row_mut(x,y,width);
                    for p in &mut *row{
                        if !alpha{p[3]=65535;}
                        if let Some(rgb)=&palette{
                            let i=usize::from(byte(p[0]))*3;
                            p[..3].copy_from_slice(&[word(rgb[i]),word(rgb[i+1]),word(rgb[i+2])]);
                        }else if mode==9{
                            let v=lab(f64::from(p[0])*100./65535.,f64::from(p[1])/257.-128.,f64::from(p[2])/257.-128.);
                            p[..3].copy_from_slice(&v.map(|n|(n.clamp(0.,1.)*65535.).round()as u16));
                        }else if count==1{p[1]=p[0];p[2]=p[0];}
                    }
                    x+=row.len()as u32;
                }
            }
        }
        Ok(Tile{pixels,size:[width,height]})
    })?;
    Ok((title,id,tile))
}

fn special_data<R:Read+Seek>(r:&mut Input<R>,plane:&mut channels::Plane<'_>,bits:u32,compression:u16,b:&mut Budget<'_>)->Res<()>{
    let width=plane.rect.w;
    let packed=Bounds{w:if bits==1{width.div_ceil(8)}else{width*4},..plane.rect};
    let stream=Header{depth:Depth::Eight,..plane.head};
    let size=width as usize*plane.head.stride();
    b.claim(size)?;
    if bits==32{b.warn("浮点图案已裁剪至标准色域并转换为 16 位");}
    let mut out=vec![0;size];
    channels::decode_data(r,stream,packed,1,compression,b,|_,y,row,b|{
        let w=width as usize;
        if bits==1{
            for x in 0..w{out[x]=if row[x/8]&(128>>(x%8))==0{255}else{0};}
        }else{
            // ZIP prediction stores four byte planes within each row.
            for x in 0..w{
                let bytes=std::array::from_fn(|i|if compression==3{row[i*w+x]}else{row[4*x+i]});
                let sample=f32::from_be_bytes(bytes);
                let word=(f64::from(sample.clamp(0.,1.))*65535.).round()as u16;
                channels::put(&mut out,x,2,word);
            }
        }
        plane.apply(y,Some(&out),b)
    })?;
    b.free+=size;
    Ok(())
}
