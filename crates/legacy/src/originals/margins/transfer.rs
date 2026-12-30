//! A legacy number can refer either to a visible image or mask or to an
//! auxiliary plane. All three must be so remapped that a different layer
//! never inherits a previous project’s outside strip solely by number.
use super::*;
use std::collections::BTreeSet;

pub(in crate::originals) struct Rebase{
    pub incoming:Margins,
    pub existing:Margins,
    pub occupied:BTreeSet<usize>,
    retired_source:BTreeSet<usize>,
    retired_target:BTreeSet<usize>,
}

// After expanding a canvas, the original MDS 1 directory is deliberately
// retained. Its old numbers may never be rebound to unrelated image data.
// A detached snapshot that has no such references needs no archive bytes.
fn ledger(d:&Document,b:&mut Budget,ctx:&Context)->Result<(Margins,BTreeSet<usize>)>{
    if !Margins::possible(d){return Ok(Default::default());}
    let mut trial=Budget(b.0);
    match Margins::parse(d,&mut trial,ctx){
        Ok(v)=>{b.0=trial.0;Ok((v,BTreeSet::new()))}
        Err(e) if e==MISALIGNED=>{
            let mut scratch=Budget(b.0);
            let root=directory(d,&mut scratch,ctx)?;
            let slots=root["margins"].as_object().filter(|v|v.len()<=1024).ok_or(INVALID_MARGIN)?;
            let charge=slots.len()*96;
            scratch.spend(charge)?;b.spend(charge)?;
            let mut retired=BTreeSet::new();
            for name in slots.keys(){
                let n=name.parse::<usize>().map_err(|_|INVALID_MARGIN)?;
                if n>=1024||n.to_string()!=*name{return Err(INVALID_MARGIN.into());}
                retired.insert(n);
            }
            Ok((Margins::default(),retired))
        }
        Err(e)=>Err(e),
    }
}
impl Rebase{
    pub fn new(source:&Document,target:&Document,project:bool,b:&mut Budget,ctx:&Context)->Result<Self>{
        // Geometry conversion keeps the full original as a hidden object.
        // Its old strip coordinates have no meaning on a projected layer.
        let (incoming,retired_source)=if project||source.dimensions()!=target.dimensions()||source.depth!=target.depth{
            Default::default()
        }else{ledger(source,b,ctx)?};
        let (existing,retired_target)=ledger(target,b,ctx)?;
        let mut out=Self{incoming,existing,occupied:BTreeSet::new(),retired_source,retired_target};
        if !out.active(){return Ok(out);}
        b.spend(64*1024)?;
        out.occupied.extend(out.retired_target.iter().copied());
        out.occupied.extend(out.existing.rows.keys().copied());
        let mut reads=Budget(b.0.saturating_mul(2));
        for l in &target.layers{
            ctx.checkpoint()?;
            let Some(raw)=l.metadata.get(manifest::ROW)else{continue;};
            reads.spend(raw.len())?;
            let row=directory::parse_json(raw.as_bytes(),&mut Budget(b.0))?;
            for name in ["image","mask"]{
                if let Some(v)=nonnull(&row,name){
                    let n=count(v)?;
                    if n<1024{out.occupied.insert(n);}
                }
            }
        }
        Ok(out)
    }

    pub fn active(&self)->bool{
        !self.incoming.rows.is_empty()||!self.existing.rows.is_empty()
            ||!self.retired_source.is_empty()||!self.retired_target.is_empty()
    }

    pub fn check_source(&self,id:usize)->Result<()>{
        if self.retired_source.contains(&id){return Err(MISALIGNED.into());}
        Ok(())
    }

    pub fn matches(&self,id:usize,other:usize,work:&mut Budget,ctx:&Context)->Result<bool>{
        if self.retired_target.contains(&other){return Ok(false);}
        self.incoming.same(id,&self.existing,other,&mut work.0,ctx)
    }

    pub fn direct(&self,id:usize,hint:Option<usize>,target:&Document,work:&mut Budget,ctx:&Context)->Result<Option<usize>>{
        if self.retired_target.contains(&id){return Ok(None);}
        if !self.incoming.rows.contains_key(&id)&&!self.existing.rows.contains_key(&id){return Ok(Some(id));}
        if let Some(hint)=hint && self.existing.rows.contains_key(&hint)
            &&self.matches(id,hint,work,ctx)?{return Ok(Some(hint));}
        if self.matches(id,id,work,ctx)?{return Ok(Some(id));}
        if self.occupied.contains(&id)||target.planes.contains_key(&manifest::plane_key(id)){return Ok(None);}
        Ok(Some(id))
    }

    pub fn install(mut self,slots:&BTreeMap<usize,usize>,target:&Document,plan:&mut LayerSources,
        b:&mut Budget,work:&mut Budget,ctx:&Context)->Result<()>{
        if !slots.iter().any(|(id,to)|self.incoming.rows.contains_key(id)&&!self.existing.rows.contains_key(to)){
            return Ok(());
        }
        let mut root=if target.metadata.contains_key(manifest::ROOT){directory(target,b,ctx)?}
            else{Value::Object(Default::default())};
        if nonnull(&root,"width").is_some_and(|w|*w!=target.width)
            ||nonnull(&root,"height").is_some_and(|h|*h!=target.height)
            ||nonnull(&root,"depth").is_some_and(|d|(*d==16)!=(target.depth==Depth::Sixteen)){
            return Err(MISALIGNED.into());
        }
        root["width"]=target.width.into();
        root["height"]=target.height.into();
        root["depth"]=(if target.depth==Depth::Sixteen{16}else{8}).into();
        if root["margins"].is_null(){root["margins"]=Value::Object(Default::default());}
        let book=root["margins"].as_object_mut().ok_or(INVALID_MARGIN)?;
        // The ordinary object and pattern pass may already have appended
        // entries. Use its proposed directory and its original block lengths.
        let mut parts=if let Some(raw)=plan.metadata.get(assets::PARTS){
            directory::reserve_json(raw.as_bytes(),b)?;
            serde_json::from_str::<Vec<Vec<usize>>>(raw).map_err(|_|DAMAGED)?
        }else{
            let current=layers::index(target,b)?;
            if target.assets.keys().filter(|k|k.starts_with("mds1.asset.")).count()!=current.len(){
                return Err(DAMAGED.into());
            }
            current
        };
        let mut names=BTreeMap::new();
        let mut grew=false;
        for (&id,&to) in slots{
            ctx.checkpoint()?;
            let Some(strips)=self.incoming.rows.remove(&id)else{continue;};
            if self.existing.rows.contains_key(&to){continue;}
            let mut records=Vec::with_capacity(strips.len());
            for mut item in strips{
                let slot=if let Some(&prior)=names.get(&item.slot){prior}else{
                    let grid=self.incoming.assets.get(&item.slot).ok_or(INVALID_MARGIN)?;
                    let reuse=if let Some(previous)=self.existing.assets.get(&item.slot){
                        grid.size==previous.size&&grid.offsets==previous.offsets
                            &&layers::same_bytes(&grid.data,&previous.data,work,ctx)?
                    }else{false};
                    let slot=if reuse{item.slot}else{
                        let i=parts.len();
                        if i>=2048{return Err(RANGE.into());}
                        b.spend(512+32*grid.offsets.len())?;
                        let key=assets::key(i);
                        if target.assets.contains_key(&key)||plan.assets.contains_key(&key){return Err(WRONG.into());}
                        plan.assets.insert(key,grid.data.clone());
                        parts.push(grid.offsets.windows(2).map(|w|w[1]-w[0]).collect());
                        grew=true;
                        i
                    };
                    names.insert(item.slot,slot);
                    slot
                };
                item.record["attachment"]=slot.into();
                records.push(item.record);
            }
            if book.insert(to.to_string(),Value::Array(records)).is_some(){return Err(INVALID_MARGIN.into());}
        }
        if grew{
            if parts.iter().map(Vec::len).sum::<usize>()>MAX_REFS*4{return Err(RANGE.into());}
            store(plan,assets::PARTS,serde_json::to_string(&parts).map_err(|_|DAMAGED)?,b)?;
        }
        store(plan,manifest::ROOT,root.to_string(),b)
    }
}
fn store(plan:&mut LayerSources,key:&str,raw:String,b:&mut Budget)->Result<()>{
    if raw.len()>HEAD_LIMIT{return Err(RANGE.into());}
    b.spend(raw.len()+128)?;
    plan.metadata.insert(key.into(),raw.into());
    Ok(())
}
