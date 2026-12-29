//! Named alpha and spot planes. The plain codec keeps its independent
//! channel index. The workbench uses the same editable directory as MDS.
use super::*;
use serde_json::{Value,json};
use std::collections::BTreeSet;

const ROOT:&str="mds1.root";
const DISPLAY:&str="psd.resource.1077";
const EARLY:&str="psd.resource.1007";
const IDS:&str="psd.resource.1053";
const META:&str="部分附加通道显示属性无法完整识别，已保留通道像素，请核对专色与原文件";
const INVALID:&str="附加通道编号、名称或像素面无效，已保留原始通道目录";
const DUPLICATE:&str="附加通道目录存在重名引用，请先保留原始工程";
const DEFAULT:[u8;3]=[255,25,58];

fn table(d:&Document)->Option<(&[u8],usize)>{
    if let Some(raw)=d.assets.get(DISPLAY){
        let body=raw.strip_prefix(&[0,0,0,1])?;
        if body.len().is_multiple_of(13)&&body.len()<=56*13{return Some((body,13));}
    }else if let Some(raw)=d.assets.get(EARLY)&&raw.len().is_multiple_of(14)&&raw.len()<=56*14{
        return Some((raw,14));
    }
    None
}
pub(super) fn count(d:&Document)->usize{
    table(d).map_or(0,|(bytes,step)|bytes.len()/step)
}
fn native_rgb(raw:&[u8])->Option<[u8;3]>{adjust::sample_color(raw).map(|p|p.map(byte))}
fn hex([r,g,b]:[u8;3])->String{format!("#{r:02x}{g:02x}{b:02x}")}
fn color(v:&Value)->Res<[u8;3]>{
    if v.is_null(){return Ok(DEFAULT);}
    let raw=v.as_str().and_then(|s|s.strip_prefix('#'))
        .filter(|s|s.len()==6&&s.bytes().all(|c|c.is_ascii_hexdigit())).ok_or(INVALID)?;
    let [_,r,g,b]=u32::from_str_radix(raw,16).map_err(|_|INVALID)?.to_be_bytes();
    Ok([r,g,b])
}
fn aligned(raw:&[u8],size:usize,count:usize)->Option<&[u8]>{
    if raw.len()==size*count{return Some(raw);}
    if raw.len()==size*(count+1){return Some(&raw[size..]);}
    None
}
/// Channel IDs, colors and modes follow their corresponding alpha channel
/// when reordered. Never index them with a merged transparency offset twice.
pub(super) fn annotate(d:&Document,items:&mut [Value],b:&mut Budget<'_>){
    let n=items.len();
    if let Some((rows,step))=table(d)
        &&let Some(rows)=aligned(rows,step,n){
        for (item,row) in items.iter_mut().zip(rows.chunks_exact(step)){
            let opacity=u16::from_be_bytes([row[10],row[11]]);
            let kind=match row[12]{0=>"selected",1=>"masked",2=>"spot",_=>{b.preserve(META);"masked"}};
            let rgb=native_rgb(&row[..10]).unwrap_or_else(||{b.preserve(META);DEFAULT});
            if opacity>100{b.preserve(META);}
            item["display"]=json!(kind);
            item["color"]=json!(hex(rgb));
            item["opacity"]=json!(f64::from(opacity.min(100))/100.);
            // Preserve e.g. Lab spot ink and all 16-bit components as long
            // as the user has not changed the corresponding swatch.
            item["psdColor"]=json!(&row[..10]);
        }
    }else if d.assets.contains_key(DISPLAY)||d.assets.contains_key(EARLY){b.preserve(META);}
    if let Some(raw)=d.assets.get(IDS){
        if let Some(ids)=aligned(raw,4,n){
            for (item,id) in items.iter_mut().zip(ids.chunks_exact(4)){
                item["psdId"]=json!(u32::from_be_bytes(id.try_into().unwrap()));
            }
        }else{b.preserve(META);}
    }
}
pub(super) fn consume(d:&mut Document){
    for key in [DISPLAY,EARLY,IDS]{d.assets.remove(key);}
}

pub(super) fn parse(text:&str,b:&Budget<'_>,limit:usize)->Res<Value>{
    if text.len()>limit{return Err(LIMIT.into());}
    let (mut quoted,mut escape,mut nodes)=(false,false,1usize);
    for c in text.bytes(){
        if escape{escape=false;}
        else if quoted&&c==b'\\'{escape=true;}
        else if c==b'"'{quoted=!quoted;}
        else if !quoted&&matches!(c,b'{'|b'['|b':'|b','){nodes+=1;}
    }
    if text.len().saturating_mul(4).saturating_add(nodes.saturating_mul(96))>b.free{return Err(LIMIT.into());}
    serde_json::from_str(text).map_err(|_|INVALID.into())
}
fn list(doc:&Document,b:&Budget<'_>)->Res<Vec<Value>>{
    let Some(text)=doc.metadata.get(CHANNELS_KEY)else{return Ok(vec![]);};
    let Value::Array(items)=parse(text,b,1<<20)?else{return Err(INVALID.into());};
    if items.len()>56||items.iter().any(|v|!v.is_object()){return Err(INVALID.into());}
    Ok(items)
}
pub(super) fn root(doc:&Document,b:&Budget<'_>)->Res<Value>{
    let value=match doc.metadata.get(ROOT){
        Some(text)=>parse(text,b,16<<20)?,None=>json!({}),
    };
    if !value.is_object()||!(value["channels"].is_null()||value["channels"].is_array()){return Err(INVALID.into());}
    Ok(value)
}
fn key(plane:u64)->String{format!("mds1.plane.{plane}")}

pub(super) fn upgrade(doc:&mut Document,b:&mut Budget<'_>)->Res<()>{
    if !doc.metadata.contains_key(CHANNELS_KEY){return Ok(());}
    b.ctx.checkpoint()?;
    let mut incoming=list(doc,b)?;
    if incoming.is_empty(){return Ok(());}
    let mut root=root(doc,b)?;
    if root["channels"].is_null(){root["channels"]=json!([]);}
    let rows=root["channels"].as_array_mut().ok_or(INVALID)?;
    if incoming.len()+rows.len()>128{return Err("附加通道总数超过 128，已保留旧通道目录".into());}
    let mut ids=BTreeSet::new();
    let mut seen=BTreeSet::new();
    for row in rows.iter(){
        let plane=key(row["mask"].as_u64().ok_or(INVALID)?);
        let id=row["id"].as_str().filter(|s|!s.is_empty()).ok_or(INVALID)?;
        if !doc.planes.contains_key(&plane)||!ids.insert(id.to_owned())||!seen.insert(plane){return Err(DUPLICATE.into());}
    }
    for layer in &doc.layers{
        b.ctx.checkpoint()?;
        if let Some(text)=layer.metadata.get("mds1.row")
            &&let Some(id)=parse(text,b,16<<20)?["id"].as_str(){ids.insert(id.to_owned());}
    }
    annotate(doc,&mut incoming,b);
    let mut staged=vec![];
    let mut next=65536u64;
    let mut collision=false;
    for mut item in incoming{
        let source=item["plane"].as_str().ok_or(INVALID)?.to_owned();
        // Migrate only the dedicated namespace emitted by our PSD importer.
        // An arbitrary shared plane could also be a mask or a filter source.
        if !source.strip_prefix("psd.channel.").is_some_and(|s|s.parse::<u16>().is_ok_and(|n|n<56&&s==n.to_string()))
            ||!seen.insert(source.clone()){return Err(INVALID.into());}
        let pixels=doc.planes.get(&source).ok_or(INVALID)?.clone();
        let title=item["name"].as_str().ok_or(INVALID)?;
        if title.trim().is_empty()||title.chars().any(char::is_control)||title.chars().count()>256{
            return Err("附加通道名称过长或包含控制符，已保留原始通道目录".into());
        }
        let (plane,id)=loop{
            let n=next;next+=1;
            let name=format!("aux-{n}");
            if !doc.planes.contains_key(&key(n))&&ids.insert(name.clone()){break(n,name);}
            collision=true;
        };
        item.as_object_mut().ok_or(INVALID)?.remove("plane");
        item["mask"]=json!(plane);item["id"]=json!(id);
        rows.push(item);
        staged.push((source,key(plane),pixels));
    }
    let raw=serde_json::to_string(&root).map_err(|_|INVALID)?;
    if raw.len()>16<<20{return Err(LIMIT.into());}
    b.claim(raw.len().saturating_mul(2).saturating_add(staged.len()*512))?;
    b.ctx.checkpoint()?;
    for (old,new,pixels) in staged{
        doc.planes.remove(&old);
        doc.planes.insert(new,pixels);
    }
    doc.metadata.remove(CHANNELS_KEY);
    doc.metadata.insert(ROOT.into(),raw.into());
    consume(doc);
    if collision{b.warn("已保留原有通道，新增的 Photoshop 通道使用空闲编号");}
    Ok(())
}

/// Upgrade only a recognized PSD index, without changing the file, opening
/// external resources or copying the plane pixels. Failed migrations leave
/// the entire document unchanged.
pub fn upgrade_channels(doc:&mut Document,budget:usize,ctx:&Context)->Result<Vec<String>,String>{
    if !doc.metadata.contains_key(CHANNELS_KEY){return Ok(vec![]);}
    let mut b=Budget::new(budget,ctx).map_err(|e|e.0)?;
    upgrade(doc,&mut b).map_err(|e|e.0)?;
    Ok(b.warnings)
}

pub(super) struct Catalog<'a>{
    pub planes:Vec<(String,&'a Tiles)>,
    display:Vec<u8>,
    ids:Vec<u8>,
}

impl<'a> Catalog<'a>{
    pub fn load(doc:&'a Document,b:&mut Budget<'_>)->Res<Self>{
        let mut records=list(doc,b)?;
        if !records.is_empty(){annotate(doc,&mut records,b);}
        if doc.metadata.contains_key(ROOT){
            let mut root=root(doc,b)?;
            if let Some(rows)=root["channels"].as_array_mut(){
                if records.len()+rows.len()>52{return Err("PSD 附加通道数量超限，请保留 MDS 工程".into());}
                for mut row in rows.drain(..){
                    let mask=row["mask"].as_u64().ok_or(INVALID)?;
                    row["plane"]=json!(key(mask));
                    records.push(row);
                }
            }
        }
        if records.len()>52{return Err("PSD 附加通道数量超限，请保留 MDS 工程".into());}
        let mut this=Self{planes:vec![],display:1u32.to_be_bytes().to_vec(),ids:vec![]};
        let mut used=BTreeSet::new();
        let mut identifiers=BTreeSet::new();
        let id=|v:&Value|v["psdId"].as_u64().and_then(|n|u32::try_from(n).ok()).filter(|&v|v!=0);
        let mut reserved: BTreeSet<_>=records.iter().filter_map(id).collect();
        let mut next=1u32;
        for row in &records{
            let plane=row["plane"].as_str().ok_or(INVALID)?;
            if !used.insert(plane){return Err(DUPLICATE.into());}
            let pixels=doc.planes.get(plane).ok_or(INVALID)?;
            let name=row["name"].as_str().unwrap_or("Alpha");
            b.claim(name.len()+128)?;
            this.planes.push((name.to_owned(),pixels));
            let channel=id(row).filter(|n|identifiers.insert(*n)).unwrap_or_else(||{
                while reserved.contains(&next){next+=1;}
                reserved.insert(next);next
            });
            this.ids.extend_from_slice(&channel.to_be_bytes());
            let rgb=color(&row["color"])?;
            let original=serde_json::from_value::<[u8;10]>(row["psdColor"].clone()).ok()
                .filter(|v|native_rgb(v).unwrap_or(DEFAULT)==rgb);
            if let Some(bytes)=original{
                this.display.extend_from_slice(&bytes);
            }else{
                this.display.extend_from_slice(&[0,0]);
                for c in rgb{this.display.extend_from_slice(&word(c).to_be_bytes());}
                this.display.extend_from_slice(&[0,0]);
            }
            let opacity=row["opacity"].as_f64().unwrap_or(0.5);
            if !(0.0..=1.).contains(&opacity){return Err(INVALID.into());}
            this.display.extend_from_slice(&((opacity*100.).round()as u16).to_be_bytes());
            this.display.push(match row["display"].as_str(){
                Some("spot")=>2,Some("selected")=>0,
                Some("masked")|None=>u8::from(row["selectionLayer"]!=true),
                _=>return Err(INVALID.into()),
            });
        }
        Ok(this)
    }
    pub fn resources<W:Write+Seek>(&self,w:&mut Output<W>)->Res<()>{
        if self.planes.is_empty(){return Ok(());}
        let mut names=vec![];
        let mut fallback=vec![];
        for (title,_) in &self.planes{
            binary::unicode(title,&mut names)?;
            if names.len()>65536{return Err("附加通道名称过长".into());}
            let name:Vec<_>=title.chars().take(255).map(|c|if c.is_ascii(){c as u8}else{b'_'}).collect();
            fallback.push(name.len() as u8);
            fallback.extend(name);
        }
        w.resource(1006,&fallback)?;
        w.resource(1045,&names)?;
        w.resource(1053,&self.ids)?;
        w.resource(1077,&self.display)
    }
}
