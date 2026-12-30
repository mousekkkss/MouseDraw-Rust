use super::*;
use source::{parse,detach,unique};
pub fn place(d:&mut Document,s:Source,fit:Fit,linked:bool,budget:usize,ctx:&Context)->Result<u64>{
    d.validate()?;
    if d.layers.len()>=canvas::MAX_LAYERS{return Err("图层数量已达上限".into());}
    let row=d.active_layer();
    let parent=if row.group{Some(row.id)}else{row.parent};
    if parent.is_some_and(|id|!d.editable(id)){return Err("目标图层组已锁定或隐藏".into());}
    let index=d.active_index().ok_or(MISS)?+usize::from(!row.group);
    let mut next=d.clone();
    let object=s.item(d,fit.matrix(s.size(),d.dimensions()),linked);
    let (pixels,mut free)=s.composite(budget,ctx)?;
    let mut layer=Layer::empty(d.next_id(),&object.name);
    layer.parent=parent;
    layer.pixels=project::instance(&pixels,s.size(),d.dimensions(),d.depth,object.matrix,&mut free,ctx)?;
    object.store(&mut layer)?;
    let id=layer.id;
    next.assets.insert(object.key(),s.bytes);
    next.layers.insert(index,layer);
    next.active=id;next.edit_mask=false;
    publish(d,next,ctx)?;
    Ok(id)
}
fn shared(d:&Document,expected:&Object)->Result<Vec<(u64,Object)>>{
    let mut rows=vec![];
    for l in &d.layers{
        if !l.metadata.contains_key(META){continue;}
        let item=parse(l)?;
        if item.id!=expected.id{continue;}
        if l.group||item.digest!=expected.digest||item.dimensions!=expected.dimensions||item.format!=expected.format
            ||item.levels!=expected.levels||item.linked!=expected.linked{return Err(BAD.into());}
        rows.push((l.id,item));
    }
    if rows.is_empty(){return Err(MISS.into());}
    Ok(rows)
}
pub(super) fn refresh(d:&mut Document,id:u64,object:&Object,plane:&Tiles,free:&mut usize,ctx:&Context)->Result<()>{
    ctx.checkpoint()?;
    let before=*free;
    let pixels=project::instance(plane,object.dimensions,d.dimensions(),d.depth,object.matrix,free,ctx)?;
    let cost=pixels.len()*PAGE;
    mousedraw_filters::replace_base(d,id,pixels,*free,ctx)?;
    let l=d.layer_mut(id).ok_or(MISS)?;
    if effect::has_stack(l){
        let charge=cost.max(before-*free).saturating_add(l.pixels.len()*PAGE);
        *free=before.checked_sub(charge).ok_or(LIMIT)?;
    }
    object.store(l)
}
/// Replace all ordinary copies in one transaction. A replacement with a
/// different resolution inherits the same four document-space corners.
pub fn replace(d:&mut Document,id:u64,s:Source,fit:Option<Fit>,linked:bool,budget:usize,ctx:&Context)->Result<usize>{
    d.validate()?;writable(d,id)?;
    let mut next=d.clone();
    upgrade(&mut next,id,budget,ctx)?;
    let root=info(&next,id)?;
    let copies=shared(&next,&root)?;
    let (plane,mut free)=s.composite(budget,ctx)?;
    let variants=if copies.iter().any(|(_,o)|o.variant.is_some()){
        Some(canvas::history::comps::Book::load(&s.doc)?)
    }else{None};
    let resident=if variants.is_some(){s.resident()}else{0};
    let scale=Matrix::rescale(s.size(),root.dimensions);
    for (key,mut item) in copies.iter().cloned(){
        ctx.checkpoint()?;
        item.update(&s);
        item.linked=linked;
        if let Some(fit)=fit&&key==id{
            item.matrix=fit.matrix(s.size(),next.dimensions());
            item.reset=item.matrix;
        }else{
            item.matrix=scale.then(item.matrix);
            item.reset=scale.then(item.reset);
        }
        item.variant=item.variant.filter(|v|variants.as_ref().is_some_and(|b|b.find(*v).is_ok()));
        if item.variant.is_some(){
            let allowance=free.saturating_add(resident);
            let (pixels,mut cap)=comps::image(&s,item.variant,allowance,1,ctx)?;
            let prior=cap;
            refresh(&mut next,key,&item,&pixels,&mut cap,ctx)?;
            free=free.checked_sub(prior-cap).ok_or(LIMIT)?;
        }else{
            refresh(&mut next,key,&item,&plane,&mut free,ctx)?;
        }
    }
    next.assets.insert(root.key(),s.bytes);
    publish(d,next,ctx)?;
    Ok(copies.len())
}
pub fn embed(d:&mut Document,id:u64,budget:usize,ctx:&Context)->Result<usize>{
    writable(d,id)?;
    let mut next=d.clone();upgrade(&mut next,id,budget,ctx)?;
    let root=info(&next,id)?;
    if !root.linked{return Err("此对象已经嵌入工程".into());}
    let _=source(&next,id,budget,ctx)?;
    let copies=shared(&next,&root)?;
    for (key,mut item) in copies.iter().cloned(){
        item.linked=false;
        item.store(next.layer_mut(key).ok_or(MISS)?)?;
    }
    publish(d,next,ctx)?;
    Ok(copies.len())
}
/// Duplicate the appearance and allocate a distinct source key. Arc bytes
/// are shared until an instance group receives a replacement.
pub fn independent(d:&mut Document,id:u64,budget:usize,ctx:&Context)->Result<u64>{
    writable(d,id)?;
    let mut next=d.clone();
    upgrade(&mut next,id,budget,ctx)?;
    let mut item=info(&next,id)?;
    let data=next.assets.get(&item.key()).ok_or(BAD)?.clone();
    next.active=id;next.edit_mask=false;
    let mut e=canvas::Editor::new(next);
    e.duplicate_layer()?;
    let (_,mut next)=e.snapshot();
    item.id=unique(&next);
    item.linked=false;
    next.assets.insert(item.key(),data);
    item.store(next.active_mut())?;
    let copy=next.active;
    publish(d,next,ctx)?;
    Ok(copy)
}
pub fn rasterize(d:&mut Document,id:u64)->Result<bool>{
    let l=writable(d,id)?;
    if !is_smart(l){return Ok(false);}
    let mut next=d.clone();
    detach(next.layer_mut(id).ok_or(MISS)?)?;
    prune(&mut next);
    next.validate()?;
    *d=next;
    Ok(true)
}
fn remap(d:&mut Document,id:u64,op:Option<Matrix>,canvas:bool,budget:usize,ctx:&Context)->Result<usize>{
    let l=d.layer(id).ok_or(MISS)?;
    if !is_smart(l){return Ok(0);}
    if !canvas&&(l.lock_position||d.ancestors(id).any(|p|p.lock_position)){return Err(LOCK.into());}
    let mut next=d.clone();upgrade(&mut next,id,budget,ctx)?;
    let mut item=info(&next,id)?;
    if let Some(after)=op{
        // Check the incoming document-space map independently from the
        // resulting source map. A translated object can lie entirely beyond
        // a pole which still cuts through the destination canvas.
        after.check(d.dimensions())?;
        item.matrix=item.matrix.then(after);
        if canvas{item.reset=item.reset.then(after);}
    }else{item.matrix=item.reset;}
    item.matrix.check(item.dimensions)?;
    item.reset.check(item.dimensions)?;
    let s=source(&next,id,budget,ctx)?;
    let (plane,mut free)=comps::image(&s,item.variant,budget,1,ctx)?;
    let prior=free;
    refresh(&mut next,id,&item,&plane,&mut free,ctx)?;
    let charge=(prior-free).max(next.layer(id).ok_or(MISS)?.pixels.len()*PAGE);
    // remap_document can be midway through transforming the other layers.
    // Validate the new pixels and metadata above, not unrelated old planes.
    ctx.checkpoint()?;
    *d=next;
    Ok(charge)
}
pub fn transform(d:&mut Document,id:u64,matrix:[f64;9],budget:usize,ctx:&Context)->Result<usize>{
    remap(d,id,Some(Matrix(matrix)),false,budget,ctx)
}
pub fn transform_canvas(d:&mut Document,id:u64,matrix:[f64;9],budget:usize,ctx:&Context)->Result<usize>{
    remap(d,id,Some(Matrix(matrix)),true,budget,ctx)
}
pub fn reset(d:&mut Document,id:u64,budget:usize,ctx:&Context)->Result<()>{
    writable(d,id)?;
    if !is_smart(d.layer(id).ok_or(MISS)?){return Err(MISS.into());}
    remap(d,id,None,false,budget,ctx)?;
    Ok(())
}
fn matrix(value:&serde_json::Value)->Result<Matrix>{
    let v=value.as_array().ok_or(BAD)?;
    if v.len()!=6{return Err(BAD.into());}
    let n=|i:usize|v[i].as_f64().ok_or(BAD);
    Ok(Matrix([n(0)?,n(2)?,n(4)?,n(1)?,n(3)?,n(5)?,0.,0.,1.]))
}
fn legacy(l:&Layer)->Result<serde_json::Value>{
    let raw=l.metadata.get(effect::OLD_ROW).ok_or(MISS)?;
    if raw.len()>8<<20{return Err(BAD.into());}
    let root:serde_json::Value=serde_json::from_str(raw).map_err(|_|BAD)?;
    let object=root.get("smart").filter(|v|v.is_object()).ok_or(MISS)?;
    if !object["develop"].is_null(){return Err("显影对象请先在原稿上完成显影或栅格化副本".into());}
    Ok(object.clone())
}
/// Import old cached source planes and supported attachments lazily. Neither
/// a relative nor an absolute link from the file is interpreted as a path.
pub fn upgrade(d:&mut Document,id:u64,budget:usize,ctx:&Context)->Result<()>{
    let l=d.layer(id).ok_or(MISS)?;
    if l.metadata.contains_key(META){return Ok(());}
    let data=legacy(l)?;
    let same=data["id"].as_str().filter(|s|!s.is_empty()&&s.len()<256);
    let peers=d.layers.iter().filter(|l|is_smart(l)&&!l.metadata.contains_key(META)).filter_map(|l|{
        let v=legacy(l).ok()?;
        (l.id==id||same.is_some()&&v["id"].as_str()==same).then_some((l.id,v))
    }).collect::<Vec<_>>();
    let attachment=data["attachment"].as_u64();
    let src=if let Some(n)=attachment{
        io::legacy_originals::object_slot(d,usize::try_from(n).map_err(|_|BAD)?,budget,ctx)?;
        let bytes=d.assets.get(&format!("mds1.asset.{n}")).ok_or(BAD)?;
        Source::from_bytes(bytes.clone(),&l.name,budget,ctx)?
    }else{
        let n=data["source"].as_u64().ok_or(BAD)?;
        let pixels=d.planes.get(&format!("mds1.plane.{n}")).ok_or(BAD)?;
        let mut scene=Document::new(d.width,d.height,d.depth)?;
        scene.paper=None;scene.active_mut().pixels=pixels.clone();
        Source::from_document(scene,&l.name,budget,ctx)?
    };
    let mut next=d.clone();
    let mut item=src.item(d,Matrix::IDENTITY,!data["linked"].is_null());
    for (key,v) in peers{
        ctx.checkpoint()?;
        let unit=Matrix::rescale(src.size(),[1,1]);
        let initial=if attachment.is_some()&&!v["sourceMap"].is_null(){
            unit.then(matrix(&v["sourceMap"])?)
        }else{Matrix::rescale(src.size(),d.dimensions())};
        item.reset=initial;
        item.matrix=initial.then(matrix(&v["matrix"])?);
        item.variant=v["variant"].as_i64().and_then(|v|i32::try_from(v).ok()).filter(|v|*v>=0);
        item.store(next.layer_mut(key).ok_or(MISS)?)?;
    }
    next.assets.insert(item.key(),src.bytes);
    ctx.checkpoint()?;
    *d=next;
    Ok(())
}
