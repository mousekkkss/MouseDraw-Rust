//! Admission for sparse documents whose logical pages would exceed a
//! worker's reservation. No global content cache, cross-file hints or
//! unchecked digest-only comparisons are used here.
use super::{BUDGET, Context, Document, HashSet, Loader, Plane, RGBA, Read, Result, Seek, THUMB_LIMIT, tick};
use mousedraw_canvas::{Layer,PIXELS,Tiles, tiles::BYTES};
use std::sync::Arc;

// Don't reserve for every logical reference. A shared attachment or
// page can recur thousands of times and needs only one slot.
fn first<T: Eq + std::hash::Hash>(seen: &mut HashSet<T>, value: T) -> Result<bool> {
    if seen.len() == seen.capacity() {
        if seen.contains(&value) { return Ok(false); }
        seen.try_reserve(1).map_err(|_| BUDGET)?;
    }
    Ok(seen.insert(value))
}

/// A metadata-only summary must continue to report the logical byte total
/// to transport and untrusted-content checks. A local open can instead
/// prove that *entire ordered lists* of validated blocks are identical.
pub(super) fn shared_attachments(
    body:&super::Manifest,root:super::Block,mut estimate:usize,budget:usize,ctx:&Context,
)->Result<usize>{
    if estimate==usize::MAX{return Err(BUDGET.into());}
    let fixed=body.assets.values().fold(super::manifest_memory(root),|n,a|{
        n.saturating_add(super::asset_charge(a))
    });
    if fixed>budget{return Err(BUDGET.into());}
    let mut seen=HashSet::new();
    for (i,asset) in body.assets.values().enumerate(){
        tick(ctx,i)?;
        if !first(&mut seen, asset.parts.as_slice())?{
            estimate=estimate.checked_sub(asset.len().saturating_mul(2)).ok_or(BUDGET)?;
        }
    }
    Ok(estimate)
}

// Charge every logical reference, even when two entire planes coincide.
// This includes room for index inflation, a live index, two COW trees,
// the page ledger, the saved stamp, and bounded preflight hash tables.
const PER_REFERENCE:usize=768;
const MAX_REFERENCES:usize=2<<20;

impl<R:Read+Seek> Loader<'_,R>{
    pub(super) fn admit_shared(
        &mut self,estimate:usize,budget:usize,planes:impl Iterator<Item=Plane>+Clone,
        mode: super::PageMode,
    )->Result<()>{
        self.ctx.checkpoint()?;
        let references=planes.clone().try_fold(0usize,|n,p|n.checked_add(p.count())).ok_or(BUDGET)?;
        if references==0 || references>MAX_REFERENCES || estimate==usize::MAX {
            return Err(BUDGET.into());
        }
        // Strip only the pixel bodies. A16 pages, assets, extended fields
        // and every 512-byte logical-page charge stay in the original sum.
        let fixed=estimate.checked_sub(references.checked_mul(BYTES).ok_or(BUDGET)?)
            .ok_or(BUDGET)?
            .saturating_add(references*(PER_REFERENCE-512))
            .saturating_add(THUMB_LIMIT*2);
        let available=budget.saturating_sub(fixed)/BYTES;
        if available==0 {return Err(BUDGET.into());}
        let mut indexes=HashSet::new();
        let mut pages=HashSet::new();
        let mut visited=0usize;
        for plane in planes {
            self.ctx.checkpoint()?;
            let Some(index)=plane.index else{continue};
            if !first(&mut indexes, index)? {continue;}
            // Like the actual loader, compare the entire checked location,
            // type, lengths, codec and digest. An equal digest at another
            // offset is not permission to skip that copy or its validation.
            let entries=match plane.entries(self.input,self.grid,RGBA){
                Ok(v)=>v,
                Err(e) if e == BUDGET => return Err(e),
                Err(_) if self.repair=>continue,
                Err(e)=>return Err(e),
            };
            for (_,block) in entries{
                visited+=1;
                tick(self.ctx,visited)?;
                first(&mut pages, block)?;
                if pages.len()>available {
                    if mode == super::PageMode::Strict { return Err(BUDGET.into()); }
                    // Studio may reopen a document whose exact resident
                    // pages fit even when every plane expanded would not.
                    // Bound CPU work as well as retained pixels. Do not
                    // infer RAM use from on-disk lengths or unchecked data.
                    // Keep extra room for the raw+packed conversion while
                    // the previous pages and full index remain live.
                    self.retained_left = Some(budget.checked_sub(fixed)
                        .and_then(|n| n.checked_sub(2 * BYTES)).ok_or(BUDGET)?);
                    self.pages_left = references.min(available.saturating_mul(4));
                    if mode == super::PageMode::Editable {
                        // A uniform page needs no sample classification or
                        // per-pixel packing after the mandatory digest pass.
                        // Keep the original work bound on all general pages,
                        // and a combined ceiling of 4x the editor budget.
                        // Charge the full directory and every new slab from
                        // retained_left independently of this CPU bound.
                        let total = references.min((budget / BYTES).saturating_mul(4));
                        self.uniform_left = total.saturating_sub(self.pages_left);
                    }
                    self.compact = true;
                    return self.ctx.checkpoint();
                }
            }
        }
        // Enforce the cap again at actual allocation, even on recovery
        // and on a caller-supplied Read + Seek that changes between reads.
        self.pages_left=available;
        self.ctx.checkpoint()
    }
}

/// Conservative resident page charge for follow-up import tasks. Include
/// selection storage, omit other data such as assets (charge it separately).
/// Only inspect page identities on a worker when the simple estimate would
/// use the entire allowance. A charge above budget leaves no spare room.
pub fn tile_charge(doc:&Document,budget:usize,ctx:&Context)->Result<usize>{
    pages(doc,budget,ctx,false)
}

fn pages(doc:&Document,budget:usize,ctx:&Context,editable:bool)->Result<usize>{
    ctx.checkpoint()?;
    let references=doc.stored_tiles();
    let selection=doc.selection.as_ref().map_or(0,|s|{
        let bytes=s.bytes();
        bytes.saturating_add(bytes/(PIXELS*2)*512)
    });
    let planes=doc.layers.iter().flat_map(|l|std::iter::once(&l.pixels).chain(&l.mask))
        .chain(doc.planes.values());
    charge(planes,references,selection,budget,ctx,editable)
}

/// Additional retained memory for a single plane, e.g. a history-brush
/// source. Identity is local to the lifetime of the borrowed tiles.
pub fn plane_charge(tiles:&Tiles,budget:usize,ctx:&Context)->Result<usize>{
    ctx.checkpoint()?;
    charge(std::iter::once(tiles),tiles.len(),0,budget,ctx,false)
}

/// Conservative live-document estimate for workers that keep the full
/// result, including names, JSON, attachments and selection. No pixel reads.
pub fn document_charge(d:&Document,budget:usize,ctx:&Context)->Result<usize>{
    charge_document(d,budget,ctx,false)
}

/// For metadata validation immediately after a verified local editable
/// load, before exposing the document or materializing any pixel views.
/// Never use this to admit a decoder, repair, external import or transport.
pub fn editable_postload_charge(d:&Document,budget:usize,ctx:&Context)->Result<usize>{
    charge_document(d,budget,ctx,true)
}

fn charge_document(d:&Document,budget:usize,ctx:&Context,editable:bool)->Result<usize>{
    ctx.checkpoint()?;
    let mut fixed=std::mem::size_of::<Document>();
    let mut originals=HashSet::new();
    for (i,(name,asset)) in d.assets.iter().enumerate(){
        tick(ctx,i)?;
        fixed=fixed.saturating_add(name.len()+256);
        if d.assets.len()==1||first(&mut originals, Arc::as_ptr(asset))?{
            fixed=fixed.saturating_add(asset.len());
        }
    }
    drop(originals);
    for name in d.planes.keys(){fixed=fixed.saturating_add(name.len()+192);}
    for layer in &d.layers{
        fixed=fixed.saturating_add(layer.name.len()+std::mem::size_of::<Layer>().max(512));
    }
    for fields in std::iter::once(&d.metadata).chain(d.layers.iter().map(|l|&l.metadata)){
        ctx.checkpoint()?;
        for (key,value) in fields{
            fixed=fixed.saturating_add(key.len()+192).saturating_add(value.len());
        }
    }
    let pages=pages(d,budget.saturating_sub(fixed),ctx,editable)?;
    Ok(fixed.saturating_add(pages))
}

fn charge<'a>(planes:impl Iterator<Item=&'a Tiles>,references:usize,selection:usize,budget:usize,ctx:&Context,editable:bool)->Result<usize>{
    let estimate=selection.saturating_add(references.saturating_mul(BYTES+512));
    if estimate<budget || references>MAX_REFERENCES {return Ok(estimate);}
    let mut cost=selection.saturating_add(references.saturating_mul(PER_REFERENCE));
    if cost>=budget {return Ok(estimate);}
    // In the existing bounded identity pass, also account for the actual
    // local backing. Retain the reader's full working margin; keep the old
    // result whenever sharing alone already fits. The fresh document owns
    // all live batch members, so the rounded shares include unused slots.
    let mut retained=if editable {
        cost.saturating_add(2*THUMB_LIMIT+2*BYTES)
    }else{usize::MAX};
    let mut seen=HashSet::new();
    let mut visited=0usize;
    for tiles in planes {
        for (_,tile) in tiles.iter(){
            visited+=1;
            tick(ctx,visited)?;
            if first(&mut seen, Arc::as_ptr(tile))? {
                cost=cost.saturating_add(BYTES);
                if retained<budget {
                    retained=retained.saturating_add(tile.buffer_bytes());
                }
                if cost>=budget && retained>=budget {return Ok(estimate);}
            }
        }
    }
    ctx.checkpoint()?;
    Ok(if cost<budget {cost}else{retained})
}
