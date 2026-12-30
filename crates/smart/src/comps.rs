//! Bounded, transactional projection of document and embedded layer comps.
use super::*;
use canvas::{history::comps as model,CLEAR};
use model::{Book,Comp,Point,Look};
use io::legacy_originals::Margins;
use border::Plane;
mod border;
const NOT_FOUND:&str="原稿中的图层复合已删除，请重新选择一个版本";
const EDITING:&str="请先结束滤镜原稿编辑，再应用图层复合";
const OVER:&str="图层复合的位移或预览超出当前内存预算，未更改原稿";

pub fn variants(d:&Document,id:u64,budget:usize,ctx:&Context)->Result<(Option<i32>,Book)>{
    let mut next=d.clone();
    upgrade(&mut next,id,budget,ctx)?;
    let item=info(&next,id)?;
    let s=source(&next,id,budget,ctx)?;
    Ok((item.variant,Book::load(&s.doc)?))
}
/// Only one nested branch is materialized at a time. Never change the source
/// or select a peer just because both instances share a source attachment.
pub(super) fn image(s:&Source,variant:Option<i32>,budget:usize,depth:u8,ctx:&Context)->Result<(Tiles,usize)>{
    let Some(variant)=variant else{return s.composite(budget,ctx);};
    if depth>MAX_DEPTH{return Err(LEVEL.into());}
    let free=budget.checked_sub(s.resident(budget,ctx)?).ok_or(OVER)?;
    let book=Book::load(&s.doc)?;
    let state=book.find(variant).map_err(|_|NOT_FOUND)?;
    let mut child=s.doc.clone();
    let mut free=free;
    project_into(&mut child,state,depth,&mut free,ctx)?;
    if let Some(t)=io::direct(&child,true){return Ok((t.clone(),free));}
    let pixels=io::flatten(&child,true,free,ctx)?;
    let free=free.checked_sub(pixels.len()*PAGE).ok_or(OVER)?;
    Ok((pixels,free))
}
fn rerender(d:&mut Document,id:u64,delta:[f64;2],variant:Option<i32>,depth:u8,free:&mut usize,ctx:&Context)->Result<()>{
    if depth>=MAX_DEPTH{return Err(LEVEL.into());}
    upgrade(d,id,*free,ctx)?;
    let mut item=info(d,id)?;
    item.variant=variant;
    if delta!=[0.,0.]{
        item.matrix=item.matrix.then(Matrix([1.,0.,delta[0],0.,1.,delta[1],0.,0.,1.]));
    }
    item.matrix.check(item.dimensions)?;
    let s=source(d,id,*free,ctx)?;
    let (plane,mut left)=image(&s,variant,*free,depth+1,ctx)?;
    let before=left;
    content::refresh(d,id,&item,&plane,&mut left,ctx)?;
    let charge=(before-left).max(d.layer(id).ok_or(MISS)?.pixels.len()*PAGE);
    *free=free.checked_sub(charge).ok_or(OVER)?;
    Ok(())
}
pub fn set_variant(d:&mut Document,id:u64,variant:Option<i32>,budget:usize,ctx:&Context)->Result<()>{
    writable(d,id)?;
    let mut next=d.clone();
    let mut free=budget;
    rerender(&mut next,id,[0.,0.],variant,0,&mut free,ctx)?;
    publish(d,next,ctx)
}
fn offset(from:Point,to:Point)->[i32;2]{
    // Round absolute positions. Rounding each intermediate delta instead
    // would cause one-pixel drift when cycling fractional legacy positions.
    [to.x.round() as i32-from.x.round() as i32,to.y.round() as i32-from.y.round() as i32]
}
fn appearance(d:&mut Document,id:u64,look:&Look,free:&mut usize,ctx:&Context)->Result<()>{
    let l=d.layer_mut(id).ok_or(MISS)?;
    look.apply(l)?;
    if let Some(on)=look.vector&&let Some(mut m)=mousedraw_paths::layer_mask(l)?{
        let before=(m.enabled,m.density,m.feather);
        m.enabled=on;
        m.density=look.vector_density.unwrap_or(1.);
        m.feather=look.vector_feather.unwrap_or_default();
        if before!=(m.enabled,m.density,m.feather){
            mousedraw_paths::set_mask(d,id,Some(&m),mousedraw_paths::Work::new(ctx,*free))?;
            if let Some((v,_))=vector_mask::get(d,id){*free=free.checked_sub(v.len()*PAGE).ok_or(OVER)?;}
        }
    }
    Ok(())
}
struct Move{
    to:[Point;2],
    variant:Option<i32>,
    mapped:bool,
    depth:u8,
}
impl Move{
    fn run(self,d:&mut Document,id:u64,free:&mut usize,ctx:&Context)->Result<()>{
        let l=d.layer(id).ok_or(MISS)?;
        let from=model::origins(l)?;
        if self.to.iter().any(|p|!p.valid()){return Err(OVER.into());}
        let smart=is_smart(l);
        let group=l.group;
        let [pos,mask]=[0,1].map(|i|offset(from[i],self.to[i]));
        let delta=[self.to[0].x-from[0].x,self.to[0].y-from[0].y];
        if delta!=[0.,0.]{
            if !self.mapped{
                let map=|[x,y]:[f64;2]|[x+delta[0],y+delta[1]];
                mousedraw_paths::transform(d,Some(&[id]),map)?;
                mousedraw_guides::transform(d,Some(&[id]),map)?;
            }
            let l=d.layer_mut(id).ok_or(MISS)?;
            l.forget_exterior(false);
            if effect::text(l){mousedraw_typography::transform(l,[1.,0.,0.,1.,delta[0] as f32,delta[1] as f32])?;}
            if !smart&&!group&&pos!=[0,0]{
                let data=l.pixels.clone();
                let pixels=border::shift(d,Plane{layer:id,role:"pixels",data:&data,base:CLEAR},pos,free,ctx)?;
                d.layer_mut(id).ok_or(MISS)?.pixels=pixels;
            }
            if let Some((_,base))=vector_mask::get(d,id){
                let path=mousedraw_paths::layer_mask(d.layer(id).ok_or(MISS)?)?;
                if let Some(path)=path{
                    if path.linked{
                        mousedraw_paths::set_mask(d,id,Some(&path),mousedraw_paths::Work::new(ctx,*free))?;
                        if let Some((t,_))=vector_mask::get(d,id){*free=free.checked_sub(t.len()*PAGE).ok_or(OVER)?;}
                    }
                }else{
                    let key=vector_mask::key(id);
                    let data=d.planes.get(&key).ok_or(BAD)?.clone();
                    let pixels=border::shift(d,Plane{layer:id,role:"vector",data:&data,base:[0,0,0,base]},pos,free,ctx)?;
                    d.planes.insert(key,pixels);
                }
            }
            let prefix=effect::plane_prefix(id);
            let keys=d.planes.range(prefix.clone()..).take_while(|(k,_)|k.starts_with(&prefix))
                .map(|(k,_)|k.clone()).collect::<Vec<_>>();
            for key in keys{
                if smart&&key==effect::source_key(id){continue;}
                let role=format!("fx.{}",&key[prefix.len()..]);
                let data=d.planes[&key].clone();
                let pixels=border::shift(d,Plane{layer:id,role:&role,data:&data,base:CLEAR},pos,free,ctx)?;
                d.planes.insert(key,pixels);
            }
        }
        if mask!=[0,0]{
            let l=d.layer_mut(id).ok_or(MISS)?;
            if let Some(data)=l.mask.clone(){
                l.forget_exterior(true);
                let base=[0,0,0,l.mask_default];
                let pixels=border::shift(d,Plane{layer:id,role:"mask",data:&data,base},mask,free,ctx)?;
                d.layer_mut(id).ok_or(MISS)?.mask=Some(pixels);
            }
        }
        if smart&&(self.variant.is_some()||delta!=[0.,0.]){
            upgrade(d,id,*free,ctx)?;
            let current=info(d,id)?.variant;
            let variant=self.variant.map_or(current,|n|(n>=0).then_some(n));
            if variant!=current||delta!=[0.,0.]{rerender(d,id,delta,variant,self.depth,free,ctx)?;}
        }
        if self.to!=from{model::set_origins(d.layer_mut(id).ok_or(MISS)?,self.to)?;}
        Ok(())
    }
}
fn project_into(d:&mut Document,state:&Comp,depth:u8,free:&mut usize,ctx:&Context)->Result<usize>{
    ctx.checkpoint()?;
    if d.layers.iter().any(effect::editing){return Err(EDITING.into());}
    let refs=model::references(d)?;
    let f=state.capture;
    if f.position&&Margins::possible(d){
        let targets=state.rows.iter().filter_map(|row|refs.get(&row.id).map(|&id|(id,row)))
            .collect::<BTreeMap<_,_>>();
        let room=free.checked_sub(targets.len()*128).ok_or(OVER)?;
        let charge=Margins::prepare_edges(d,room,ctx,|l|{
            let Some(row)=targets.get(&l.id)else{return Ok([false;2]);};
            let [pixels,mask]=model::origins(l)?;
            Ok([row.at.is_some_and(|p|offset(pixels,p)!=[0,0]),
                row.mask_at.is_some_and(|p|offset(mask,p)!=[0,0])])
        })?;
        *free=free.checked_sub(charge).ok_or(OVER)?;
    }
    for row in &state.rows{
        ctx.checkpoint()?;
        let Some(&id)=refs.get(&row.id)else{continue;};
        if f.visibility&&let Some(v)=row.visible{d.layer_mut(id).ok_or(MISS)?.visible=v;}
        if f.appearance&&let Some(look)=&row.look{appearance(d,id,look,free,ctx)?;}
        if !f.position&&(!f.objects||row.variant.is_none()){continue;}
        let l=d.layer(id).ok_or(MISS)?;
        let mut to=model::origins(l)?;
        if f.position{
            if let Some(p)=row.at{to[0]=p;}
            if let Some(p)=row.mask_at&&l.mask.is_some(){to[1]=p;}
        }
        let variant=if f.objects{row.variant}else{None};
        Move{to,variant,mapped:false,depth}.run(d,id,free,ctx)?;
    }
    model::prune(d);
    d.validate()?;
    Ok(state.missing(&refs))
}
/// Apply to a private COW candidate. The caller stores the chosen active ID
/// after the projection has succeeded and can keep a separate previous comp.
pub fn project(d:&mut Document,comp:&Comp,budget:usize,ctx:&Context)->Result<usize>{
    let mut next=d.clone();
    let mut free=budget;
    let n=project_into(&mut next,comp,0,&mut free,ctx)?;
    publish(d,next,ctx)?;
    Ok(n)
}

/// Select only the actual transform targets. A free-standing mask retains
/// its original coordinates when its owning image is moved independently.
pub fn prepare_layers(d:&mut Document,ids:&[u64],mask:bool,budget:usize,ctx:&Context)->Result<usize>{
    if ids.is_empty()||!Margins::possible(d){return Ok(0);}
    let room=budget.checked_sub(ids.len().saturating_mul(96)).ok_or(OVER)?;
    let selected=ids.iter().copied().collect::<BTreeSet<_>>();
    Margins::prepare_edges(d,room,ctx,|l|{
        if !selected.contains(&l.id){return Ok([false;2]);}
        Ok([!mask||l.mask_linked,mask||l.mask_linked])
    })
}

/// Called by the transaction that already mapped guides and curve geometry.
/// Only integral translations replace its usual resampler.
pub fn move_for_transform(d:&mut Document,id:u64,matrix:[f64;9],mask:bool,budget:usize,ctx:&Context)->Result<Option<usize>>{
    if !model::present(d)&&!d.layer(id).is_some_and(|l|l.metadata.keys().any(|k|k.starts_with(model::EDGE_PREFIX))){
        return Ok(None);
    }
    let [a,b,c,e,f,g,h,i,k]=matrix;
    if k.abs()<=1e-12||[a/k-1.,b/k,e/k,f/k-1.,h/k,i/k].into_iter().any(|x|!x.is_finite()||x.abs()>1e-10){
        return Ok(None);
    }
    let x=c/k;let y=g/k;
    if (x-x.round()).abs()>1e-7||(y-y.round()).abs()>1e-7{return Ok(None);}
    let l=d.layer(id).ok_or(MISS)?;
    let mut to=model::origins(l)?;
    if !mask||l.mask_linked{to[0]=to[0].shifted(x.round(),y.round());}
    if (mask||l.mask_linked)&&l.mask.is_some(){to[1]=to[1].shifted(x.round(),y.round());}
    let mut free=budget;
    Move{to,variant:None,mapped:true,depth:0}.run(d,id,&mut free,ctx)?;
    Ok(Some(budget-free))
}

/// Finish the ordinary in-canvas resampling in a private workbench transaction.
pub fn remap_edges(d:&mut Document,source:Coord,matrix:[f64;9],budget:usize,ctx:&Context)->Result<usize>{
    border::canvas_edges(d,source,matrix,budget,ctx)
}
pub fn finish_transform(d:&mut Document,old:&Document,id:u64,mask:bool,matrix:[f64;9],budget:usize,ctx:&Context)->Result<usize>{
    border::layer_edges(d,old,id,mask,matrix,budget,ctx)
}
