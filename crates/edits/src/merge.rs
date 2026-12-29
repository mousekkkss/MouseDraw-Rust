use super::*;

#[derive(Clone,Copy,PartialEq,Eq)]
pub enum Merge{Visible,StampVisible,StampSelection,Selected,Flatten,Clipping}
fn clipping_members(doc:&Document)->Result<BTreeSet<LayerId>>{
    let mut base=None;
    let mut list=BTreeSet::new();
    for l in doc.layers.iter().filter(|l|l.parent==doc.active_layer().parent){
        if !l.clip{
            if list.contains(&doc.active){break;}
            list.clear();
            base=Some(l.id);
        }
        if base.is_some(){list.insert(l.id);}
    }
    if list.len()<2||!list.contains(&doc.active){return Err("当前层不在剪贴组中".into());}
    Ok(list)
}
fn requested(doc:&Document,ids:&[LayerId])->BTreeSet<LayerId>{
    let roots:BTreeSet<_>=ids.iter().copied().collect();
    let mut set=roots.clone();
    for l in &doc.layers{
        if doc.ancestors(l.id).any(|p|roots.contains(&p.id)){set.insert(l.id);}
        if roots.contains(&l.id){set.extend(doc.ancestors(l.id).map(|p|p.id));}
    }
    set
}
fn validate_bases(d:&Document)->Result<()>{
    let mut parents=BTreeSet::new();
    for layer in &d.layers {
        if parents.insert(layer.parent)&&layer.clip{return Err("操作会使部分剪贴图层失去底图".into());}
    }
    Ok(())
}
pub fn combine(doc:&mut Document,how:Merge,ids:&[LayerId],work:&mut Work<'_>)->Result<LayerId>{
    let whole=matches!(how,Merge::Visible|Merge::Flatten|Merge::StampVisible);
    let stamp=matches!(how,Merge::StampVisible|Merge::StampSelection);
    let flat=how==Merge::Flatten;
    let clipped=how==Merge::Clipping;
    let mut view=doc.clone();
    let mut parent=None;
    let mut collapsed=BTreeSet::new();
    if !whole{
        let keys=if clipped{clipping_members(doc)?}else{
            if ids.is_empty(){return Err("未选中图层".into());}
            ids.iter().copied().collect()
        };
        let include=requested(doc,&keys.iter().copied().collect::<Vec<_>>());
        if !stamp {
            let first=doc.layers.iter().find(|l|keys.contains(&l.id)).ok_or("未找到选中图层")?;
            parent=first.parent;
            if keys.iter().any(|&id|doc.layer(id).is_none_or(|l|l.parent!=parent)){
                return Err("合并时请选择同一组的图层".into());
            }
            let mut end=false;
            let mut started=false;
            for layer in doc.layers.iter().filter(|l|l.parent==parent){
                if keys.contains(&layer.id){
                    if end{return Err("不连续的图层请先盖印所选图层".into());}
                    started=true;
                }else if started{end=true;}
            }
            for l in &doc.layers{
                if keys.contains(&l.id)||doc.ancestors(l.id).any(|p|keys.contains(&p.id)){
                    collapsed.insert(l.id);
                }
            }
            view.layers.retain(|l|collapsed.contains(&l.id));
            for layer in &mut view.layers{
                if layer.parent==parent{layer.parent=None;}
            }
        }else{
            view.layers.retain(|l|include.contains(&l.id));
        }
    }else if !stamp{
        for layer in &doc.layers{
            if flat||doc.effective_visible(layer.id){collapsed.insert(layer.id);}
        }
        if !flat{
            // Preserve hidden branches and ancestors required to keep them hidden.
            for layer in &doc.layers{
                if !collapsed.contains(&layer.id){
                    for group in doc.ancestors(layer.id){collapsed.remove(&group.id);}
                }
            }
        }
    }
    if !flat && !view.layers.iter().any(|l|!l.group&&view.effective_visible(l.id)){
        return Err("没有可以合成的可见图层".into());
    }
    if !stamp && doc.layers.iter().any(|l|collapsed.contains(&l.id)&&l.locked){
        return Err("待合并的图层中包含锁定图层，请先解锁或改用盖印".into());
    }
    if stamp&&doc.layers.len()>=MAX_LAYERS{return Err("图层数量已达上限".into());}
    validate_bases(&view)?;
    let mut layer=Layer::empty(doc.next_id(),match how{
        Merge::Flatten=>"背景",Merge::Clipping=>"合并剪贴蒙版",Merge::Visible=>"合并可见图层",
        Merge::StampVisible=>"盖印可见图层",Merge::Selected=>"合并图层",Merge::StampSelection=>"盖印所选图层",
    });
    layer.parent=parent;
    let keys=view.content_coords();
    let mut paper:Option<Arc<Tile>>=None;
    if flat && view.paper.is_none(){view.paper=Some([FULL;4]);}
    let mut render=|key:Coord,empty:bool|->Result<()>{
        work.checkpoint()?;
        if flat&&empty&&doc.tile_size(key)==[EDGE,EDGE]{
            if paper.is_none(){
                work.page()?;
                paper=Tile::from_pixels(vec![quantize(view.paper.unwrap_or([FULL;4]),doc.depth);PIXELS]).map(Arc::new);
            }
            work.reserve(96)?;
            layer.pixels.set(key,paper.clone());
            return Ok(());
        }
        work.page()?;
        let mut block=flatten_tile(&view,key,flat);
        if doc.depth==Depth::Eight{for v in &mut block{*v=quantize(*v,doc.depth);}}
        store(&mut layer.pixels,key,block,CLEAR);
        Ok(())
    };
    if flat{
        for key in super::keys(view.dimensions()){render(key,!keys.contains(&key))?;}
    }else{for key in keys{render(key,false)?;}}
    let mut next=doc.clone();
    let pos=if stamp{
        if whole{doc.layers.len()}else{
            let i=doc.active_index().ok_or("图层不存在")?;
            layer.parent=doc.layers[i].parent;
            i+1
        }
    }else{
        let first=doc.layers.iter().position(|l|collapsed.contains(&l.id)).ok_or("未找到可合并的内容")?;
        next.layers.retain(|l|!collapsed.contains(&l.id));
        first.min(next.layers.len())
    };
    next.active=layer.id;
    next.edit_mask=false;
    next.layers.insert(pos,layer);
    if flat{next.paper=None;}
    next.canonicalize()?;
    validate_bases(&next)?;
    next.validate()?;
    *doc=next;
    Ok(doc.active)
}
