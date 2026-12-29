//! Off-screen fill samples. Preview pixels are local to the dialog and never
//! become layers, clipboard entries, history states or project attachments.
use super::*;
use std::collections::BTreeSet;

pub struct Preview{pub size:Coord,pub rgba:Vec<u8>,pub notice:String}

fn sheet(size:Coord,w:&mut Work<'_>)->Result<Document>{
    let pages=size[0].div_ceil(EDGE)as usize*size[1].div_ceil(EDGE)as usize;
    w.reserve(pages*(BYTES+sel::PAGE_BYTES+192))?;
    let mut doc=Document::new(size[0],size[1],Depth::Sixteen)?;
    doc.paper=None;Ok(doc)
}
pub fn thumbnail(doc:&Document,selected:&[LayerId],refs:&BTreeSet<LayerId>,o:&Options,side:u32,w:&mut Work<'_>)->Result<Document>{
    let factor=(side.clamp(64,724)as f64/doc.width.max(doc.height) as f64).min(1.);
    let size=doc.dimensions().map(|n|(n as f64*factor).round().max(1.) as u32);
    let mut page=sheet(size,w)?;
    let mut temp=Work::new(w.ctx,w.remaining());
    let source=Source::new(doc,selected,Some(refs),o,&mut temp)?;
    let reader=source.reader()?;
    let mut selection=doc.selection.as_ref().map(|_|Selection::new(size,0));
    let source_at=|n:u32,axis:usize|((n as f64+0.5)*doc.dimensions()[axis] as f64/size[axis] as f64) as u32;
    let pixels=&mut page.active_mut().pixels;
    for y in 0..size[1]{
        w.checkpoint()?;
        let old_y=source_at(y,1);
        for x in 0..size[0]{
            let old_x=source_at(x,0);
            let p=reader.sample([old_x,old_y]);
            pixels.row_mut(x,y,size[0])[0]=if reader.monochrome(){[p[3],p[3],p[3],FULL]}else{p};
            if let (Some(s),Some(q))=(&doc.selection,&mut selection){q.row_mut(x,y)[0]=s.value(old_x,old_y);}
        }
    }
    page.selection=selection;
    Ok(page)
}

/// An analytic flower study with a broken outline, narrow cells, a pair of
/// leaves and a coloured centre. It does not require bundled images or fonts.
pub fn example(w:&mut Work<'_>)->Result<Document>{
    let mut d=sheet([480,346],w)?;
    let petals:[(f32,f32);8]=std::array::from_fn(|i|(i as f32*std::f32::consts::FRAC_PI_4).sin_cos());
    let pixels=&mut d.active_mut().pixels;
    let dark=rgb([67,49,53]);
    let gold=rgb([243,180,72]);
    let ellipse=|x:f32,y:f32,a:f32,b:f32|((x/a).hypot(y/b)-1.)*a.min(b);
    for y in 0..346{
        w.checkpoint()?;
        for x in 0..480{
            let (u,v)=(x as f32+0.5,y as f32+0.5);
            let (dx,dy)=(u-211.,v-128.);
            let mut line=1000f32;
            let mut inside=false;
            for &(s,c) in &petals{
                let a=c*dx+s*dy;
                let b=s*dx-c*dy-68.;
                let z=ellipse(a,b,23.,46.);
                if z<0.{inside=true;}
                if !(v<18.&&(u-211.).abs()<2.){line=line.min(z.abs());}
            }
            for (cx,cy,sign,rx,ry) in [(343.,243.,1.,70.,24.),(171.,288.,-1.,55.,21.)]{
                let a=(u-cx)*0.88-sign*(v-cy)*0.48;
                let b=sign*(u-cx)*0.48+(v-cy)*0.88;
                let leaf=ellipse(a,b,rx,ry);
                if leaf<0.{inside=true;}
                line=line.min(leaf.abs());
                if a.abs()<rx-7.{line=line.min(b.abs()+0.9);}
            }
            if !inside&&(141.0..=327.).contains(&v){
                let axis=211.+(v-141.).powi(2)*0.003;
                line=line.min(((u-axis).abs()-6.).abs());
            }
            let distance=dx.hypot(dy);
            if distance<32.{line=1000.;}
            line=line.min((distance-32.).abs());
            let mut fill=if distance<32.{gold}else{CLEAR};
            if distance<24.&&(dx+24.).rem_euclid(11.).hypot((dy+24.).rem_euclid(11.))<2.5{fill=dark;}
            let alpha=((2.55-line).clamp(0.,1.)*65535.) as u16;
            if alpha>0{fill=blend_at(fill,dark,alpha,Blend::Normal,x,y);}
            if fill[3]!=0{pixels.row_mut(x,y,480)[0]=fill;}
        }
    }
    Ok(d)
}

pub fn render(mut doc:Document,mut req:Request,only_mask:bool,w:&mut Work<'_>)->Result<Preview>{
    req.retarget(doc.dimensions())?;
    req.mask=false;
    req.options.reference=Reference::Layer;
    req.options.vector=false;
    let mut notice=String::new();
    let mut mask=None;
    match region(&doc,&req,&[],w){
        Ok(result) if only_mask=>mask=Some(result),
        Ok(result)=>if let Err(e)=output::paint(&mut doc,&result,&req,w){notice=e;},
        Err(e)=>notice=e,
    }
    let bytes=doc.width as usize*doc.height as usize*4;
    w.reserve(bytes)?;
    let mut rgba=Vec::with_capacity(bytes);
    for y in 0..doc.height{
        w.checkpoint()?;
        for x in 0..doc.width{
            let pixel=if only_mask{
                let a=mask.as_ref().map_or(0,|s|s.value(x,y));
                let v=doc.selection.as_ref().map_or(a,|s|mul(a,s.value(x,y)));
                [v,v,v,FULL]
            }else{doc.active_layer().pixels.pixel(x,y)};
            rgba.extend_from_slice(&super::super::rgba8(pixel));
        }
    }
    Ok(Preview{size:doc.dimensions(),rgba,notice})
}
