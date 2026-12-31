use super::*;

#[derive(Clone)]
enum Shape{Weighted(Vec<f64>),Box{half:usize,outside:f64,passes:usize}}
impl Shape{
    fn make(radius:f64,uniform:bool)->Self{
        if uniform||radius<=0.{
            return Self::Box{half:radius.round().max(0.) as usize,outside:0.,passes:1}
        }
        if radius<=4.{
            let limit=(radius*4.).ceil() as usize;
            let mut weights:Vec<_>=(0..=limit).map(|j|(-0.5*(j as f64/radius).powi(2)).exp()).collect();
            let s=weights.iter().sum::<f64>()*2.-1.;
            for v in &mut weights{*v/=s}
            return Self::Weighted(weights)
        }
        let variance=radius.powi(2)/3.;
        let half=((12.*variance+1.).sqrt()*0.5-0.5).floor();
        let residual=variance-half*(half+1.)/3.;
        let outside=residual*(half+0.5)/((half+1.).powi(2)-variance);
        Self::Box{half:half as usize,outside:outside.clamp(0.,1.),passes:3}
    }
    fn halo(&self)->usize{
        match self{
            Self::Weighted(t)=>t.len()-1,
            &Self::Box{half,outside,passes}=>(half+usize::from(outside>0.))*passes
        }
    }
    fn process(&self,plane:&mut [f64],dims:[usize;2],vertical:bool,clamp:bool,temp:&mut [f64]){
        if self.halo()==0{return}
        let [w,h]=dims;
        let (n,lines,delta,stride)=if vertical{(h,w,w,1)}else{(w,h,1,w)};
        let (pad,count)=match self{
            Self::Weighted(t)=>(t.len(),1),
            &Self::Box{half,passes,..}=>(half+1,passes),
        };
        for _ in 0..count{
            for j in 0..lines{
                let start=j*stride;
                temp[..pad].fill(if clamp{plane[start]}else{0.});
                temp[pad+n..pad*2+n].fill(if clamp{plane[start+(n-1)*delta]}else{0.});
                for k in 0..n{temp[k+pad]=plane[start+k*delta]}
                match self{
                    Self::Weighted(t)=>{
                        for i in 0..n{
                            let center=i+pad;
                            let mut v=temp[center]*t[0];
                            for (offset,&a) in t.iter().enumerate().skip(1){v+=a*(temp[center-offset]+temp[center+offset])}
                            plane[start+i*delta]=v;
                        }
                    }
                    &Self::Box{half,outside,..}=>{
                        let inv=1./((half*2+1) as f64+2.*outside);
                        let mut running=temp[1..pad*2].iter().sum::<f64>();
                        for i in 0..n{
                            let entering=temp[2*pad+i];
                            plane[start+i*delta]=(running+(temp[i]+entering)*outside)*inv;
                            running+=entering-temp[i+1];
                        }
                    }
                }
            }
        }
    }
}
pub(super) fn smooth(src:Input<'_>,radii:[f64;2],uniform:bool,clamp:bool,ctx:&Context)->Result<Tiles,String>{
    let kernel=radii.map(|x|Shape::make(x.clamp(0.,128.),uniform));
    convolve(src,kernel,clamp,ctx)
}
/// The Ocular exponential operator uses an explicitly truncated Gaussian
/// with sigma equal to half the support, including the outer fractional tap.
pub(super) fn truncated(src:Input<'_>,radius:f64,ctx:&Context)->Result<Tiles,String>{
    let mut taps:Vec<_>=(0..=radius.ceil() as usize).map(|i|(-2.*(i as f64/radius).powi(2)).exp()).collect();
    let norm=2.*taps.iter().sum::<f64>()-1.;
    for a in &mut taps{*a/=norm}
    let shape=Shape::Weighted(taps);
    convolve(src,[shape.clone(),shape],true,ctx)
}
fn convolve(src:Input<'_>,kernel:[Shape;2],clamp:bool,ctx:&Context)->Result<Tiles,String>{
    let halo=kernel.each_ref().map(Shape::halo);
    if halo==[0;2]{return Ok(src.tex.clone())}
    // Process at most 4x4 output pages at a time. The outer samples always
    // come from the original image; no output page is fed into a neighbor.
    let groups:BTreeSet<_>=src.pages(Domain::Halo(halo[0].max(halo[1]) as u32))
        .into_iter().map(|p|p.map(|n|n/4)).collect();
    let mut out=Tiles::default();
    let [width,height]=src.size.map(|n|n as usize);
    let mut coverage=Vec::<f64>::new();let mut values=Vec::<f64>::new();
    let mut line=Vec::new();let mut result=Vec::new();
    for [cx,cy] in groups{
        ctx.checkpoint()?;
        let left=cx as usize*4*SIDE;let top=cy as usize*4*SIDE;
        let right=width.min(left+4*SIDE);let bottom=height.min(top+4*SIDE);
        let x0=left.saturating_sub(halo[0]);let x1=(right+halo[0]).min(width);
        let y0=top.saturating_sub(halo[1]);let y1=(bottom+halo[1]).min(height);
        let w=x1-x0;let h=y1-y0;
        values.resize(w*h,0.);coverage.resize(w*h,0.);
        result.resize((right-left)*(bottom-top),CLEAR);
        line.resize(w.max(h)+2*(halo[0].max(halo[1])+2),0.);
        let read=|plane:&mut [f64],channel:usize|{
            for (j,y) in (y0..y1).enumerate(){
                let mut x=x0;
                while x<x1{
                    let mut scratch=[[0;4];mousedraw_canvas::SIDE];
                    let srcrow=src.tex.scan_row(x as u32,y as u32,x1 as u32,&mut scratch);
                    let k=j*w+x-x0;
                    for (v,p) in plane[k..k+srcrow.len()].iter_mut().zip(srcrow){
                        *v=if channel==3{p[3] as f64}else{p[channel] as f64*p[3] as f64}
                    }
                    x+=srcrow.len();
                }
            }
        };
        for c in [3usize,0,1,2]{
            ctx.checkpoint()?;
            read(&mut values,c);
            kernel[0].process(&mut values,[w,h],false,clamp,&mut line);
            ctx.checkpoint()?;
            kernel[1].process(&mut values,[w,h],true,clamp,&mut line);
            if c==3{std::mem::swap(&mut coverage,&mut values)}
            for j in top..bottom{
                for i in left..right{
                    let at=(j-y0)*w+i-x0;let dst=(j-top)*(right-left)+i-left;
                    let alpha=coverage[at];
                    result[dst][c]=if c==3{word(alpha)}
                        else if alpha>1e-6{word(values[at]/alpha)}
                        else{src.at(i as u32,j as u32)[c]};
                }
            }
        }
        for y in (top..bottom).step_by(SIDE){
            for x in (left..right).step_by(SIDE){
                let mut pixels=vec![CLEAR;PIXELS];
                let span=SIDE.min(right-x);
                for j in 0..SIDE.min(bottom-y){
                    let at=(y+j-top)*(right-left)+x-left;
                    pixels[j*SIDE..j*SIDE+span].copy_from_slice(&result[at..at+span]);
                }
                put(&mut out,[(x/SIDE) as u32,(y/SIDE) as u32],pixels);
            }
        }
    }
    Ok(out)
}
/// Convolve a small collection of scalar fields with coverage normalization.
/// Recycle the same halo for each field. Only the inner block is retained;
/// this allows large Retinex scales without allocating a dense source plane.
pub(super) fn fields<const N:usize>(
    src:Input<'_>,radius:f64,uniform:bool,ctx:&Context,
    read:impl Fn(u32,u32,Color,usize)->f64,
    mut emit:impl FnMut(u32,u32,Color,[f64;N]),
)->Result<(),String>{
    let shape=Shape::make(radius,uniform);
    let halo=shape.halo();
    let blocks:BTreeSet<_>=src.tex.iter().map(|(k,_)|k.map(|u|u/4)).collect();
    let [width,height]=src.size.map(|u|u as usize);
    let mut values=Vec::new();let mut result=Vec::new();let mut line=Vec::new();
    for block in blocks{
        ctx.checkpoint()?;
        let [x,y]=block.map(|u|u as usize*4*SIDE);
        let w=(width-x).min(4*SIDE);let h=(height-y).min(4*SIDE);
        let left=x.saturating_sub(halo);let top=y.saturating_sub(halo);
        let right=(x+w+halo).min(width);let bottom=(y+h+halo).min(height);
        let stride=right-left;let rows=bottom-top;
        if values.capacity()<stride*rows{values=Vec::with_capacity(stride*rows)}
        values.resize(stride*rows,0.);
        result.resize(w*h,(0f64,[0f64;N]));
        line.resize(rows.max(stride)+2*(halo+2),0.);
        for pass in 0..=N{
            for j in top..bottom{
                if j&63==0{ctx.checkpoint()?}
                let mut start=left;
                while start<right{
                    let mut scratch=[[0;4];mousedraw_canvas::SIDE];
                    let strip=src.tex.scan_row(start as u32,j as u32,right as u32,&mut scratch);
                    let offset=(j-top)*stride+start-left;
                    for (k,&p) in strip.iter().enumerate(){
                        let a=p[3] as f64;
                        values[offset+k]=if pass==0||a==0.{a}else{a*read((start+k) as u32,j as u32,p,pass-1)};
                    }
                    start+=strip.len()
                }
            }
            for axis in [false,true]{
                ctx.checkpoint()?;
                shape.process(&mut values,[stride,rows],axis,true,&mut line)
            }
            for j in 0..h{for i in 0..w{
                let v=values[(j+y-top)*stride+i+x-left];
                let dst=&mut result[j*w+i];
                if pass==0{dst.0=v}
                else{dst.1[pass-1]=if dst.0>1e-12{v/dst.0}else{0.}}
            }}
        }
        for j in 0..h{
            let mut start=x;
            while start<x+w{
                let mut scratch=[[0;4];mousedraw_canvas::SIDE];
                let strip=src.tex.scan_row(start as u32,(y+j) as u32,(x+w) as u32,&mut scratch);
                for (i,&p) in strip.iter().enumerate(){
                    if p[3]!=0{emit((start+i) as u32,(y+j) as u32,p,result[j*w+start+i-x].1)}
                }
                start+=strip.len()
            }
        }
    }
    Ok(())
}
