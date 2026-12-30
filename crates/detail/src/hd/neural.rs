//! Tiled prediction. Two short strips of unquantized output are enough for
//! smooth four-way joins. The source stays intact on cancellation or error.
use super::*;

#[derive(Clone,Copy)]
struct Band{
    input:u32,total:u32,step:u32,fade:u32,context:u32,
}
impl Band{
    fn new(input:u32,total:u32,side:u32,limit:u32)->Self{
        let context=(side/4).min(32);
        let max=if input<=side{total}else{
            ((side-2*context-2)*total/input).max(1)
        }.min(limit);
        let fade=if max==total{0}else{(8*total).div_ceil(input).clamp(1,24).min(max/4)};
        Self{input,total,step:max-fade,fade,context}
    }
    fn extra(self,start:u32,len:u32)->u32{self.fade.min(self.total-start-len)}
    fn support(self,start:u32,len:u32,side:u32)->(u32,u32){
        if self.input<=side{return (0,self.input);}
        let lo=(start*self.input/self.total).saturating_sub(self.context);
        let hi=(((start+len)*self.input).div_ceil(self.total)+self.context).min(self.input);
        (lo,hi-lo)
    }
}
#[derive(Clone,Copy)]
struct Grid{
    x:Band,y:Band,side:u32,border:u32,
}
impl Grid{
    fn piece(&self,core:Rect)->(Rect,Rect){
        let more_x=self.x.extra(core.x,core.w);
        let more_y=self.y.extra(core.y,core.h);
        let visible=Rect{w:core.w+more_x,h:core.h+more_y,..core};
        let (x,w)=self.x.support(visible.x,visible.w,self.side);
        let (y,h)=self.y.support(visible.y,visible.h,self.side);
        (visible,Rect{x,y,w,h})
    }
    fn area(self)->usize{(self.x.input.min(self.side)*self.y.input.min(self.side))as usize}
    fn fits(
        self,local:&Local,precision:Precision,room:usize,base:&sample::Sampler<'_>,scaled:&sample::Sampler<'_>,
    )->bool{
        let width=(self.x.step+self.x.fade+2*self.border).min(self.x.total)as usize;
        let height=(self.y.step+self.y.fade+2*self.border).min(self.y.total)as usize;
        let traces=(self.y.fade*self.x.total)as usize+self.x.fade as usize*height;
        let scratch=width*height*96+traces*16
            +self.y.input.min(self.side)as usize*4*width*12
            +base.scratch(width)+scaled.scratch(self.side as usize);
        room.checked_sub(scratch).is_some_and(|r|local.fits(self.area(),precision,r))
    }
}

struct Seam{
    top:Vec<Rgba>,left:Vec<Rgba>,wx:usize,wy:usize,width:usize,
}
fn mix(p:&mut Rgba,q:Rgba,i:usize,n:usize){
    let u=(i as f32+0.5)/n as f32;
    let amount=0.5*(1.+(std::f32::consts::PI*u).cos());
    for k in 0..3{p[k]+=(q[k]-p[k])*amount;}
}
impl Seam{
    fn new(grid:Grid)->Result<Self>{
        let width=grid.x.total as usize;
        let wx=grid.x.fade as usize;
        let wy=grid.y.fade as usize;
        Ok(Self{
            width,wx,wy,
            top:buffer(wy*width,[0.;4])?,
            left:buffer(wx*grid.y.step.saturating_add(grid.y.fade)as usize,[0.;4])?,
        })
    }
    fn join(&mut self,core:Rect,visible:Rect,area:Rect,data:&mut[Rgba]){
        let x=(core.x-area.x)as usize;
        let y=(core.y-area.y)as usize;
        let w=core.w as usize;
        let h=core.h as usize;
        let horizontal=(visible.w-core.w)as usize;
        let vertical=(visible.h-core.h)as usize;
        let stride=area.w as usize;
        // Horizontal matching first, including the next row's overlap.
        // This makes a corner the tensor product of the two 1D weights.
        for j in 0..visible.h as usize{
            let row=&mut data[(j+y)*stride+x..];
            let left=&mut self.left[j*self.wx..];
            if core.x>0{
                let span=w.min(self.wx);
                for i in 0..span{mix(&mut row[i],left[i],i,span);}
            }
            left[..horizontal].copy_from_slice(&row[w..w+horizontal]);
        }
        if core.y>0{
            let span=h.min(self.wy);
            for j in 0..span{
                let row=&mut data[(j+y)*stride+x..];
                let top=&self.top[j*self.width+core.x as usize..];
                for i in 0..w{mix(&mut row[i],top[i],j,span);}
            }
        }
        for j in 0..vertical{
            let row=&data[(y+j+h)*stride+x..];
            let dst=&mut self.top[j*self.width+core.x as usize..];
            dst[..w].copy_from_slice(&row[..w]);
        }
    }
}

// Nearest visible colours extrapolated through wholly transparent pixels
// are used only by the network. Transparency and hidden RGB in the source
// and final image are handled by the conventional resampler.
fn extend_rgb(data:&mut[Rgba],w:usize)->Result<bool>{
    let mut queue=Vec::new();
    queue.try_reserve_exact(data.len()).map_err(|_|MEMORY)?;
    for (i,p) in data.iter_mut().enumerate(){
        if p[3]>0.{queue.push(i);}else{*p=[0.;4];}
    }
    if queue.is_empty(){return Ok(false);}
    let n=data.len();
    let mut next=0;
    while queue.len()<n{
        let i=queue[next];next+=1;
        let value=data[i];
        let mut visit=|at:usize|{
            if data[at][3]==0.{data[at]=value;queue.push(at);}
        };
        if i%w!=0{visit(i-1);}
        if (i+1)%w!=0{visit(i+1);}
        if i>=w{visit(i-w);}
        if i+w<n{visit(i+w);}
    }
    for p in data{p[3]=0.;}
    Ok(true)
}

impl Job<'_>{
    pub(super) fn neural(
        &self,local:&Local,precision:Precision,tablet:bool,report:&mut impl FnMut(f32),
    )->Result<Output>{
        let Self{source,s,planned,depth,budget,ctx}=*self;
        ctx.checkpoint()?;
        let size=source.size();
        let [width,height]=planned.size;
        if planned.scale<0.97{return Err("目标小于原图，已跳过超分辨率模型".into());}
        let aa=[1f64,0.94,0.87,0.80,0.72][s.aa as usize];
        let factor=aa.max(planned.scale/4.6).min(1.);
        let low=size.map(|n|((n as f64*factor).round()as u32).max(1));
        if low[0]*low[1]>if tablet{1_500_000}else{4_800_000}{
            return Err("原图超过本机模型处理上限".into());
        }
        let room=left(budget,plane_bytes(planned.size))?;
        let stripe_size=if s.destripe==Stripe::Off{0}else{(size[0]+size[1])as usize*112};
        let tables=offset_tables(source,planned.size)+offset_tables(source,low)
            +sample::Sampler::tables(low.map(|v|v*4),planned.size);
        let room=left(room,tables+stripe_size)?;
        let corrections=stripe::estimate(source,s.destripe,ctx)?;
        let base=sample::Sampler::new(source,planned.size,&corrections,&Settings{aa:0,..s},ctx)?;
        let scaled=sample::Sampler::new(source,low,&corrections,&Settings{aa:0,alpha:Alpha::Protect,..s},ctx)?;
        let projection=sample::Projection::new(low,planned.size,ctx)?;
        let border=filter::halo(&s,planned.scale)+if s.color_fix{12}else{2};
        let limit=if tablet{352}else{512};
        let grid=[160,144,128,112,96,80,64].into_iter()
            .filter(|&side|!tablet||side<=128)
            .map(|side|Grid{
                x:Band::new(low[0],width,side,limit),
                y:Band::new(low[1],height,side,limit),side,border,
            })
            .find(|&g|g.fits(local,precision,room,&base,&scaled))
            .ok_or("本机模型临时计算超出预算")?;
        let mut seam=Seam::new(grid)?;
        ctx.checkpoint()?;
        let gpu=local.runner(grid.area(),precision)?;
        let step=[grid.x.step,grid.y.step];
        let total=width.div_ceil(step[0])*height.div_ceil(step[1]);
        let mut out=Tiles::default();
        let mut previous=None;
        let mut cached=None;
        report(0.05);
        let mut inferred=false;
        for (i,core) in Rect::each(planned.size,step).enumerate(){
            ctx.checkpoint()?;
            let progress=|p:f32|0.05+0.95*(i as f32+p)/total as f32;
            let (visible,patch)=grid.piece(core);
            let area=visible.extend(border,planned.size);
            let key=[patch.x,patch.y,patch.w,patch.h];
            if previous!=Some(key){
                let mut pixels=scaled.patch(patch,ctx)?;
                cached=None;
                if extend_rgb(&mut pixels,patch.w as usize)?{
                    cached=Some(gpu.infer(&pixels,[patch.w,patch.h],ctx,|v|report(progress(v*0.85)))?);
                    inferred=true;
                }
                previous=Some(key);
            }
            let mut data=base.patch(area,ctx)?;
            if let Some(prediction)=cached.as_ref(){
                projection.apply(&mut data,area,prediction,patch,s.color_fix,ctx)?;
            }
            filter::finish(&mut data,area.w as usize,&s,planned.scale,true,ctx)?;
            seam.join(core,visible,area,&mut data);
            commit(&mut out,core,area,&data,width,depth,ctx)?;
            report(progress(1.));
        }
        ctx.checkpoint()?;
        if !inferred{return Err("有效区域完全透明，已保留原图颜色".into());}
        Ok(Output{
            image:Plane{pixels:out,area:[0,0,width as i32,height as i32]},
            plan:planned,engine:Engine::RealEsrgan,precision,fallback:None,tiles:total as usize,
        })
    }
}

#[cfg(test)]
mod tests;
