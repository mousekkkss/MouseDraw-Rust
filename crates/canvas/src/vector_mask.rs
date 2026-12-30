//! Render cache for editable vector masks. Paths own the control points and
//! rasterize density, inversion and feather into an independent A16 plane.
//! The user's hand-painted mask stays editable and is never overwritten.
use crate::{Color, Document, Layer, LayerId, Selection, Tile, Tiles, tiles, mul};
use std::sync::Arc;
const PREFIX:&str="mousedraw.vector.coverage.";
pub const BASE:&str="mousedraw.vector.base";
pub fn key(id:LayerId)->String{format!("{PREFIX}{id}")}

pub fn set(d:&mut Document,id:LayerId,value:Option<&Selection>)->Result<(),String>{
    if value.is_some_and(|s|s.size()!=d.dimensions()){
        return Err("矢量蒙版尺寸与画布不一致".into());
    }
    let row=d.layer_mut(id).ok_or("找不到矢量蒙版对应的图层")?;
    if let Some(s)=value{
        let mut plane=Tiles::default();
        let base=s.base();
        for (coord,coverage) in s.iter(){
            if coverage.iter().all(|&a|a==base){continue;}
            let block=coverage.iter().map(|&a|[0,0,0,a]).collect();
            plane.set(coord,Tile::from_pixels(block).map(Arc::new));
        }
        row.metadata.insert(BASE.into(),base.to_string().into());
        d.planes.insert(key(id),plane);
    }else{
        row.metadata.remove(BASE);
        d.planes.remove(&key(id));
    }
    Ok(())
}

pub fn for_layer<'a>(d:&'a Document,l:&Layer)->Option<(&'a Tiles,u16)>{
    let base=l.metadata.get(BASE)?.parse().ok()?;
    Some((d.planes.get(&key(l.id))?,base))
}
pub fn get(d:&Document,id:LayerId)->Option<(&Tiles,u16)>{
    for_layer(d,d.layer(id)?)
}
pub fn base_for(d:&Document,name:&str)->Color{
    let a=name.strip_prefix(PREFIX).and_then(|id|id.parse().ok())
        .and_then(|id|d.layer(id)).and_then(|l|l.metadata.get(BASE))
        .and_then(|s|s.parse().ok()).unwrap_or_default();
    [0,0,0,a]
}
/// Combined raster and vector opacity prior to layer opacity and clipping.
pub fn weight(d:&Document,l:&Layer,x:u32,y:u32)->u16{
    let raster=l.mask_weight_at(d.dimensions(),x,y);
    if let Some((plane,base))=for_layer(d,l){
        let vector=plane.tile(tiles::coord(x,y)).map_or(base,|p|p.span(tiles::offset(x,y), 1)[0][3]);
        mul(raster,vector)
    }else{raster}
}
pub fn duplicate(d:&mut Document,old:LayerId,new:LayerId){
    if let Some((p,_))=get(d,old){
        d.planes.insert(key(new),p.clone());
    }
}
pub fn prune(d:&mut Document){
    let layers=&d.layers;
    d.planes.retain(|name,_|name.strip_prefix(PREFIX).is_none_or(|s|s.parse::<LayerId>().is_ok_and(|id|
        layers.iter().any(|l|l.id==id&&l.metadata.contains_key(BASE)))));
}

#[cfg(test)]
mod tests{
    use super::*;
    use crate::{Depth,Editor,flatten_tile,sample,CLEAR};
    #[test]
    fn independent_masks_compose_copy_and_undo(){
        let mut d=Document::new(260,17,Depth::Sixteen).unwrap();
        let ink=[444,2222,1234,65535];
        for x in [127,128,256]{d.active_mut().pixels.row_mut(x,3,260)[0]=ink;}
        let mut a=Selection::new(d.dimensions(),50000);
        a.row_mut(127,3)[0]=12345;
        a.install_mask(d.active_mut());
        d.active_mut().mask_density=32768;
        let mut v=Selection::new(d.dimensions(),23456);
        v.row_mut(127,3)[0]=30001;
        v.row_mut(128,3)[0]=0;
        set(&mut d,1,Some(&v)).unwrap();
        assert_eq!(get(&d,1).unwrap().0.len(),2);
        for x in [127,128,256]{
            let a=mul(d.active_layer().mask_weight(x,3),v.value(x,3));
            assert_eq!(sample(&d,x,3,false)[3],a);
            assert_eq!(flatten_tile(&d,tiles::coord(x,3),false)[tiles::offset(x,3)][3],a);
        }
        assert_eq!(sample(&d,128,3,false),CLEAR);
        let mut e=Editor::new(d);
        e.duplicate_layer().unwrap();
        let id=e.doc().active;
        assert!(get(e.doc(),id).unwrap().0.same(get(e.doc(),1).unwrap().0));
        e.edit("停用矢量蒙版",|d|set(d,id,None)).unwrap();
        assert!(get(e.doc(),id).is_none());
        assert!(e.doc().active_layer().mask.is_some());
        assert_ne!(sample(e.doc(),128,3,false),CLEAR);
        assert!(e.undo());
        assert_eq!(sample(e.doc(),128,3,false),CLEAR);
        e.remove_layer().unwrap();
        assert!(!e.doc().planes.contains_key(&key(id)));
        assert!(get(e.doc(),1).is_some());
    }
    #[test]
    fn pass_folder_and_live_correction_respect_vector_coverage(){
        let mut d=Document::new(5,3,Depth::Sixteen).unwrap();
        let ink=[131,201,199,65535];
        d.active_mut().pixels.row_mut(0,0,5).fill(ink);
        d.active_mut().parent=Some(3);
        let mut l=Layer::empty(2,"反相");
        l.parent=Some(3);
        crate::effect::set_adjustment(&mut l,&mousedraw_tone::Adjustment::new(83,[0;3],[255;3]).unwrap()).unwrap();
        let mut g=Layer::empty(3,"组");
        g.group=true;g.passthrough=true;
        d.layers.extend([l,g]);
        let a=Selection::rectangle(d.dimensions(),[0,0],[2,3]);
        let b=Selection::rectangle(d.dimensions(),[0,0],[3,3]);
        set(&mut d,2,Some(&a)).unwrap();
        set(&mut d,3,Some(&b)).unwrap();
        assert_eq!(sample(&d,0,0,false),[!ink[0],!ink[1],!ink[2],65535]);
        assert_eq!(sample(&d,2,0,false),ink);
        assert_eq!(sample(&d,3,0,false),CLEAR);
        assert!(set(&mut d,2,Some(&Selection::new([8,8],0))).is_err());
    }
}
