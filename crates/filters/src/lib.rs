//! Prepared, cancellable edits over shared RGBA16 pages. Preview buffers never
//! participate in a document transaction. The caller owns the revision guard.
#![forbid(unsafe_code)]
mod catalog;
mod gallery;
pub mod icc;
pub mod retouch;
pub mod liquify;
pub mod perspective;
mod develop;
mod study;
pub use study::{Analysis,DevelopStudy};
pub use develop::*;
pub use gallery::*;
pub use spatial::{gallery_map,Matting,MatteMode};
mod feather;
pub use feather::{feather,feather_bytes};
mod point;
mod stack;
mod grade;
pub use grade::Grade;
mod focus;
pub use focus::Focus;
mod render;
mod proof;
mod spatial;
pub use catalog::*;
pub use stack::*;
pub use proof::{Proof,Preview,preview_base};
use mousedraw_canvas::{Document,Layer,LayerId,Tiles,EDGE,MAX_LAYERS,effect,tiles};
use mousedraw_workset::Context;
pub use mousedraw_tone::Automatic;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Output{Replace,New,Stack,NewStack}
impl Output{
    pub fn new_layer(self)->bool{matches!(self,Self::New|Self::NewStack)}
    pub fn editable(self)->bool{matches!(self,Self::Stack|Self::NewStack)}
}
#[derive(Clone)]
pub struct Job {
    pub layer:LayerId,
    pub target_mask:bool,
    pub visible:bool,
    pub output:Output,
    pub steps:Vec<Step>,
    pub source:Tiles,
}
#[derive(Clone,Copy,PartialEq,Eq)]
pub enum Quality{Final,Preview(u32)}
pub(crate) const MEMORY:&str="滤镜预计超出工作内存，请减少处理范围或提高工作内存预算";
const CHANGED:&str="工程、图层或选区已经改变，请重新应用滤镜";
const LOCKED:&str="请先解锁图层，或输出到新图层";
impl Job{
    pub fn single(d:&Document,op:Op,out:Output,visible:bool)->Result<Self,String>{
        let l=d.active_layer();
        let mut stack=if !visible&&out.editable(){Stack::read(d,l.id)?}else{None};
        let target_mask=d.edit_mask&&!matches!(op,Op::Matting(_));
        let source=if target_mask{l.mask.clone().ok_or("活动图层没有蒙版")?}
            else{stack.as_ref().map_or_else(||l.pixels.clone(),|s|s.source(l))};
        let mut steps=stack.take().map(|s|s.steps).unwrap_or_default();
        steps.push(Step::new(op,d.selection.as_ref()));
        let job=Self{layer:l.id,target_mask,visible,output:out,steps,source};
        job.validate(d)?;
        Ok(job)
    }
    pub fn stack(d:&Document,stack:&Stack)->Self{
        Self{layer:d.active,target_mask:false,visible:false,output:Output::Stack,
            steps:stack.steps.clone(),source:stack.source(d.active_layer())}
    }
    pub fn validate(&self,d:&Document)->Result<(),String>{
        let matte=self.steps.len()==1&&matches!(self.steps[0].op,Op::Matting(_));
        if self.layer!=d.active||self.target_mask!=d.edit_mask&&!(matte&&self.output==Output::New&&!self.target_mask){return Err(CHANGED.into())}
        if matte&&(self.visible||self.target_mask||self.output.editable()||effect::adjustment(d.active_layer())||!d.editable(d.active)){
            return Err("修边需要一个可见且未锁定的图层".into())
        }
        let l=d.active_layer();
        if self.target_mask&&(l.mask.is_none()||self.output.editable()||self.visible){
            return Err("图层蒙版仅支持像素滤镜和输出到新图层".into())
        }
        if self.output.new_layer(){
            if d.layers.len()>=MAX_LAYERS{return Err("图层数量达到上限".into())}
        }else{
            if self.visible||!d.editable(l.id)||!self.target_mask&&(l.lock_pixels||l.group||effect::adjustment(l)||effect::text(l)){
                return Err(LOCKED.into())
            }
            if !self.target_mask&&self.output==Output::Replace&&effect::protected(l){
                return Err("请先编辑滤镜原图，或输出到新图层".into())
            }
        }
        if l.group&&!self.visible&&!self.target_mask{return Err("请选择像素图层或取样可见图层".into())}
        if self.steps.len()>STEPS{return Err("一个图层最多可应用 24 项可编辑滤镜".into())}
        if self.steps.is_empty()&&self.output!=Output::Stack{return Err("没有滤镜步骤".into())}
        for step in &self.steps{step.validate()?}
        Ok(())
    }
    pub fn working_bytes(&self,d:&Document,quality:Quality)->Result<usize,String>{
        self.validate(d)?;
        self.estimate(d,quality)
    }
    fn estimate(&self,d:&Document,quality:Quality)->Result<usize,String>{
        let size=match quality{
            Quality::Final=>d.dimensions(),
            Quality::Preview(limit)=>proof::size(d.dimensions(),limit)
        };
        let pages=u64::from(size[0].div_ceil(EDGE))*u64::from(size[1].div_ceil(EDGE));
        let mut count=if self.visible||self.target_mask||quality!=Quality::Final{pages}else{self.source.len() as u64};
        let scale=size[0].max(size[1]) as f64/d.width.max(d.height) as f64;
        let mut spatial=false;
        let mut scratch=0;
        for step in self.steps.iter().filter(|s|s.active()){
            if let Op::Liquify(model)=&step.op{
                spatial=true;
                let (changed,bytes)=model.resources(size,pages);
                count=(count+changed).min(pages);scratch=scratch.max(bytes);
            }
            if let Op::Develop(_)=&step.op{spatial=true;scratch=scratch.max(4<<20)}
            if let Op::Matting(m)=&step.op{
                spatial=true;
                if m.mode==MatteMode::Defringe{scratch=scratch.max(7<<20)}
            }
            if let Op::Gallery(g)=&step.op{
                spatial=true;
                let (used,bytes)=spatial::gallery_budget(g,size,count,pages);
                count=used;scratch=scratch.max(bytes)
            }
            if let Op::Filter(r)=&step.op&&r.code>=18{
                spatial=true;
                count=spatial::extra_pages(r,count,pages,scale);
                if matches!(r.code,136|137|150|151|161){
                    let stride=match r.code{136=>4,137=>9,150|151=>24,_=>1};
                    let line=if matches!(r.code,150|151){u64::from(size[0].max(size[1]))*48}else{0};
                    scratch=scratch.max((count+1)*u64::from(EDGE).pow(2)*stride+line+pages*8);
                }
                if matches!(r.code,174|183|186|187){
                    let stride=match r.code{186=>12,187=>24,_=>8};
                    let area=u64::from(size[0].min(2020))*u64::from(size[1].min(2020));
                    let block=u64::from(size[0].min(512))*u64::from(size[1].min(512));
                    scratch=scratch.max((count+1)*u64::from(EDGE).pow(2)*stride+pages*8+area*8+block*40);
                }
                if matches!(r.code,18|19|24|26|31|38|39|63|64|66..=68|90..=111|113|117|141..=143|147|152|160){
                    let area=u64::from(size[0].min(1300))*u64::from(size[1].min(1300));
                    scratch=scratch.max(area*16+2*1024*1024);
                }
            }
        }
        let masks:u64=self.steps.iter().flat_map(|s|s.mask.iter().chain(s.depth.iter()))
            .map(|m|if matches!(m,Mask::Coverage(_)|Mask::Luma(_)){m.pages() as u64}else{0}).sum();
        let extra=if quality!=Quality::Final{pages*5}else if self.visible||self.target_mask{pages}else{0};
        count=count.saturating_mul(if spatial{3}else{2}).saturating_add(extra);
        if self.output.editable()&&quality==Quality::Final{count=count.saturating_add(masks)}
        usize::try_from(count.saturating_mul(tiles::BYTES as u64).saturating_add((4<<20)+scratch)).map_err(|_|MEMORY.into())
    }
}

pub struct Prepared{
    layer:LayerId,target_mask:bool,output:Output,
    visible:bool,result:Tiles,stack:Option<Stack>,label:String,copy_visual:bool,prior_mask:bool,
}
impl Prepared{
    pub fn label(&self)->&str{&self.label}
    pub fn apply(self,d:&mut Document)->Result<(),String>{
        if d.active!=self.layer||d.edit_mask!=self.prior_mask{return Err(CHANGED.into())}
        if self.stack.is_none(){return self.apply_to(d)}
        // Saving an editable stack can still fail after rendering, e.g. if
        // another layer shares its old surfaces and no more planes fit.
        // Keep the original layer, visibility and focus until it succeeds.
        let mut next=d.clone();
        self.apply_to(&mut next)?;
        *d=next;
        Ok(())
    }
    fn apply_to(self,d:&mut Document)->Result<(),String>{
        if self.output.new_layer(){
            if d.layers.len()>=MAX_LAYERS{return Err("图层数量达到上限".into())}
            let id=d.next_id();
            let mut l=Layer::empty(id,&self.label);
            if self.copy_visual{
                let base=d.active_layer();
                l.name=format!("{} · {}",base.name,self.label);
                l.opacity=base.opacity;l.fill_opacity=base.fill_opacity;l.blend=base.blend;l.clip=base.clip;
                l.mask=base.mask.clone();l.mask_density=base.mask_density;l.mask_default=base.mask_default;
                l.mask_enabled=base.mask_enabled;l.mask_linked=base.mask_linked;l.tag=base.tag;
                d.active_mut().visible=false;
            }
            l.pixels=self.result;
            let index=if self.visible{d.layers.len()}else{
                l.parent=d.active_layer().parent;
                d.active_index().ok_or(CHANGED)?+1
            };
            d.layers.insert(index,l);d.active=id;d.edit_mask=false;
        }else{
            if !d.editable(d.active)||!self.target_mask&&d.active_layer().lock_pixels{return Err(LOCKED.into())}
            if self.target_mask{
                d.active_mut().mask=Some(self.result);
                d.active_mut().mask_default=0;
            }else{
                d.active_mut().pixels=self.result;
            }
        }
        if let Some(stack)=self.stack{let id=d.active;stack.store(d,id)?}
        d.validate()
    }
}
pub fn render(d:&Document,job:&Job,budget:usize,ctx:&Context)->Result<Prepared,String>{
    ctx.checkpoint()?;
    if job.working_bytes(d,Quality::Final)?>budget{return Err(MEMORY.into())}
    let original=render::source(d,job,ctx)?;
    let mut result=original.clone();
    let mut steps=job.steps.clone();
    for step in &mut steps{
        ctx.checkpoint()?;
        if job.output.editable()&&let Op::Liquify(model)=&step.op&&model.grid().is_some(){
            step.op=Op::Liquify(model.seal()?.into());
        }
        result=render::run(&result,d.dimensions(),d.depth,step,1.,d.selection.as_ref(),ctx)?;
    }
    if job.target_mask&&!job.output.new_layer(){result=render::pack_alpha(&result,d.dimensions(),ctx)?}
    let copy_visual=job.steps.len()==1&&matches!(job.steps[0].op,Op::Matting(_));
    if copy_visual&&result.len()==original.len()&&result.iter().all(|(key,t)|original.tile(key).is_some_and(|old|std::sync::Arc::ptr_eq(old,t)||old.pixels()==t.pixels())){
        return Err("没有需要修复的边缘，图层保持不变".into())
    }
    let mut stack=job.output.editable().then(||Stack{base:original,steps,editing:false});
    if let Some(editable)=stack.as_mut(){
        for step in &mut editable.steps{
            for mask in step.mask.iter_mut().chain(step.depth.iter_mut()){
                ctx.checkpoint()?;
                if !matches!(mask,Mask::Plane(..)){*mask=Mask::Plane(mask.tiles(),mask.base())}
            }
        }
    }
    let label=job.steps.last().map_or("移除滤镜",|s|s.op.name()).to_owned();
    ctx.checkpoint()?;
    Ok(Prepared{layer:job.layer,target_mask:job.target_mask,output:job.output,visible:job.visible,result,stack,label,copy_visual,prior_mask:d.edit_mask})
}
/// Reproject an object instance while retaining its independent effects.
/// The caller authorizes the object update. Linked hidden and locked copies
/// receive fresh projections without taking focus or changing their flags.
pub fn replace_base(d:&mut Document,id:LayerId,pixels:Tiles,budget:usize,ctx:&Context)->Result<(),String>{
    ctx.checkpoint()?;
    let layer=d.layer(id).ok_or(CHANGED)?;
    if layer.group||effect::adjustment(layer)||effect::editing(layer){return Err("该图层暂时不能更新关联原稿".into())}
    let [cols,rows]=d.dimensions().map(|n|n.div_ceil(EDGE));
    if pixels.iter().any(|([x,y],_)|x>=cols||y>=rows){return Err("关联原稿像素超出画布".into())}
    let Some(mut stack)=Stack::read(d,id)? else{
        d.layer_mut(id).ok_or(CHANGED)?.pixels=pixels;return Ok(())
    };
    if stack.editing{return Err("请先完成原图编辑".into())}
    stack.base=pixels;
    let job=Job{layer:id,target_mask:false,visible:false,output:Output::Stack,steps:stack.steps.clone(),source:stack.base.clone()};
    if job.estimate(d,Quality::Final)?>budget{return Err(MEMORY.into())}
    let mut result=stack.base.clone();
    for step in &stack.steps{
        ctx.checkpoint()?;
        let area=match step.mask.as_ref().filter(|_|step.mask_enabled){Some(Mask::Coverage(v))=>Some(v),_=>None};
        result=render::run(&result,d.dimensions(),d.depth,step,1.,area,ctx)?;
    }
    ctx.checkpoint()?;
    if layer.metadata.contains_key(effect::STACK){
        d.planes.insert(effect::source_key(id),stack.base);
    }else{
        let mut next=d.clone();
        stack.store(&mut next,id)?;
        *d=next;
    }
    d.layer_mut(id).ok_or(CHANGED)?.pixels=result;
    Ok(())
}
pub fn edit_source(d:&mut Document)->Result<(),String>{
    let l=d.active_layer();
    if l.lock_pixels||!d.editable(l.id)||d.edit_mask{return Err(LOCKED.into())}
    if effect::smart(l)||effect::vector(l)||effect::gradient(l){return Err("请使用对象的编辑内容命令修改原稿".into())}
    let mut stack=Stack::read(d,l.id)?.ok_or("此图层没有可编辑滤镜")?;
    if stack.editing{return Err("正在编辑滤镜原图".into())}
    stack.editing=true;
    let id=l.id;
    stack.store(d,id)?;
    d.active_mut().pixels=stack.base;
    Ok(())
}
pub fn bake(d:&mut Document)->Result<(),String>{
    let l=d.active_layer();
    if !d.editable(l.id)||l.lock_pixels||d.edit_mask||effect::editing(l){return Err(LOCKED.into())}
    if !effect::has_stack(l){return Err("此图层没有滤镜组".into())}
    let id=l.id;
    stack::clear(d,id)
}
#[cfg(test)]
mod tests;
