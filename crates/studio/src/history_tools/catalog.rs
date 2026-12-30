//! Session-only snapshots. Small captures share immutable pages. Larger
//! captures use the same bounded, single-version encoding as embedded MDS.
use super::*;

const ASSOC:&str="interchange.psd.link";
const HEAVY:&str="快照超出可用预算，请移除旧快照或提高快照内存上限";
const MAX:usize=64;
#[derive(Clone,Copy,PartialEq,Eq,Default,Debug)]
pub(super) enum Kind{#[default]Full,Merged,Layer}
impl Kind{
    pub fn name(self)->&'static str{
        match self{Self::Full=>"完整文档",Self::Merged=>"合并图层",Self::Layer=>"当前图层"}
    }
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) enum Origin{Revision(u64),Snapshot(u64)}
impl Origin{
    pub fn current(d:&Desk)->Self{Self::Revision(d.editor.revision())}
}
#[derive(Clone)]
pub(super) enum Body{
    Shared(Arc<Document>),
    Resume(FrozenDocument),
    Packed(Arc<[u8]>),
}
impl Body{
    /// A cold origin allocates a document before we start a second task
    /// such as merging, compressing or flattening it in the same worker.
    pub fn for_capture(self,cap:usize,ctx:&Work)->Result<(Document,usize)>{
        let shared=matches!(&self,Self::Shared(_));
        let doc=self.read(cap,ctx)?;
        let used=if shared{0}else{mds::document_charge(&doc,cap,ctx)?};
        Ok((doc,cap.checked_sub(used).ok_or(HEAVY)?))
    }
    pub fn read(self,cap:usize,ctx:&Work)->Result<Document>{
        ctx.checkpoint()?;
        match self{
            Self::Shared(d)=>Ok(Arc::try_unwrap(d).unwrap_or_else(|d|(*d).clone())),
            Self::Resume(data)=>data.thaw_with_limit(ctx,cap),
            Self::Packed(data)=>mds::decode_with_limit(&data,cap,ctx),
        }
    }
}
pub(super) struct Snapshot{
    pub id:u64,pub title:String,pub kind:Kind,pub size:Coord,
    pub bytes:usize,pub body:Body,pub image:egui::ColorImage,pub texture:Option<egui::TextureHandle>,
}
pub(super) struct Source{
    pub title:String,pub origin:Origin,pub ink:HistoryInk,
}
#[derive(Default)]
pub(super) struct Book{
    pub previous:Option<Arc<history::comps::Comp>>,
    pub items:Vec<Snapshot>,
    pub source:Option<Source>,
    pub collapsed:bool,
    pub scroll:Option<u64>,
    next:u64,
}
impl Book{
    pub fn used(&self)->usize{self.items.iter().map(|v|v.bytes).sum()}
    pub fn remaining(&self,max:usize)->Result<usize>{
        if self.items.len()>=MAX{return Err("最多保留 64 个快照，请先移除旧快照".into());}
        max.checked_sub(self.used()).filter(|v|*v>=4096).ok_or_else(||HEAVY.into())
    }
    pub fn add(&mut self,mut snap:Snapshot,max:usize,first:bool)->Result<()>{
        if snap.bytes>self.remaining(max)?{return Err(HEAVY.into());}
        self.next+=1;snap.id=self.next;
        if first{self.items.insert(0,snap);}else{self.items.push(snap);}
        Ok(())
    }
    pub fn default_name(&self)->String{format!("快照 {:02}",self.next+1)}
    pub fn discard(&mut self,id:u64){
        self.items.retain(|v|v.id!=id);
        if self.source.as_ref().is_some_and(|s|s.origin==Origin::Snapshot(id)){self.source=None;}
    }
    pub fn resolve(&self,d:&Desk,origin:Origin)->Result<(Body,String,Kind)>{
        match origin{
            Origin::Snapshot(id)=>{
                let snap=self.items.iter().find(|r|r.id==id).ok_or(STALE)?;
                Ok((snap.body.clone(),snap.title.clone(),snap.kind))
            }
            Origin::Revision(state)=>{
                let n=d.editor.history_index(state).ok_or(STALE)?;
                let name=d.editor.history_point(n).ok_or(STALE)?.label.to_owned();
                let body=match d.editor.history_value(state).ok_or(STALE)?{
                    HistoryValue::Live(doc)=>Body::Shared(Arc::new(doc)),
                    HistoryValue::Cold(id)=>Body::Resume(cold(d,id)?),
                };
                Ok((body,name,Kind::Full))
            }
        }
    }
}
pub(super) fn cold(d:&Desk,id:HistoryId)->Result<FrozenDocument>{
    d.resources.cold.older.get(&id).cloned().ok_or_else(||"对应的历史暂存文件当前不可用".into())
}
pub(super) fn thumbnail(d:&Document,ctx:&Work)->Result<egui::ColorImage>{
    let scale=(94./f64::from(d.width)).min(74./f64::from(d.height));
    let [w,h]=d.dimensions().map(|n|(f64::from(n)*scale).round().max(1.) as usize);
    let mut out=Vec::with_capacity(w*h*4);
    let at=|n:usize,r:usize,width:u32|((n*2+1)*width as usize/(r*2)) as u32;
    for y in 0..h{
        ctx.checkpoint()?;
        for x in 0..w{
            let c=canvas::sample(d,at(x,w,d.width),at(y,h,d.height),true);
            out.extend_from_slice(&canvas::rgba8(c));
        }
    }
    Ok(egui::ColorImage::from_rgba_unmultiplied([w,h],&out))
}
fn merged(d:&Document,budget:usize,ctx:&Work)->Result<Document>{
    let mut out=Document::new(d.width,d.height,d.depth)?;
    out.dpi=d.dpi;out.paper=d.paper;
    out.active_mut().name="合并图层".into();
    out.active_mut().pixels=io::flatten(d,false,budget,ctx)?;
    let icc=io::ICC_KEY;
    if let Some(profile)=d.assets.get(icc){out.assets.insert(icc.into(),profile.clone());}
    if let Some(settings)=d.metadata.get(mousedraw_filters::icc::SETTINGS){
        out.metadata.insert(mousedraw_filters::icc::SETTINGS.into(),settings.clone());
    }
    Ok(out)
}
pub(super) fn capture(doc:Document,name:String,kind:Kind,space:usize,cap:usize,ctx:&Work)->Result<Snapshot>{
    ctx.checkpoint()?;
    if cap<64<<10{return Err(HEAVY.into());}
    let d=match kind{
        Kind::Full=>doc,
        Kind::Merged=>merged(&doc,cap*2/3,ctx)?,
        Kind::Layer=>mousedraw_smart::isolate_layer_with_limit(&doc,doc.active,cap,ctx)?,
    };
    let size=d.dimensions();
    let image=thumbnail(&d,ctx)?;
    let keep=space.checked_sub(image.pixels.len()*8+1024).ok_or(HEAVY)?;
    let overhead=space-keep;
    let estimated=mds::document_charge(&d,keep.min(12*MIB),ctx)?;
    let (body,bytes)=if estimated<=keep.min(12*MIB){
        (Body::Shared(Arc::new(d)),estimated)
    }else{
        let materialized=if kind==Kind::Merged{mds::document_charge(&d,cap,ctx)?}else{0};
        let scratch=cap.saturating_sub(overhead).saturating_sub(materialized);
        let encoded=mds::encode_embedded_with_limit(&d,keep.min(cap/3),scratch,ctx)?;
        let bytes=encoded.len();
        (Body::Packed(encoded.into()),bytes)
    };
    ctx.checkpoint()?;
    Ok(Snapshot{id:0,title:name,kind,size,bytes:bytes+overhead,body,image,texture:None})
}
pub(super) fn source(d:&Document,layer_only:bool,name:String,origin:Origin,size:Coord,cap:usize,ctx:&Work)->Result<Source>{
    if d.dimensions()!=size{return Err("来源尺寸与当前画布不同，请选择相同尺寸的状态".into());}
    let pixels=if layer_only{
        let l=d.active_layer();
        if l.group||canvas::effect::adjustment(l){return Err("请选择有独立像素的图层作为来源".into());}
        l.pixels.clone()
    }else{io::flatten(d,false,cap,ctx)?};
    if mds::plane_charge(&pixels,cap,ctx)?>cap{return Err("画笔来源超过当前工作内存".into());}
    Ok(Source{title:name,origin,ink:HistoryInk::plain(pixels,size)})
}
pub(super) fn separate(mut doc:Document)->Document{
    doc.metadata.remove(ASSOC);
    doc.metadata.remove("mousedraw.recovery.title");
    doc
}
pub(super) fn restore(point:Document,mut host:Document,kind:Kind)->Result<Document>{
    if kind!=Kind::Layer{
        let mut d=separate(point);
        if let Some(link)=host.metadata.get(ASSOC){d.metadata.insert(ASSOC.into(),link.clone());}
        d.validate()?;return Ok(d);
    }
    if point.dimensions()!=host.dimensions()||point.depth!=host.depth{
        return Err("图层快照与当前画布的尺寸或位深不同，请由快照新建工程".into());
    }
    let id=point.active;
    let mut layer=point.active_layer().clone();
    if let Some(dest)=host.layer_mut(id){
        if dest.group{return Err("原图层已变为图层组，请由快照新建工程".into());}
        layer.clip=dest.clip;layer.link=dest.link;layer.parent=dest.parent;
        *dest=layer;
    }else{
        if host.layers.len()>=canvas::MAX_LAYERS{return Err("图层数量已达上限".into());}
        host.layers.push(layer);
    }
    let plane_prefix=canvas::effect::plane_prefix(id);
    let vector=canvas::vector_mask::key(id);
    host.planes.retain(|k,_|!k.starts_with(&plane_prefix)&&*k!=vector);
    for (k,v) in point.planes{
        if host.planes.get(&k).is_some_and(|old|!old.same(&v)){
            return Err("图层依赖的旧版通道已变化，请由快照新建工程".into());
        }
        host.planes.insert(k,v);
    }
    for (k,v) in point.assets{
        if k==io::ICC_KEY{continue;}
        if host.assets.get(&k).is_some_and(|old|!Arc::ptr_eq(old,&v)&&**old!=*v){
            return Err("该图层引用的联动素材已修改，请由快照新建工程".into());
        }
        host.assets.insert(k,v);
    }
    host.active=id;host.edit_mask=false;
    host.canonicalize()?;host.validate()?;Ok(host)
}
