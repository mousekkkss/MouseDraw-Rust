//! Global pixel-centre coordinates. A tile boundary cannot change the
//! phase of a reconstruction filter or the amount of ink in a reduction.
use super::*;
use stripe::Offsets;
mod projection;
pub(super) use projection::Projection;

#[derive(Clone,Copy)]
struct Tap{index:u16,weight:f32}
#[derive(Clone,Copy)]
struct Node{
    start:usize,end:usize,low:u16,high:u16,nearest:u16,mix:f32,
}
struct Axis{
    nodes:Vec<Node>,
    terms:Vec<Tap>,
    window:usize,
}
fn sinc(x:f64)->f64{
    if x.abs()<1e-12{1.}else{let t=x*std::f64::consts::PI;t.sin()/t}
}
fn kernel(x:f64,cubic:bool)->f64{
    let a=x.abs();
    if !cubic{if a>=3.{0.}else{sinc(a)*sinc(a/3.)}}
    else if a<1.{1.+a*a*(1.5*a-2.5)}
    else if a<2.{(2.-a).powi(2)*(1.-a)*0.5}
    else{0.}
}

impl Axis{
    fn new(n:u32,dst:u32,aa:f64,cubic:bool,area:bool,ctx:&Context)->Result<Self>{
        let step=n as f64/dst as f64;
        let narrow=aa.min(1./step);
        let radius=(if cubic{2.}else{3.})/narrow;
        let mut nodes=Vec::with_capacity(dst as usize);
        let mut terms:Vec<Tap>=Vec::with_capacity((n as usize+dst as usize)*8);
        let mut window=1usize;
        let index=|x:i32|x.clamp(0,n as i32-1)as u16;
        for p in 0..dst{
            if p%256==0{ctx.checkpoint()?;}
            let boundary=p as f64*step;
            let center=boundary+(step-1.)*0.5;
            let anchor=center.floor()as i32;
            let nearest=index((center+0.5).floor()as i32);
            let (lo,hi)=if area{(boundary.floor()as i32,(boundary+step).ceil()as i32-1)}
                else{((center-radius).ceil()as i32,(center+radius).floor()as i32)};
            let start=terms.len();
            let mut total=0.;
            for j in lo..=hi{
                let weight=if area{
                    ((j+1)as f64).min(boundary+step)-(j as f64).max(boundary)
                }else{kernel((j as f64-center)*narrow,cubic)};
                if weight.abs()<1e-13{continue;}
                let i=index(j);
                total+=weight;
                if terms.len()>start&&let Some(last)=terms.last_mut().filter(|v|v.index==i){
                    last.weight+=weight as f32;
                }else{terms.push(Tap{index:i,weight:weight as f32});}
            }
            if total.abs()<1e-12{return Err(BAD.into());}
            for tap in &mut terms[start..]{tap.weight/=total as f32;}
            let node=Node{start,end:terms.len(),low:index(anchor),high:index(anchor+1),nearest,mix:(center-anchor as f64)as f32};
            let first=terms[start].index.min(node.low);
            let last=terms[node.end-1].index.max(node.high);
            window=window.max((last-first)as usize+1);
            nodes.push(node);
        }
        Ok(Self{nodes,terms,window})
    }
    fn range(&self,start:usize,end:usize)->(usize,usize){
        let first=self.nodes[start];let last=self.nodes[end-1];
        (first.low.min(self.terms[first.start].index)as usize,
            last.high.max(self.terms[last.end-1].index)as usize+1)
    }
    fn taps(&self,n:Node)->&[Tap]{&self.terms[n.start..n.end]}
}
#[derive(Clone,Copy,Default)]
struct Row{
    filtered:Rgba,
    low:Rgba,
    high:Rgba,
    closest:Rgba,
    alpha:f32,
}
#[inline]
fn limits(a:Rgba,b:Rgba)->(Rgba,Rgba){
    let mut low=[0.;4];let mut high=[0.;4];
    let c=if a[3]==0.{b}else{a};
    let d=if b[3]==0.{a}else{b};
    for k in 0..3{
        low[k]=c[k].min(d[k]);high[k]=c[k].max(d[k]);
    }
    low[3]=a[3].min(b[3]);high[3]=a[3].max(b[3]);
    (low,high)
}
pub(super) struct Sampler<'a>{
    pub source:&'a Plane,
    x:Axis,y:Axis,
    offset:&'a Offsets,
    alpha:Alpha,
    area:bool,
}
impl<'a> Sampler<'a>{
    pub fn tables(source:[u32;2],target:[u32;2])->usize{
        let n=source[0]as usize+source[1]as usize+target[0]as usize+target[1]as usize;
        n*152
    }
    pub fn new(source:&'a Plane,target:[u32;2],offset:&'a Offsets,settings:&Settings,ctx:&Context)->Result<Self>{
        let [w,h]=source.size();
        let [a,b]=target;
        let area=w>2*a||h>2*b;
        let cubic=settings.model==Model::Lite;
        let aa=[1.,0.94,0.87,0.80,0.72][settings.aa as usize];
        Ok(Self{source,x:Axis::new(w,a,aa,cubic,area,ctx)?,y:Axis::new(h,b,aa,cubic,area,ctx)?,
            offset,alpha:settings.alpha,area})
    }
    pub fn scratch(&self,width:usize)->usize{
        let line=self.source.size()[0]as usize*size_of::<Rgba>();
        line+self.y.window*(width*size_of::<Row>()+64)
    }
    fn scan(&self,y:usize,range:(usize,usize),at:usize,line:&mut [Rgba],out:&mut [Row]){
        let (x0,end)=range;
        let mut start=x0;
        while start<end{
            let span=self.source.pixels.row(start as u32,y as u32,end as u32);
            for (k,&color) in span.iter().enumerate(){
                let mut p=linear(color);
                self.offset.correct(start+k,y,&mut p);
                line[start+k-x0]=p;
            }
            start+=span.len();
        }
        for (i,dst) in out.iter_mut().enumerate(){
            let n=self.x.nodes[at+i];
            let mut total=[0.;4];
            for tap in self.x.taps(n){
                let src=line[tap.index as usize-x0];
                let weight=tap.weight*src[3];
                for k in 0..3{total[k]+=weight*src[k];}
                total[3]+=weight;
            }
            let p=line[n.low as usize-x0];
            let q=line[n.high as usize-x0];
            let (low,high)=limits(p,q);
            *dst=Row{filtered:total,closest:line[n.nearest as usize-x0],low,high,alpha:p[3]+(q[3]-p[3])*n.mix};
        }
    }
    #[inline]
    fn resolve(&self,p:Rgba,a:Row,b:Row,nearest:Rgba,mix:f32)->Rgba{
        let mut coverage=if self.area{unit(p[3])}else{
            let lo=a.low[3].min(b.low[3]);let hi=a.high[3].max(b.high[3]);
            let filtered=p[3].clamp(lo,hi);
            if self.alpha==Alpha::Smooth{filtered*0.35+(a.alpha+(b.alpha-a.alpha)*mix)*0.65}else{filtered}
        };
        if self.alpha==Alpha::Pixel{coverage=nearest[3];}
        if coverage<=0.{return [nearest[0],nearest[1],nearest[2],0.];}
        let mut value=[0.,0.,0.,coverage];
        for k in 0..3{
            let mut c=if p[3]>1e-7{unit(p[k]/p[3])}else{nearest[k]};
            if !self.area{
                let (lo,hi)=if a.high[3]==0.{(b.low[k],b.high[k])}
                    else if b.high[3]==0.{(a.low[k],a.high[k])}
                    else{(a.low[k].min(b.low[k]),a.high[k].max(b.high[k]))};
                c=c.clamp(lo,hi);
            }
            value[k]=c;
        }
        value
    }
    pub fn patch(&self,area:Rect,ctx:&Context)->Result<Vec<Rgba>>{
        let width=area.w as usize;
        let x=area.x as usize;
        let range=self.x.range(x,x+width);
        let mut line=buffer(range.1-range.0,[0.;4])?;
        let ring=self.y.window;
        let mut history=buffer(ring,usize::MAX)?;
        let mut cache=buffer(ring*width,Row::default())?;
        let mut result=buffer(area.count(),[0.;4])?;
        for (j,scan) in result.chunks_exact_mut(width).enumerate(){
            pulse(ctx,j)?;
            let at=area.y as usize+j;
            let n=self.y.nodes[at];
            let (first,end)=self.y.range(at,at+1);
            for y in first..end{
                let slot=y%ring;
                if history[slot]!=y{
                    self.scan(y,range,x,&mut line,&mut cache[slot*width..(slot+1)*width]);
                    history[slot]=y;
                }
            }
            for tap in self.y.taps(n){
                let start=(tap.index as usize%ring)*width;
                for (pixel,sample) in scan.iter_mut().zip(&cache[start..start+width]){
                    for k in 0..4{pixel[k]+=sample.filtered[k]*tap.weight;}
                }
            }
            for (col,p) in scan.iter_mut().enumerate(){
                let fetch=|row:u16|cache[row as usize%ring*width+col];
                *p=self.resolve(*p,fetch(n.low),fetch(n.high),fetch(n.nearest).closest,n.mix);
            }
        }
        Ok(result)
    }
}
