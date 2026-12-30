//! A previous restore may have relocated the same layer's attachment
//! or helper plane. A slot at the same typed field is only a candidate.
//! The caller checks complete bytes, coordinates, roles and occupancy.
use super::*;
use mousedraw_canvas::Layer;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Hints{
    pub assets:BTreeMap<usize,usize>,
    pub planes:BTreeMap<usize,usize>,
}

fn remember(out:&mut BTreeMap<usize,usize>,left:&Value,right:&Value,limit:usize){
    let (Ok(old),Ok(now))=(count(left),count(right))else{return;};
    if old!=now&&old<limit&&now<limit{out.entry(old).or_insert(now);}
}
impl Hints{
    pub(super) fn snapshot(src:&Layer,host:&Document,cap:usize,ctx:&Context)->Result<Self>{
        ctx.checkpoint()?;
        let mut out=Self::default();
        let Some(before)=src.metadata.get(manifest::ROW)else{return Ok(out);};
        let Some(current)=host.layer(src.id).and_then(|l|l.metadata.get(manifest::ROW))else{return Ok(out);};
        if Arc::ptr_eq(before,current){return Ok(out);}
        let mut b=Budget(cap);
        let first=directory::parse_json(before.as_bytes(),&mut b)?;
        let second=directory::parse_json(current.as_bytes(),&mut b)?;
        for path in ["/smart/attachment","/smart/develop/attachment","/gradient/fill/tile/attachment"]{
            if let (Some(left),Some(right))=(first.pointer(path),second.pointer(path)){
                remember(&mut out.assets,left,right,2048);
            }
        }
        for path in ["/smart/source","/filterBase","/warpSelection","/image","/mask"]{
            if let (Some(left),Some(right))=(first.pointer(path),second.pointer(path)){
                remember(&mut out.planes,left,right,1024);
            }
        }
        if let (Some(a),Some(b))=(first["filters"].as_array(),second["filters"].as_array()){
            for (i,(left,right)) in a.iter().zip(b).enumerate(){
                if i%128==0{ctx.checkpoint()?;}
                for k in ["mask","depthMap"]{
                    remember(&mut out.planes,&left[k],&right[k],1024);
                }
            }
        }
        Ok(out)
    }
}
