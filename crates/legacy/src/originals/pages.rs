//! Bound comparison work by logical references plus distinct page pairs.
//! Both planes are immutably borrowed for the duration of the comparison.
//! No address, content digest or success is retained across calls.
use super::*;
use mousedraw_canvas::{Tiles,tiles};
use std::collections::BTreeSet;

/// Compare every coordinate and all RGBA16 components, including colors
/// under an alpha of zero. Decoding a packed snapshot gives fresh Arcs even
/// if it contains the exact same immutable pages as the live document.
pub fn planes_equal(a:&Tiles,b:&Tiles,remaining:&mut usize,ctx:&Context)->Result<bool>{
    ctx.checkpoint()?;
    if a.same(b){return Ok(true);}
    if a.len()!=b.len(){return Ok(false);}
    let mut checked=BTreeSet::new();
    for (i,((x,p),(y,q))) in a.iter().zip(b.iter()).enumerate(){
        if i%128==0{ctx.checkpoint()?;}
        *remaining=remaining.checked_sub(512).ok_or(BUDGET)?;
        if x!=y{return Ok(false);}
        if Arc::ptr_eq(p,q){continue;}
        let pair=(Arc::as_ptr(p),Arc::as_ptr(q));
        if checked.insert(pair){
            *remaining=remaining.checked_sub(tiles::BYTES).ok_or(BUDGET)?;
            if (0..tiles::SIDE).any(|row|p.row(row)!=q.row(row)){return Ok(false);}
        }
    }
    ctx.checkpoint()?;
    Ok(true)
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn repeated()->Tiles{
        let mut plane=Tiles::default();
        plane.row_mut(0,0,16384)[0]=[991,245,4017,0];
        let page=plane.tile([0,0]).unwrap().clone();
        for i in 1..16384{plane.set([i%128,i/128],Some(page.clone()));}
        plane
    }

    #[test]
    fn comparison_and_legacy_export_leave_an_invisible_layer_compressed(){
        use mousedraw_canvas::{Depth,Layer};
        let ctx=Context::standalone();
        let mut d=Document::new(210,17,Depth::Sixteen).unwrap();
        let mut hidden=Layer::empty(2,"Stored");
        hidden.visible=false;
        hidden.pixels.row_mut(2,3,210)[0]=[245,16,571,0];
        hidden.pixels.row_mut(5,8,210)[0]=[1,2,3,65535];
        let raw=hidden.pixels.clone();
        let compact=Arc::new(raw.tile([0,0]).unwrap().compact_rows().unwrap());
        let cold=compact.buffer_bytes();
        assert!(cold<tiles::BYTES);
        hidden.pixels.set([0,0],Some(compact.clone()));
        assert!(planes_equal(&raw,&hidden.pixels,&mut (1<<20),&ctx).unwrap());
        assert_eq!(compact.buffer_bytes(),cold);
        d.layers.push(hidden);
        let dir=tempfile::tempdir().unwrap();
        let file=dir.path().join("hidden.mds");
        crate::write(&file,&d,&[],&ctx).unwrap();
        assert_eq!(compact.buffer_bytes(),cold);
        let reopened=crate::read(&file,false,64<<20,&ctx).unwrap().doc;
        let restored=reopened.layers.iter().find(|l|l.name=="Stored").unwrap();
        assert!(!restored.visible);
        assert_eq!(restored.pixels.pixel(2,3),[245,16,571,0]);
    }

    #[test]
    fn cold_and_live_16k_coverages_compare_once_per_pair_and_charge_every_coordinate(){
        let live=repeated();
        let mut cold=repeated();
        let ctx=Context::standalone();
        let cost=16384*512+tiles::BYTES;
        let mut free=cost;
        assert!(planes_equal(&live,&cold,&mut free,&ctx).unwrap());
        assert_eq!(free,0);
        assert!(planes_equal(&live,&cold,&mut (cost-1),&ctx).is_err());
        cold.row_mut(127*128,127*128,16384)[0][1]^=1;
        assert!(!planes_equal(&live,&cold,&mut (cost+tiles::BYTES),&ctx).unwrap());
        assert!(!planes_equal(&cold,&live,&mut (cost+tiles::BYTES),&ctx).unwrap());
        let stopped=Context::from_stop(Arc::new(AtomicBool::new(true)));
        assert!(planes_equal(&live,&live,&mut free,&stopped).is_err());
    }
    #[test]
    fn identical_pages_do_not_hide_different_coordinates(){
        let mut one=Tiles::default();
        one.row_mut(0,0,256)[0]=[1,2,3,4];
        let mut two=Tiles::default();
        two.set([1,0],one.tile([0,0]).cloned());
        let mut budget=512;
        assert!(!planes_equal(&one,&two,&mut budget,&Context::standalone()).unwrap());
    }
}
