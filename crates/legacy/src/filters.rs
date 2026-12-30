//! Editable filters use numbered legacy surfaces in the file. An optional
//! marker records the sparse defaults that legacy readers materialize. It
//! never overrides a recipe, a depth source, a mask or a visible pixel.
use crate::*;
use mousedraw_canvas::{Depth,Layer,Tiles,effect};
use mousedraw_filters::{Mask,Mode,Op,Stack,Step};
use mousedraw_workset::Context;
use serde_json::json;
use std::sync::Arc;

const MARK:&str="nativeFilters";
const MAX:usize=8<<20;
const BAD:&str="旧版无法完整还原此滤镜、蒙版或深度图，请保留 MDS 2 原稿";
const EDITING:&str="请先完成滤镜原图编辑，再保存 MDS 1 副本。保留编辑状态请使用 MDS 2";
const CHANGED:&str="滤镜记录已变化或有额外数据，已保留旧版滤镜、存储像素和所有关联面，未套用原生稀疏蒙版设置";

pub(crate) fn count_planes(d:&Document,l:&Layer)->Result<usize>{
    if l.metadata.contains_key(effect::SOURCE_EDIT){return Err(EDITING.into());}
    if !l.metadata.contains_key(effect::STACK){return Ok(0);}
    if l.group{return Err(BAD.into());}
    let prefix=effect::plane_prefix(l.id);
    Ok(d.planes.range(prefix.clone()..).take_while(|(name,_)|name.starts_with(&prefix)).count())
}

fn hex([r,g,b]:[u8;3])->String {format!("#{r:02x}{g:02x}{b:02x}")}

fn recipe(step:&Step,scratch:&Budget)->Result<Value>{
    if step.focus.is_some(){return Err(BAD.into());}
    let mut item=json!({
        "enabled":step.enabled,"opacity":f64::from(step.opacity)/65535.,
        "blend":step.blend.code(),"maskEnabled":step.mask_enabled,
        "values":[],"fg":"#000000","bg":"#ffffff"
    });
    match &step.op{
        Op::Filter(r) if (1..=190).contains(&r.code)=>{
            let def=mousedraw_filters::definition(r.code).ok_or(BAD)?;
            item["id"]=json!(def.key);
            item["values"]=json!(&r.values);
            item["fg"]=json!(hex(r.fg));
            item["bg"]=json!(hex(r.bg));
        }
        Op::Gallery(g)=>{
            let label=|v:&str|v.trim()==v && v.encode_utf16().count()<=144 && !v.chars().any(|c|c<' ');
            if g.width>16384 || g.height>16384 || g.seed>1_000_000_000
                || !label(&g.lens.name) || !label(&g.lens.channel)
                || !Mode::GROUP.into_iter().filter(|m|g.enabled.contains(m)).eq(g.enabled.iter().copied())
            {return Err(BAD.into());}
            item["id"]=json!(if g.mode==Mode::Lens{"lensBlur"}else{"blurGallery"});
            item["gallery"]=json!(g);
        }
        Op::Liquify(q)=>{
            // Metadata validation only checks the declared mesh size.
            // Check the actual stream before offering the file to the old reader.
            let data=json!(q);
            let nodes=count(&data["cols"])?.checked_mul(count(&data["rows"])?).ok_or(BAD)?;
            scratch.need(nodes.saturating_mul(40).saturating_add(4<<20))?;
            q.resolve().map_err(|_|BAD)?;
            item["id"]=json!("liquify");
            item["liquify"]=data;
        }
        _=>return Err(BAD.into()),
    }
    if step.depth.is_some()!=matches!(&step.op,Op::Gallery(g) if g.needs_depth()){
        return Err(BAD.into());
    }
    Ok(item)
}

enum Slot { Source, Mask(usize,u16), Depth(usize,u16) }
struct Rebuilt{
    records:Arc<str>,
    bindings:Vec<(usize,Slot)>,
    digest:String,
}

// Run the actual legacy parser and native stack encoder on an empty page
// directory. Pixel references are transferred only after this check.
fn rebuild(row:&Value,defaults:&Value,scratch:&mut Budget)->Result<Rebuilt>{
    let items=row["filters"].as_array().ok_or(BAD)?;
    let bases=defaults.as_array().ok_or(BAD)?;
    if !(1..=mousedraw_filters::STEPS).contains(&items.len()) || bases.len()!=items.len()
        || !row["editingSource"].is_null()
    {return Err(BAD.into());}
    let base=count(&row["filterBase"])?;
    let slim=format!("{{\"filterBase\":{base},\"filters\":{}}}",row["filters"]);
    if slim.len()>MAX{return Err(BAD.into());}
    directory::reserve_json(slim.as_bytes(),scratch)?;
    scratch.spend(slim.len()*4+65536)?;
    let mut fake=Document::new(1,1,Depth::Sixteen)?;
    let id=fake.active;
    let mut bindings=vec![(base,Slot::Source)];
    fake.planes.insert(manifest::plane_key(base),Tiles::default());
    for (i,(step,values)) in items.iter().zip(bases).enumerate(){
        if values.as_array().is_none_or(|v|v.len()!=2){return Err(BAD.into());}
        for (j,name) in ["mask","depthMap"].into_iter().enumerate(){
            if step[name].is_null() && values[j].is_null(){continue;}
            let n=count(&step[name])?;
            let v=u16::try_from(count(&values[j])?).map_err(|_|BAD)?;
            if fake.planes.insert(manifest::plane_key(n),Tiles::default()).is_some(){
                return Err(BAD.into());
            }
            bindings.push((n,if j==0{Slot::Mask(i,v)}else{Slot::Depth(i,v)}));
        }
    }
    let mut hash=Sha256::new();
    hash.update(slim.as_bytes());
    fake.active_mut().metadata.insert(manifest::ROW.into(),slim.into());
    let mut stack=Stack::read(&fake,id).map_err(|_|BAD)?.ok_or(BAD)?;
    for (_,slot) in &bindings{
        let (target,default)=match *slot {
            Slot::Mask(i,v)=>(&mut stack.steps[i].mask,v),
            Slot::Depth(i,v)=>(&mut stack.steps[i].depth,v),
            Slot::Source=>continue,
        };
        let Some(Mask::Plane(_,value))=target else{return Err(BAD.into());};
        *value=default;
    }
    fake.active_mut().metadata.clear();
    fake.planes.clear();
    stack.store(&mut fake,id).map_err(|_|BAD)?;
    let records=fake.active_mut().metadata.remove(effect::STACK).ok_or(BAD)?;
    hash.update(records.as_bytes());
    Ok(Rebuilt{records,bindings,digest:format!("{:x}",hash.finalize())})
}

pub(crate) fn project<'a>(
    doc:&'a Document,l:&Layer,row:&mut Value,budget:&mut Budget,ctx:&Context,
    mut add:impl FnMut(&'a Tiles,u16)->Result<usize>,
)->Result<()>{
    let Some(data)=l.metadata.get(effect::STACK)else{return Ok(());};
    if data.len()>MAX || nonnull(&row[manifest::STATE],MARK).is_some()
        || ["filterBase","editingSource","filters"].into_iter().any(|k|nonnull(row,k).is_some())
    {return Err(BAD.into());}
    directory::reserve_json(data.as_bytes(),budget)?;
    budget.spend(8192)?;
    let mut scratch=Budget(budget.0);
    scratch.spend(data.len()*4+65536)?;
    let stack=Stack::read(doc,l.id).map_err(|_|BAD)?.ok_or(BAD)?;
    let mut insert=|key:String,base:u16|add(doc.planes.get(&key).ok_or(BAD)?,base);
    row["filterBase"]=json!(insert(effect::source_key(l.id),0)?);
    let mut recipes=Vec::with_capacity(stack.steps.len());
    let mut bases=Vec::with_capacity(stack.steps.len());
    for (i,step) in stack.steps.iter().enumerate(){
        ctx.checkpoint()?;
        let mut item=recipe(step,&scratch)?;
        let mask=step.mask.as_ref().map(Mask::base);
        let depth=step.depth.as_ref().map(Mask::base);
        if let Some(v)=mask {item["mask"]=json!(insert(effect::mask_key(l.id,i),v)?);}
        if let Some(v)=depth {item["depthMap"]=json!(insert(effect::depth_key(l.id,i),v)?);}
        recipes.push(item);
        bases.push([mask,depth]);
    }
    row["filters"]=Value::Array(recipes);
    let defaults=json!(bases);
    // Include the exact JSON conversion performed by the directory reader.
    let wire=directory::parse_json(row["filters"].to_string().as_bytes(),&mut scratch)?;
    let mut raw=json!({"filterBase":row["filterBase"]});
    raw["filters"]=wire;
    let result=rebuild(&raw,&defaults,&mut scratch)?;
    if result.records.as_ref()!=data.as_ref() || result.bindings.len()!=count_planes(doc,l)? {
        return Err(BAD.into());
    }
    row[manifest::STATE][MARK]=json!({"v":1,"defaults":defaults,"sha256":result.digest});
    Ok(())
}

pub(crate) fn restore(
    doc:&mut Document,root:&Value,budget:&mut Budget,warnings:&mut Vec<String>,
)->Result<()>{
    let size=doc.dimensions();
    let mut zero=None;
    for l in &mut doc.layers{
        let Some(input)=l.metadata.get(manifest::ROW).filter(|s|s.contains(MARK))else{continue;};
        let mut scratch=Budget(budget.0);
        let mut row=directory::parse_json(input.as_bytes(),&mut scratch)?;
        let marker=&row[manifest::STATE][MARK];
        if marker["v"]!=1 || l.group{continue;}
        let valid=rebuild(&row,&marker["defaults"],&mut scratch);
        let result=match valid{
            Ok(v) if marker.as_object().is_some_and(|m|m.len()==3)
                && marker["sha256"]==v.digest
                && v.bindings.iter().all(|(n,_)|root["margins"].get(n.to_string()).is_none())=>Some(v),
            Err(e) if e==BUDGET=>return Err(e),
            _=>None
        };
        // Avoid resurrecting stale defaults if the project was edited in a
        // legacy application. Leave every legacy step and plane in place.
        if let Some(v)=result{
            budget.spend(v.records.len()+v.bindings.len()*128)?;
            for (n,slot) in v.bindings{
                let (key,base)=match slot{
                    Slot::Source=>(effect::source_key(l.id),0),
                    Slot::Mask(i,v)=>(effect::mask_key(l.id,i),v),
                    Slot::Depth(i,v)=>(effect::depth_key(l.id,i),v),
                };
                let mut plane=doc.planes.remove(&manifest::plane_key(n)).ok_or(MISSING)?;
                manifest::restore_default(&mut plane,size,base,&mut zero,budget)?;
                if doc.planes.insert(key,plane).is_some(){return Err(MISSING.into());}
            }
            l.metadata.insert(effect::STACK.into(),v.records);
            let map=row.as_object_mut().ok_or(INVALID)?;
            map.remove("filterBase");
            map.remove("filters");
        }else if !warnings.iter().any(|v|v==CHANGED){warnings.push(CHANGED.into());}
        row[manifest::STATE].as_object_mut().ok_or(INVALID)?.remove(MARK);
        l.metadata.insert(manifest::ROW.into(),row.to_string().into());
    }
    Ok(())
}
