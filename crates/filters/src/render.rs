use super::{Job,Step,point::Point};
use mousedraw_canvas::{Color,Coord,Document,Depth,Tile,Tiles,Blend,Selection,EDGE,SIDE,PIXELS,CLEAR,rgba8,rgba16,blend,interpolate,mul,sample_span};
use mousedraw_tone::{luma,word};
use mousedraw_workset::Context;
use std::sync::Arc;

pub(crate) fn valid(size:Coord,key:Coord)->[usize;2]{
    std::array::from_fn(|i|(size[i].saturating_sub(key[i]*EDGE)).min(EDGE) as usize)
}
pub(crate) fn put(out:&mut Tiles,key:Coord,pixels:Vec<Color>){
    if pixels.iter().any(|&p|p!=CLEAR){
        out.set(key,Some(Arc::new(Tile::from_pixels(pixels).expect("full RGBA16 page"))));
    }
}
pub(crate) fn source(d:&Document,job:&Job,ctx:&Context)->Result<Tiles,String>{
    if !job.visible&&!job.target_mask{return Ok(job.source.clone())}
    let mut out=Tiles::default();
    let base=d.active_layer().mask_default;
    let mut page=|key:Coord|->Result<(),String>{
        ctx.checkpoint()?;
        let [w,h]=valid(d.dimensions(),key);
        let mut pix=vec![CLEAR;PIXELS];
        let input=job.source.tile(key);
        for (y,line) in pix.chunks_exact_mut(SIDE).take(h).enumerate(){
            if job.visible{sample_span(d,key[0]*EDGE,key[1]*EDGE+y as u32,false,&mut line[..w]);}
            else{
                let mut alpha=[base;SIDE];
                if let Some(t)=input{t.copy_alpha_span(y*SIDE,&mut alpha[..w]);}
                for (p,&v) in line[..w].iter_mut().zip(&alpha){*p=[v,v,v,65535];}
            }
        }
        put(&mut out,key,pix);
        Ok(())
    };
    if job.visible{
        for key in d.content_coords(){page(key)?}
    }else{
        for y in 0..d.height.div_ceil(EDGE){for x in 0..d.width.div_ceil(EDGE){page([x,y])?}}
    }
    Ok(out)
}
pub(crate) fn pack_alpha(image:&Tiles,size:Coord,ctx:&Context)->Result<Tiles,String>{
    let mut t=Tiles::default();
    for (key,page) in image.iter(){
        ctx.checkpoint()?;
        let [w,h]=valid(size,key);
        let mut pix=vec![CLEAR;PIXELS];
        let mut scratch=[CLEAR;SIDE];
        for y in 0..h{
            let start=y*SIDE;
            let row=page.scan(start,&mut scratch[..w]);
            for (c,&p) in pix[start..start+w].iter_mut().zip(row){c[3]=mul(word(luma(p)),p[3]);}
        }
        put(&mut t,key,pix);
    }
    Ok(t)
}
#[inline]
pub(crate) fn mix(before:Color,after:Color,t:u16,mode:Blend,x:u32,y:u32,w:u32)->Color{
    if t==0||after==before&&mode==Blend::Normal{return before}
    if mode==Blend::Normal{return interpolate(before,after,t)}
    if mode==Blend::Dissolve{
        if t==65535{return after}
        let mut k=y.wrapping_mul(w).wrapping_add(x).wrapping_add(1).wrapping_mul(0x45d9f3b);
        k=(k^(k>>16)).wrapping_mul(0x45d9f3b);
        return if u64::from(k)*65535<(u64::from(t)<<32){after}else{before}
    }
    // A non-normal filter acts on the original color and alpha. Filter mixing
    // replaces a fraction of the original instead of compositing two layers.
    let mut opaque=after;
    opaque[3]=65535;
    let mut top=blend(before,opaque,65535,mode);
    top[3]=after[3];
    interpolate(before,top,t)
}
pub(crate) fn run(image:&Tiles,size:Coord,depth:Depth,step:&Step,scale:f64,selection:Option<&Selection>,ctx:&Context)->Result<Tiles,String>{
    if !step.active(){return Ok(image.clone())}
    if let super::Op::Liquify(model)=&step.op{
        return super::liquify::render(image,size,depth,step,model,None,ctx)
    }
    if let super::Op::Develop(d)=&step.op{
        return super::spatial::run_develop(image,size,d,depth,step,scale,ctx)
    }
    if let super::Op::Matting(m)=&step.op{
        return super::spatial::run_matte(image,size,m,depth,step,scale,ctx)
    }
    if let super::Op::Gallery(g)=&step.op{
        return super::spatial::run_gallery(image,size,g,depth,step,scale<1.,ctx)
    }
    if let super::Op::Filter(recipe)=&step.op&&recipe.code>=18{
        return super::spatial::run(image,size,recipe,depth,step,scale,ctx)
    }
    let shader=Point::prepare(&step.op,image,size,selection,ctx)?;
    let mut out=image.clone();
    let mask=step.mask.as_ref().filter(|_|step.mask_enabled);
    let focus=step.focus.map(|f|f.field(size));
    for (key,page) in image.iter(){
        ctx.checkpoint()?;
        let [w,h]=valid(size,key);
        let mut diff:Option<Vec<Color>>=None;
        for j in 0..h{
            let y=key[1]*EDGE+j as u32;
            let mut scratch=[CLEAR;SIDE];
            for (i,&p) in page.scan(j*SIDE,&mut scratch[..w]).iter().enumerate(){
                let k=j*SIDE+i;
                if p[3]==0{continue}
                let x=key[0]*EDGE+i as u32;
                let strength=mask.map_or(step.opacity,|m|mul(step.opacity,m.value(x,y)));
                let strength=focus.map_or(strength,|f|f.apply(x,y,strength));
                if strength==0{continue}
                let mut c=mix(p,shader.apply(p,x,y),strength,step.blend,x,y,size[0]);
                if depth==Depth::Eight{c=rgba16(rgba8(c))}
                if c!=p{diff.get_or_insert_with(||page.read_pixels().into_owned())[k]=c}
            }
        }
        if let Some(pix)=diff{
            out.set(key,Some(Arc::new(Tile::from_pixels(pix).expect("full RGBA16 page"))))
        }
    }
    Ok(out)
}
