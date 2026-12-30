//! Native working depth throughout. Sampling is separable and premultiplied,
//! with an area filter for strong reductions. Detail kernels work on each
//! output tile plus enough border to reproduce a full-frame operation.
use super::*;
mod filter;
mod sample;
mod settings;
mod stripe;
#[cfg(test)]mod tests;
pub use settings::*;

#[derive(Clone,Debug)]
pub struct Output{
    pub image:Plane,
    pub plan:Plan,
    pub engine:Engine,
    pub precision:Precision,
    pub fallback:Option<String>,
    pub tiles:usize,
}

pub fn render(
    source:&Plane,settings:&Settings,tablet:bool,depth:Depth,budget:usize,ctx:&Context,
)->Result<Output>{
    render_progress(source,settings,tablet,depth,budget,ctx,|_|{})
}
pub fn render_progress(
    source:&Plane,settings:&Settings,tablet:bool,depth:Depth,budget:usize,ctx:&Context,
    mut report:impl FnMut(f32),
)->Result<Output>{
    let s=settings.normalized();
    let fallback=if s.model==Model::Anime{Some("未启用本机插画模型，已使用边缘引导放大".into())}else{None};
    let job=Job{source,s,planned:plan(input(source)?,&s,tablet)?,depth,budget,ctx};
    job.software(None,fallback,&mut report)
}

struct Job<'a>{
    source:&'a Plane,
    s:Settings,
    planned:Plan,
    depth:Depth,
    budget:usize,
    ctx:&'a Context,
}
impl Job<'_>{
    fn software(
        &self,override_tile:Option<[u32;2]>,fallback:Option<String>,report:&mut impl FnMut(f32),
    )->Result<Output>{
        let Self{source,s,planned,depth,budget,ctx}=*self;
        ctx.checkpoint()?;
        report(0.);
        let engine=match s.model{
            Model::Lite=>Engine::Cubic,Model::None=>Engine::Lanczos,
            Model::Bold=>Engine::Contour,Model::Faithful|Model::Anime=>Engine::Edge,
        };
        let [width,height]=planned.size;
        let area=[0,0,width as i32,height as i32];
        if source.size()==planned.size&&depth==Depth::Sixteen&&s.destripe==Stripe::Off&&
            s.aa==0&&s.sharpen==0&&s.ink==0&&s.texture==0&&(s.model!=Model::Bold||s.line_dark==0){
            report(1.);ctx.checkpoint()?;
            return Ok(Output{image:Plane{area,pixels:source.pixels.clone()},plan:planned,
                engine,precision:Precision::Exact,fallback,tiles:0});
        }
        let room=left(budget,plane_bytes(planned.size))?;
        let [a,b]=source.size().map(|n|n as usize);
        let stripe=if s.destripe==Stripe::Off{0}else{(a+b)*112};
        let room=left(room,offset_tables(source,planned.size).saturating_add(stripe))?;
        let corrections=stripe::estimate(source,s.destripe,ctx)?;
        report(0.08);
        let sampler=sample::Sampler::new(source,planned.size,&corrections,&s,ctx)?;
        let border=filter::halo(&s,planned.scale);
        let fits=|shape:[u32;2]|{
            let cols=(shape[0]+2*border).min(width)as usize;
            let rows=(shape[1]+2*border).min(height)as usize;
            let working=cols.saturating_mul(rows).saturating_mul(80)
                .saturating_add(sampler.scratch(cols)).saturating_add(64<<10);
            working<=room
        };
        let tile=if let Some(size)=override_tile.filter(|&n|fits(n)){size}
            else{[[512,192],[384,128],[192,128],[128,64],[64,32],[32,16]].into_iter().find(|&n|fits(n)).ok_or(MEMORY)?};
        let mut out=Tiles::default();
        let mut done=0u32;
        let mut tiles=0;
        for core in Rect::each(planned.size,tile){
            ctx.checkpoint()?;
            let area=core.extend(border,planned.size);
            let mut patch=sampler.patch(area,ctx)?;
            filter::finish(&mut patch,area.w as usize,&s,planned.scale,false,ctx)?;
            commit(&mut out,core,area,&patch,width,depth,ctx)?;
            done+=core.w*core.h;tiles+=1;
            report(0.08+0.92*done as f32/(width*height)as f32);
        }
        ctx.checkpoint()?;
        Ok(Output{image:Plane{area,pixels:out},plan:planned,engine,precision:Precision::Exact,fallback,tiles})
    }
}
fn offset_tables(source:&Plane,dst:[u32;2])->usize{sample::Sampler::tables(source.size(),dst)}
fn commit(
    out:&mut Tiles,core:Rect,region:Rect,pixels:&[Rgba],width:u32,depth:Depth,ctx:&Context,
)->Result<()>{
    let mut row=buffer(core.w as usize,[0;4])?;
    for j in 0..core.h{
        pulse(ctx,j as usize)?;
        let start=((core.y+j-region.y)*region.w+(core.x-region.x))as usize;
        for (p,&f) in row.iter_mut().zip(&pixels[start..]){*p=encode(f,depth);}
        out.blit([core.x,core.y+j],[core.w,1],&row,width);
    }
    Ok(())
}
