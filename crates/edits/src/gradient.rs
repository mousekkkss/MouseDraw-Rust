//! Publish a fill only after its pattern, selection, tiles and (when
//! present) non-destructive filter stack have all been computed.
use super::*;
use mousedraw_canvas::effect;
use mousedraw_fill::{self as fill,Spec,Material};
#[cfg(test)]mod tests;

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,serde::Serialize,serde::Deserialize)]
pub enum Destination{#[default]Pixels,Layer,Edit}
#[derive(Clone,Debug,PartialEq,serde::Serialize,serde::Deserialize)]
pub struct Recipe{
    pub spec:Spec,pub destination:Destination,pub opacity:u16,pub blend:Blend,pub clip:bool,
}
impl Recipe{
    pub fn new(spec:Spec)->Self{Self{spec,destination:Destination::Layer,opacity:FULL,blend:Blend::Normal,clip:false}}
    pub fn existing(l:&Layer)->Result<Self>{
        Ok(Self{spec:fill::open(l)?,destination:Destination::Edit,opacity:l.opacity,blend:l.blend,clip:l.clip})
    }
    pub fn title(&self)->String{
        match self.destination{
            Destination::Pixels=>if self.spec.fill.is_some(){self.spec.title().into()}else{"渐变".into()},
            Destination::Edit=>format!("编辑{}",self.spec.title()),
            Destination::Layer=>format!("新建{}图层",self.spec.title()),
        }
    }
    pub fn check(&self,doc:&Document)->Result<()>{
        let l=doc.active_layer();
        if self.destination==Destination::Pixels{
            if self.opacity==0{return Err("不透明度为零".into());}
            return writeable(doc);
        }
        if doc.ancestors(l.id).any(|l|l.locked||!l.visible){return Err("请先显示并解锁所在图层组".into());}
        if self.destination==Destination::Edit{
            if l.group||l.locked||!l.visible||l.lock_pixels||effect::editing(l){return Err("请先显示并解锁填充图层或结束原图编辑".into());}
            let old=fill::open(l)?;
            if l.lock_position&&(old.start!=self.spec.start||old.end!=self.spec.end||old.axis!=self.spec.axis||old.perspective!=self.spec.perspective){
                return Err("请先解除填充图层的位置锁定".into());
            }
        }else if doc.layers.len()>=MAX_LAYERS{return Err("图层数量已达上限".into());}
        Ok(())
    }
}
fn mask(selection:&Selection,w:&mut Work<'_>)->Result<Tiles>{
    // The default value is stored separately. An inverted selection on a
    // 16K sheet must not allocate a plane of fully opaque pages.
    let mut out=Tiles::default();
    let base=alpha(selection.base());
    let [width,height]=selection.size();
    for (key,page) in selection.iter(){
        let mut values=None;
        let end_x=(width-key[0]*EDGE).min(EDGE)as usize;
        let end_y=(height-key[1]*EDGE).min(EDGE)as usize;
        for y in 0..end_y{
            for x in 0..end_x{
                let i=y*SIDE+x;
                if page[i]!=base[3]{
                    if values.is_none(){w.page()?;}
                    values.get_or_insert_with(||vec![base;PIXELS])[i]=alpha(page[i]);
                }
            }
        }
        if let Some(page)=values{store(&mut out,key,page,base);}
    }
    Ok(out)
}
fn pixels(doc:&mut Document,recipe:&Recipe,pattern:Option<&Tiles>,w:&mut Work<'_>)->Result<()>{
    let layer=doc.active_layer();
    let mask=doc.edit_mask;
    let target=layer.plane(mask);
    let base=if mask{alpha(layer.mask_default)}else{CLEAR};
    let locked=layer.alpha_lock&&!mask;
    let clip=doc.selection.as_ref();
    let mut output=target.clone();
    let mut changed=false;
    let mut pass=Pass{paint:Paint::Solid(CLEAR),opacity:recipe.opacity,blend:recipe.blend,preserve_alpha:locked,outside:false};
    let mut job=fill::Work::new(w.ctx,w.remaining());
    let source=fill::Source::new(&recipe.spec,pattern,doc.depth,1.,&mut job)?;
    w.reserve(w.remaining()-job.remaining())?;
    let iter:Box<dyn Iterator<Item=Coord>+'_>=if locked{
        Box::new(target.iter().map(|(key,_)|key))
    }else{pages(doc,clip,false)};
    for key in iter{
        w.checkpoint()?;
        let coverage=clip.and_then(|s|s.page(key));
        let default=clip.map_or(FULL,Selection::base);
        if coverage.is_none()&&default==0{continue;}
        let old=target.tile(key);
        let mut page:Option<Vec<Color>>=None;
        let [dx,dy]=doc.tile_size(key);
        for j in 0..dy{
            for i in 0..dx{
                let k=j as usize*SIDE+i as usize;
                let strength=mul(pass.opacity,coverage.map_or(default,|a|a[k]));
                if strength==0{continue;}
                let p=old.map_or(base,|v|v.pixel(k));
                if locked&&p[3]==0{continue;}
                let x=key[0]*EDGE+i;let y=key[1]*EDGE+j;
                pass.paint=Paint::Solid(source.pixel(x,y));
                let value=quantize(super::pixels::over(p,pass,strength,mask,x,y),doc.depth);
                if p!=value{
                    if page.is_none(){w.page()?;}
                    page.get_or_insert_with(||old.map_or_else(||vec![base;PIXELS],|t|t.read_pixels().into_owned()))[k]=value;
                }
            }
        }
        if let Some(v)=page{store(&mut output,key,v,base);changed=true;}
    }
    if !changed{return Err("所选范围内没有可修改的像素".into());}
    *doc.active_mut().plane_mut(mask)=output;
    Ok(())
}
fn unique(doc:&Document,title:&str)->String{
    let names=doc.layers.iter().map(|l|l.name.as_str()).collect::<BTreeSet<_>>();
    for i in 1..=names.len()+1{
        let name=format!("{title} {i}");
        if !names.contains(name.as_str()){return name;}
    }
    title.into()
}
pub fn apply(doc:&mut Document,recipe:&Recipe,pattern:Option<&Tiles>,w:&mut Work<'_>)->Result<()>{
    recipe.check(doc)?;
    let mut q=recipe.clone();q.spec.validate()?;
    let mut next=doc.clone();
    let mut job=fill::Work::new(w.ctx,w.remaining());
    let decoded=if pattern.is_none(){fill::pattern_tile(doc,&q.spec,&mut job)?}else{None};
    let tile=pattern.or(decoded.as_ref());
    if q.destination==Destination::Pixels{
        w.reserve(w.remaining()-job.remaining())?;
        pixels(&mut next,&q,tile,w)?;
    }else{
        if let Some(Material::Pattern(p))=&q.spec.fill&&(pattern.is_some()||p.tile.attachment.is_none()){
            fill::embed(&mut next,&mut q.spec,tile.ok_or("缺少图案素材")?,&mut job)?;
        }
        let data=fill::draw(doc.dimensions(),doc.depth,&q.spec,tile,&mut job)?;
        w.reserve(w.remaining()-job.remaining())?;
        let id=if q.destination==Destination::Layer{
            let mut layer=Layer::empty(1,unique(doc,q.spec.title()));
            if let Some(selection)=&doc.selection{
                layer.mask_default=selection.base();
                layer.mask=Some(mask(selection,w)?);
            }
            insert_layer(&mut next,layer)?
        }else{doc.active};
        let l=next.layer_mut(id).ok_or("填充图层已关闭")?;
        fill::save(l,&q.spec)?;
        l.opacity=q.opacity;l.blend=q.blend;l.clip=q.clip;l.forget_exterior(false);
        mousedraw_filters::replace_base(&mut next,id,data,w.remaining(),w.ctx)?;
        next.edit_mask=false;
    }
    w.checkpoint()?;next.validate()?;*doc=next;Ok(())
}
/// Called while remapping document planes. The recipe, never a scaled
/// copy of the last result, is the source of editable fill pixels.
pub(crate)fn reproject(original:&Document,l:&mut Layer,size:Coord,matrix:Option<[f64;9]>,layer_only:bool,w:&mut Work<'_>)->Result<bool>{
    if !effect::gradient(l){return Ok(false);}
    if effect::editing(l){return Err("请先结束滤镜原图编辑".into());}
    let mut q=fill::open(l)?;
    let fixed=layer_only&&matches!(&q.fill,Some(Material::Pattern(p)) if !p.linked);
    if !fixed{
        let m=matrix.ok_or("填充图层网格变形前请制作副本并栅格化")?;
        q.project(m)?;
        fill::save(l,&q)?;
    }
    if effect::has_stack(l){return Ok(false);}
    let mut job=fill::Work::new(w.ctx,w.remaining());
    let pattern=fill::pattern_tile(original,&q,&mut job)?;
    l.pixels=fill::draw(size,original.depth,&q,pattern.as_ref(),&mut job)?;
    w.reserve(w.remaining()-job.remaining())?;
    Ok(true)
}
/// Update only a disposable proxy. Pattern embedding and changes to old
/// attachments must happen once on commit, never during pointer movement.
pub fn preview(original:&Document,proxy:&Document,recipe:&Recipe,pattern:Option<&Tiles>,w:&mut Work<'_>)->Result<Document>{
    let mut doc=proxy.clone();
    let mut q=recipe.clone();
    q.spec.project([doc.width as f64/original.width as f64,0.,0.,0.,doc.height as f64/original.height as f64,0.,0.,0.,1.])?;
    if q.destination==Destination::Pixels{
        if let Err(e)=pixels(&mut doc,&q,pattern,w)&&e!="所选范围内没有可修改的像素"{return Err(e);}
        return Ok(doc);
    }
    let mut job=fill::Work::new(w.ctx,w.remaining());
    let mut data=fill::draw(doc.dimensions(),doc.depth,&q.spec,pattern,&mut job)?;
    w.reserve(w.remaining()-job.remaining())?;
    if q.destination==Destination::Layer{
        let mut l=Layer::empty(1,"填充预览");
        if let Some(s)=&doc.selection{
            l.mask_default=s.base();l.mask=Some(mask(s,w)?);
        }
        insert_layer(&mut doc,l)?;
    }else if effect::has_stack(original.active_layer()){
        data=mousedraw_filters::preview_base(original,original.active,data,doc.dimensions(),w.remaining(),w.ctx)?;
    }
    let l=doc.active_mut();l.blend=q.blend;l.opacity=q.opacity;l.clip=q.clip;l.pixels=data;
    Ok(doc)
}
