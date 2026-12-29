//! User regions and linked slices. URLs, alternative text and cell contents
//! are strings only. No html is evaluated and no document link is followed.
use super::*;
use descriptor::{Field,Fields};
mod modern;
const MAX_MANUAL:usize=512;
const MAX_AUTO:usize=4096;
const UNBOUND:&str="部分切片的关联图层已删除或存在重名，已按原矩形保留，未重新绑定";
const GAPS:&str="自动切片数量过多，本次仅交换手动切片";
const FORMATS:[&str;9]=["png","jpg","webp","gif","tiff","psd","psb","ora","none"];
type Rect=[u32;4]; // left, top, right, bottom
#[derive(Default)]
struct Row{
    id:u32,group:u32,origin:u32,linked:u32,name:String,image:bool,
    area:[i32;4],url:String,target:String,message:String,alt:String,text:String,
    bg:[u8;4],
}
fn classic(r:&mut Cursor<'_>)->Res<Row>{
    let id=r.number()?;
    let group=r.number()?;
    let origin=r.number()?;
    if origin>2{return Err(BAD.into());}
    let linked=if origin==1{r.number()?}else{0};
    let name=r.text(116)?;
    let image=match r.number()?{0=>false,1=>true,_=>return Err(BAD.into())};
    let area=[r.number()?as i32,r.number()?as i32,r.number()?as i32,r.number()?as i32];
    let url=r.text(2048)?;
    let target=r.text(64)?;
    let message=r.text(512)?;
    let alt=r.text(512)?;
    r.byte()?;
    let text=r.text(1024)?;
    r.take(8)?;
    let bg=r.take(4)?.try_into().unwrap();
    Ok(Row{id,group,origin,linked,name,image,area,url,target,message,alt,text,bg})
}
fn rows(bytes:&[u8],b:&mut Budget<'_>)->Res<Vec<Row>>{
    let mut r=Cursor(bytes);
    match r.number()?{
        6=>{
            r.take(16)?;r.text(256)?;
            let count=r.number()?as usize;
            if count>MAX_MANUAL+MAX_AUTO||count>r.0.len()/69{return Err(BAD.into());}
            let mut out=Vec::with_capacity(count);
            for i in 0..count{
                if i%32==0{b.ctx.checkpoint()?;}
                out.push(classic(&mut r)?);
            }
            // Photoshop may append a second, descriptor-based copy after
            // the complete v6 records. The v6 body remains authoritative.
            if !r.0.is_empty()&&!r.0.starts_with(&[0,0,0,16])&&r.0.iter().any(|v|*v!=0){
                return Err(BAD.into());
            }
            Ok(out)
        }
        7|8=>modern::parse(r.0,b),
        _=>Err(BAD.into())
    }
}
fn layer_key(layer:&Layer,b:&Budget<'_>)->Res<String>{
    if let Some(raw)=layer.metadata.get("mds1.row")
        &&let Some(id)=spot::parse(raw,b,16<<20)?["id"].as_str().filter(|s|valid_id(s)){return Ok(id.to_owned());}
    Ok(format!("rust-{}",layer.id))
}
fn layer_keys(doc:&Document,b:&Budget<'_>)->Res<BTreeMap<String,u64>>{
    let mut ids=BTreeMap::new();
    for layer in doc.layers.iter().filter(|l|!l.group){
        b.ctx.checkpoint()?;
        ids.entry(layer_key(layer,b)?).and_modify(|v|*v=0).or_insert(layer.id);
    }
    Ok(ids)
}
fn options(v:&Value)->Res<(&str,u32,f64)>{
    let format=v["format"].as_str().unwrap_or("png");
    let quality=v["quality"].as_u64().unwrap_or(92);
    let scale=v["scale"].as_f64().unwrap_or(1.);
    if !FORMATS.contains(&format)||!(1..=100).contains(&quality)||!(0.05..=8.).contains(&scale){return Err(BAD.into());}
    Ok((format,quality as u32,scale))
}
fn restore(book:&mut Value,precise:&Value)->Res<()>{
    let current=book["items"].as_array().ok_or(BAD)?;
    let options_list=precise["items"].as_array().filter(|v|v.len()==current.len()).ok_or(BAD)?;
    let mut used=BTreeSet::new();
    for (row,data) in current.iter().zip(options_list){
        let (format,_,_)=options(data)?;
        let id=data["id"].as_str().filter(|id|valid_id(id)).ok_or(BAD)?;
        if !used.insert(id)||row["psdId"]!=data["psdId"]||(format=="none")!=(row["format"]=="none"){return Err(BAD.into());}
    }
    for (row,data) in book["items"].as_array_mut().ok_or(BAD)?.iter_mut().zip(options_list){
        let (format,q,k)=options(data)?;
        row["id"]=data["id"].clone();
        row["format"]=json!(format);
        row["quality"]=json!(q);
        row["scale"]=json!(k);
    }
    book["visible"]=json!(precise["visible"]!=false);
    book["locked"]=json!(precise["locked"]==true);
    book["automatic"]=json!(precise["automatic"]==true);
    Ok(())
}
pub(super) fn read(doc:&Document,precise:Option<Value>,layers:&BTreeMap<u64,u64>,b:&mut Budget<'_>)->Res<Value>{
    let bytes=doc.assets.get(&asset(1050)).ok_or(BAD)?;
    let source=rows(bytes,b)?;
    let keys=if source.iter().any(|r|r.origin==1){layer_keys(doc,b)?}else{BTreeMap::new()};
    let mut items=vec![];
    let mut seen=BTreeSet::new();
    let mut automatic=false;
    for row in source{
        if row.origin==0{automatic=true;continue;}
        if items.len()>=MAX_MANUAL||!seen.insert(row.id){return Err(BAD.into());}
        let [x,y,r,bottom]=row.area;
        let (l,t,r,bottom)=(x.max(0),y.max(0),r.min(doc.width as i32),bottom.min(doc.height as i32));
        if r<=l||bottom<=t{b.preserve(SKIP);continue;}
        let bg=if row.bg[0]>0{mousedraw_guides::hex([row.bg[1],row.bg[2],row.bg[3]])}else{String::new()};
        let mut item=json!({
            "id":format!("psd-slice-{}",row.id),"psdId":row.id,"psdGroup":row.group,
            "name":if row.name.trim().is_empty(){format!("切片 {:02}",items.len()+1)}else{row.name},
            "x":l,"y":t,"w":r-l,"h":bottom-t,"format":if row.image{"png"}else{"none"},
            "url":row.url,"target":row.target,"message":row.message,"alt":row.alt,
            "text":row.text,"background":bg,"quality":92,"scale":1
        });
        if row.origin==1{
            if let Some(&bound)=layers.get(&u64::from(row.linked))&&bound!=0
                &&let Some((id,_))=keys.iter().find(|(_,n)|**n==bound){
                item["layer"]=json!(id);
            }else{b.warn(UNBOUND);}
        }
        items.push(item);
    }
    let mut result=json!({"items":items,"visible":true,"locked":false,"automatic":automatic});
    if let Some(settings)=precise&&restore(&mut result,&settings).is_err(){b.warn(FALLBACK);}
    Ok(result)
}
fn area(v:&Value,doc:&Document)->Res<Rect>{
    let n=|k:&str|v[k].as_u64().and_then(|n|u32::try_from(n).ok()).ok_or(BAD);
    let (x,y,w,h)=(n("x")?,n("y")?,n("w")?,n("h")?);
    let r=x.checked_add(w).ok_or(BAD)?;let bottom=y.checked_add(h).ok_or(BAD)?;
    if w==0||h==0||r>doc.width||bottom>doc.height{return Err(BAD.into());}
    Ok([x,y,r,bottom])
}
fn text<'a>(v:&'a Value,key:&str,cap:usize)->Res<&'a str>{
    let value=v[key].as_str().unwrap_or("");
    if value.chars().count()>cap||value.contains('\0'){return Err(BAD.into());}
    Ok(value)
}
fn record(out:&mut Vec<u8>,row:&Value,id:u32,rect:Rect,origin:u32,link:u32)->Res<()>{
    push(out,id);
    push(out,row["psdGroup"].as_u64().and_then(|n|n.try_into().ok()).unwrap_or(0));
    push(out,origin);if origin==1{push(out,link);}
    binary::unicode(text(row,"name",116)?,out)?;
    push(out,u32::from(row["format"]!="none"));
    for n in rect{push(out,n);}
    for (key,cap) in [("url",2048),("target",64),("message",512),("alt",512)]{binary::unicode(text(row,key,cap)?,out)?;}
    out.push(0);
    binary::unicode(text(row,"text",1024)?,out)?;
    push(out,0);push(out,0);
    if let Some(rgb)=row["background"].as_str().and_then(mousedraw_guides::rgb){
        out.push(255);out.extend_from_slice(&rgb);
    }else{push(out,0);}
    Ok(())
}

// Walk horizontal bands, extending uncovered rectangles only while their
// two horizontal bounds coincide. Memory scales with slices, not pixels.
fn uncovered(used:&[Rect],size:[u32;2],b:&mut Budget<'_>)->Res<Vec<Rect>>{
    let mut cuts=vec![0,size[1]];
    for [_,top,_,bottom] in used{cuts.extend([*top,*bottom]);}
    cuts.sort_unstable();cuts.dedup();
    let mut out:Vec<Rect>=vec![];
    let mut above=BTreeMap::<(u32,u32),usize>::new();
    for pair in cuts.windows(2){
        b.ctx.checkpoint()?;
        let (a,z)=(pair[0],pair[1]);
        let mut intervals=used.iter().filter(|r|r[1]<z&&r[3]>a).map(|r|(r[0],r[2])).collect::<Vec<_>>();
        intervals.sort_unstable();
        let mut live=BTreeMap::new();
        let mut edge=0;
        for (x,right) in intervals.into_iter().chain([(size[0],size[0])]){
            if x>edge{
                let key=(edge,x);
                let slot=if let Some(&i)=above.get(&key){out[i][3]=z;i}else{
                    if out.len()>=MAX_AUTO{b.warn(GAPS);return Ok(vec![]);}
                    out.push([edge,a,x,z]);out.len()-1
                };
                live.insert(key,slot);
            }
            edge=edge.max(right);
        }
        above=live;
    }
    Ok(out)
}

pub(super) fn encode(doc:&Document,book:&Value,ids:&BTreeMap<u64,u32>,b:&mut Budget<'_>)->Res<OutputData>{
    let items=book["items"].as_array().filter(|v|v.len()<=MAX_MANUAL).ok_or(BAD)?;
    let mut boxes=vec![];
    for row in items{boxes.push(area(row,doc)?);}
    let links=if items.iter().any(|r|r["layer"].is_string()){layer_keys(doc,b)?}else{BTreeMap::new()};
    let auto=if book["automatic"]==true&&!items.is_empty(){uncovered(&boxes,doc.dimensions(),b)?}else{vec![]};
    let mut raw=vec![];
    for n in [6,0,0,doc.height,doc.width]{push(&mut raw,n);}
    binary::unicode("MouseDraw",&mut raw)?;
    push(&mut raw,(items.len()+auto.len())as u32);
    let mut details=vec![];
    let native_id=|row:&Value|row["psdId"].as_u64().and_then(|n|u32::try_from(n).ok()).filter(|&n|n!=0);
    let mut reserved:BTreeSet<_>=items.iter().filter_map(native_id).collect();
    let mut assigned=BTreeSet::new();
    let mut names=BTreeSet::new();
    let mut next=1u32;
    let mut fresh=||{
        while reserved.contains(&next){next+=1;}
        reserved.insert(next);next
    };
    for (row,rect) in items.iter().zip(boxes){
        b.ctx.checkpoint()?;
        let (format,quality,scale)=options(row)?;
        let label=row["id"].as_str().filter(|s|valid_id(s)).ok_or(BAD)?;
        if !names.insert(label){return Err(BAD.into());}
        let index=native_id(row).filter(|n|assigned.insert(*n)).unwrap_or_else(&mut fresh);
        let link=row["layer"].as_str().and_then(|name|links.get(name)).filter(|n|**n!=0)
            .and_then(|n|ids.get(n)).copied().unwrap_or(0);
        if row["layer"].is_string()&&link==0{b.warn(UNBOUND);}
        record(&mut raw,row,index,rect,if link!=0{1}else{2},link)?;
        if raw.len()>8<<20||raw.len().saturating_mul(2)>b.free{return Err(LIMIT.into());}
        details.push(json!({"psdId":index,"id":label,"format":format,"quality":quality,"scale":scale}));
    }
    for (i,rect) in auto.into_iter().enumerate(){
        if i%64==0{b.ctx.checkpoint()?;}
        record(&mut raw,&json!({"name":format!("自动切片 {}",i+1)}),fresh(),rect,0,0)?;
    }
    let options=json!({"visible":book["visible"]!=false,"automatic":book["automatic"]==true,
        "locked":book["locked"]==true,"items":details});
    Ok(OutputData{native:vec![(1050,raw)],options})
}

#[cfg(test)]
#[test]
fn automatic_slices_cover_free_space_once_without_a_canvas_sized_mask(){
    let ctx=Context::standalone();
    let mut b=Budget::new(4<<20,&ctx).unwrap();
    let manual=[[0,0,4,2],[3,1,6,5],[7,1,8,4]];
    let free=uncovered(&manual,[8,6],&mut b).unwrap();
    for y in 0..6{
        for x in 0..8{
            let inside=|r:&Rect|x>=r[0]&&x<r[2]&&y>=r[1]&&y<r[3];
            assert_eq!(free.iter().filter(|r|inside(r)).count(),usize::from(!manual.iter().any(inside)));
        }
    }
    let full=uncovered(&[[1,1,179999,179999]],[180000;2],&mut b).unwrap();
    assert_eq!(full.len(),4);
}
