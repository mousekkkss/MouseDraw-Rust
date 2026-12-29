use super::*;
use super::protection::{Source,manual};

#[derive(Clone,Copy,Default)]
struct Feature{light:f32,rg:f32,gb:f32,alpha:f32}
impl Feature{
    fn add(&mut self,[r,g,b,a]:Color,weight:f32){
        let alpha=weight*a as f32/65535.;
        let [r,g,b]=[r,g,b].map(|v|alpha*v as f32/65535.);
        self.light+=0.2126*r+0.7152*g+0.0722*b;
        self.rg+=r-g;self.gb+=g-b;self.alpha+=alpha;
    }
    fn diff(self,b:Self)->f32{
        (self.light-b.light).abs()+0.28*((self.rg-b.rg).abs()+(self.gb-b.gb).abs())+(self.alpha-b.alpha).abs()
    }
}
pub(super) struct Grid{
    pub size:Coord,pub guard:Vec<f32>,features:Vec<Feature>,
}
impl Grid{
    fn sample(doc:&Document,q:&State,preview:bool,w:&mut Work<'_>)->Result<Self>{
        let side=if preview{if cfg!(target_os="android"){248.}else{312.}}else{
            match q.quality{Quality::Quick=>320.,Quality::Normal=>590.,Quality::Fine=>900.}
        };
        let frame=q.source;
        let scale=(side/frame.w.max(frame.h)).min(1.);
        let size=[frame.w,frame.h].map(|n|(n*scale).round().max(1.) as u32);
        let [nx,ny]=size;
        let len=nx as usize*ny as usize;
        // Covers the reusable dynamic programming buffers, prefix tables,
        // two planar analyses, stroke rasterization and alignment overhead.
        w.reserve(len*72+65536)?;
        let mut features=vec![Feature::default();len];
        let mut guard=vec![0.;len];
        let paint=manual(&q.guard,frame,size,w)?;
        let source=Source::new(doc,q)?;
        let [dx,dy]=[frame.w/nx as f64,frame.h/ny as f64];
        let pattern:&[Point]=if dx.max(dy)<1.5{&[[0.5,0.5]]}else{&[[0.17,0.34],[0.38,0.81],[0.64,0.16],[0.84,0.62]]};
        let weight=1./pattern.len() as f32;
        for y in 0..ny{
            w.checkpoint()?;
            for x in 0..nx{
                let i=(y*nx+x)as usize;
                let mut importance=0.;
                for &[u,v] in pattern{
                    let a=(frame.x+(x as f64+u)*dx)as u32;
                    let b=(frame.y+(y as f64+v)*dy)as u32;
                    let (color,score)=source.sample([a,b]);
                    features[i].add(color,weight);
                    importance+=score*weight;
                }
                guard[i]=paint.get(i).map_or(importance,|p|p.mix(importance));
            }
        }
        Ok(Self{size,guard,features})
    }
}

#[derive(Default)]
pub(super) struct Field{horizontal:Option<Axis>,vertical:Option<Axis>}
impl Field{
    pub fn source(&self,[u,v]:Point)->Point{
        let y=self.vertical.as_ref().map_or(v,|a|a.inverse(v,u));
        [self.horizontal.as_ref().map_or(u,|a|a.inverse(u,y)),y]
    }
    pub fn target(&self,[u,v]:Point)->Point{
        let x=self.horizontal.as_ref().map_or(u,|a|a.forward(u,v));
        [x,self.vertical.as_ref().map_or(v,|a|a.forward(v,x))]
    }
}
struct Axis{width:usize,lines:usize,prefix:Vec<f32>}
impl Axis{
    fn curve(&self,v:f64)->impl Fn(usize)->f64+'_{
        let y=(v*self.lines as f64-0.5).clamp(0.,(self.lines-1)as f64);
        let top=y.floor()as usize;
        let mix=y-top as f64;
        let a=top*(self.width+1);
        let b=(top+1).min(self.lines-1)*(self.width+1);
        move|i|self.prefix[a+i] as f64*(1.-mix)+self.prefix[b+i] as f64*mix
    }
    fn forward(&self,u:f64,v:f64)->f64{
        if !(0.0..1.).contains(&u){return u;}
        let sample=self.curve(v);
        let pos=u*self.width as f64;
        let i=(pos.floor()as usize).min(self.width-1);
        sample(i)+(sample(i+1)-sample(i))*(pos-i as f64)
    }
    fn inverse(&self,t:f64,v:f64)->f64{
        if !(0.0..1.).contains(&t){return t;}
        let sample=self.curve(v);
        let (mut lo,mut hi)=(0,self.width);
        while hi>lo+1{
            let mid=(hi+lo)/2;
            if sample(mid)<=t{lo=mid;}else{hi=mid;}
        }
        let a=sample(lo);
        let b=sample(hi);
        (lo as f64+((t-a)/(b-a).max(1e-12)).clamp(0.,1.))/self.width as f64
    }
}

struct Paths{
    width:usize,height:usize,features:Vec<Feature>,guard:Vec<f32>,cost:Vec<f32>,
    columns:Vec<usize>,from:Vec<i8>,previous:Vec<f32>,line:Vec<f32>,visits:Vec<f32>,
}
impl Paths{
    fn new(grid:&Grid,transpose:bool)->Self{
        let [a,b]=grid.size.map(|n|n as usize);
        let (width,height)=if transpose{(b,a)}else{(a,b)};
        let n=a*b;
        let mut features=vec![Feature::default();n];
        let mut guard=vec![0.;n];
        let mut columns=vec![0;n];
        for j in 0..height{
            for i in 0..width{
                let k=j*width+i;
                let src=if transpose{i*a+j}else{k};
                features[k]=grid.features[src];
                guard[k]=grid.guard[src];
                columns[k]=k;
            }
        }
        let mut edge=vec![0.;n];
        for j in 0..height{
            for i in 0..width{
                let k=j*width+i;
                let left=features[k-usize::from(i>0)];
                let right=features[k+usize::from(i+1<width)];
                let above=features[k-width*usize::from(j>0)];
                let below=features[k+width*usize::from(j+1<height)];
                let horizontal=left.diff(right)+features[k].diff(left).max(features[k].diff(right))*0.43;
                edge[k]=horizontal.hypot(above.diff(below)*0.78);
            }
        }
        let nearby=blur(&edge,width,height,(width/110).clamp(1,7),false);
        let cost=(0..n).map(|k|{
            let keep=guard[k];
            let bias=if keep>=0.{24.}else{6.};
            let priority=((k%width)as f32*0.618_034).fract()*0.0005;
            edge[k]+nearby[k]*0.95+features[k].alpha*0.055+keep*bias+priority
        }).collect();
        Self{width,height,features,guard,cost,columns,from:vec![0;n],previous:vec![0.;width],line:vec![0.;width],visits:vec![0.;n]}
    }
    fn remove_path(&mut self,n:usize,w:&Work<'_>)->Result<()>{
        let width=self.width;
        for y in 0..self.height{
            if y.is_multiple_of(24){w.checkpoint()?;}
            let start=width*y;
            for x in 0..n{
                let k=start+x;
                let current=self.columns[k];
                let a=self.features[self.columns[k-usize::from(x>0)]];
                let b=self.features[self.columns[k+usize::from(x+1<n)]];
                let local=self.cost[current]+a.diff(b);
                let mut trace=0;
                let mut best=0.;
                if y>0{
                    let up=self.features[self.columns[k-width]];
                    best=self.previous[x];
                    if x>0{
                        let left=self.previous[x-1]+up.diff(a)+0.012;
                        if left<best{best=left;trace= -1;}
                    }
                    if x+1<n{
                        let right=self.previous[x+1]+up.diff(b)+0.012;
                        if right<best{best=right;trace=1;}
                    }
                }
                self.line[x]=best+local;
                self.from[k]=trace;
            }
            std::mem::swap(&mut self.line,&mut self.previous);
        }
        let mut pos=0;
        for x in 1..n{if self.previous[x]<self.previous[pos]{pos=x;}}
        for y in (0..self.height).rev(){
            let i=y*width+pos;
            self.visits[self.columns[i]]=1.;
            self.columns.copy_within(i+1..y*width+n,i);
            pos=(pos as isize+self.from[i] as isize) as usize;
        }
        Ok(())
    }
    fn table(self,ratio:f64,amount:f32,w:&Work<'_>)->Result<Axis>{
        let width=self.width;
        let mut influence=self.visits;
        let radius=(width/96).clamp(1,8);
        for _ in 0..2{
            w.checkpoint()?;
            influence=blur(&influence,width,self.height,radius,false);
            influence=blur(&influence,width,self.height,(self.height/120).clamp(1,6),true);
        }
        let mut prefix=vec![0.;(width+1)*self.height];
        let mut weights=vec![0.;width];
        let mut widths=vec![0.;width];
        for y in 0..self.height{
            if y.is_multiple_of(24){w.checkpoint()?;}
            for (x,move_by) in weights.iter_mut().enumerate(){
                let k=y*width+x;
                let guard=self.guard[k] as f64;
                let local=1./(1.+self.cost[k].max(0.) as f64*11.);
                let weight=influence[k] as f64+0.12*local+0.003;
                *move_by=weight*(1.-guard.max(0.)*0.99997).powi(2)+(-guard).max(0.)*1.8+1e-9;
            }
            distribute(&weights,ratio,&mut widths);
            let row=&mut prefix[y*(width+1)..(y+1)*(width+1)];
            let mut sum=0.;
            for (i,&length) in widths.iter().enumerate(){
                sum+=length;
                let ideal=(i+1) as f64/width as f64;
                let adjusted=sum/(ratio*width as f64);
                row[i+1]=(ideal+(adjusted-ideal)*amount as f64).clamp(0.,1.) as f32;
            }
            row[width]=1.;
        }
        Ok(Axis{width,lines:self.height,prefix})
    }
}
/// Distribute the requested length change over flexible cells. A small
/// positive lower bound keeps every source interval represented.
fn distribute(weights:&[f64],ratio:f64,out:&mut [f64]){
    let total=ratio*weights.len() as f64;
    if ratio>=1.{
        let change=(total-weights.len() as f64)/weights.iter().sum::<f64>();
        for (dst,&weight) in out.iter_mut().zip(weights){*dst=1.+weight*change;}
    }else{
        let floor=(ratio*0.05).min(0.008);
        let mut lo=0.;
        let mut hi=1.;
        let remaining=|t:f64|weights.iter().map(|&a|(1.-a*t).max(floor)).sum::<f64>();
        while remaining(hi)>total&&hi<2e9{hi*=2.;}
        for _ in 0..40{
            let mid=(lo+hi)*0.5;
            if remaining(mid)>total{lo=mid;}else{hi=mid;}
        }
        for (dst,&weight) in out.iter_mut().zip(weights){*dst=(1.-weight*hi).max(floor);}
        let normalize=total/out.iter().sum::<f64>();
        for x in out{*x*=normalize;}
    }
}
fn blur(input:&[f32],width:usize,height:usize,radius:usize,vertical:bool)->Vec<f32>{
    let mut out=vec![0.;width*height];
    let (n,lines,stride,start)=if vertical{(height,width,width,1)}else{(width,height,1,width)};
    for line in 0..lines{
        let base=line*start;
        let (mut left,mut right)=(0,0);
        let mut sum=0f64;
        for i in 0..n{
            while right<n.min(i+radius+1){sum+=input[base+right*stride] as f64;right+=1;}
            while i>left+radius{sum-=input[base+left*stride] as f64;left+=1;}
            out[base+i*stride]=(sum/(right-left)as f64)as f32;
        }
    }
    out
}
pub(super) fn analyze(d:&Document,q:&State,preview:bool,w:&mut Work<'_>,progress:&mut dyn FnMut(f32))->Result<(Field,Grid)>{
    let grid=Grid::sample(d,q,preview,w)?;
    progress(0.04);
    let mut field=Field::default();
    if q.amount==0.||grid.guard.iter().all(|g|*g==0.)&&grid.features.iter().all(|v|v.diff(grid.features[0])<1e-6){
        progress(1.);return Ok((field,grid));
    }
    let ratios=[q.target.w/q.source.w,q.target.h/q.source.h];
    let counts:[usize;2]=std::array::from_fn(|axis|{
        let n=grid.size[axis]as usize;
        let request=((1.-ratios[axis]).abs()*n as f64).ceil() as usize;
        let cap=if preview{68}else{244};
        request.min(n.saturating_sub(1)).min(cap)
    });
    let total=counts.iter().sum::<usize>().max(1);
    let mut done=0;
    for axis in 0..2{
        if counts[axis]==0{continue;}
        let mut paths=Paths::new(&grid,axis==1);
        for i in 0..counts[axis]{
            paths.remove_path(paths.width-i,w)?;
            done+=1;
            progress(0.04+0.92*done as f32/total as f32);
        }
        let table=paths.table(ratios[axis],q.amount,w)?;
        if axis==0{field.horizontal=Some(table);}else{field.vertical=Some(table);}
    }
    progress(1.);
    Ok((field,grid))
}
