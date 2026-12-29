//! Ownership rules for auxiliary images. No filter evaluation runs while a
//! brush stroke is using the document. Clones get separate keys and share pages.
use crate::{Document,Layer,LayerId};
use std::collections::BTreeSet;

pub const STACK:&str = "mousedraw.fx.stack.v1";
pub const SOURCE_EDIT:&str = "mousedraw.fx.source-edit.v1";
pub const ADJUSTMENT:&str = "mousedraw.adjustment.v1";
pub const OLD_ROW:&str="mds1.row";
const PREFIX:&str="mousedraw.fx.v1.";

pub fn plane_prefix(owner:LayerId)->String { format!("{PREFIX}{owner}.") }
pub fn source_key(owner:LayerId)->String {format!("{}source",plane_prefix(owner))}
pub fn mask_key(owner:LayerId,slot:usize)->String {format!("{}mask.{slot}",plane_prefix(owner))}
pub fn depth_key(owner:LayerId,slot:usize)->String {format!("{}depth.{slot}",plane_prefix(owner))}

fn has_legacy(l:&Layer, field:&str) -> bool {
    let Some(old)=l.metadata.get(OLD_ROW) else{return false};
    if !old.contains(field){return false}
    // Recognized rows are compact when written. Parsing also handles explicit nulls.
    serde_json::from_str::<serde_json::Value>(old).map_or(true,|row|row.get(field).is_some_and(|x|!x.is_null()))
}
pub fn has_stack(l:&Layer)->bool {
    l.metadata.contains_key(STACK)||has_legacy(l,"filterBase")
}
pub fn adjustment(l:&Layer)->bool { l.metadata.contains_key(ADJUSTMENT)||has_legacy(l,"adjustment") }
pub fn editing(l:&Layer)->bool {
    l.metadata.contains_key(STACK)&&l.metadata.get(SOURCE_EDIT).is_some_and(|s|s.as_ref()=="true")
}
pub fn protected(l:&Layer)->bool {
    adjustment(l)||(has_stack(l)&&!editing(l))
}

pub fn duplicate(d:&mut Document,old:LayerId,new:LayerId)->Result<(),String>{
    if old==new {return Err("滤镜副本必须使用新图层编号".into())}
    let before=plane_prefix(old);
    let after=plane_prefix(new);
    let copies:Vec<_>=d.planes.range(before.clone()..).take_while(|(key,_)|key.starts_with(&before))
        .map(|(key,tiles)|(format!("{after}{}",&key[before.len()..]),tiles.clone())).collect();
    if d.planes.len().saturating_add(copies.len())>4096||copies.iter().any(|(key,_)|d.planes.contains_key(key)){
        return Err("滤镜原图或蒙版数量超出工程容量，未复制图层".into())
    }
    d.planes.extend(copies);
    Ok(())
}
pub fn prune(d:&mut Document){
    if d.planes.is_empty(){return}
    let live:BTreeSet<_>=d.layers.iter().filter(|l|l.metadata.contains_key(STACK)).map(|l|l.id).collect();
    d.planes.retain(|key,_|{
        key.strip_prefix(PREFIX).and_then(|s|s.split_once('.')).and_then(|(id,_)|id.parse::<LayerId>().ok())
            .is_none_or(|id|live.contains(&id))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Depth,Tiles};
    #[test]
    fn auxiliary_pages_share_on_copy_but_do_not_dangle_on_removal(){
        let mut d=Document::new(128,128,Depth::Sixteen).unwrap();
        let mut src=Tiles::default();
        src.row_mut(0,0,128)[0]=[123,11,2,1];
        d.planes.insert(source_key(1),src);
        d.planes.insert("other.extension".into(),Tiles::default());
        d.active_mut().metadata.insert(STACK.into(),"[]".into());
        assert!(protected(d.active_layer()));
        duplicate(&mut d,1,2).unwrap();
        let mut copy=d.active_layer().clone();copy.id=2;
        d.layers.push(copy);
        assert!(d.planes[&source_key(1)].same(&d.planes[&source_key(2)]));
        d.planes.get_mut(&source_key(2)).unwrap().row_mut(0,0,128)[0][0]=56;
        assert_eq!(d.planes[&source_key(1)].pixel(0,0)[0],123);
        d.layers.remove(0);d.active=2;
        prune(&mut d);
        assert!(!d.planes.contains_key(&source_key(1)));
        assert!(d.planes.contains_key(&source_key(2))&&d.planes.contains_key("other.extension"));
        d.active_mut().metadata.insert(SOURCE_EDIT.into(),"true".into());
        assert!(editing(d.active_layer())&&!protected(d.active_layer()));
    }
}
