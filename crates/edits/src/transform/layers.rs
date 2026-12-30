use super::*;
use super::raster::Surface;
use mousedraw_canvas::{Editor,effect,vector_mask};
fn text(layer:&mut Layer,field:&Field)->Result<()>{
    if effect::text(layer){
        let invalid="文字图层仅支持仿射变换，变形前请先制作副本并栅格化";
        let Matrix([a,b,c,d,e,f,g,h,i])=field.forward().ok_or(invalid)?;
        if g.abs()>1e-10||h.abs()>1e-10||i.abs()<1e-10{return Err(invalid.into());}
        mousedraw_typography::transform(layer,[a,d,b,e,c,f].map(|v|(v/i) as f32))?;
    }
    Ok(())
}
#[derive(Debug,Clone,Copy,Default,PartialEq,Eq)]
pub enum Scope{#[default] Layers,Mask,Selection}
#[derive(Debug,Clone,Copy)]
pub struct Options{pub scope:Scope,pub copy:bool,pub kernel:Kernel}
impl Default for Options{
    fn default()->Self{Self{scope:Scope::Layers,copy:false,kernel:Kernel::Cubic}}
}
pub fn targets(doc:&Document,selected:&[LayerId],options:Options)->Result<Vec<LayerId>>{
    if options.scope==Scope::Selection{return Ok(vec![]);}
    let mask=options.scope==Scope::Mask;
    let mut ids=BTreeSet::from([doc.active]);
    if mask&&doc.active_layer().mask.is_none(){return Err("当前层没有蒙版".into());}
    if mask&&options.copy&&doc.selection.is_none(){return Err("请选择蒙版的一部分或切换到图层缩略图".into());}
    if !mask{
        ids.extend(selected.iter().copied());
        if !options.copy && doc.selection.is_none(){
            let links:BTreeSet<_>=doc.layers.iter().filter(|l|ids.contains(&l.id)).filter_map(|l|l.link).collect();
            ids.extend(doc.layers.iter().filter(|l|l.link.is_some_and(|g|links.contains(&g))).map(|l|l.id));
        }
        for l in &doc.layers{
            if doc.ancestors(l.id).any(|p|ids.contains(&p.id)){ids.insert(l.id);}
        }
    }
    let mut order=vec![];
    for l in doc.layers.iter().filter(|l|ids.contains(&l.id)){
        if l.locked||l.lock_position||doc.ancestors(l.id).any(|p|p.locked||p.lock_position){
            return Err("图层位置已锁定，请先解锁".into());
        }
        if !mask&&doc.selection.is_some()&&(l.lock_pixels||l.alpha_lock||l.group||effect::protected(l)){
            return Err("请使用未锁定的像素层进行局部变换".into());
        }
        order.push(l.id);
    }
    if order.len()!=ids.len(){return Err("图层已发生变化，请重新选择".into());}
    Ok(order)
}
pub fn range(doc:&Document,selected:&[LayerId],options:Options,w:&Work<'_>)->Result<Bounds>{
    let ids=targets(doc,selected,options)?;
    if let Some(s)=&doc.selection{
        return s.bounds().map(|v|v.map(f64::from)).ok_or("选区为空".into());
    }
    if options.scope==Scope::Selection{return Err("请先建立选区".into());}
    if options.scope==Scope::Mask&&doc.active_layer().mask_default!=0{return Ok(canvas(doc.dimensions()));}
    let mut points=Vec::new();
    for id in ids{
        let layer=doc.layer(id).ok_or("找不到待变换的图层")?;
        if let Some(b)=crate::geometry::bounds(layer.plane(options.scope==Scope::Mask),doc.dimensions(),w)?{
            points.extend(rectangle(b.map(f64::from)));
        }
    }
    if points.is_empty(){return Err("当前图层没有可变换的内容".into());}
    Ok(bbox(points))
}
fn copied(doc:&mut Document,ids:&[LayerId])->Result<Vec<LayerId>>{
    let before:BTreeSet<_>=doc.layers.iter().map(|l|l.id).collect();
    let roots:Vec<_>=ids.iter().copied().filter(|&id|!doc.ancestors(id).any(|l|ids.contains(&l.id))).collect();
    let mut active=None;
    let mut editor=Editor::new(doc.clone());
    for id in roots{
        editor.activate(id);
        editor.duplicate_layer()?;
        if id==doc.active||doc.inside(doc.active,id){active=Some(editor.doc().active);}
    }
    *doc=editor.snapshot().1;
    if let Some(id)=active{doc.active=id;}
    let mut result=Vec::new();
    for l in &mut doc.layers{
        if !before.contains(&l.id){l.link=None;result.push(l.id);}
    }
    Ok(result)
}
fn intersecting(src:&Tiles,s:&Selection)->BTreeSet<Coord>{
    src.iter().filter_map(|(k,_)|(s.base()!=0||s.page(k).is_some()).then_some(k)).collect()
}
fn transform_part(surface:Surface<'_>,selection:&Selection,after:&Selection,options:Options,depth:Depth,field:&Field,w:&mut Work<'_>)->Result<Tiles>{
    let mask=options.scope==Scope::Mask;
    let base=surface.base;
    let size=surface.size;
    let lifted=if mask{
        let mut coverage=Selection::from_alpha(size,surface.data,base[3]);
        let old=coverage.clone();
        let mut pages:BTreeSet<_>=old.iter().map(|(k,_)|k).collect();
        pages.extend(selection.iter().map(|(k,_)|k));
        coverage=Selection::new(size,mul(old.base(),selection.base()));
        for key in pages{
            w.reserve(2*PIXELS+32)?;
            let a=old.page(key);let b=selection.page(key);
            coverage.set_page(key,(0..PIXELS).map(|i|mul(a.map_or(old.base(),|a|a[i]),b.map_or(selection.base(),|b|b[i]))).collect())?;
        }
        let moved=field.transform_selection(&coverage,size,options.kernel,w)?;
        let mut out=Tiles::default();
        for (k,p) in moved.iter(){
            w.page()?;
            store(&mut out,k,p.iter().map(|&v|alpha(v)).collect(),CLEAR);
        }
        out
    }else{
        field.surface(Surface{selection:Some(selection),..surface},size,depth,options.kernel,w)?
    };
    let mut keys=if options.copy{BTreeSet::new()}else if mask&&base[3]!=0{
        pages_for_selected(size,selection)
    }else{intersecting(surface.data,selection)};
    keys.extend(lifted.iter().map(|(k,_)|k));
    if mask{keys.extend(after.iter().map(|(k,_)|k));}
    let mut result=surface.data.clone();
    for key in keys{
        w.page()?;
        let mut block=surface.data.tile(key).map_or_else(||vec![base;PIXELS],|p|p.read_pixels().into_owned());
        let a=selection.page(key);let coverage=after.page(key);let top=lifted.tile(key);
        for (i,p) in block.iter_mut().enumerate(){
            let v=if options.copy{0}else{a.map_or(selection.base(),|q|q[i])};
            let moved=top.map_or(CLEAR,|t|t.span(i,1)[0]);
            if mask{
                let old=mul(p[3],!v);
                let mix=coverage.map_or(after.base(),|q|q[i]);
                *p=alpha(mul(old,!mix).saturating_add(moved[3]));
            }else if v!=0||moved!=CLEAR{
                let mut original=*p;
                if v!=0{
                    original[3]=mul(original[3],!v);
                    if original[3]==0{original=CLEAR;}
                }
                *p=if moved[3]==0&&original==CLEAR{moved}
                    else{quantize(mousedraw_canvas::blend(original,moved,FULL,Blend::Normal),depth)};
            }
        }
        store(&mut result,key,block,base);
    }
    Ok(result)
}
fn pages_for_selected(size:Coord,s:&Selection)->BTreeSet<Coord>{
    if s.base()==0{s.iter().map(|(k,_)|k).collect()}else{keys(size).collect()}
}
fn apply_plane(data:&mut Tiles,src:Coord,dst:Coord,base:Color,depth:Depth,field:&Field,k:Kernel,w:&mut Work<'_>)->Result<()>{
    *data=field.surface(Surface{data,size:src,base,selection:None},dst,depth,k,w)?;
    Ok(())
}
pub fn apply(doc:&mut Document,selected:&[LayerId],field:&Field,options:Options,w:&mut Work<'_>)->Result<()>{
    let mut ids=targets(doc,selected,options)?;
    let size=doc.dimensions();
    let mut next=doc.clone();
    if let Some(s)=&doc.selection{
        let transformed=field.transform_selection(s,size,options.kernel,w)?;
        if options.scope!=Scope::Selection{
            for id in &ids{
                let l=next.layer_mut(*id).ok_or("图层已不存在")?;
                let mask=options.scope==Scope::Mask;
                let surface=Surface{size,data:l.plane(mask),base:if mask{alpha(l.mask_default)}else{CLEAR},selection:None};
                let pixels=transform_part(surface,s,&transformed,options,doc.depth,field,w)?;
                *l.plane_mut(mask)=pixels;
            }
        }
        next.selection=transformed.bounds().is_some().then_some(transformed);
    }else{
        if options.scope==Scope::Selection{return Err("请先建立选区".into());}
        if options.copy{ids=copied(&mut next,&ids)?;}
        if options.scope!=Scope::Mask||next.active_layer().mask_linked{
            mousedraw_paths::transform(&mut next,Some(&ids),|p|field.map_point(p))?;
            mousedraw_guides::transform(&mut next,Some(&ids),|p|field.map_point(p))?;
        }
        // A selection box only describes the visible extent. A linked mask
        // or a hidden filter source can have data far beyond that box.
        let extended=field.forward().filter(|m|m.0[6].abs()<1e-12&&m.0[7].abs()<1e-12)
            .and_then(|m|Field::mapped(canvas(size),m).ok());
        let field=extended.as_ref().unwrap_or(field);
        if field.forward().is_some(){
            let added=mousedraw_smart::comps::prepare_layers(&mut next,&ids,options.scope==Scope::Mask,w.remaining(),w.ctx)?;
            w.reserve(added)?;
        }
        let copied=options.copy.then(||next.clone());
        for id in ids{
            if let Some(matrix)=field.forward()
                &&let Some(charge)=mousedraw_smart::comps::move_for_transform(&mut next,id,matrix.0,options.scope==Scope::Mask,w.remaining(),w.ctx)?{
                w.reserve(charge)?;
                continue;
            }
            let l=next.layer_mut(id).ok_or("变换源已不存在")?;
            let mask=options.scope==Scope::Mask;
            let only_mask=mask&&!l.mask_linked;
            let smart=mousedraw_smart::is_smart(l);
            if !only_mask{
                text(l,field)?;
                l.forget_exterior(false);
                if !smart&&!crate::gradient::reproject(doc,l,size,field.forward().map(|m|m.0),true,w)?{apply_plane(&mut l.pixels,size,size,CLEAR,doc.depth,field,options.kernel,w)?;}
            }
            if l.mask_linked||mask{l.forget_exterior(true);}
            if (l.mask_linked||mask)&&let Some(m)=&mut l.mask{
                apply_plane(m,size,size,alpha(l.mask_default),Depth::Sixteen,field,options.kernel,w)?;
            }
            if !only_mask{
                if let Some((_,base))=vector_mask::get(&next,id)
                    &&!mousedraw_paths::layer_mask(next.layer(id).ok_or("图层不存在")?)?.is_some_and(|v|!v.linked)
                    &&let Some(v)=next.planes.get_mut(&vector_mask::key(id)){
                    apply_plane(v,size,size,alpha(base),Depth::Sixteen,field,options.kernel,w)?;
                }
                let prefix=effect::plane_prefix(id);
                for (_,data) in next.planes.range_mut(prefix.clone()..).take_while(|(k,_)|k.starts_with(&prefix)){
                    apply_plane(data,size,size,CLEAR,Depth::Sixteen,field,options.kernel,w)?;
                }
                if smart{
                    let matrix=field.forward().ok_or("智能对象需要先栅格化副本才能使用网格变形")?;
                    let charge=mousedraw_smart::transform(&mut next,id,matrix.0,w.remaining(),w.ctx)?;
                    w.reserve(charge)?;
                }
            }
            if let Some(matrix)=field.forward(){
                let charge=mousedraw_smart::comps::finish_transform(&mut next,copied.as_ref().unwrap_or(doc),id,
                    mask,matrix.0,w.remaining(),w.ctx)?;
                w.reserve(charge)?;
            }
        }
    }
    next.validate()?;
    w.checkpoint()?;
    *doc=next;
    Ok(())
}
/// Flatten no layers. The same inverse field maps every plane, including the
/// user selection. Rotation and perspective crops never touch the original.
pub fn remap_document(doc:&mut Document,field:&Field,size:Coord,k:Kernel,w:&mut Work<'_>)->Result<()>{
    if size.iter().any(|&v|v==0||v>MAX_SIDE){return Err("变换目标尺寸无效".into());}
    let src=doc.dimensions();
    let mut next=doc.clone();
    super::prepare_smart(&mut next,false,w)?;
    if field.forward().is_none()&&next.layers.iter().any(|l|l.metadata.keys()
        .any(|k|k.starts_with(mousedraw_canvas::history::comps::EDGE_PREFIX))){
        return Err("无法用网格变形同步画布外像素，已保留原画布".into());
    }
    mousedraw_paths::transform(&mut next,None,|p|field.map_point(p))?;
    mousedraw_guides::transform(&mut next,None,|p|field.map_point(p))?;
    mousedraw_measure::transform(&mut next,src,size,|p|field.map_point(p))?;
    if let Some(m)=field.forward()&&let Some([a,b,c,d,_,_])=mousedraw_smart::Matrix(m.0).affine(){
        mousedraw_canvas::history::comps::remap(&mut next,[a,b,c,d].map(f64::from))?;
    }
    let ratio=field.forward().and_then(|m|mousedraw_smart::Matrix(m.0).affine())
        .map_or(1.,|[a,b,c,d,_,_]|f64::from(a*d-b*c).abs().sqrt());
    mousedraw_filters::perspective::Book::project(&mut next,ratio,|p|field.map_point(p))?;
    crate::regions::transform(&mut next,size,|p|field.map_point(p))?;
    for l in &mut next.layers{
        text(l,field)?;
        if !mousedraw_smart::is_smart(l)&&!crate::gradient::reproject(doc,l,size,field.forward().map(|m|m.0),false,w)?{apply_plane(&mut l.pixels,src,size,CLEAR,doc.depth,field,k,w)?;}
        if let Some(m)=&mut l.mask{apply_plane(m,src,size,alpha(l.mask_default),Depth::Sixteen,field,k,w)?;}
    }
    for (key,p) in &mut next.planes{
        apply_plane(p,src,size,vector_mask::base_for(doc,key),Depth::Sixteen,field,k,w)?;
    }
    if let Some(v)=&mut next.selection{
        *v=field.transform_selection(v,size,k,w)?;
        if v.bounds().is_none(){next.selection=None;}
    }
    [next.width,next.height]=size;
    if let Some(m)=field.forward(){
        let charge=mousedraw_smart::comps::remap_edges(&mut next,src,m.0,w.remaining(),w.ctx)?;
        w.reserve(charge)?;
    }
    if next.layers.iter().any(mousedraw_smart::is_smart){
        let matrix=field.forward().ok_or("智能对象需要先栅格化副本才能使用网格变形")?;
        super::replace_smart(&mut next,src,matrix.0,w)?;
    }
    next.validate()?;
    w.checkpoint()?;
    *doc=next;
    Ok(())
}

#[cfg(test)]
#[test]
fn comp_position_survives_layer_transform_and_clockwise_page_turn(){
    use mousedraw_canvas::history::comps::{Book,Flags};
    use crate::geometry::{Layout,Basis};
    let ctx=Context::standalone();
    let mut work=Work::new(&ctx,64<<20);
    let mut d=Document::new(262,43,Depth::Sixteen).unwrap();
    d.active_mut().pixels.row_mut(257,17,262)[0]=[1,2,3,411];
    d.active_mut().pixels.row_mut(230,17,262)[0]=[13,43,56,0];
    let mut book=Book::default();
    let key=book.add(&mut d,"原位","",Flags::ALL).unwrap();
    book.save(&mut d).unwrap();
    let f=Field::mapped(canvas(d.dimensions()),Matrix::translation([29.,1.])).unwrap();
    apply(&mut d,&[],&f,Options::default(),&mut work).unwrap();
    Layout::turn(d.dimensions(),Basis::Clockwise).apply(&mut d,&mut work).unwrap();
    let b=Book::load(&d).unwrap();
    mousedraw_smart::comps::project(&mut d,b.find(key).unwrap(),32<<20,&ctx).unwrap();
    assert_eq!(d.active_layer().pixels.pixel(25,257),[1,2,3,411]);
    assert_eq!(d.active_layer().pixels.pixel(25,230),[13,43,56,0]);
}
