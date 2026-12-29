//! Batch changes use a single transaction, regardless of how many parent
//! and child rows are selected. Pixel maps are shared until first edit.
use super::*;
use crate::{Document,LayerId};
use std::collections::{BTreeMap,BTreeSet};
type Ids=BTreeSet<LayerId>;

fn members(d:&Document,selection:&[LayerId])->Result<Ids,String>{
    let roots:Ids=selection.iter().copied().collect();
    if roots.is_empty()||d.layers.iter().filter(|r|roots.contains(&r.id)).count()!=roots.len(){
        return Err("所选图层已发生变化".into());
    }
    let mut all=roots;
    // A valid imported tree need not have been stored in display order.
    for i in d.tree_order(true){
        let l=&d.layers[i];
        if l.parent.is_some_and(|id|all.contains(&id)){all.insert(l.id);}
    }
    Ok(all)
}
fn editable(d:&Document,ids:&Ids,moving:bool)->Result<(),String>{
    let mut locked=Ids::new();
    for i in d.tree_order(true){
        let l=&d.layers[i];
        if l.locked||moving&&l.lock_position||l.parent.is_some_and(|p|locked.contains(&p)){
            if ids.contains(&l.id){return Err("所选图层或图层组包含锁定项".into());}
            locked.insert(l.id);
        }
    }
    Ok(())
}
impl Editor{
    pub fn remove_layers(&mut self,selection:&[LayerId])->Result<(),String>{
        self.edit("删除图层",|d|{
            let all=members(d,selection)?;
            if all.len()==d.layers.len(){return Err("至少保留一个图层".into());}
            editable(d,&all,false)?;
            let index=d.layers.iter().position(|l|all.contains(&l.id)).ok_or("未选择图层")?;
            let mut released=Ids::new();
            let mut touched=BTreeSet::new();
            crate::history::comps::retire(d,&all)?;
            d.layers.retain(|l|{
                if !all.contains(&l.id){return true;}
                if let Some(link)=l.link{released.insert(link);}
                touched.insert(l.parent);
                false
            });
            for l in &mut d.layers{
                if touched.remove(&l.parent){l.clip=false;}
            }
            if !released.is_empty(){
                let mut counts=BTreeMap::new();
                for link in d.layers.iter().filter_map(|l|l.link){*counts.entry(link).or_insert(0usize)+=1;}
                for l in &mut d.layers{
                    if l.link.is_some_and(|n|released.contains(&n)&&counts.get(&n)==Some(&1)){l.link=None;}
                }
            }
            if all.contains(&d.active){d.active=d.layers[index.saturating_sub(1)].id;}
            d.canonicalize()
        })
    }

    pub fn duplicate_layers(&mut self,selection:&[LayerId])->Result<Vec<LayerId>,String>{
        let mut selected=Vec::new();
        self.edit("复制图层",|d|{
            let all=members(d,selection)?;
            if d.layers.len()+all.len()>crate::MAX_LAYERS{return Err("图层数量达到上限".into());}
            let used:Ids=d.layers.iter().map(|l|l.id).collect();
            let start=d.next_id().max(1);
            let mut available=(start..=u64::MAX).chain(1..start).filter(|id|!used.contains(id));
            let mut map=BTreeMap::new();
            let mut insert=0;
            let mut copies=Vec::with_capacity(all.len());
            for (i,l)in d.layers.iter().enumerate(){
                if !all.contains(&l.id){continue;}
                map.insert(l.id,available.next().ok_or("无法分配图层编号")?);
                insert=i+1;
                copies.push(l.clone());
            }
            for (&old,&new)in &map{
                crate::effect::duplicate(d,old,new)?;
                crate::vector_mask::duplicate(d,old,new);
            }
            for l in &mut copies{
                l.id=map[&l.id];
                if let Some(parent)=l.parent.and_then(|p|map.get(&p)){
                    l.parent=Some(*parent);
                }else{
                    l.name.push_str(" 副本");
                    l.locked=false;
                    selected.push(l.id);
                }
            }
            crate::history::comps::assign_copies(d,&mut copies)?;
            d.layers.splice(insert..insert,copies);
            d.active=*selected.last().ok_or("未找到要复制的图层")?;
            d.canonicalize()
        })?;
        Ok(selected)
    }

    pub fn move_layers(&mut self,selection:&[LayerId],delta:i32)->Result<(),String>{
        self.edit("排列图层",|d|{
            let all=members(d,selection)?;
            editable(d,&all,true)?;
            let mut targets=BTreeSet::new();
            for l in &d.layers{
                if all.contains(&l.id)&&l.parent.is_none_or(|p|!all.contains(&p)){targets.insert(l.parent);}
            }
            let mut slots=BTreeMap::<Option<LayerId>,Vec<usize>>::new();
            for (i,l) in d.layers.iter().enumerate(){
                if targets.contains(&l.parent){slots.entry(l.parent).or_default().push(i);}
            }
            let mut changed=false;
            for indexes in slots.values(){
                let mut stay=Vec::new();
                let mut moving=Vec::new();
                let mut pos=0;
                for &i in indexes{
                    if all.contains(&d.layers[i].id){
                        if moving.is_empty()||delta>0{pos=stay.len();}
                        moving.push(i);
                    }else{stay.push(i);}
                }
                let desired=(pos as i64+delta as i64).clamp(0,stay.len()as i64)as usize;
                if desired==pos{continue;}
                stay.splice(desired..desired,moving);
                if d.layers[stay[0]].clip{return Err("最下层不能是剪贴层，请先释放剪贴".into());}
                let order=stay.iter().map(|&i|d.layers[i].clone()).collect::<Vec<_>>();
                for (&i,l) in indexes.iter().zip(order){d.layers[i]=l;}
                changed=true;
            }
            if !changed{return Err("图层已在边界".into());}
            d.canonicalize()
        })
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    fn setup()->Editor{
        let mut d=Document::new(63,57,crate::Depth::Sixteen).unwrap();
        for i in 2..=5{d.layers.push(Layer::empty(i,format!("{i}")));}
        d.layers[1].pixels.row_mut(2,3,63)[0]=[123,456,789,1111];
        d.active=3;
        Editor::new(d)
    }
    fn order(e:&Editor)->Vec<u64>{e.doc().layers.iter().map(|l|l.id).collect()}
    #[test]
    fn copy_storage_and_selected_order_then_restore_as_one_step(){
        let mut e=setup();
        let selection=e.duplicate_layers(&[3,2]).unwrap();
        assert_eq!(selection,[6,7]);assert_eq!(order(&e),[1,2,3,6,7,4,5]);
        assert!(e.doc().layer(2).unwrap().pixels.same(&e.doc().layer(6).unwrap().pixels));
        e.move_layers(&selection,-1).unwrap();assert_eq!(order(&e),[1,2,6,7,3,4,5]);
        e.move_layers(&selection,i32::MAX).unwrap();assert_eq!(order(&e),[1,2,3,4,5,6,7]);
        e.remove_layers(&selection).unwrap();assert_eq!(order(&e),[1,2,3,4,5]);
        assert!(e.undo());assert_eq!(order(&e),[1,2,3,4,5,6,7]);
    }
    #[test]
    fn parent_and_child_are_one_branch_and_locked_descendants_cancel_entire_batch(){
        let mut e=setup();
        e.group_layers(&[2,3]).unwrap();
        let root=e.doc().active;
        let copy=e.duplicate_layers(&[3,root]).unwrap();
        assert_eq!(copy.len(),1);
        assert_eq!(e.doc().layers.len(),9);
        assert_eq!(e.doc().layers.iter().filter(|l|l.parent==Some(copy[0])).count(),2);
        e.edit("lock",|d|{d.layer_mut(2).unwrap().locked=true;Ok(())}).unwrap();
        let old=e.revision();
        assert!(e.remove_layers(&[root,1]).is_err());
        assert_eq!(old,e.revision());
        e.remove_layers(&copy).unwrap();
        assert_eq!(order(&e),[1,2,3,root,4,5]);
    }

    #[test]
    fn imported_order_and_fold_state_do_not_orphan_hidden_grandchildren(){
        let mut d=setup().doc().clone();
        d.layers[0].group=true;
        d.layers[0].expanded=false;
        d.layers[1].group=true;
        d.layers[1].parent=Some(1);
        d.layers[2].parent=Some(2);
        d.layers[3].parent=Some(1);
        let ids=|list:Vec<usize>|list.iter().map(|&i|d.layers[i].id).collect::<Vec<_>>();
        assert_eq!(ids(d.display_order()),[5,1]);
        assert_eq!(ids(d.tree_order(true)),[5,1,4,2,3]);
        d.layers[0].locked=true;
        let mut e=Editor::new(d);
        assert!(e.remove_layers(&[3]).is_err());
        e.edit("解除锁定",|d|{d.layers[0].locked=false;Ok(())}).unwrap();
        e.remove_layers(&[1]).unwrap();
        assert_eq!(order(&e),[5]);
    }
    #[test]
    fn selected_siblings_move_inside_each_parent_as_one_edit(){
        let mut e=setup();
        e.group_layers(&[2,3]).unwrap();
        let g=e.doc().active;
        let before=order(&e);
        e.move_layers(&[2,4],1).unwrap();
        assert_eq!(order(&e),[1,3,2,g,5,4]);
        assert!(e.undo());
        assert_eq!(order(&e),before);
        e.edit("锁定组内图层",|d|{d.layer_mut(2).unwrap().lock_position=true;Ok(())}).unwrap();
        assert!(e.move_layers(&[2,4],1).is_err());
        assert_eq!(order(&e),before);
    }
}
