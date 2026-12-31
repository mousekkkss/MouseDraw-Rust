//! Edge maps are stored only for occupied source pages. Coordinates in the
//! connectivity queue are packed separately, keeping row transitions explicit.
use super::*;
use std::collections::BTreeSet;
fn luminance(p:Color)->u16{
    ((77*u32::from(p[0])+150*u32::from(p[1])+29*u32::from(p[2])+128)>>8) as u16
}
fn reflected(i:i64,len:u32)->u32{
    if len==1{return 0}
    let end=i64::from(len-1);
    (end-(i.rem_euclid(2*end)-end).abs()) as u32
}
fn sample(src:Input<'_>,x:i64,y:i64)->Color{
    src.at(reflected(x,src.size[0]),reflected(y,src.size[1]))
}
pub(super) struct Index{
    stride:usize,offsets:Vec<usize>,size:Coord,pub(super) len:usize
}
impl Index{
    pub(super) fn new(src:Input<'_>)->Self{
        let [w,h]=src.size.map(|v|v.div_ceil(EDGE) as usize);
        let mut offsets=vec![0;w*h];
        let mut len=PIXELS;
        for ([x,y],_) in src.tex.iter(){offsets[y as usize*w+x as usize]=len;len+=PIXELS}
        Self{stride:w,offsets,size:src.size,len}
    }
    pub(super) fn pos(&self,x:u32,y:u32)->usize{
        let (x,y)=(x as usize,y as usize);
        self.offsets[y/SIDE*self.stride+x/SIDE]+y%SIDE*SIDE+x%SIDE
    }
    fn at<T:Copy+Default>(&self,b:&[T],x:i64,y:i64)->T{
        if x<0||y<0||x>=i64::from(self.size[0])||y>=i64::from(self.size[1]){return T::default()}
        b[self.pos(x as u32,y as u32)]
    }
    pub(super) fn each(&self,src:Input<'_>,ctx:&Context,mut f:impl FnMut(u32,u32,usize,Color))->Result<(),String>{
        for (k,t) in src.tex.iter(){
            ctx.checkpoint()?;
            let [w,h]=valid(src.size,k);
            let [x0,y0]=k.map(|i|i*EDGE);
            let base=self.pos(x0,y0);
            for j in 0..h{
                if j&15==15{ctx.checkpoint()?}
                for i in 0..w{
                    let at=j*SIDE+i;let p=t.pixel(at);
                    if p[3]!=0{f(x0+i as u32,y0+j as u32,base+at,p)}
                }
            }
        }
        Ok(())
    }
}
fn gaussian(src:Input<'_>,x:i64,y:i64,large:bool)->f64{
    let radius=if large{2i64}else{1};
    let kernel=if large{[[15,12,5],[12,9,4],[5,4,2]]}else{[[4,2,0],[2,1,0],[0,0,0]]};
    let mut weight=0u64;let mut sum=0u64;
    for j in -radius..=radius{for i in -radius..=radius{
        let p=sample(src,x+i,y+j);
        let w=kernel[i.unsigned_abs() as usize][j.unsigned_abs() as usize] as u64*u64::from(p[3]);
        sum+=w*u64::from(luminance(p));weight+=w
    }}
    sum as f64/weight.max(1) as f64
}
fn gradient(x:u32,y:u32,p:Color,src:Input<'_>,code:u16,soft:Option<(&Index,&[f32])>)->(f64,f64){
    let field=|x:u32,y:u32,c:Color|match soft{Some((index,values))=>values[index.pos(x,y)] as f64,None=>luminance(c) as f64};
    let center=field(x,y,p);
    let coord=|v:i64,n:u32|if code<=135{reflected(v,n)}else{v.clamp(0,i64::from(n)-1) as u32};
    let get=|dx:i64,dy:i64|{
        let sx=coord(i64::from(x)+dx,src.size[0]);let sy=coord(i64::from(y)+dy,src.size[1]);
        let q=src.at(sx,sy);
        let coverage=(q[3] as f64/p[3] as f64).min(1.);
        center+(field(sx,sy,q)-center)*coverage
    };
    if code==135{return (center-get(1,1),get(1,0)-get(0,1))}
    let [a,b,c,d]=[get(-1,-1),get(1,-1),get(-1,1),get(1,1)];
    let horizontal=if code==134{1.}else{2.};
    let vertical=if code==139{1.}else{horizontal};
    (b+d-a-c+horizontal*(get(1,0)-get(-1,0)),c+d-a-b+vertical*(get(0,1)-get(0,-1)))
}
fn canny(src:Input<'_>,r:&Recipe,ctx:&Context)->Result<Tiles,String>{
    let index=Index::new(src);
    let mut soft=vec![0f32;index.len];
    index.each(src,ctx,|x,y,i,_|soft[i]=gaussian(src,x as i64,y as i64,r.value(0)>0.) as f32)?;
    let mut magnitude=vec![0f32;index.len];let mut state=vec![0u8;index.len];
    index.each(src,ctx,|x,y,i,p|{
        let (dx,dy)=gradient(x,y,p,src,137,Some((&index,&soft)));
        magnitude[i]=dx.hypot(dy) as f32;
        let turn=std::f64::consts::SQRT_2-1.;
        state[i]=if dy.abs()<turn*dx.abs(){0}else if dx.abs()<turn*dy.abs(){1}
            else if dx*dy>0.{2}else{3};
    })?;
    drop(soft);
    let low=(r.value(1).min(r.value(2))*257.) as f32;
    let high=(r.value(1).max(r.value(2))*257.) as f32;
    let mut seeds=Vec::with_capacity(index.len-PIXELS);
    index.each(src,ctx,|x,y,i,_|{
        let (u,v)=(x as i64,y as i64);
        let (dx,dy)=[(1,0),(0,1),(1,1),(1,-1)][state[i] as usize];
        let g=magnitude[i];
        // Break equal-height plateaus consistently in one direction.
        if g<=low||g<=index.at(&magnitude,u-dx,v-dy)||g<index.at(&magnitude,u+dx,v+dy){state[i]=0}
        else if g>high{state[i]=2;seeds.push((y<<16)|x)}
        else{state[i]=1}
    })?;
    drop(magnitude);
    let mut visits=0usize;
    while let Some(key)=seeds.pop(){
        visits+=1;if visits&16383==0{ctx.checkpoint()?}
        let x=key&65535;let y=key>>16;
        for v in y.saturating_sub(1)..=(y+1).min(src.size[1]-1){
            for u in x.saturating_sub(1)..=(x+1).min(src.size[0]-1){
                let k=index.pos(u,v);
                if state[k]==1{state[k]=2;seeds.push((v<<16)|u)}
            }
        }
    }
    src.map(Domain::Image,ctx,|x,y,p|if p[3]==0{p}else{gray(if state[index.pos(x,y)]==2{MAX}else{0.},p[3])})
}
/// Normalized second derivative of a Gaussian with a DC correction for the
/// finite support. Horizontal moments are local to a page plus its halo.
fn laplacian(src:Input<'_>,sigma:f64,ctx:&Context)->Result<Tiles,String>{
    let index=Index::new(src);
    let mut response=vec![0f32;index.len];
    let radius=(3.*sigma).round().max(1.) as usize;
    let n=2*radius+1;
    let kernel:Vec<_>=(0..n).map(|k|{
        let u=(k as f64-radius as f64).powi(2)/(2.*sigma*sigma);
        let g=(-u).exp();[g,g*(0.5-u)]
    }).collect();
    let correction=2.*kernel.iter().map(|v|v[0]).sum::<f64>()*kernel.iter().map(|v|v[1]).sum::<f64>()/(n*n) as f64;
    let mut max=0f32;
    let mut row=vec![[[0f64;3];2];(SIDE+2*radius)*SIDE];
    for (key,tile) in src.tex.iter(){
        ctx.checkpoint()?;
        let [w,h]=valid(src.size,key);
        let [x0,y0]=key.map(|v|i64::from(v*EDGE)-radius as i64);
        for y in 0..h+2*radius{
            if y&31==0{ctx.checkpoint()?}
            for x in 0..w{
                let mut sums=[[0.;3];2];
                for (i,&[g,d]) in kernel.iter().enumerate(){
                    let q=sample(src,x0+(x+i) as i64,y0+y as i64);
                    let a=q[3] as f64/MAX;
                    for (s,v) in sums.iter_mut().zip([a,a*luminance(q) as f64]){
                        s[0]+=v;s[1]+=g*v;s[2]+=d*v
                    }
                }
                row[y*SIDE+x]=sums
            }
        }
        let base=index.pos(key[0]*EDGE,key[1]*EDGE);
        for y in 0..h{for x in 0..w{
            let at=y*SIDE+x;
            if tile.pixel(at)[3]==0{continue}
            let mut smooth=[0.;2];let mut derivative=[0.;2];
            for (j,&[g,d]) in kernel.iter().enumerate(){
                for (ch,&[weight,mean,slope]) in row[at+j*SIDE].iter().enumerate(){
                    smooth[ch]+=mean*g;derivative[ch]+=mean*d+slope*g-correction*weight;
                }
            }
            let q=(derivative[1]-derivative[0]*(smooth[1]/smooth[0])).abs();
            if q>1e-8{response[base+at]=q as f32;max=max.max(q as f32)}
        }}
    }
    let factor=if max==0.{0.}else{MAX/max as f64};
    src.map(Domain::Image,ctx,|x,y,p|if p[3]==0{p}else{gray(response[index.pos(x,y)] as f64*factor,p[3])})
}
pub(super) fn execute(src:Input<'_>,r:&Recipe,scale:f64,ctx:&Context)->Result<Tiles,String>{
    match r.code{
        136=>laplacian(src,(r.value(0)*scale).max(0.25),ctx),
        137=>canny(src,r,ctx),
        140=>{
            let mut hist=vec![0u64;65536];
            for (_,t) in src.tex.iter(){
                ctx.checkpoint()?;
                for p in t.rows().flatten(){if p[3]!=0{hist[luminance(*p) as usize]+=u64::from(p[3])}}
            }
            let threshold=threshold::choose(&hist,r.value(0).round() as u8,ctx)?;
            src.map(Domain::Image,ctx,|_,_,p|if p[3]==0{p}else{gray(if luminance(p)>threshold{MAX}else{0.},p[3])})
        }
        _=>src.map(Domain::Image,ctx,|x,y,p|{
            if p[3]==0{return p}
            let (dx,dy)=gradient(x,y,p,src,r.code,None);
            gray(dx.hypot(dy)*if r.code==139{std::f64::consts::FRAC_1_SQRT_2}else{1.},p[3])
        })
    }
}
fn removable(pattern:u8)->u8{
    // Zhang–Suen thinning. Alternating passes protect opposing corners.
    if !(2..=6).contains(&pattern.count_ones())||(pattern&!pattern.rotate_left(1)).count_ones()!=1{return 0}
    let n=pattern&1!=0;let e=pattern&4!=0;let s=pattern&16!=0;let w=pattern&64!=0;
    u8::from(!(e&&s&&(n||w)))|(u8::from(!(n&&w&&(e||s)))<<1)
}
pub(super) fn skeleton(src:Input<'_>,threshold:f64,ctx:&Context)->Result<Tiles,String>{
    let table:[u8;256]=std::array::from_fn(|i|removable(i as u8));
    let index=Index::new(src);
    let mut ink=vec![0u8;index.len];
    index.each(src,ctx,|_,_,i,p|ink[i]=u8::from(luma(p)<threshold))?;
    let blocks:Vec<_>=src.tex.iter().map(|(k,_)|k).collect();
    let mut pending=[BTreeSet::from_iter(blocks.iter().copied()),BTreeSet::from_iter(blocks.iter().copied())];
    let mut changed=Vec::new();
    while pending.iter().any(|v|!v.is_empty()){
        for pass in 0..2{
            let active=std::mem::take(&mut pending[pass]);
            for k in active{
                ctx.checkpoint()?;
                let [x0,y0]=k.map(|v|v*EDGE);
                let x1=(x0+EDGE).min(src.size[0]-1);let y1=(y0+EDGE).min(src.size[1]-1);
                let mut dirty=false;
                for y in y0.max(1)..y1{for x in x0.max(1)..x1{
                    let i=index.pos(x,y);
                    if ink[i]==0{continue}
                    let mut mask=0u8;
                    let coords=[(x,y-1),(x+1,y-1),(x+1,y),(x+1,y+1),(x,y+1),(x-1,y+1),(x-1,y),(x-1,y-1)];
                    for (bit,(u,v)) in coords.into_iter().enumerate(){mask|=(ink[index.pos(u,v)]&1)<<bit}
                    if table[mask as usize]&(1<<pass)!=0{ink[i]=3;dirty=true}
                }}
                if dirty{changed.push(k)}
            }
            // Commit the entire pass together so the result does not depend
            // on which side of a tile seam is visited first.
            for [x,y] in changed.drain(..){
                let at=index.pos(x*EDGE,y*EDGE);
                for v in &mut ink[at..at+PIXELS]{if *v==3{*v=0}}
                for j in y.saturating_sub(1)..=y+1{for i in x.saturating_sub(1)..=x+1{
                    if src.tex.tile([i,j]).is_some(){for next in &mut pending{next.insert([i,j]);}}
                }}
            }
        }
    }
    src.map(Domain::Image,ctx,|x,y,p|if p[3]==0{p}else{gray(if ink[index.pos(x,y)]==1{0.}else{MAX},p[3])})
}
