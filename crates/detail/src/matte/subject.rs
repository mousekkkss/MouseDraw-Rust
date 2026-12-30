//! Explicitly requested foreground analysis. Reuse the selection engine
//! on a small local plane; never feed a model or any external service.
use super::*;
use mousedraw_canvas::Document;
use mousedraw_selection::{lab::{self,Analysis,Kind},Source as InputSource,Work};

fn working_size([w,h]:[u32;2],budget:usize)->Result<[u32;2]>{
    let long=w.max(h);
    for side in [1280u32,1024,896,512,384,256]{
        let scale=side.min(long);
        let size=[w,h].map(|n|((n*scale+long/2)/long).max(1));
        let stride=scale.div_ceil(640);
        let grid=size[0].div_ceil(stride)*size[1].div_ceil(stride);
        let peak=3*plane_bytes(size)+128*grid as usize+(2<<20);
        if peak<=budget{return Ok(size);}
    }
    Err(MEMORY.into())
}

/// Return a mask in local coordinates. This is a background-distance
/// estimate from the image, so the caller may replace it with a painted
/// mask. The mask excludes the foreground image's own alpha.
pub fn subject(original:&Plane,budget:usize,ctx:&Context)->Result<Plane>{
    ctx.checkpoint()?;
    let size=input(original)?;
    let [width,height]=working_size(size,budget)?;
    let small=hd::analysis_image(original,[width,height],budget,ctx)?;
    let retained=if size==small.size(){0}else{plane_bytes(small.size())};
    let available=left(left(budget,retained)?,64<<10)?;
    let mut doc=Document::new(width,height,Depth::Sixteen)?;
    doc.paper=None;
    doc.active_mut().pixels=small.pixels.clone();
    let mut settings=Analysis::new(Kind::Subject);
    settings.source=InputSource::Layer(doc.active);
    settings.prefer_alpha=false;
    let mask=lab::analyze(&doc,&settings,Work::new(ctx,available))?;
    ctx.checkpoint()?;
    if mask.bounds().is_none(){
        return Err("未找到与背景分离的主体，请使用手绘选区、现有抠图或透明度".into());
    }
    left(left(available,mask.bytes())?,plane_bytes(small.size()))?;
    let mut pixels=Tiles::default();
    let mut row=buffer(width as usize,[0;4])?;
    for y in 0..height{
        pulse(ctx,y as usize)?;
        let mut x=0;
        while x<width{
            let src=small.pixels.row(x,y,width);
            let key=tiles::coord(x,y);
            let page=mask.page(key);
            let start=tiles::offset(x,y);
            for (j,p) in src.iter().enumerate(){
                let selected=page.map_or(mask.base(),|v|v[start+j]);
                row[x as usize+j][3]=confidence(selected,p[3]);
            }
            x+=src.len()as u32;
        }
        pixels.blit([0,y],[width,1],&row,width);
    }
    ctx.checkpoint()?;
    Ok(Plane{area:[0,0,width as i32,height as i32],pixels})
}
fn confidence(selected:u16,alpha:u16)->u16{
    if alpha==0{return 0;}
    let a=u32::from(alpha);
    ((u32::from(selected.min(alpha))*65535+a/2)/a)as u16
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn a_semipermeable_subject_gets_its_intrinsic_alpha_once(){
        for a in [0,1,15,8191,13945,32768,65535]{
            for b in [0,1,12049,32768,45210,65535]{
                let v=mousedraw_canvas::mul(a,b);
                assert_eq!(mousedraw_canvas::mul(a,confidence(v,a)),v);
            }
        }
    }
    #[test]
    fn large_sources_fit_a_smaller_analysis_plane(){
        let full=working_size([16384,4096],128<<20).unwrap();
        let low=working_size([16384,4096],8<<20).unwrap();
        assert_eq!(full,[1280,320]);
        assert!(low[0]<full[0]&&low[0]==low[1]*4);
        assert!(working_size([8,8],50).is_err());
    }
}
