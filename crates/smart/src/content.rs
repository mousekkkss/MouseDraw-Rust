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
fn compatible(a:&Object,b:&Object)->bool{
    a.digest==b.digest&&a.dimensions==b.dimensions&&a.format==b.format
        &&a.levels==b.levels&&a.linked==b.linked
}
fn shared(d:&Document,expected:&Object)->Result<Vec<(u64,Object)>>{
    let mut rows=vec![];
    for l in &d.layers{
        if !l.metadata.contains_key(META){continue;}
        let item=parse(l)?;
        if item.id!=expected.id{continue;}
        if l.group||!compatible(&item,expected){return Err(BAD.into());}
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
    Ok(replace_counted(d,id,s,fit,linked,budget,ctx)?.instances)
}

#[derive(Clone,Copy,Debug)]
pub struct Replacement{
    pub instances:usize,
    /// New bytes, projections and metadata retained by this parent after
    /// the worker's scratch and input document have been released.
    pub retained:usize,
}

/// Build a candidate for an enclosing smart document. Only one layer
/// comp and one transform need to be materialized at a time. The copies'
/// masks, visibility, filters and source placement remain independent.
pub fn replace_counted(d:&mut Document,id:u64,s:Source,fit:Option<Fit>,linked:bool,
    budget:usize,ctx:&Context)->Result<Replacement>{
    ctx.checkpoint()?;
    d.validate()?;
    let legacy=!writable(d,id)?.metadata.contains_key(META);
    // The new document is already live while old placement is resolved.
    // A migration must not borrow its budget for a second decoder.
    let resident=s.resident(budget,ctx)?;
    let room=budget.checked_sub(resident).ok_or(LIMIT)?;
    let mut next=d.try_history_copy().ok_or(LIMIT)?;
    let migrated=if legacy{upgrade_record(&mut next,id,room,ctx)?.rows}else{0};
    let root=info(&next,id)?;
    // A legacy cache may have required a fresh MDS snapshot. Discard this
    // temporary body before rendering, while keeping its original typed
    // legacy attachments intact and charging the rewritten layer metadata.
    if legacy{next.assets.insert(root.key(),s.bytes.clone());}
    let copies=shared(&next,&root)?;
    let instances=copies.len();
    let bookkeeping=instances.saturating_mul(2048+s.name.len()*2).saturating_add(migrated);
    let start=room.checked_sub(bookkeeping).ok_or(LIMIT)?;
    let variants=if copies.iter().any(|(_,o)|o.variant.is_some()){
        Some(canvas::history::comps::Book::load(&s.doc)?)
    }else{None};
    let mut groups=Projections::new();
    let scale=Matrix::rescale(s.size(),root.dimensions);
    for (key,mut item) in copies{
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
        enqueue(&mut groups,key,item);
    }
    drop(variants);
    let charge=draw_instances(&mut next,&s,groups,resident,start,false,ctx)?;
    let retained=s.bytes.len().saturating_add(bookkeeping).saturating_add(charge);
    next.assets.insert(root.key(),s.bytes);
    publish(d,next,ctx)?;
    Ok(Replacement{instances,retained})
}
type Instances=Vec<(u64,Object)>;
type Projections=BTreeMap<Option<i32>,BTreeMap<[u64;9],Instances>>;
fn enqueue(groups:&mut Projections,key:u64,item:Object){
    let matrix=item.matrix.0.map(|x|if x==0.{0}else{x.to_bits()});
    groups.entry(item.variant).or_default().entry(matrix).or_default().push((key,item));
}
fn draw_instances(next:&mut Document,s:&Source,groups:Projections,resident:usize,
    start:usize,decoded:bool,ctx:&Context)->Result<usize>{
    let mut free=start;
    let mut borrowed=BTreeSet::new();
    let mut held=0usize;
    for (variant,positions) in groups{
        ctx.checkpoint()?;
        let (image,room)=comps::image(s,variant,resident+free,1,ctx)?;
        let mut left=room.min(free);
        let base=left;
        let mut direct=false;
        for items in positions.into_values(){
            let matrix=items[0].1.matrix;
            let prior=left;
            let plane=project::instance(&image,s.size(),next.dimensions(),next.depth,matrix,&mut left,ctx)?;
            if plane.same(&image){left=prior;direct=true;}
            for (key,item) in items{
                ctx.checkpoint()?;
                mousedraw_filters::replace_base(next,key,plane.clone(),left,ctx)?;
                let layer=next.layer_mut(key).ok_or(MISS)?;
                if !layer.pixels.same(&plane){
                    let filtered=mds::plane_charge(&layer.pixels,left,ctx)?;
                    left=left.checked_sub(filtered).ok_or(LIMIT)?;
                }
                item.store(layer)?;
            }
        }
        free=free.checked_sub(base-left).ok_or(LIMIT)?;
        // A 1:1 projection may retain the freshly flattened image itself.
        // Source pages that an ordinary single layer already owns were
        // included in resident. All other retained images count once.
        if direct{
            if let Some(layer)=s.doc.layers.iter().find(|l|l.pixels.same(&image)){
                // A canvas transform discards its newly decoded document
                // after each source. Any borrowed pixels then outlive it.
                if decoded&&borrowed.insert(layer.id){
                    held=held.checked_add(mds::plane_charge(&image,resident,ctx)?).ok_or(LIMIT)?;
                }
            }else{
                let charge=mds::plane_charge(&image,free,ctx)?;
                free=free.checked_sub(charge).ok_or(LIMIT)?;
            }
        }
    }
    (start-free).checked_add(held).ok_or_else(||LIMIT.into())
}

/// Reproject the smart layers of an already prepared canvas in one transaction.
/// The caller has transformed ordinary planes and set the new canvas dimensions.
/// Keep different source IDs isolated even when they share byte storage.
pub fn transform_objects(d:&mut Document,from:Coord,matrix:[f64;9],budget:usize,ctx:&Context)->Result<usize>{
    ctx.checkpoint()?;
    if !d.layers.iter().any(is_smart){return Ok(0);}
    let after=Matrix(matrix);
    after.check(from)?;
    let mut batches=BTreeMap::<String,Instances>::new();
    let mut free=budget;
    for l in &d.layers{
        if !l.metadata.contains_key(META)&&!is_smart(l){continue;}
        ctx.checkpoint()?;
        let raw=l.metadata.get(META).ok_or("请先在原画布上解析旧版智能对象")?;
        if l.group||raw.len()>4096{return Err(BAD.into());}
        free=free.checked_sub(2048+raw.len()*2).ok_or(LIMIT)?;
        let item=parse(l)?;
        let peers=batches.entry(item.id.clone()).or_default();
        if peers.first().is_some_and(|(_,a)|!compatible(a,&item)){return Err(BAD.into());}
        peers.push((l.id,item));
    }
    let mut next=d.clone();
    for peers in batches.into_values(){
        ctx.checkpoint()?;
        let s=source(d,peers[0].0,free,ctx)?;
        let resident=s.resident(free,ctx)?;
        let mut groups=Projections::new();
        for (key,mut item) in peers{
            item.matrix=item.matrix.then(after);
            item.reset=item.reset.then(after);
            item.matrix.check(item.dimensions)?;
            item.reset.check(item.dimensions)?;
            enqueue(&mut groups,key,item);
        }
        let room=free.checked_sub(resident).ok_or(LIMIT)?;
        let charge=draw_instances(&mut next,&s,groups,resident,room,true,ctx)?;
        free=free.checked_sub(charge).ok_or(LIMIT)?;
    }
    // Intermediate canvas states may still have old off-canvas bounds.
    // The owner validates all planes together before publishing the edit.
    ctx.checkpoint()?;
    *d=next;
    Ok(budget-free)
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
const CONFLICT:&str="同一编号的旧版智能对象关联了不同原稿或链接。请逐层导出原件并分别置入，当前工程未修改";

// A layer can carry a large unrelated style tree. Stream past it and
// retain only the object fields needed to check and position each peer.
#[derive(Deserialize)]
struct Row<T>{smart:T}
#[derive(Deserialize)]
struct Identity{id:Option<String>}
#[derive(Deserialize,PartialEq)]
struct Link{path:Option<String>,rev:Option<String>}
#[derive(Deserialize)]
struct Legacy{
    id:Option<String>,
    attachment:Option<usize>,
    source:Option<usize>,
    format:Option<String>,
    linked:Option<Link>,
    develop:Option<serde::de::IgnoredAny>,
    matrix:[f64;6],
    #[serde(rename="sourceMap")]
    placement:Option<[f64;6]>,
    variant:Option<i32>,
}
struct Peer{
    id:u64,
    placement:Option<[f64;6]>,
    matrix:[f64;6],
    variant:Option<i32>,
}
impl Legacy{
    fn slot(&self)->Result<usize>{self.attachment.or(self.source).ok_or_else(||BAD.into())}
    fn peer(&self,id:u64)->Peer{
        Peer{id,placement:self.placement,matrix:self.matrix,variant:self.variant.filter(|n|*n>=0)}
    }
}
fn matrix([a,b,c,d,e,f]:[f64;6])->Matrix{Matrix([a,c,e,b,d,f,0.,0.,1.])}
fn legacy_row(layer:&Layer,budget:usize)->Result<&str>{
    let raw=layer.metadata.get(effect::OLD_ROW).ok_or(MISS)?;
    if raw.len()>8*MIB || raw.len().saturating_mul(16)>budget/2{return Err(LIMIT.into());}
    Ok(raw.as_ref())
}

fn same_source(
    d:&Document,first:&Legacy,other:&Legacy,work:&mut usize,ctx:&Context,
)->Result<()>{
    let (a,b)=(first.slot()?,other.slot()?);
    if first.attachment.is_some(){
        let asset=|n|d.assets.get(&format!("mds1.asset.{n}")).ok_or(BAD);
        let (left,right)=(asset(a)?,asset(b)?);
        if Arc::ptr_eq(left,right){return Ok(());}
        if left.len()!=right.len() || left.len()>MAX_SOURCE {return Err(CONFLICT.into());}
        *work=work.checked_sub(left.len()).ok_or(LIMIT)?;
        for (x,y) in left.chunks(256<<10).zip(right.chunks(256<<10)){
            ctx.checkpoint()?;
            if x!=y{return Err(CONFLICT.into());}
        }
    }else{
        let plane=|n|d.planes.get(&format!("mds1.plane.{n}")).ok_or(BAD);
        let (left,right)=(plane(a)?,plane(b)?);
        if !io::legacy_originals::planes_equal(left,right,work,ctx)?{return Err(CONFLICT.into());}
    }
    Ok(())
}

// Merged legacy objects may use the same ID for unrelated sources. Require
// evidence for each distinct slot before publishing one native shared key.
// The placement matrix, layer name and displayed comp may differ.
fn legacy_peers(
    d:&Document,id:u64,data:&Legacy,budget:usize,ctx:&Context,
)->Result<Vec<Peer>>{
    let mut peers=vec![data.peer(id)];
    let Some(identity)=data.id.as_deref().filter(|v|!v.is_empty()&&v.len()<256)else{return Ok(peers)};
    let mut checked=BTreeSet::from([data.slot()?]);
    let mut margins=None;
    let mut work=budget.saturating_mul(4).min(1<<30);
    for l in &d.layers{
        ctx.checkpoint()?;
        if l.id==id||l.metadata.contains_key(META)||!is_smart(l){continue;}
        let raw=legacy_row(l,budget)?;
        work=work.checked_sub(raw.len()).ok_or(LIMIT)?;
        let candidate=serde_json::from_str::<Row<Identity>>(raw).map_err(|_|BAD)?.smart;
        if candidate.id.as_deref()!=Some(identity){continue;}
        let v=serde_json::from_str::<Row<Legacy>>(raw).map_err(|_|CONFLICT)?.smart;
        if v.develop.is_some() || v.linked!=data.linked
            || v.attachment.is_some()!=data.attachment.is_some() || v.format!=data.format {
            return Err(CONFLICT.into());
        }
        let index=v.slot()?;
        if checked.insert(index){
            if v.attachment.is_some(){
                for key in ["mds1.root","mds1.parts"]{
                    work=work.checked_sub(d.metadata.get(key).map_or(0,|s|s.len())).ok_or(LIMIT)?;
                }
                io::legacy_originals::object_slot(d,index,budget,ctx)?;
            }else{
                if margins.is_none(){
                    margins=Some(io::legacy_originals::Margins::read(d,budget/2,ctx)?);
                }
                let book=margins.as_ref().ok_or(BAD)?;
                if !book.same(data.slot()?,book,index,&mut work,ctx)?{return Err(CONFLICT.into());}
            }
            same_source(d,data,&v,&mut work,ctx)?;
        }
        peers.push(v.peer(l.id));
    }
    Ok(peers)
}

fn rename_legacy(layer:&mut Layer,id:&str,budget:usize)->Result<()>{
    let mut row:serde_json::Value=serde_json::from_str(legacy_row(layer,budget)?).map_err(|_|BAD)?;
    row["smart"].as_object_mut().ok_or(BAD)?.insert("id".into(),id.into());
    let packed=row.to_string();
    if packed.len()>8*MIB{return Err(LIMIT.into());}
    layer.metadata.insert(effect::OLD_ROW.into(),packed.into());
    Ok(())
}

/// An older snapshot and a later live instance can refer to different
/// originals under the same legacy identifier. Detach only the restored
/// instance when there is positive evidence they no longer match.
pub(super) fn restored_identity(d:&mut Document,id:u64,budget:usize,ctx:&Context)->Result<()>{
    let layer=d.layer(id).ok_or(MISS)?;
    if !is_smart(layer)||layer.metadata.contains_key(META){return Ok(());}
    let data=serde_json::from_str::<Row<Legacy>>(legacy_row(layer,budget)?).map_err(|_|BAD)?.smart;
    match legacy_peers(d,id,&data,budget,ctx){
        Ok(_)=>Ok(()),
        Err(e) if e==CONFLICT=>{
            let next=unique(d);
            rename_legacy(d.layer_mut(id).ok_or(MISS)?,&next,budget)
        }
        Err(e)=>Err(e),
    }
}

/// Identifiers in a nested MDS 1 file belong to its own namespace.
/// Preserve internal relationships across expansion, never join them to
/// an identically named source that happens to be in the parent file.
pub(super) fn incoming_identities(parent:&Document,scene:&mut Document,budget:usize,ctx:&Context)->Result<()>{
    let old=|l:&Layer|is_smart(l)&&!l.metadata.contains_key(META);
    if !scene.layers.iter().any(old)||!parent.layers.iter().any(old){return Ok(());}
    let mut free=budget;
    let mut identity=|l:&Layer|->Result<Option<String>>{
        ctx.checkpoint()?;
        let raw=legacy_row(l,budget)?;
        free=free.checked_sub(raw.len()+128).ok_or(LIMIT)?;
        Ok(serde_json::from_str::<Row<Identity>>(raw).map_err(|_|BAD)?.smart.id
            .filter(|s|!s.is_empty()&&s.len()<256))
    };
    let mut taken=BTreeSet::new();
    for l in &parent.layers{
        if old(l)&&let Some(id)=identity(l)?{taken.insert(id);}
    }
    let mut names=BTreeMap::new();
    for l in &mut scene.layers{
        if old(l)&&let Some(id)=identity(l)?&&taken.contains(&id){
            let fresh=names.entry(id).or_insert_with(||unique(parent));
            rename_legacy(l,fresh,budget)?;
        }
    }
    Ok(())
}

/// Import old cached source planes and supported attachments lazily. Neither
/// a relative nor an absolute link from the file is interpreted as a path.
pub fn upgrade(d:&mut Document,id:u64,budget:usize,ctx:&Context)->Result<()>{
    ctx.checkpoint()?;
    if d.layer(id).ok_or(MISS)?.metadata.contains_key(META){return Ok(());}
    let mut next=d.clone();
    upgrade_record(&mut next,id,budget,ctx)?;
    ctx.checkpoint()?;
    *d=next;
    Ok(())
}

/// A false result means an increase to 16 bits can keep the short path.
pub fn needs_canvas(d:&Document)->bool{
    io::legacy_originals::Margins::possible(d)||d.layers.iter().any(is_smart)
}

/// Resolve legacy placement against the old canvas, before changing any
/// source planes, dimensions or precision. Linked peers are converted once.
/// Depth changes leave file-backed and raw development recipes untouched.
pub fn prepare_canvas(d:&mut Document,depth_only:bool,budget:usize,ctx:&Context)->Result<usize>{
    ctx.checkpoint()?;
    let old=|l:&Layer|!l.metadata.contains_key(META)&&is_smart(l);
    if !d.layers.iter().any(old){
        return io::legacy_originals::Margins::prepare_edges(d,budget,ctx,|_|Ok([true;2]));
    }
    let mut next=d.clone();
    let mut free=budget;
    for i in 0..next.layers.len(){
        ctx.checkpoint()?;
        let l=&next.layers[i];
        if !old(l){continue;}
        if depth_only{
            let row=serde_json::from_str::<Row<Legacy>>(legacy_row(l,free)?).map_err(|_|BAD)?.smart;
            if row.attachment.is_some()||row.develop.is_some(){continue;}
        }
        let id=l.id;
        let charge=upgrade_record(&mut next,id,free,ctx)?.retained();
        free=free.checked_sub(charge).ok_or(LIMIT)?;
    }
    let edges=io::legacy_originals::Margins::prepare_edges(&mut next,free,ctx,|_|Ok([true;2]))?;
    free=free.checked_sub(edges).ok_or(LIMIT)?;
    ctx.checkpoint()?;
    *d=next;
    Ok(budget-free)
}

struct Promotion{rows:usize,body:usize}
impl Promotion{
    fn retained(&self)->usize{self.rows.saturating_add(self.body)}
}

// The caller owns a private candidate. Failure never publishes any peer.
fn upgrade_record(d:&mut Document,id:u64,budget:usize,ctx:&Context)->Result<Promotion>{
    let l=d.layer(id).ok_or(MISS)?;
    let data=serde_json::from_str::<Row<Legacy>>(legacy_row(l,budget)?).map_err(|_|BAD)?.smart;
    if data.develop.is_some(){return Err("显影对象请先在原稿上完成显影或栅格化副本".into());}
    let peers=legacy_peers(d,id,&data,budget,ctx)?;
    let mut retained=512usize;
    for p in &peers{
        let raw=legacy_row(d.layer(p.id).ok_or(MISS)?,budget)?;
        retained=retained.saturating_add(raw.len()).saturating_add(4096);
    }
    let budget=budget.checked_sub(retained).ok_or(LIMIT)?;
    let linked=data.linked.is_some();
    let attachment=data.attachment;
    let slot=data.slot()?;
    if attachment.is_some(){
        io::legacy_originals::object_slot(d,slot,budget,ctx)?;
        let bytes=d.assets.get(&format!("mds1.asset.{slot}")).ok_or(BAD)?;
        let detected=Format::detect(bytes).ok_or(BAD)?;
        if !matches!(detected,Format::Mds|Format::Psd|Format::Psb|Format::Png|Format::Jpg|Format::Webp)
            || data.format.as_deref()!=Some(detected.extension()) {
            return Err(BAD.into());
        }
    }
    drop(data);
    let (src,origin)=if attachment.is_some(){
        let bytes=d.assets.get(&format!("mds1.asset.{slot}")).ok_or(BAD)?;
        (Source::from_bytes(bytes.clone(),&l.name,budget,ctx)?,None)
    }else{
        let cache=io::legacy_originals::expand_plane(d,slot,budget,ctx)?;
        let mut scene=Document::new(cache.size[0],cache.size[1],d.depth)?;
        scene.paper=None;
        scene.dpi=72.;
        scene.active_mut().name=l.name.clone();
        scene.active_mut().pixels=cache.pixels;
        let free=budget.checked_sub(cache.retained).ok_or(LIMIT)?;
        (Source::from_document(scene,&l.name,free,ctx)?,Some(cache.origin))
    };
    let mut item=src.item(d,Matrix::IDENTITY,linked);
    let size=src.size();
    // The input attachment (when present) is already held by the document.
    // A freshly encoded plane is an additional allocation.
    let body=if attachment.is_none(){src.bytes.len()}else{0};
    if body>budget{return Err(LIMIT.into());}
    let bytes=src.bytes;
    drop(src.doc);
    for peer in peers{
        ctx.checkpoint()?;
        let initial=if let Some([x,y])=origin{
            // The source canvas was expanded before applying the saved
            // matrix. Its local (0, 0) is the old cache's top left.
            Matrix([1.,0.,x as f64,0.,1.,y as f64,0.,0.,1.])
        }else if let Some(map)=peer.placement{
            Matrix::rescale(size,[1,1]).then(matrix(map))
        }else{Matrix::rescale(size,d.dimensions())};
        item.reset=initial;
        item.matrix=initial.then(matrix(peer.matrix));
        item.variant=peer.variant;
        item.store(d.layer_mut(peer.id).ok_or(MISS)?)?;
    }
    d.assets.insert(item.key(),bytes);
    ctx.checkpoint()?;
    Ok(Promotion{rows:retained,body})
}
