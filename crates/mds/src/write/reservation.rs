//! Admission estimates use only field lengths and sparse row counts. No
//! image samples, style compilation or file reads on the scheduling thread.
use super::*;
use crate::Stamp;

const MIB:usize=1<<20;
pub(crate) const COMPACT_LIMIT:&str="整理历史的索引超过本次内存额度，请减少保留版本数或提高工作内存预算。原文件未修改";
pub(crate) const SAVE_LIMIT:&str="保存工程所需的目录和索引超过工作内存额度，请提高内存预算。原文件未修改";

struct Inventory {
    root:usize,
    names:usize,
    entries:usize,
    style:bool,
}

impl Inventory {
    // A near-limit document can get a second, precise estimate on its
    // worker. Escaped JSON is often much smaller than six bytes per byte.
    fn collect(doc:&Document,journal:bool,exact:Option<&Context>)->Self{
        let quoted=|v:&str|if exact.is_some(){fields::quoted(v)}else{v.len().saturating_mul(6).saturating_add(2)};
        let mut root=4096usize;
        let mut names=0usize;
        let mut eligible=0usize;
        let mut inline=0usize;
        let mut minimum=0usize;
        let mut descriptors=0usize;
        let mut parts=0usize;
        for map in std::iter::once(&doc.metadata).chain(doc.layers.iter().map(|l|&l.metadata)){
            for (key,value) in map{
                // The caller checks cancellation before using a refined estimate.
                if exact.is_some_and(Context::cancelled){break;}
                names=names.saturating_add(key.len()+256);
                root=root.saturating_add(quoted(key)+16);
                minimum=minimum.saturating_add(key.len()+value.len()+5);
                if value.len()>=fields::THRESHOLD{
                    eligible=eligible.saturating_add(value.len());
                    inline=inline.saturating_add(quoted(value));
                    let n=value.len().div_ceil(PART);
                    parts=parts.saturating_add(n);
                    descriptors=descriptors.saturating_add(128+n*320);
                }else{root=root.saturating_add(quoted(value));}
            }
        }
        // The encoder skips the inline attempt for these two cases.
        let split=(journal && eligible>LOG_INLINE)||minimum>MAX_ROOT;
        root=root.saturating_add(if split{descriptors}else{inline.max(descriptors)});
        let mut style=false;
        for l in &doc.layers{
            names=names.saturating_add(l.name.len()+384);
            root=root.saturating_add(quoted(&l.name)+1600);
            if !journal && l.visible && l.opacity!=0
                && let Some(row)=l.metadata.get(mousedraw_canvas::effect::OLD_ROW)
            {
                // Long fields might contain styles. Defer scanning them to
                // the optional second pass on the worker.
                style|=(row.len()>512&&exact.is_none())||row.contains("\"style\"")||row.contains("\\u");
            }
        }
        for key in doc.planes.keys(){
            names=names.saturating_add(key.len()+192);
            root=root.saturating_add(quoted(key)+384);
        }
        for (key,data) in &doc.assets{
            let n=data.len().div_ceil(PART);
            names=names.saturating_add(key.len()+256);
            parts=parts.saturating_add(n);
            root=root.saturating_add(quoted(key)+128+n*320);
        }
        let selection=doc.selection.as_ref().map_or(0,|s|s.bytes()/(mousedraw_canvas::PIXELS*2));
        let entries=doc.stored_tiles().saturating_add(selection).saturating_add(parts);
        Self{root:root.min(MAX_ROOT),names,entries,style}
    }

    fn capture(&self,base:Option<&Stamp>,journal:bool)->usize{
        let old=base.map_or(0,|s|s.head.root.raw as usize);
        // The old root is checked under lock, not expanded as a full image.
        let directory=(self.root*4).max(old*2);
        let scratch=if journal{4*MIB}else if self.style{24*MIB}else{8*MIB};
        let floor=if journal{8*MIB}else{16*MIB};
        floor.max(scratch.saturating_add(directory)
            .saturating_add(self.names.saturating_mul(3))
            .saturating_add(self.entries.saturating_mul(768)))
    }

    fn embedded(&self)->usize{
        // One snapshot, no thumbnail or previous root. The codec buffer,
        // uncompressed index and transaction-local maps outlive individual
        // page writes. Input pages belong to the immutable source snapshot.
        (3*MIB).saturating_add(self.root*4)
            .saturating_add(self.names.saturating_mul(3))
            .saturating_add(self.entries.saturating_mul(768))
    }
}

/// Directory and encoding scratch only. Excludes input and output bytes.
pub fn embedded_reservation(doc:&Document)->usize{
    Inventory::collect(doc,false,None).embedded()
}

/// Split the remaining allowance between encoding and one handoff copy.
/// A cheap upper estimate suffices unless escaping could shrink the output
/// ceiling. In that case count the real UTF-8 quoting on this worker.
pub(super) fn embedded_room(doc:&Document,limit:usize,budget:usize,ctx:&Context)->Result<usize>{
    ctx.checkpoint()?;
    fields::preflight(doc)?;
    let room=|scratch:usize| limit.min(budget.saturating_sub(scratch)/2);
    let mut bytes=room(embedded_reservation(doc));
    if bytes<limit {
        bytes=room(Inventory::collect(doc,false,Some(ctx)).embedded());
    }
    ctx.checkpoint()?;
    if bytes<=START as usize{
        return Err("保留原稿所需的目录、索引和输出缓冲超出本次内存额度，原工程未修改".into());
    }
    Ok(bytes)
}

pub fn log_reservation(doc:&Document,base:Option<&Stamp>)->usize{
    Inventory::collect(doc,true,None).capture(base,true)
}

pub fn save_reservation(doc:&Document,base:Option<&Stamp>)->usize{
    Inventory::collect(doc,false,None).capture(base,false)
}

// Scheduling only reads string lengths. Refine a pessimistic escape bound
// on the worker, using the same inline/spill policy as this particular file.
fn check_capture(doc:&Document,base:Option<&Stamp>,budget:usize,journal:bool,ctx:&Context)->Result<()>{
    ctx.checkpoint()?;
    if Inventory::collect(doc,journal,None).capture(base,journal)>budget{
        let actual=Inventory::collect(doc,journal,Some(ctx)).capture(base,journal);
        ctx.checkpoint()?;
        if actual>budget{return Err(SAVE_LIMIT.into());}
    }
    Ok(())
}

pub(crate) fn check_save(doc:&Document,base:Option<&Stamp>,budget:usize,ctx:&Context)->Result<()>{
    check_capture(doc,base,budget,false,ctx)
}

pub(crate) fn check_log(doc:&Document,base:Option<&Stamp>,budget:usize,ctx:&Context)->Result<()>{
    check_capture(doc,base,budget,true,ctx)
}

// Estimate shared history indexes by the size of the current document.
// Check each older version again on the worker before growing any tables.
pub fn compact_reservation(doc:&Document,base:&Stamp,keep:usize)->usize{
    let inventory=Inventory::collect(doc,true,None);
    let versions=keep.max(1).min(base.generation.min(65536) as usize);
    let tables=inventory.entries.saturating_mul(1024)
        .saturating_mul(versions.min(4));
    let rebound=base.cache.as_deref().map_or(0,rebind_cost);
    (48*MIB).max((8*MIB).saturating_add(base.directory_reservation().saturating_mul(2))
        .saturating_add(inventory.names.saturating_mul(3))
        .saturating_add(tables)
        .saturating_add(rebound)
        .saturating_add(versions*1024))
}

pub(crate) fn rebind_cost(cache:&Cache)->usize{
    let mut bytes=0usize;
    for (axis,plane) in &cache.planes{
        let extra=match axis{Axis::Extra(s)=>s.len(),_=>0};
        bytes=bytes.saturating_add(extra+384).saturating_add(plane.pages.len().saturating_mul(192));
    }
    for (key,item) in &cache.assets{
        bytes=bytes.saturating_add(key.len()+256+item.parts.parts.len()*96);
    }
    for ((_,key),item) in &cache.fields{
        bytes=bytes.saturating_add(key.len()+256+item.data.parts.len()*96);
    }
    bytes
}

impl Repack{
    pub(crate) fn remaining(&self,budget:usize)->Result<usize>{
        budget.checked_sub(self.mapped.len().saturating_mul(640)).ok_or_else(||COMPACT_LIMIT.into())
    }
    pub(crate) fn check_room(&self,head:Head,body:&Manifest,budget:usize)->Result<()>{
        let mut entries=1usize+usize::from(body.preview.is_some());
        let mut widest=0usize;
        for plane in body.layers.iter().flat_map(|l|[Some(l.pixels),l.mask]).flatten()
            .chain(body.planes.values().copied()).chain(body.selection.map(|s|s.plane))
        {
            widest=widest.max(plane.count());
            if let Some(index)=plane.index && !self.mapped.contains_key(&index){
                entries=entries.saturating_add(plane.count()+1);
            }
        }
        for asset in body.assets.values().chain(body.fields.iter().map(|v|&v.data)){
            entries=entries.saturating_add(asset.parts.len());
        }
        // Only one plane index is decoded at once. Surviving mapping and
        // ledger entries from older generations remain live throughout.
        let need=(4*MIB).saturating_add(manifest_memory(head.root))
            .saturating_add(widest.saturating_mul(192))
            .saturating_add(entries.saturating_mul(640));
        if self.remaining(budget)?<need{return Err(COMPACT_LIMIT.into());}
        Ok(())
    }
}
