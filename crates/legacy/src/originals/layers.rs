//! Project the explicit layer-owned part of a legacy directory. Build a
//! detached plan first: a bad index must leave both documents untouched.
use super::*;
use mousedraw_canvas::{Layer,Tiles};
use mousedraw_fill::archive;
use std::collections::{BTreeMap,BTreeSet};
use super::margins::Rebase;

#[derive(Default)]
pub struct LayerSources {
    /// Rewritten rows by position in the supplied slice.
    pub rows: Vec<(usize,Arc<str>)>,
    pub planes: BTreeMap<String,Tiles>,
    pub assets: BTreeMap<String,Arc<[u8]>>,
    pub metadata: BTreeMap<String,Arc<str>>,
}

#[derive(Clone,Copy,PartialEq,Eq)]
enum Role { Plane, Direct, Object, Pattern }

fn visit(row:&mut Value,direct:[bool;2],mut apply:impl FnMut(Role,&mut Value)->Result<()>)->Result<()> {
    use Role::*;
    if !row.is_object(){return Err(DAMAGED.into());}
    for (enabled,key) in direct.into_iter().zip(["image","mask"]){
        if enabled&&let Some(v)=row.get_mut(key).filter(|v|!v.is_null()){apply(Direct,v)?;}
    }
    for (role,path) in [
        (Plane,"/filterBase"),(Plane,"/warpSelection"),(Plane,"/smart/source"),
        (Object,"/smart/attachment"),(Object,"/smart/develop/attachment"),
        (Pattern,"/gradient/fill/tile/attachment"),
    ] {
        if let Some(v)=row.pointer_mut(path).filter(|v|!v.is_null()){apply(role,v)?;}
    }
    if let Some(filters)=row.get_mut("filters").filter(|v|!v.is_null()){
        for op in filters.as_array_mut().ok_or(DAMAGED)? {
            for key in ["mask","depthMap"]{
                if let Some(v)=op.get_mut(key).filter(|v|!v.is_null()){apply(Plane,v)?;}
            }
        }
    }
    Ok(())
}

fn reserved(d:&Document,cap:usize,ctx:&Context)->Result<BTreeSet<usize>>{
    let mut slots=BTreeSet::new();
    if d.metadata.contains_key(manifest::ROOT){
        let mut root=directory(d,&mut Budget(cap),ctx)?;
        root["layers"]=Value::Array(Vec::new());
        assets::check_remaining(&mut root,|v|{
            let i=count(v)?;
            if i>=2048{return Err(DAMAGED.into());}
            slots.insert(i);
            Ok(())
        })?;
    }
    Ok(slots)
}

pub(super) fn index(d:&Document,b:&mut Budget)->Result<Vec<Vec<usize>>>{
    let Some(raw)=d.metadata.get(assets::PARTS)else{return Ok(Vec::new());};
    directory::reserve_json(raw.as_bytes(),b)?;
    let parts:Vec<Vec<usize>>=serde_json::from_str(raw).map_err(|_|DAMAGED)?;
    if parts.len()>2048{return Err(DAMAGED.into());}
    let mut refs=0;
    for (i,row) in parts.iter().enumerate(){
        refs+=row.len();
        if refs>MAX_REFS*4 || row.iter().any(|n|!(2..=MAX_BLOCK).contains(n))
            || d.assets.get(&assets::key(i)).is_none_or(|data|
                data.len()>ASSET_LIMIT||row.iter().map(|&v|v as u64).sum::<u64>()!=data.len() as u64){
            return Err(DAMAGED.into());
        }
    }
    Ok(parts)
}

// Older detached snapshots did not carry mds1.parts. Reconstruct chunks
// only for the selected object, never an unreferenced part of its parent.
fn lengths(mut n:usize)->Vec<usize>{
    let mut out=Vec::new();
    while n>0{
        let k=n.min(MAX_BLOCK-1);
        let k=if n-k==1{k-1}else{k};
        out.push(k);
        n-=k;
    }
    out
}

pub(super) fn same_bytes(a:&Arc<[u8]>,b:&Arc<[u8]>,work:&mut Budget,ctx:&Context)->Result<bool>{
    if Arc::ptr_eq(a,b){return Ok(true);}
    if a.len()!=b.len(){return Ok(false);}
    for (x,y) in a.chunks(256<<10).zip(b.chunks(256<<10)){
        ctx.checkpoint()?;
        work.spend(x.len())?;
        if x!=y{return Ok(false);}
    }
    Ok(true)
}
// A short prefix and suffix only select candidates. Confirmation always
// checks the complete compressed payload and its recorded pattern shape.
fn sample(data:&[u8])->(usize,[u8;32]){
    let mut key=[0;32];
    let n=data.len().min(16);
    key[..n].copy_from_slice(&data[..n]);
    key[16..16+n].copy_from_slice(&data[data.len()-n..]);
    (data.len(),key)
}
struct Import<'a>{
    source:&'a Document,
    target:&'a Document,
    work:Budget,
    free:Budget,
    ctx:&'a Context,
    plan:LayerSources,
    hints:hints::Hints,
}
impl Import<'_>{
    fn copy_assets(&mut self,needs:BTreeMap<usize,Role>)->Result<BTreeMap<usize,usize>>{
        let mut map=BTreeMap::new();
        if needs.is_empty(){return Ok(map);}
        let blocked=reserved(self.source,self.free.0,self.ctx)?;
        let occupied=reserved(self.target,self.free.0,self.ctx)?;
        let old=index(self.source,&mut self.free)?;
        let mut parts=index(self.target,&mut self.free)?;
        if occupied.iter().any(|&i|i>=parts.len()) ||
            self.target.assets.keys().filter(|k|k.starts_with("mds1.asset.")).count()!=parts.len(){
            return Err(DAMAGED.into());
        }
        for d in [self.source,self.target]{
            if let Some(raw)=d.metadata.get(archive::INDEX){
                if raw.len()>192<<10{return Err(DAMAGED.into());}
                self.free.spend(raw.len().saturating_mul(12))?;
            }
        }
        let source_patterns=archive::index(self.source)?;
        let mut patterns=archive::index(self.target)?;
        let mut lookup=BTreeMap::new();
        if !source_patterns.is_empty(){
            self.free.spend(patterns.len()*256)?;
            for &slot in patterns.keys(){
                if occupied.contains(&slot){continue;}
                let data=self.target.assets.get(&assets::key(slot)).ok_or(DAMAGED)?;
                lookup.entry(sample(data)).or_insert_with(Vec::new).push(slot);
            }
        }
        let mut changed=false;
        let mut changed_patterns=false;
        for (id,role) in needs{
            self.ctx.checkpoint()?;
            if blocked.contains(&id){return Err(WRONG.into());}
            let size=source_patterns.get(&id);
            if size.is_some()&&role!=Role::Pattern{return Err(WRONG.into());}
            let key=assets::key(id);
            let data=self.source.assets.get(&key).filter(|v|(2..=ASSET_LIMIT).contains(&v.len())).ok_or(DAMAGED)?;
            if id>=old.len()&&self.source.metadata.contains_key(assets::PARTS){return Err(DAMAGED.into());}
            if id<parts.len()&&!occupied.contains(&id)&&patterns.get(&id)==size
                &&let Some(prior)=self.target.assets.get(&key)
                &&same_bytes(prior,data,&mut self.work,self.ctx)?{
                map.insert(id,id);
                continue;
            }
            if let Some(&slot)=self.hints.assets.get(&id)
                &&slot<parts.len()&&!occupied.contains(&slot)&&patterns.get(&slot)==size
                &&let Some(prior)=self.target.assets.get(&assets::key(slot))
                &&same_bytes(prior,data,&mut self.work,self.ctx)?{
                map.insert(id,slot);
                continue;
            }
            // A detached snapshot has a dense table. The original may have
            // the exact same pattern at a different index, including after
            // a previous restore. Reuse it without changing either owner.
            if size.is_some()&&let Some(slots)=lookup.get(&sample(data)){
                for &slot in slots{
                    if slot==id||patterns.get(&slot)!=size{continue;}
                    let prior=self.target.assets.get(&assets::key(slot)).ok_or(DAMAGED)?;
                    if same_bytes(prior,data,&mut self.work,self.ctx)?{
                        map.insert(id,slot);
                        break;
                    }
                }
                if map.contains_key(&id){continue;}
            }
            if parts.len()>=2048{return Err(RANGE.into());}
            let at=parts.len();
            let row=old.get(id).cloned().unwrap_or_else(||lengths(data.len()));
            self.free.spend(row.len()*32+512)?;
            parts.push(row);
            changed=true;
            if let Some(size)=size{patterns.insert(at,*size);changed_patterns=true;}
            self.plan.assets.insert(assets::key(at),data.clone());
            map.insert(id,at);
        }
        if changed{
            let raw=serde_json::to_string(&parts).map_err(|_|DAMAGED)?;
            if raw.len()>HEAD_LIMIT||parts.iter().map(Vec::len).sum::<usize>()>MAX_REFS*4{return Err(RANGE.into());}
            self.plan.metadata.insert(assets::PARTS.into(),raw.into());
        }
        if changed_patterns{
            let raw=serde_json::to_string(&patterns).map_err(|_|DAMAGED)?;
            if raw.len()>192<<10{return Err(RANGE.into());}
            self.plan.metadata.insert(archive::INDEX.into(),raw.into());
        }
        Ok(map)
    }

    fn copy_planes(&mut self,needs:BTreeSet<usize>,direct:BTreeSet<usize>,project:bool,edges:&Rebase)->Result<BTreeMap<usize,usize>>{
        let mut map=BTreeMap::new();
        if !needs.is_disjoint(&direct){return Err(DAMAGED.into());}
        let mut free=(0..1024).filter(|i|!needs.contains(i)&&!direct.contains(i)&&!edges.occupied.contains(i)
            &&!self.target.planes.contains_key(&manifest::plane_key(*i)));
        for &id in &direct{
            let hint=self.hints.planes.get(&id).copied();
            let to=match edges.direct(id,hint,self.target,&mut self.work,self.ctx)?{
                Some(n)=>n,
                None=>free.next().ok_or(RANGE)?,
            };
            map.insert(id,to);
        }
        for &id in &needs{
            self.ctx.checkpoint()?;
            let key=manifest::plane_key(id);
            let plane=self.source.planes.get(&key).ok_or(MISSING)?;
            if !project&&let Some(&slot)=self.hints.planes.get(&id)
                &&let Some(prior)=self.target.planes.get(&manifest::plane_key(slot))
                &&edges.matches(id,slot,&mut self.work,self.ctx)?
                &&planes_equal(prior,plane,&mut self.work.0,self.ctx)?{
                map.insert(id,slot);
                continue;
            }
            let to=if let Some(prior)=self.target.planes.get(&key){
                if !project&&edges.matches(id,id,&mut self.work,self.ctx)?
                    &&planes_equal(prior,plane,&mut self.work.0,self.ctx)?{
                    map.insert(id,id);
                    continue;
                }
                free.next().ok_or(RANGE)?
            }else if edges.occupied.contains(&id){free.next().ok_or(RANGE)?}else{id};
            map.insert(id,to);
            self.plan.planes.insert(manifest::plane_key(to),plane.clone());
        }
        Ok(map)
    }
}

/// Plan an independent layer snapshot or a merge into an existing parent.
/// Project the returned planes before installation when project is true.
/// The caller commits the complete plan and the layers in one transaction.
pub fn layer_sources(source:&Document,layers:&[Layer],target:&Document,project:bool,
    cap:usize,ctx:&Context)->Result<LayerSources>{
    prepare(source,layers,target,project,hints::Hints::default(),cap,ctx)
}

/// As layer_sources, with validated reuse of the previous restore's slots.
pub fn restore_sources(source:&Document,target:&Document,cap:usize,ctx:&Context)->Result<LayerSources>{
    if source.layers.len()!=1||source.layers[0].id!=source.active{return Err(DAMAGED.into());}
    let hints=hints::Hints::snapshot(&source.layers[0],target,cap,ctx)?;
    prepare(source,&source.layers,target,false,hints,cap,ctx)
}

fn prepare(source:&Document,layers:&[Layer],target:&Document,project:bool,hints:hints::Hints,
    cap:usize,ctx:&Context)->Result<LayerSources>{
    ctx.checkpoint()?;
    let free=cap.checked_sub(128*(hints.assets.len()+hints.planes.len())).ok_or(BUDGET)?;
    let mut job=Import{source,target,work:Budget(cap.saturating_mul(4)),free:Budget(free),ctx,hints,plan:LayerSources::default()};
    let edges=Rebase::new(source,target,project,&mut job.free,ctx)?;
    let mut objects=BTreeMap::new();
    let mut planes=BTreeSet::new();
    let mut primary=BTreeSet::new();
    let mut used=Vec::new();
    for (pos,l) in layers.iter().enumerate(){
        let Some(raw)=l.metadata.get(manifest::ROW)else{continue;};
        ctx.checkpoint()?;
        job.work.spend(raw.len())?;
        let mut row=directory::parse_json(raw.as_bytes(),&mut Budget(job.free.0))?;
        let mut referenced=false;
        let direct=[edges.active()&&!l.group,edges.active()&&l.mask.is_some()];
        visit(&mut row,direct,|role,v|{
            let id=count(v)?;
            if matches!(role,Role::Plane|Role::Direct){
                if id>=1024{return Err(RANGE.into());}
                edges.check_source(id)?;
                let ids=if role==Role::Direct{&mut primary}else{&mut planes};
                if ids.insert(id){job.free.spend(384)?;}
            }else{
                if id>=2048{return Err(RANGE.into());}
                match objects.insert(id,role){
                    Some(other) if other!=role=>return Err(WRONG.into()),
                    None=>job.free.spend(384)?,
                    _=>{}
                }
            }
            referenced=true;
            Ok(())
        })?;
        if referenced{used.push((pos,raw,direct));}
    }
    let objects=job.copy_assets(objects)?;
    let planes=job.copy_planes(planes,primary,project,&edges)?;
    edges.install(&planes,target,&mut job.plan,&mut job.free,&mut job.work,ctx)?;
    if objects.iter().chain(planes.iter()).any(|(a,b)|a!=b){
        for (pos,raw,direct) in used{
            ctx.checkpoint()?;
            let mut row=directory::parse_json(raw.as_bytes(),&mut Budget(job.free.0))?;
            let mut changed=false;
            visit(&mut row,direct,|role,v|{
                let id=count(v)?;
                let map=if matches!(role,Role::Plane|Role::Direct){&planes}else{&objects};
                let new=*map.get(&id).ok_or(DAMAGED)?;
                if new!=id{*v=Value::from(new);changed=true;}
                Ok(())
            })?;
            if changed{
                let raw=row.to_string();
                if raw.len()>HEAD_LIMIT{return Err(RANGE.into());}
                job.free.spend(raw.len()+128)?;
                job.plan.rows.push((pos,raw.into()));
            }
        }
    }
    Ok(job.plan)
}
