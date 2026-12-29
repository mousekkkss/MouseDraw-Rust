//! A display transform is a separate cache, never part of a raster layer.
//! The red axis is contiguous. Alpha in the table is always fully opaque.
use super::{Document,Filters};
use std::sync::Arc;
type Lut=Arc<[[u16;4]]>;
const SIDE:usize=33;
const ASSIGNED:&str="color.icc";
const TARGET:&str="color.proof.icc";
const SETTINGS:&str="mousedraw.color.v1";
#[derive(Clone,Default)]
pub(super) struct DisplayCache{
    source:Option<Arc<[u8]>>,proof:Option<Arc<[u8]>>,settings:Option<Arc<str>>,table:Option<Lut>
}
fn same<T:?Sized>(a:Option<&Arc<T>>,b:Option<&Arc<T>>)->bool{
    match (a,b){(Some(x),Some(y))=>Arc::ptr_eq(x,y),(None,None)=>true,_=>false}
}
impl DisplayCache{
    fn matches(&self,d:&Document)->bool{
        same(self.source.as_ref(),d.assets.get(ASSIGNED))&&same(self.proof.as_ref(),d.assets.get(TARGET))
            &&same(self.settings.as_ref(),d.metadata.get(SETTINGS))
    }
    fn new(d:&Document,table:Option<Lut>)->Self{
        Self{source:d.assets.get(ASSIGNED).cloned(),proof:d.assets.get(TARGET).cloned(),settings:d.metadata.get(SETTINGS).cloned(),table}
    }
}
fn lattice(transform:impl Fn([u16;3])->[u16;3])->Lut{
    (0..SIDE.pow(3)).map(|i|{
        let q=[i%SIDE,i/SIDE%SIDE,i/(SIDE*SIDE)].map(|x|((x*65535+16)/32) as u16);
        let [r,g,b]=transform(q);[r,g,b,65535]
    }).collect::<Vec<_>>().into()
}
impl Filters{
    pub fn display_lut(&self,doc:&Document)->Option<Lut>{
        if self.display.matches(doc){self.display.table.clone()}else{None}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    use mousedraw_canvas::Depth;
    #[test]
    fn display_lut_is_red_fastest_and_never_changes_alpha_or_source(){
        let mut d=Document::new(2,1,Depth::Sixteen).unwrap();
        d.active_mut().pixels.row_mut(0,0,2)[0]=[103,204,305,406];
        let mut f=Filters::default();
        let toy=lattice(|[r,g,b]|[65535-r,b,g]);
        f.display=DisplayCache::new(&d,Some(toy.clone()));
        let map=f.display_lut(&d).unwrap();
        assert_eq!(map.len(),35937);
        assert_eq!(map[32],[0,0,0,65535]);
        assert_eq!(map[32*33],[65535,0,65535,65535]);
        assert_eq!(map[32*33*33],[65535,65535,0,65535]);
        assert!(map.iter().all(|p|p[3]==65535));
        assert_eq!(d.active_layer().pixels.pixel(0,0),[103,204,305,406]);
        d.metadata.insert(SETTINGS.into(),"{}".into());
        assert!(f.display_lut(&d).is_none());
    }
}
