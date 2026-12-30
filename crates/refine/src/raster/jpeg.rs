use super::*;

// Preserve the single TIFF orientation value. Following pointers to other
// EXIF directories could retain camera, location or user information.
fn orientation(d:&[u8])->Option<u16>{
    let tiff=d.strip_prefix(b"Exif\0\0")?;
    let little=match tiff.get(..2)?{b"II"=>true,b"MM"=>false,_=>return None};
    let u16_at=|i|if little{le16(tiff,i).ok()}else{be16(tiff,i).ok()};
    let u32_at=|i|if little{le32(tiff,i).ok()}else{be32(tiff,i).ok()};
    if u16_at(2)?!=42{return None;}
    let start=u32_at(4)?as usize;
    if !(8..tiff.len()).contains(&start){return None;}
    for i in 0..u16_at(start)?.min(1024)as usize{
        let at=start+2+12*i;
        if u16_at(at)?==274&&u16_at(at+2)?==3&&u32_at(at+4)?==1{
            let value=u16_at(at+8)?;
            return (2..=8).contains(&value).then_some(value as u16);
        }
    }
    None
}
pub(super) fn orientation_tag(value:u16)->[u8;36]{
    let mut bytes=[0u8;36];
    bytes[..4].copy_from_slice(b"\xff\xe1\0\x22");
    bytes[4..10].copy_from_slice(b"Exif\0\0");
    bytes[10..18].copy_from_slice(b"MM\0\x2a\0\0\0\x08");
    bytes[18..20].copy_from_slice(&1u16.to_be_bytes());
    bytes[20..22].copy_from_slice(&274u16.to_be_bytes());
    bytes[22..24].copy_from_slice(&3u16.to_be_bytes());
    bytes[24..28].copy_from_slice(&1u32.to_be_bytes());
    bytes[28..30].copy_from_slice(&value.to_be_bytes());
    bytes
}
pub(super) fn inspect(data:&[u8],plan:&mut Strips,ctx:&Context)->Result<ImageInfo>{
    let mut i=2;
    let mut size=None;
    let mut in_scan=false;
    let mut scanned=false;
    let mut quarter_turn=false;
    let mut orientation_seen=false;
    let mut headers=0;
    let mut next_pulse=0;
    while i<data.len(){
        if i>=next_pulse{ctx.checkpoint()?;next_pulse=i+(256<<10);}
        if in_scan{
            let block=&data[i..next_pulse.min(data.len())];
            let Some(shift)=block.iter().position(|b|*b==255)else{i+=block.len();continue;};
            i+=shift;
        }
        if data[i]!=255{return Err(BAD.into());}
        let start=i;
        while data.get(i)==Some(&255){i+=1;}
        let marker=*data.get(i).ok_or(BAD)?;i+=1;
        if in_scan&&matches!(marker,0|0xd0..=0xd7){continue;}
        in_scan=false;
        if marker==0xd9{
            if i!=data.len()||!scanned{return Err(BAD.into());}
            let mut size:[u32;2]=size.ok_or(BAD)?;
            if quarter_turn{size.swap(0,1);}
            return ImageInfo::new(JPEG,size);
        }
        headers+=1;
        if headers>16384{return Err(BAD.into());}
        let len=be16(data,i)?as usize;
        if len<2||i+len>data.len(){return Err(BAD.into());}
        let end=i+len;
        let body=&data[i+2..end];
        match marker{
            0xc0..=0xc2 if size.is_none()=>{
                if len<11||body[0]!=8||!matches!(body[5],1|3|4)||len!=8+3*usize::from(body[5]){return Err(BAD.into());}
                size=Some([be16(body,3)?,be16(body,1)?]);
            }
            0xda if size.is_some()&&len>=6=>{in_scan=true;scanned=true;}
            0xe1=>{
                if !orientation_seen&&let Some(turn)=orientation(body){
                    quarter_turn=turn>=5;
                    orientation_seen=true;
                    if data[start..end]==orientation_tag(turn){i=end;continue;}
                    plan.orientation=Some(turn);
                }
                plan.remove(start,end);
            }
            0xe0 if len==16&&body.starts_with(b"JFIF\0")&&body[12..]==[0,0]=>{},
            0xee if len==14&&body.starts_with(b"Adobe")=>{},
            0xe0..=0xef|0xfe=>plan.remove(start,end),
            0xc4|0xcc|0xdb|0xdd=>{},
            _=>return Err(BAD.into()),
        }
        i=end;
    }
    Err(BAD.into())
}
