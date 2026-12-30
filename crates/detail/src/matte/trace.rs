use super::*;

const FAR:u8=u8::MAX;
#[derive(Clone,Copy)]
struct Cell{
    observed:Rgba,
    guide:Rgba,
    back:Rgba,
    contrast:f32,
}
impl Cell{
    fn clear(self)->bool{self.guide[3]<0.015}
    fn coloured(self)->bool{self.observed[3]>0.04&&self.contrast>0.055}
    fn ground(self)->bool{self.back[3]>0.45&&self.contrast<0.10}
}
#[derive(Clone,Copy)]
struct Path{
    origin:u32,
    steps:u8,
}
impl Path{
    const NONE:Self=Self{origin:0,steps:FAR};
}
/// A bounded multi-source search. The same global row-major tie breaker
/// applies in overlapping regions. Search radii are smaller than the halo.
fn trace(
    cells:&[Cell],width:usize,limit:u32,
    start:impl Fn(Cell)->bool,pass:impl Fn(Cell)->bool,ctx:&Context,
)->Result<Vec<Path>>{
    let mut result=buffer(cells.len(),Path::NONE)?;
    let mut queue=Vec::new();
    queue.try_reserve_exact(cells.len()).map_err(|_|MEMORY)?;
    for (i,&c) in cells.iter().enumerate(){
        if start(c){
            result[i]=Path{origin:i as u32,steps:0};
            queue.push(i as u32);
        }
    }
    let mut front=0;
    let height=cells.len()/width;
    while front<queue.len(){
        if front%8192==0{ctx.checkpoint()?;}
        let here=queue[front]as usize;
        front+=1;
        let path=result[here];
        if path.steps as u32>=limit{continue;}
        let x=here%width;let y=here/width;
        for j in y.saturating_sub(1)..=(y+1).min(height-1){
            for k in x.saturating_sub(1)..=(x+1).min(width-1){
                let i=j*width+k;
                if result[i].steps!=FAR||!pass(cells[i]){continue;}
                result[i]=Path{origin:path.origin,steps:path.steps+1};
                queue.push(i as u32);
            }
        }
    }
    Ok(result)
}

struct Maps{
    core:Vec<Path>,
    attached:Vec<Path>,
    outside:Vec<Path>,
}
impl Maps{
    fn new(cells:&[Cell],width:usize,job:&Inputs<'_>,dynamic:bool)->Result<Self>{
        let core=if job.config.decontaminate||dynamic{
            trace(cells,width,job.reach*2,|p|p.guide[3]>=0.98&&p.observed[3]>=0.6&&p.coloured(),|_|true,job.ctx)?
        }else{vec![]};
        let attached=if dynamic{
            trace(cells,width,job.reach*2,|p|p.guide[3]>=0.42&&p.coloured(),Cell::coloured,job.ctx)?
        }else{vec![]};
        let outside=if dynamic{
            trace(cells,width,job.reach*2,|p|p.clear()&&p.ground(),Cell::ground,job.ctx)?
        }else{vec![]};
        Ok(Self{core,attached,outside})
    }
}
/// Fit the observed colour along the segment from the estimated
/// background to a nearby clean colour. Residual orthogonal to that
/// segment lowers trust in the projection.
#[derive(Clone,Copy)]
struct Fit{
    color:Rgb,
    ratio:f32,
    trust:f32,
}
impl Fit{
    fn new(back:Rgb,observed:Rgb,fg:Rgb)->Self{
        let axis=delta(fg,back);
        let span=dot(axis,axis);
        let ratio=unit(dot(delta(observed,back),axis)/span.max(1e-8));
        let residual=error(mix(back,fg,ratio),observed);
        let trust=ease(0.055,0.235,span.sqrt())*(1.-ease(0.015,0.115,residual));
        Self{color:fg,ratio,trust}
    }
}

fn narrow(cells:&[Cell],at:usize,width:usize)->bool{
    let x=at%width;
    let pair=|offset:usize|!cells[at-offset].coloured()&&!cells[at+offset].coloured();
    if x>0&&x+1<width&&pair(1){return true;}
    if at<width||at+width>=cells.len(){return false;}
    if pair(width){return true;}
    x>0&&x+1<width&&(pair(width-1)||pair(width+1))
}
fn cavity(cells:&[Cell],at:usize,width:usize)->bool{
    if at<width||at+width>=cells.len()||at%width==0||at%width+1==width{return false;}
    [at-1,at+1,at-width,at+width].into_iter().all(|n|cells[n].contrast>cells[at].contrast+0.11)
}

fn evaluate(job:&Inputs<'_>,cells:&[Cell],maps:&Maps,i:usize,width:usize)->Rgba{
    let item=cells[i];
    let p=item.observed;
    let original=item.guide[3];
    let options=job.config;
    let keep_color=options.colour_only||!options.decontaminate;
    if p[3]==0.{return if keep_color{p}else{[0.;4]};}
    let fg=rgb(item.guide);let shown=rgb(p);let back=rgb(item.back);
    let dynamic=!maps.outside.is_empty()&&item.back[3]>0.05;
    if original<=0.&&!options.colour_only&&(!dynamic||maps.attached[i].steps==FAR){
        return if options.decontaminate{[0.;4]}else{[p[0],p[1],p[2],0.]};
    }
    let path=maps.core.get(i).copied().unwrap_or(Path::NONE);
    let nearby=if path.steps==FAR{None}else{Some(rgb(cells[path.origin as usize].observed))};
    let mut fit=if !job.direct&&original>0.{Fit::new(back,shown,fg)}
        else{Fit{color:shown,ratio:original,trust:0.}};
    if let Some(c)=nearby{
        let other=Fit::new(back,shown,c);
        if other.trust>fit.trust+0.015||job.direct||original<=0.{fit=other;}
    }
    let mut opacity=original;
    let mut physical=original;
    let mut stable=false;
    if dynamic{
        let strength=item.back[3];
        let fitted=fit.ratio;
        let compatible=fit.trust>0.6&&(fitted-original).abs()<0.055;
        let straight=error(shown,fit.color)<0.014;
        stable=options.outline==Outline::Auto&&original>0.&&original<1.&&
            (compatible||straight||original<0.02&&item.contrast<0.065);
        let mut proposed=original;
        if !stable{
            let exterior=maps.outside[i].steps as u32;
            let close=maps.attached[i].steps as u32;
            if original<=0.{
                let fine=narrow(cells,i,width);
                let reach=if fine&&options.strands{job.reach*2}else{job.reach};
                if close<=reach&&(!fine||options.strands){
                    let tone=ease(0.055,0.27,item.contrast);
                    let edge=tone+(fitted-tone)*fit.trust;
                    let fade=1.-ease((reach as f32*0.55).max(1.),reach as f32+1.,close as f32);
                    proposed=edge*fade;
                }
            }else if exterior<=job.reach*2&&item.ground(){
                let remove=if exterior<=job.reach{1.}else{
                    1.-ease(job.reach as f32,(job.reach*2+1)as f32,exterior as f32)
                };
                let keep=ease(0.018,0.10,item.contrast);
                proposed=original*(1.-remove*(1.-keep));
            }else if options.holes&&original<0.98&&item.ground()&&cavity(cells,i,width){
                proposed=0.;
            }else if original>0.&&original<1.&&fit.trust>0.{
                let confidence=if job.direct&&options.outline==Outline::Auto{0.45}else{1.};
                proposed=original+(fitted-original)*confidence*fit.trust;
            }
        }
        physical=unit(original+(proposed-original)*strength);
        let tight=unit((physical-options.choke)/(1.-options.choke));
        opacity=physical+(tight-physical)*strength;
    }
    let alpha=if options.colour_only{p[3]}else{p[3]*unit(opacity)};
    if alpha==0.&&!keep_color{return [0.;4];}
    let mut color=shown;
    if options.decontaminate&&physical>0.&&physical<1.&&(!job.direct||nearby.is_some()){
        let clean=error(shown,fit.color)<0.008;
        let trust=if item.back[3]>0.{item.back[3]}else if options.colour_only{1.}else{0.};
        if !clean&&trust>0.{
            let agree=1.-ease(0.045,0.25,(fit.ratio-physical).abs());
            let weight=trust*agree*fit.trust;
            if weight>0.{
                let raw=std::array::from_fn(|k|unit((shown[k]-back[k]*(1.-physical))/physical));
                let safe=mix(fit.color,raw,ease(0.04,0.36,physical));
                color=mix(shown,safe,weight);
            }else if !job.direct&&stable&&original<0.025{
                color=fg;
            }
        }
    }
    [color[0],color[1],color[2],alpha]
}

pub(super) fn patch(job:&Inputs<'_>,field:&Field,region:Rect,out:Rect,depth:Depth,dst:&mut Tiles)->Result<()>{
    let mut cells=Vec::new();
    cells.try_reserve_exact(region.count()).map_err(|_|MEMORY)?;
    let mut min=1f32;let mut max=0f32;
    for j in 0..region.h{
        pulse(job.ctx,j as usize)?;
        let y=region.y+j;
        for x in region.x..region.x+region.w{
            let (observed,guide)=job.sample(x,y);
            min=min.min(guide[3]);max=max.max(guide[3]);
            let back=field.at(x,y);
            let contrast=error(rgb(observed),rgb(back));
            cells.push(Cell{observed,guide,back,contrast});
        }
    }
    let solid=min>=1.;
    let clear=max<=0.;
    let maps=if solid||clear{None}else{
        let dynamic=job.config.outline!=Outline::Source&&field.known();
        Some(Maps::new(&cells,region.w as usize,job,dynamic)?)
    };
    let mut row=buffer(out.w as usize,[0u16;4])?;
    for j in 0..out.h{
        pulse(job.ctx,j as usize)?;
        let offset=((out.y+j-region.y)*region.w+out.x-region.x)as usize;
        for (column,value) in row.iter_mut().enumerate(){
            let i=offset+column;
            let pixel=if let Some(maps)=&maps{evaluate(job,&cells,maps,i,region.w as usize)}else{
                let mut p=cells[i].observed;
                if clear&&!job.config.colour_only{
                    if job.config.decontaminate{p=[0.;4];}else{p[3]=0.;}
                }
                p
            };
            *value=encode(pixel,depth);
        }
        dst.blit([out.x,out.y+j],[out.w,1],&row,job.size[0]);
    }
    Ok(())
}
