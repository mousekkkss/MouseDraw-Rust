//! Photoshop's normal-over cannot directly replace transparency. Work from
//! front to back, distributing a pixel's remaining transmission across the
//! editable masks beneath it. Only tiles touched by cutouts need scratch.
use super::*;
use std::collections::BTreeSet;

fn quantized(alpha:f64,depth:Depth)->u16{
    let a=alpha.clamp(0.,1.);
    if depth==Depth::Sixteen{(a*65535.).round()as u16}else{(a*255.).round()as u16*257}
}
pub(super) fn correct(doc:&mut Document,visible:&[(usize,bool)],w:&mut Work<'_>)->Result<()>{
    let mut keys=BTreeSet::new();
    for &(index,replace) in visible{
        if !replace||doc.layers[index].opacity==0{continue;}
        let mask=doc.layers[index].mask.as_ref().ok_or(INVALID)?;
        w.take(mask.len()*64)?;
        keys.extend(mask.iter().map(|(key,_)|key));
    }
    if keys.is_empty(){return Ok(());}
    w.take(canvas::PIXELS*size_of::<f64>())?;
    let mut transmission=vec![1.0;canvas::PIXELS];
    let mut base=Tiles::default();
    let depth=doc.depth;
    let mut changed=false;
    for key in keys{
        w.ctx.checkpoint()?;
        let [x,y]=key.map(|n|n*EDGE);
        let [cols,rows]=doc.tile_size(key);
        transmission.fill(1.);
        let mut started=false;
        for &(index,replace) in visible.iter().rev(){
            if !started&&!replace{continue;}
            let layer=&mut doc.layers[index];
            let opacity=layer.opacity as f64/65535.;
            let mask=layer.mask.as_mut().ok_or(INVALID)?;
            if mask.tile(key).is_none()||opacity==0.{continue;}
            started=true;
            for j in 0..rows{
                let color=layer.pixels.row(x,y+j,doc.width);
                let cover=mask.row_mut(x,y+j,doc.width);
                let offset=(j*EDGE)as usize;
                for k in 0..cols as usize{
                    let a=cover[k][3]as f64/65535.;
                    if a==0.{continue;}
                    let t=&mut transmission[offset+k];
                    let alpha=color[k][3]as f64/65535.;
                    if *t==1.&&(!replace||alpha==1.){continue;}
                    let fraction=opacity*a;
                    let visible=fraction*alpha;
                    let lost=if replace{fraction}else{visible};
                    let denominator=1.-*t*visible;
                    cover[k][3]=quantized(a * *t,depth);
                    *t=if denominator<=1e-14{1.}else{(*t*(1.-lost)/denominator).clamp(0.,1.)};
                    changed=true;
                }
            }
        }
        if transmission.iter().all(|n|*n>=1.){continue;}
        w.take(PAGE)?;
        for j in 0..rows{
            let m=base.row_mut_with(x,y+j,doc.width,[0,0,0,65535]);
            for (k,color) in m.iter_mut().enumerate(){
                color[3]=quantized(transmission[(j*EDGE)as usize+k],depth);
            }
        }
    }
    if !base.is_empty(){
        doc.layers[0].mask_default=65535;
        doc.layers[0].mask=Some(base);
    }
    if changed{w.warn("透明替换已写入底图和下方候选的蒙版，改选其他候选时请一并检查这些蒙版");}
    Ok(())
}
