use super::*;
use mousedraw_paths as paths;
use serde_json::Value;
mod extras;
mod restore;
pub use restore::restore_layer;
#[cfg(test)]
mod tests;

fn children(d:&Document,ids:&[u64])->Result<(Vec<u64>,BTreeSet<u64>)>{
    let mut roots:BTreeSet<_>=ids.iter().copied().collect();
    if roots.is_empty(){roots.insert(d.active);}
    for &id in &roots{d.layer(id).ok_or(MISS)?;}
    let ordered=d.layers.iter().filter(|l|roots.contains(&l.id)&&!d.ancestors(l.id).any(|p|roots.contains(&p.id)))
        .map(|l|l.id).collect::<Vec<_>>();
    let first=*ordered.first().ok_or(MISS)?;
    let parent=writable(d,first)?.parent;
    if ordered.len()==1&&effect::adjustment(d.layer(first).ok_or(MISS)?){
        return Err("请选择调整图层及其下方受影响的图层".into());
    }
    for &id in &ordered{
        if writable(d,id)?.parent!=parent{return Err("请先选择同一图层组内的连续图层".into());}
    }
    let mut region=false;
    let mut ended=false;
    for l in d.layers.iter().filter(|l|l.parent==parent){
        if ordered.contains(&l.id){
            if ended{return Err("请先选择连续的图层，避免改变中间图层的叠放顺序".into());}
            region=true;
        }else if region{ended=true;}
    }
    let all=d.layers.iter().filter(|l|ordered.contains(&l.id)||d.ancestors(l.id).any(|p|ordered.contains(&p.id)))
        .map(|l|l.id).collect();
    Ok((ordered,all))
}
fn carry_outer(inner:&mut Layer,outer:&mut Layer)->Result<()>{
    outer.visible=inner.visible;outer.clip=inner.clip;outer.lock_position=inner.lock_position;
    outer.alpha_lock=inner.alpha_lock;outer.link=inner.link.take();outer.tag=inner.tag;
    outer.blend=inner.blend;outer.opacity=inner.opacity;outer.fill_opacity=inner.fill_opacity;
    inner.visible=true;inner.clip=false;inner.lock_position=false;inner.tag=0;
    inner.blend=Blend::Normal;inner.opacity=65535;inner.fill_opacity=65535;
    outer.mask=inner.mask.take();outer.mask_default=inner.mask_default;
    outer.mask_enabled=inner.mask_enabled;outer.mask_density=inner.mask_density;outer.mask_linked=inner.mask_linked;
    for key in [vector_mask::BASE,"psd.feather","psd.outside.-2","psd.outside.-3","mousedraw.crop.mask"]{
        if let Some(value)=inner.metadata.remove(key){outer.metadata.insert(key.into(),value);}
    }
    for role in ["vector","mask"]{
        let key=format!("{}{role}",canvas::history::comps::EDGE_PREFIX);
        if let Some(link)=inner.metadata.remove(&key){outer.metadata.insert(key,link);}
    }
    if let Some(row)=inner.metadata.get(paths::ROW){
        let mut json:Value=serde_json::from_str(row).map_err(|_|BAD)?;
        let entries=json.as_object_mut().ok_or(BAD)?;
        let mut mask=serde_json::Map::new();
        // The raw mask number also owns its legacy off-canvas strips.
        // The new outer layer remains in that document's attachment space.
        if outer.mask.is_some()&&let Some(slot)=entries.remove("mask"){
            mask.insert("mask".into(),slot);
        }
        for k in ["vectorMask","vectorMaskEnabled","vectorMaskLinked","vectorMaskDensity","vectorMaskFeather",
            "maskOrigin","maskFeather","compOrigin","id","style"]{
            if let Some(value)=entries.remove(k){mask.insert(k.to_owned(),value);}
        }
        if let Some(id)=entries.get("mouseDrawRustV1").and_then(|v|v.get("id")).cloned(){
            mask.insert("mouseDrawRustV1".into(),serde_json::json!({"id":id}));
        }
        if entries.is_empty(){inner.metadata.remove(paths::ROW);}
        else{inner.metadata.insert(paths::ROW.into(),json.to_string().into());}
        if !mask.is_empty(){outer.metadata.insert(paths::ROW.into(),Value::Object(mask).to_string().into());}
    }
    Ok(())
}
fn subset(d:&Document,mut layers:Vec<Layer>,roots:&[u64],budget:usize,ctx:&Context)->Result<Document>{
    let mut out=Document::new(d.width,d.height,d.depth)?;
    out.dpi=d.dpi;out.paper=None;
    // Claim any document-profile slots first. The layer plan can then
    // append its own strip directory without overwriting the color record.
    io::legacy_originals::snapshot_colors(d,&mut out,budget,ctx)?;
    let plan=io::legacy_originals::layer_sources(d,&layers,&out,false,budget,ctx)?;
    for (i,row) in plan.rows{layers[i].metadata.insert(effect::OLD_ROW.into(),row);}
    out.planes.extend(plan.planes);
    out.assets.extend(plan.assets);
    out.metadata.extend(plan.metadata);
    let mut assets=BTreeSet::new();
    let mut planes=BTreeSet::new();
    for l in &mut layers{
        ctx.checkpoint()?;
        if roots.contains(&l.id){l.parent=None;}
        l.forget_exterior(false);l.forget_exterior(true);
        if l.metadata.contains_key(META){
            let key=source::parse(l)?.key();
            if !d.assets.contains_key(&key){return Err(BAD.into());}
            assets.insert(key);
        }
        if l.metadata.contains_key(vector_mask::BASE){planes.insert(vector_mask::key(l.id));}
        if l.metadata.contains_key(effect::STACK){
            let prefix=effect::plane_prefix(l.id);
            for (k,_) in d.planes.range(prefix.clone()..).take_while(|(k,_)|k.starts_with(&prefix)){planes.insert(k.clone());}
        }
        extras::psd_assets(d,l,&mut assets)?;
        for (key,raw) in &l.metadata{
            if let Some(edge)=extras::edge(key,raw){assets.insert(edge);}
            // A title or extra metadata string is not an attachment
            // capability. Include importer slots only via their typed roles.
            if matches!(key.as_str(),"interchange.source"|"interchange.profile")
                &&raw.len()<=128&&let Ok(slot)=serde_json::from_str::<String>(raw){
                let source=key=="interchange.source"&&matches!(slot.as_str(),io::ORIGINAL_KEY|"interchange.svg");
                let profile=key=="interchange.profile"&&slot.strip_prefix("interchange.profile.")
                    .is_some_and(|n|n=="ora"||n.parse::<u16>().is_ok_and(|i|(1..=128).contains(&i)));
                if source||profile{assets.insert(slot);}
            }
        }
    }
    for key in assets{if let Some(raw)=d.assets.get(&key){out.assets.insert(key,raw.clone());}}
    for key in planes{out.planes.insert(key.clone(),d.planes.get(&key).ok_or(BAD)?.clone());}
    out.active=if layers.iter().any(|l|l.id==d.active){d.active}else{roots[0]};
    out.layers=layers;
    out.canonicalize()?;
    out.validate()?;
    Ok(out)
}
/// A detached, single-layer snapshot with just that layer's editable sources.
pub fn isolate_layer(d:&Document,id:u64)->Result<Document>{
    isolate_layer_with_limit(d,id,64*MIB,&Context::standalone())
}
pub fn isolate_layer_with_limit(d:&Document,id:u64,budget:usize,ctx:&Context)->Result<Document>{
    let mut layer=d.layer(id).ok_or(MISS)?.clone();
    if layer.group||effect::adjustment(&layer){return Err("图层组和调整图层请使用完整文档快照".into());}
    layer.parent=None;layer.clip=false;layer.link=None;layer.visible=true;
    layer.forget_exterior(false);layer.forget_exterior(true);
    subset(d,vec![layer],&[id],budget,ctx)
}
pub fn convert(d:&mut Document,ids:&[u64],budget:usize,ctx:&Context)->Result<u64>{
    ctx.checkpoint()?;d.validate()?;
    let (roots,all)=children(d,ids)?;
    let root=d.layer(*roots.last().ok_or(MISS)?).ok_or(MISS)?;
    let slot=d.layers.iter().position(|l|all.contains(&l.id)).ok_or(MISS)?;
    let mut outer=Layer::empty(root.id,if roots.len()==1{root.name.clone()}else{format!("智能对象 · {} 个图层",roots.len())});
    outer.parent=root.parent;
    let mut layers=d.layers.iter().filter(|l|all.contains(&l.id)).cloned().collect::<Vec<_>>();
    if roots.len()==1{carry_outer(layers.iter_mut().find(|l|l.id==root.id).ok_or(MISS)?,&mut outer)?;}
    let scene=subset(d,layers,&roots,budget,ctx)?;
    let s=Source::from_document(scene,&outer.name,budget,ctx)?;
    let item=s.item(d,Matrix::IDENTITY,false);
    let (pixels,_)=s.composite(budget,ctx)?;
    outer.pixels=pixels;item.store(&mut outer)?;
    item.remember_capture(&mut outer);
    let mut next=d.clone();
    next.layers.retain(|l|!all.contains(&l.id));
    next.active=outer.id;next.edit_mask=false;
    next.layers.insert(slot,outer);
    next.assets.insert(item.key(),s.bytes);
    prune(&mut next);
    effect::prune(&mut next);
    vector_mask::prune(&mut next);
    publish(d,next,ctx)?;
    Ok(d.active)
}
fn paper_layer(d:&mut Document,free:&mut usize,ctx:&Context)->Result<()>{
    if !d.paper.is_some_and(|p|p[3]!=0){return Ok(());}
    let mut backdrop=Document::new(d.width,d.height,d.depth)?;
    backdrop.paper=d.paper;
    let mut layer=Layer::empty(d.next_id(),"纸张");
    layer.pixels=io::flatten(&backdrop,true,*free,ctx)?;
    *free=free.checked_sub(layer.pixels.len()*PAGE).ok_or(LIMIT)?;
    d.layers.insert(0,layer);d.paper=None;
    Ok(())
}
fn project_scene(d:&mut Document,target:Coord,depth:Depth,m:Matrix,free:&mut usize,ctx:&Context)->Result<()>{
    let old=d.dimensions();
    if old==target&&m==Matrix::IDENTITY&&depth==d.depth{return Ok(());}
    paths::transform(d,None,|p|m.map(p))?;
    for l in &mut d.layers{
        ctx.checkpoint()?;
        if effect::gradient(l)&&m!=Matrix::IDENTITY{extras::project_fill(l,m)?;}
        // The old smart cache may be clipped by its child canvas. Sample its
        // original once the masks and filter planes have new coordinates.
        if !is_smart(l){
            l.pixels=project::plane(&l.pixels,old,target,depth,m,[0;4],free,ctx)?;
        }
        if let Some(mask)=&mut l.mask{
            *mask=project::plane(mask,old,target,Depth::Sixteen,m,[0,0,0,l.mask_default],free,ctx)?;
        }
        if effect::text(l){
            mousedraw_typography::transform(l,m.affine().ok_or("透视文字无法直接展开，请先在内部转换为像素图层")?)?;
        }
    }
    let bases=d.planes.keys().map(|k|(k.clone(),vector_mask::base_for(d,k))).collect::<Vec<_>>();
    for (key,base) in bases{
        let plane=d.planes.get_mut(&key).ok_or(BAD)?;
        *plane=project::plane(plane,old,target,Depth::Sixteen,m,base,free,ctx)?;
    }
    [d.width,d.height]=target;d.depth=depth;
    let charge=comps::remap_edges(d,old,m.0,*free,ctx)?;
    *free=free.checked_sub(charge).ok_or(LIMIT)?;
    let charge=transform_objects(d,old,m.0,*free,ctx)?;
    *free=free.checked_sub(charge).ok_or(LIMIT)?;
    Ok(())
}
/// Expand into a real group. Preserve a hidden instance below it for any
/// outer effect that has no equivalent group representation.
pub fn unpack(d:&mut Document,id:u64,budget:usize,ctx:&Context)->Result<(u64,bool)>{
    writable(d,id)?;
    let mut next=d.clone();
    upgrade(&mut next,id,budget,ctx)?;
    let item=info(&next,id)?;
    let src=source(&next,id,budget,ctx)?;
    let mut free=budget.checked_sub(memory(&src.doc,budget,ctx)?).ok_or(LIMIT)?;
    let mut scene=src.into_document();
    if let Some(id)=item.variant{
        let catalog=canvas::history::comps::Book::load(&scene)?;
        comps::project(&mut scene,catalog.find(id)?,free/2,ctx)?;
        free=free.checked_sub(mds::tile_charge(&scene,free,ctx)?).ok_or(LIMIT)?;
    }
    let original=scene.dimensions();
    let project=original!=next.dimensions()||item.matrix!=Matrix::IDENTITY;
    // Even an ordinary raster MDS loses information when projected:
    // clipped margins, transparent RGB, lower bits, placement or paper.
    let changed_canvas=project||scene.depth!=next.depth||scene.dpi!=next.dpi||scene.paper.is_some()
        ||item.reset!=Matrix::IDENTITY||item.linked||item.variant.is_some();
    if project||scene.depth!=next.depth{
        // An old placement's sourceMap is relative to the child canvas.
        // Resolve it exactly once before changing the coordinate system.
        let charge=prepare_canvas(&mut scene,false,free,ctx)?;
        free=free.checked_sub(charge).ok_or(LIMIT)?;
    }
    content::incoming_identities(&next,&mut scene,free,ctx)?;
    let plan=io::legacy_originals::layer_sources(&scene,&scene.layers,&next,project,free,ctx)?;
    let keep_child=extras::prepare(&mut scene)?;
    for (i,row) in plan.rows{scene.layers[i].metadata.insert(effect::OLD_ROW.into(),row);}
    for (key,plane) in plan.planes{
        let data=if project{
            project::plane(&plane,original,next.dimensions(),Depth::Sixteen,item.matrix,[0;4],&mut free,ctx)?
        }else{plane};
        next.planes.insert(key,data);
    }
    next.metadata.extend(plan.metadata);
    next.assets.extend(plan.assets);
    scene.selection=None;scene.edit_mask=false;
    paper_layer(&mut scene,&mut free,ctx)?;
    let slot=next.layers.iter().position(|l|l.id==id).ok_or(MISS)?;
    let mut group=next.layers[slot].clone();
    // An expanded image is not a replacement for the original container.
    // Keep a single hidden instance instead of moving its global attachment
    // names into the parent, which can already own another original.
    let backup=effect::has_stack(&group)||group.clip||group.link.is_some()
        ||item.format!=Format::Mds||has_original(&scene)||keep_child
        ||changed_canvas||!item.local_capture(&group);
    if next.layers.len()+scene.layers.len()+usize::from(backup)>canvas::MAX_LAYERS{
        return Err("展开后的图层数量超过上限".into());
    }
    project_scene(&mut scene,next.dimensions(),next.depth,item.matrix,&mut free,ctx)?;
    extras::edges(&mut next,&scene,ctx)?;
    let links=extras::links(&next,&scene)?;
    let mut ids=(next.next_id()..=u64::MAX).chain(1..next.next_id()).filter(|&k|next.layer(k).is_none());
    let group_id=if backup{ids.next().ok_or(BAD)?}else{id};
    let remap=scene.layers.iter().map(|l|l.id).zip(ids.take(scene.layers.len())).collect::<BTreeMap<_,_>>();
    if remap.len()!=scene.layers.len(){return Err(BAD.into());}
    source::detach(&mut group)?;
    group.group=true;group.expanded=true;group.passthrough=false;group.id=group_id;
    group.pixels=Tiles::default();group.alpha_lock=false;
    group.metadata.remove(effect::STACK);group.metadata.remove(effect::SOURCE_EDIT);
    if backup{
        next.layers[slot].visible=false;
        next.layers[slot].link=None;
        vector_mask::duplicate(&mut next,id,group_id);
    }else{next.layers.remove(slot);}
    let mut sources=BTreeMap::new();
    for l in &mut scene.layers{
        ctx.checkpoint()?;
        let old=l.id;let new=remap[&old];
        l.id=new;l.parent=Some(l.parent.and_then(|v|remap.get(&v).copied()).unwrap_or(group_id));
        l.link=l.link.and_then(|id|links.get(&id).copied());
        if let Some(v)=scene.planes.remove(&vector_mask::key(old)){next.planes.insert(vector_mask::key(new),v);}
        let prefix=effect::plane_prefix(old);
        for (key,plane) in scene.planes.range(prefix.clone()..).take_while(|(k,_)|k.starts_with(&prefix)){
            let key=format!("{}{}",effect::plane_prefix(new),&key[prefix.len()..]);
            next.planes.insert(key,plane.clone());
        }
        if l.metadata.contains_key(META){
            let mut child=source::parse(l)?;
            let data=scene.assets.get(&child.key()).ok_or(BAD)?.clone();
            child.id=sources.entry(child.id).or_insert_with(||source::unique(&next)).clone();
            child.linked=false;
            next.assets.insert(child.key(),data);
            child.store(l)?;
        }
        // The extracted plane has been projected into the parent's
        // coordinates. Its former sensor/profile references are local to
        // the hidden source and must not resolve against the parent.
        extras::clear_local(l);
    }
    scene.layers.push(group);
    let at=slot+usize::from(backup);
    next.layers.splice(at..at,scene.layers);
    next.active=group_id;next.edit_mask=false;
    prune(&mut next);
    effect::prune(&mut next);
    publish(d,next,ctx)?;
    Ok((group_id,backup))
}
