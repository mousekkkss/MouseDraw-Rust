use crate::{Check,MAX_MEDIA,MIB,Result,http::{Http,local_output},stopped};
use base64::{Engine,engine::general_purpose::STANDARD};
use image::{ImageFormat,ImageReader};
use serde_json::{Map,Value,json};
use std::{collections::HashSet,io::Cursor};

const BAD:&str="仅支持完整的 PNG、JPEG 或 WebP 静态图片";
const BUDGET:&str="图像数据超出限制，请减少图片或缩小尺寸";

fn static_chunks(bytes:&[u8],webp:bool)->bool{
    let mut pos=if webp{12}else{8};
    let mut image=false;
    let mut chunks=0usize;
    while let Some(head)=bytes.get(pos..pos+8){
        chunks+=1;
        if chunks>131_072{return false}
        let len=if webp{u32::from_le_bytes([head[4],head[5],head[6],head[7]])}
            else{u32::from_be_bytes([head[0],head[1],head[2],head[3]])} as usize;
        let kind=if webp{&head[..4]}else{&head[4..]};
        if matches!(kind,b"acTL"|b"fcTL"|b"fdAT"|b"ANIM"|b"ANMF"){return false}
        if webp && kind==b"VP8X" && bytes.get(pos+8).is_some_and(|v|v&2!=0){return false}
        if matches!(kind,b"IDAT"|b"VP8 "|b"VP8L"){image=true}
        if len>bytes.len(){return false}
        pos+=8+len+if webp{len%2}else{4};
        if !webp&&kind==b"IEND"{return len==0&&pos==bytes.len()&&image}
    }
    webp&&pos==bytes.len()&&image
}

/// Check encoded size, static container and dimensions before allocating decoded pixels.
pub(crate) fn inspect(bytes:&[u8])->Result<(&'static str,u64)>{
    if bytes.len()>MAX_MEDIA{return Err(BUDGET.into())}
    let format=image::guess_format(bytes).map_err(|_|BAD)?;
    let ext=match format{
        ImageFormat::Png if static_chunks(bytes,false)=>"png",
        ImageFormat::Jpeg if bytes.ends_with(&[0xff,0xd9])=>"jpg",
        ImageFormat::WebP if static_chunks(bytes,true)=>"webp",
        _=>return Err(BAD.into()),
    };
    let reader=ImageReader::with_format(Cursor::new(bytes),format);
    let (w,h)=reader.into_dimensions().map_err(|_|BAD)?;
    let pixels=u64::from(w)*u64::from(h);
    if w.max(h)>8192||pixels==0||pixels>32*1024*1024{return Err(BUDGET.into())}
    Ok((ext,pixels))
}

#[derive(Default)]
pub(crate) struct Assets{
    items:Vec<Value>,
    encoded:usize,
    pixels:u64,
}
impl Assets{
    pub fn push(&mut self,role:&str,data:&[u8])->Result<String>{
        let (ext,pixels)=inspect(data)?;
        self.pixels+=pixels;
        self.encoded+=data.len().div_ceil(3)*4;
        if self.encoded>64*MIB||self.pixels>64*1024*1024{return Err(BUDGET.into())}
        let name=format!("mouse-{role}.{ext}");
        let mut file=json!({"name":name});
        file["image"]=Value::String(STANDARD.encode(data));
        self.items.push(file);
        Ok(name)
    }
    pub fn contains(&self,name:&Value)->bool{
        self.items.iter().any(|item|&item["name"]==name)
    }
    pub fn attach(self,object:&mut Map<String,Value>){
        if !self.items.is_empty(){object.insert("images".into(),Value::Array(self.items));}
    }
}

fn field<'a>(item:&'a Value,keys:&[&str])->Option<&'a str>{
    keys.iter().find_map(|&key|item[key].as_str().filter(|s|!s.is_empty()))
}
fn name(item:&Value)->&str{
    field(item,&["filename","file_name","name","relative_path"]).filter(|v|v.len()<=500).unwrap_or("")
}
fn content(item:&Value)->Option<&str>{
    item.as_str().or_else(||field(item,&["data","dataUrl","data_url","image","base64","b64_json"]))
}
fn path(item:&Value)->Option<&str>{
    ["localDownloadUrl","downloadUrl","previewUrl","originalUrl","url"].into_iter()
        .filter_map(|k|item[k].as_str()).chain(content(item)).find(|s|local_output(s))
}
fn acceptable(item:&Value)->bool{
    if let Some(mime)=field(item,&["mediaType","mimeType","type"]){
        if mime.len()>128{return false}
        let mime=mime.to_ascii_lowercase();
        if mime.contains("video")||mime.contains("audio"){return false}
    }
    let short=item.as_str().filter(|s|s.len()<500).unwrap_or_else(||name(item));
    let ext=short.split(['?','#']).next().unwrap_or_default().rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    !matches!(ext.as_str(),"json"|"mov"|"mp4"|"mkv"|"webm"|"psd"|"mp3"|"wav"|"gif")
}
pub(crate) fn entries(reply:&Value)->Vec<&Value>{
    let v=reply.get("output").filter(|v|!v.is_null()).unwrap_or(reply);
    let mut images=Vec::new();
    let mut seen=HashSet::new();
    let mut consider=|item| {
        if images.len()>=5||!acceptable(item){return}
        let id=if !name(item).is_empty(){name(item)}else if let Some(id)=path(item).or_else(||content(item)){id}else{return};
        if seen.insert(id){images.push(item)}
    };
    if v.is_object(){
        if !acceptable(v){return Vec::new()}
        for key in ["images","result_images","resultImages","files","result_files","resultFiles","media","image","result"]{
            if let Some(items)=v[key].as_array(){items.iter().for_each(&mut consider)}
            else if !v[key].is_null(){consider(&v[key])}
        }
        if images.is_empty()&&(content(v).is_some()||path(v).is_some()){images.push(v)}
    }else if let Some(items)=v.as_array(){
        items.iter().for_each(consider);
    }else if v.is_string(){consider(v)}
    images
}

fn decode(raw:&str,max:usize)->Result<Vec<u8>>{
    let body=if raw.get(..5).is_some_and(|s|s.eq_ignore_ascii_case("data:")){
        let (kind,data)=raw.split_once(',').ok_or(BAD)?;
        if kind.len()>32||!matches!(kind.to_ascii_lowercase().as_str(),"data:image/png;base64"|"data:image/jpeg;base64"|"data:image/webp;base64"){
            return Err(BAD.into())
        }
        data
    }else{raw};
    if body.len()>max.div_ceil(3)*4{return Err(BUDGET.into())}
    let data=STANDARD.decode(body).map_err(|_|BAD)?;
    if data.len()>max{return Err(BUDGET.into())}
    Ok(data)
}

pub(crate) async fn collect(http:&Http,reply:&Value,sheet:bool,cancel:Check<'_>)->Result<Vec<Vec<u8>>>{
    let mut items=entries(reply);
    if items.is_empty(){return Err("任务已完成，未找到可用的静态图片".into())}
    if sheet{items.sort_by_key(|v|!name(v).to_ascii_lowercase().contains("sheet"))}
    else{items.truncate(1)}
    let mut budget=MAX_MEDIA;
    let mut pixels=0;
    let mut pictures=Vec::new();
    for item in items{
        stopped(cancel)?;
        let data=if let Some(s)=content(item).filter(|s|!s.starts_with("/api/")&&!s.contains("://")){
            decode(s,budget)?
        }else{
            let local=path(item).ok_or("原图只能从本机 Rat 服务读取")?;
            http.output(local,budget,cancel).await?
        };
        pixels+=inspect(&data)?.1;
        if pixels>64*1024*1024{return Err(BUDGET.into())}
        budget-=data.len();
        pictures.push(data);
    }
    stopped(cancel)?;
    Ok(pictures)
}
