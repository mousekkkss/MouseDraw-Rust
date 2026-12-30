//! Resample 4× predictions on the global output lattice. The crop offset
//! only changes which buffered pixel supplies a tap, never its coefficient.
use super::*;

pub(in crate::hd) struct Projection{x:Axis,y:Axis}
impl Projection{
    pub(in crate::hd) fn new([w,h]:[u32;2],[ow,oh]:[u32;2],ctx:&Context)->Result<Self>{
        Ok(Self{
            x:Axis::new(w*4,ow,1.,false,false,ctx)?,
            y:Axis::new(h*4,oh,1.,false,false,ctx)?,
        })
    }
    pub(in crate::hd) fn apply(
        &self,base:&mut[Rgba],area:Rect,pixels:&[Rgba],input:Rect,correct:bool,ctx:&Context,
    )->Result<()>{
        let width=area.w as usize;
        let iw=input.w as usize*4;
        let ih=input.h as usize*4;
        let mut horizontal=buffer(width*ih,[0f32;3])?;
        for (j,dst) in horizontal.chunks_exact_mut(width).enumerate(){
            pulse(ctx,j)?;
            let src=&pixels[j*iw..(j+1)*iw];
            for (i,c) in dst.iter_mut().enumerate(){
                let node=self.x.nodes[area.x as usize+i];
                for tap in self.x.taps(node){
                    let index=usize::from(tap.index).saturating_sub(input.x as usize*4).min(iw-1);
                    for k in 0..3{c[k]+=tap.weight*src[index][k];}
                }
            }
        }
        let mut alpha=buffer(area.count(),0.)?;
        for (v,p) in alpha.iter_mut().zip(base.iter()){*v=p[3];}
        let amount=filter::erode(&alpha,width,2,ctx)?;
        // The colour residual already carries coverage. Normalize its
        // local mean by the same coverage field before reweighting at
        // the centre, otherwise uniform translucent areas retain a tint.
        let mass=if correct{Some(filter::blur(&amount,width,3.4,ctx)?)}else{None};
        let mut delta=alpha;
        for channel in 0..3{
            for (j,row) in delta.chunks_exact_mut(width).enumerate(){
                pulse(ctx,j)?;
                row.fill(0.);
                let node=self.y.nodes[area.y as usize+j];
                for tap in self.y.taps(node){
                    let index=usize::from(tap.index).saturating_sub(input.y as usize*4).min(ih-1);
                    let src=&horizontal[index*width..];
                    for (dst,c) in row.iter_mut().zip(src){*dst+=tap.weight*c[channel];}
                }
                for (i,v) in row.iter_mut().enumerate(){
                    let at=j*width+i;
                    *v=(unit(*v)-base[at][channel])*amount[at];
                }
            }
            let drift=if correct{Some(filter::blur(&delta,width,3.4,ctx)?)}else{None};
            for (i,p) in base.iter_mut().enumerate(){
                if amount[i]<=0.{continue;}
                let offset=match (&drift,&mass){
                    (Some(low),Some(weight)) if weight[i]>0.=>low[i]*(amount[i]/weight[i]),
                    _=>0.,
                };
                p[channel]=unit(p[channel]+(delta[i]-offset));
            }
        }
        Ok(())
    }
}
