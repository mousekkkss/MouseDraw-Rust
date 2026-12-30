//! A 0.10 stroke log can drive pixel restoration on another installation.
//! A Rust undo revision isn't a revision in that log. Bind only layers that
//! the log names, and never replay the payload or load a referenced brush.
use super::*;
use mousedraw_canvas::{Depth,Layer,tiles};
use mousedraw_workset::Context;
use serde_json::json;
use std::{collections::{HashMap,HashSet},io::Write,sync::Arc};

pub(crate) const INDEX:&str="mousedraw.legacy.trace-bindings.v1";
const DETACHED:&str="inactiveCoInkV1";
const ERROR:&str="无法保留旧版协作笔迹的原始关联，请另存为 MDS 2 工程";

fn guid(v:&Value)->bool{
    v.as_str().is_some_and(|s|s.len()==36&&s.bytes().all(|b|
        b.is_ascii_digit()||matches!(b,b'a'..=b'f'|b'-')))
}

// Partial filtering must not turn an old, invalid log into an active one.
fn events<'a>(doc:&Document,log:&'a Value)->Option<&'a [Value]>{
    if log["w"]!=doc.width||log["h"]!=doc.height{return None;}
    let items=log.get("events")?.as_array()?;
    if items.is_empty()||items.len()>1024{return None;}
    let mut ids=HashSet::new();
    let mut bytes=1536usize<<10;
    for item in items{
        let layer=item.get("layer")?.as_str()?;
        let runs=item.get("runs")?.as_str()?;
        if !guid(&item["id"])||!guid(&item["author"])||!ids.insert(item["id"].as_str()?)
            ||!matches!(item["kind"].as_str(),Some("paint"|"erase"|"undo"))
            ||layer.is_empty()||layer.encode_utf16().count()>128||runs.is_empty(){return None;}
        bytes=bytes.checked_sub(runs.encode_utf16().count())?;
        if let Some(flow)=item["flow"].as_str()
            &&item["ink"].as_i64().is_some_and(|n|(-1..=0xffffff).contains(&n)){
            let n=flow.encode_utf16().count();
            if n<=65536{bytes=bytes.checked_sub(n)?;}
        }
    }
    Some(items)
}

struct Sink<'a>(&'a mut Sha256);
impl Write for Sink<'_>{
    fn write(&mut self,bytes:&[u8])->std::io::Result<usize>{
        self.0.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self)->std::io::Result<()>{Ok(())}
}

fn context(doc:&Document,root:&Value,ctx:&Context)->Result<String>{
    ctx.checkpoint()?;
    let mut digest=Sha256::new();
    digest.update(b"mds1.trace.context.v1");
    digest.update(doc.width.to_le_bytes());
    digest.update(doc.height.to_le_bytes());
    digest.update([if doc.depth==Depth::Eight{8}else{16}]);
    let crop=&root["cropSource"];
    serde_json::to_writer(Sink(&mut digest),&(&root["coInk"],crop)).map_err(|_| ERROR.to_owned())?;
    if let Some(slot)=crop.get("data"){
        let bytes=doc.assets.get(&assets::key(count(slot)?)).ok_or(MISSING)?;
        for part in bytes.chunks(256<<10){ctx.checkpoint()?;digest.update(part);}
    }
    Ok(format!("{:x}",digest.finalize()))
}

// Repeated immutable pages are common on large sheets. Keep a bounded
// identity cache, local to this call. A compact page and a dense page with
// the same valid rows produce identical fingerprints after a native reopen.
type Pages=HashMap<(usize,usize,usize),Option<Hash>>;
fn page(tile:&Arc<mousedraw_canvas::Tile>,w:usize,h:usize)->Option<Hash>{
    let mut hash=Sha256::new();
    let mut nonempty=false;
    let mut line=[0u8;tiles::SIDE*8];
    for y in 0..h{
        let row=&tile.row(y)[..w];
        if row.iter().all(|p|*p==[0;4]){continue;}
        nonempty=true;
        for (part,word) in line.chunks_exact_mut(2).zip(row.iter().flatten()){
            part.copy_from_slice(&word.to_le_bytes());
        }
        hash.update([y as u8]);
        hash.update(&line[..w*8]);
    }
    nonempty.then(||hash.finalize().into())
}

fn surface(doc:&Document,layer:&Layer,key:&str,pages:&mut Pages,ctx:&Context)->Result<String>{
    let mut digest=Sha256::new();
    digest.update(b"mds1.trace.surface.v1");
    digest.update(layer.id.to_le_bytes());
    digest.update((key.len()as u64).to_le_bytes());
    digest.update(key.as_bytes());
    for ([x,y],tile) in layer.pixels.iter(){
        ctx.checkpoint()?;
        let edge=tiles::SIDE as u32;
        let w=doc.width.saturating_sub(x.saturating_mul(edge)).min(edge)as usize;
        let h=doc.height.saturating_sub(y.saturating_mul(edge)).min(edge)as usize;
        if w==0||h==0{return Err(INVALID.into());}
        let address=(Arc::as_ptr(tile)as usize,w,h);
        let part=if let Some(existing)=pages.get(&address){*existing}else{
            let hash=page(tile,w,h);
            if pages.len()<512{pages.insert(address,hash);}
            hash
        };
        if let Some(hash)=part{
            digest.update(x.to_le_bytes());
            digest.update(y.to_le_bytes());
            digest.update(hash);
        }
    }
    Ok(format!("{:x}",digest.finalize()))
}

pub(crate) fn bind(
    doc:&mut Document,root:&Value,slots:&HashMap<String,u64>,before:&[u64],
    budget:&mut Budget,ctx:&Context,
)->Result<()>{
    let log=&root["coInk"];
    if log.is_null(){return Ok(());}
    budget.need(256<<10)?;
    let Some(events)=events(doc,log)else{return Ok(());};
    let mut data=json!({"scene":context(doc,root,ctx)?,"owners":{}});
    let mut pages=Pages::new();
    let mut seen=HashSet::new();
    for item in events{
        let key=item["layer"].as_str().ok_or(INVALID)?;
        if !seen.insert(key){continue;}
        let Some(original)=slots.get(key)else{continue;};
        let Some(pos)=before.iter().position(|old|old==original)else{continue;};
        let Some(layer)=doc.layers.get(pos).filter(|l|!l.group)else{continue;};
        budget.spend(512)?;
        data["owners"][layer.id.to_string()]=json!(surface(doc,layer,key,&mut pages,ctx)?);
    }
    let serialized=data.to_string();
    budget.spend(serialized.len())?;
    doc.metadata.insert(INDEX.into(),serialized.into());
    Ok(())
}

fn retain(
    doc:&Document,root:&Value,ids:&HashMap<u64,String>,budget:&mut Budget,ctx:&Context,
)->Result<HashSet<String>>{
    let mut safe=HashSet::new();
    let Some(data)=doc.metadata.get(INDEX)else{return Ok(safe);};
    budget.need(256<<10)?;
    let Some(rows)=events(doc,&root["coInk"])else{return Ok(safe);};
    let binding=directory::parse_json(data.as_bytes(),budget)?;
    if binding["scene"].as_str()!=Some(context(doc,root,ctx)?.as_str()){return Ok(safe);}
    let wanted=rows.iter().filter_map(|e|e["layer"].as_str()).collect::<HashSet<_>>();
    let mut pages=Pages::new();
    for layer in doc.layers.iter().filter(|l|!l.group){
        let key=ids.get(&layer.id).ok_or(INVALID)?;
        if !wanted.contains(key.as_str()){continue;}
        let Some(prior)=binding["owners"][layer.id.to_string()].as_str()else{continue;};
        if prior==surface(doc,layer,key,&mut pages,ctx)?{safe.insert(key.clone());}
    }
    Ok(safe)
}

pub(crate) fn project(
    doc:&Document,root:&mut Value,ids:&HashMap<u64,String>,budget:&mut Budget,ctx:&Context,
)->Result<()>{
    if root["coInk"].is_null(){return Ok(());}
    let safe=retain(doc,root,ids,budget,ctx)?;
    let mut log=root.as_object_mut().ok_or(INVALID)?.remove("coInk").ok_or(INVALID)?;
    let inactive=if safe.is_empty(){
        let mut copy=json!({});
        copy["log"]=log;
        copy
    }else{
        let records=log.get_mut("events").and_then(Value::as_array_mut).ok_or(INVALID)?;
        let mut archived=Vec::new();
        for (position,event) in std::mem::take(records).into_iter().enumerate(){
            if event["layer"].as_str().is_some_and(|s|safe.contains(s)){
                records.push(event);
            }else{
                budget.spend(256)?;
                archived.push(Value::Array(vec![Value::from(position),event]));
            }
        }
        root["coInk"]=log;
        if archived.is_empty(){return Ok(());}
        let mut copy=json!({"w":doc.width,"h":doc.height});
        copy["positions"]=Value::Array(archived);
        copy
    };
    let shelf=&mut root[manifest::STATE][DETACHED];
    if shelf.is_null(){*shelf=Value::Array(Vec::new());}
    shelf.as_array_mut().ok_or(ERROR)?.push(inactive);
    Ok(())
}
