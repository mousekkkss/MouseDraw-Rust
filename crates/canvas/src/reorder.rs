//! A drop is one edit, including a change of group. The vector stores
//! bottom-to-top order. A group's children follow it in the panel but are
//! stored before their parent, so absolute row deltas are not sibling deltas.
use crate::{Editor,LayerId};

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Placement {Above,Below,Inside,SwapPosition}

impl Editor {
    pub fn place_layer(&mut self,source:LayerId,target:LayerId,how:Placement)->Result<(),String>{
        if source==target{return Ok(());}
        self.edit("排列图层",|d|{
            let index=|id|d.layers.iter().position(|l|l.id==id).ok_or("找不到图层");
            let from=index(source)?;
            let to=index(target)?;
            let src=&d.layers[from];
            let dst=&d.layers[to];
            if src.locked||src.lock_position||d.ancestors(source).any(|l|l.locked||l.lock_position){
                return Err("图层位置已锁定".into());
            }
            let from_parent=src.parent;
            let into=how==Placement::Inside;
            let parent=if into {
                if !dst.group{return Err("目标不是图层组".into());}
                Some(target)
            }else{dst.parent};
            if d.inside(target,source) || parent==Some(source) {
                return Err("无法将图层组移入自身".into());
            }
            if let Some(group)=parent && (d.layer(group).is_none_or(|l|l.locked||l.lock_position)
                  ||d.ancestors(group).any(|l|l.locked||l.lock_position)){
                return Err("目标图层组已锁定".into());
            }
            let after=match how {
                Placement::Above=>true,
                Placement::Inside|Placement::Below=>false,
                Placement::SwapPosition=>from<to,
            };
            let before_index=to+usize::from(after);
            let at=before_index-usize::from(from<before_index);
            if at==from && from_parent==parent{return Err("图层已在该位置".into());}
            let mut src=d.layers.remove(from);
            src.parent=parent;
            d.layers.insert(at,src);
            if let Some(group)=parent && let Some(l)=d.layer_mut(group){l.expanded=true;}
            d.canonicalize()?;
            for parent in [from_parent,parent]{
                if d.layers.iter().find(|l|l.parent==parent).is_some_and(|l|l.clip){
                    return Err("最下层不能是剪贴层，请先释放剪贴".into());
                }
            }
            d.active=source;
            d.edit_mask=false;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::{Document,Layer,Depth};
    fn layers()->Editor{
        let mut doc=Document::new(48,60,Depth::Sixteen).unwrap();
        doc.layers=(1..=6).map(|n|Layer::empty(n,n.to_string())).collect();
        doc.active=1;
        doc.layers[3].group=true;
        doc.layers[3].expanded=true;
        doc.layers[1].parent=Some(4);
        doc.layers[2].parent=Some(4);
        Editor::new(doc)
    }
    fn order(e:&Editor)->Vec<u64>{e.doc().display_order().iter().map(|&i|e.doc().layers[i].id).collect()}
    #[test]
    fn nested_group_reorder_and_parent_change_are_single_edits(){
        let mut e=layers();
        let start=order(&e);
        assert_eq!(start,[6,5,4,3,2,1]);
        e.place_layer(6,2,Placement::Below).unwrap();
        assert_eq!(order(&e),[5,4,3,2,6,1]);
        assert_eq!(e.doc().active_layer().parent,Some(4));
        assert!(e.undo());assert_eq!(order(&e),start);
        e.place_layer(4,6,Placement::Above).unwrap();
        assert_eq!(order(&e),[4,3,2,6,5,1]);
        e.place_layer(1,4,Placement::Inside).unwrap();
        assert_eq!(order(&e),[4,1,3,2,6,5]);
        e.place_layer(4,5,Placement::SwapPosition).unwrap();
        assert_eq!(order(&e),[6,5,4,1,3,2]);
    }
    #[test]
    fn invalid_drop_never_loses_a_child_or_orphans_a_clipping_chain(){
        let mut e=layers();
        let start=order(&e);
        assert!(e.place_layer(4,2,Placement::Below).is_err());
        assert_eq!(e.revision(),0);
        e.edit("锁定",|d|{d.layer_mut(4).unwrap().locked=true;d.layer_mut(6).unwrap().clip=true;Ok(())}).unwrap();
        let rev=e.revision();
        assert!(e.place_layer(1,3,Placement::Above).is_err());
        assert!(e.place_layer(2,5,Placement::Below).is_err());
        assert!(e.place_layer(6,1,Placement::Below).is_err());
        assert_eq!(order(&e),start);
        assert_eq!(e.revision(),rev);
    }
}
