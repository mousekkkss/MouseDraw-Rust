//! Big-endian CSH v2. Each entry is parsed from its own bounded slice.
use super::*;
const ERROR:&str="CSH 文件不完整或路径记录无效";
const FIXED:f64=16777216.;
struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a>{
    fn take(&mut self,n:usize)->Result<&'a [u8]>{
        let (v,rest)=self.0.split_at_checked(n).ok_or(ERROR)?;
        self.0=rest;Ok(v)
    }
    fn short(&mut self)->Result<u16>{Ok(u16::from_be_bytes(self.take(2)?.try_into().unwrap()))}
    fn long(&mut self)->Result<u32>{Ok(u32::from_be_bytes(self.take(4)?.try_into().unwrap()))}
    fn signed(&mut self)->Result<f64>{Ok((self.long()?as i32)as f64)}
    fn point(&mut self,w:f64,h:f64)->Result<Point>{
        let y=self.signed()?*h/FIXED;
        let x=self.signed()?*w/FIXED;
        let p=Point::new(x,y);
        if !p.valid(){return Err(ERROR.into());}
        Ok(p)
    }
}
pub(super) fn read(bytes:&[u8])->Result<Vec<Preset>>{
    let mut f=Reader(bytes);
    if f.take(4)?!=b"cush"||f.long()?!=2{return Err("只支持第 2 版 CSH 形状文件".into());}
    let n=f.long()?as usize;
    if !(1..=ITEM_LIMIT).contains(&n){return Err(ERROR.into());}
    let mut total=0;
    let mut out=Vec::with_capacity(n);
    for index in 0..n{
        let count=f.long()?as usize;
        if count>4096{return Err(ERROR.into());}
        let units=f.take(count*2)?.chunks_exact(2).map(|v|u16::from_be_bytes([v[0],v[1]]));
        let name:String=char::decode_utf16(units).take_while(|c|*c!=Ok('\0')).map(|c|c.unwrap_or('�')).collect();
        f.take((4-(bytes.len()-f.0.len())%4)%4)?;
        if f.long()?!=1{return Err(ERROR.into());}
        let size=f.long()?as usize;let mut entry=Reader(f.take(size)?);
        let marker=entry.take(1)?[0]as usize;entry.take(marker)?;
        let top=entry.signed()?;let left=entry.signed()?;
        let h=entry.signed()?-top;let w=entry.signed()?-left;
        if !(1.0..=1e7).contains(&h)||!(1.0..=1e7).contains(&w){return Err(ERROR.into());}
        let mut vector=Paths::default();let mut nodes=0;
        while entry.0.len()>=26{
            let mut header=Reader(entry.take(26)?);
            let kind=header.short()?;
            if matches!(kind,6..=8){continue;}
            if !matches!(kind,0|3){return Err(ERROR.into());}
            let length=header.short()?as usize;
            nodes+=length;total+=length;
            if length<2||nodes>MAX_NODES||total>NODE_LIMIT||vector.items.len()>=MAX_CURVES{return Err(ERROR.into());}
            let mut c=Curve::new(format!("part-{}",vector.items.len()));
            c.closed=kind==0;c.stroked=!c.closed;c.filled=c.closed;c.width=1.;
            let op=match header.short()?as i16{
                0=>Op::Xor,-1|1=>Op::Add,2=>Op::Subtract,3=>Op::Intersect,_=>return Err(ERROR.into()),
            };
            c.style.op=Some(if vector.items.is_empty(){Op::Add}else{op});
            c.style.rule=if header.short()?==1{Rule::Evenodd}else{Rule::Nonzero};
            for _ in 0..length{
                let mut raw=Reader(entry.take(26)?);
                let tag=raw.short()?;
                if tag!=kind+1&&tag!=kind+2{return Err(ERROR.into());}
                let enter=raw.point(w,h)?;let at=raw.point(w,h)?;let exit=raw.point(w,h)?;
                c.nodes.push(Node{at,enter,exit,smooth:tag==kind+1});
            }
            vector.items.push(c);
        }
        if entry.0.len()>3||vector.items.is_empty(){return Err(ERROR.into());}
        let preset=Preset{id:format!("csh-{index}"),name:label(&name,"自定形状"),folder:MINE.into(),vector,width:w,height:h,colored:false};
        preset.check()?;out.push(preset);
    }
    if !f.0.is_empty(){return Err(ERROR.into());}
    Ok(out)
}
fn pad(v:&mut Vec<u8>){v.resize(v.len().next_multiple_of(4),0);}
fn fixed(v:f64)->Result<[u8;4]>{
    let rounded=(v*FIXED).round();
    if rounded<i32::MIN as f64||rounded>i32::MAX as f64{return Err("控制点超出 CSH 坐标范围".into());}
    Ok((rounded as i32).to_be_bytes())
}
pub(super) fn write(rows:&[Preset])->Result<Vec<u8>>{
    let mut bytes=b"cush".to_vec();
    bytes.extend(2u32.to_be_bytes());
    bytes.extend((rows.len()as u32).to_be_bytes());
    for (i,item) in rows.iter().enumerate(){
        let name=label(&item.name,"自定形状");
        bytes.extend(((name.encode_utf16().count()+1)as u32).to_be_bytes());
        for v in name.encode_utf16().chain(Some(0)){bytes.extend(v.to_be_bytes());}
        pad(&mut bytes);
        bytes.extend(1u32.to_be_bytes());let offset=bytes.len();
        bytes.extend([0;4]);
        let id=format!("00000000-0000-4000-8000-{i:012x}");
        bytes.push(id.len()as u8);bytes.extend(id.as_bytes());bytes.extend([0;8]);
        let (w,h)=(item.width.ceil(),item.height.ceil());
        bytes.extend((h as u32).to_be_bytes());bytes.extend((w as u32).to_be_bytes());
        for tag in [6u16,8]{bytes.extend(tag.to_be_bytes());bytes.extend([0;24]);}
        for (j,c) in item.vector.items.iter().enumerate(){
            let open=if c.closed{0u16}else{3};
            let op=match c.style.op.unwrap_or_default(){Op::Xor=>0u16,Op::Add=>1,Op::Subtract=>2,Op::Intersect=>3};
            for v in [open,c.nodes.len()as u16,if j==0{1}else{op},if c.style.rule==Rule::Evenodd{1}else{2}]{
                bytes.extend(v.to_be_bytes());
            }
            bytes.extend([0;4]);bytes.extend((j as u32).to_be_bytes());bytes.extend([0;10]);
            for n in &c.nodes{
                bytes.extend((open+if n.smooth{1}else{2}).to_be_bytes());
                for p in [n.enter,n.at,n.exit]{
                    bytes.extend(fixed(p.y/h)?);bytes.extend(fixed(p.x/w)?);
                }
            }
        }
        pad(&mut bytes);
        let size=(bytes.len()-offset-4)as u32;
        bytes[offset..offset+4].copy_from_slice(&size.to_be_bytes());
        if bytes.len()>FILE_LIMIT{return Err(FULL_LIBRARY.into());}
    }
    Ok(bytes)
}
