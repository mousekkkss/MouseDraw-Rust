//! Connected components over the active tile band. A component expires as
//! soon as no run in the newest row can reach it. Pixel indices stay 32 bit,
//! while areas and integrated values cover an entire 65536² document.
use super::*;
use std::collections::btree_map::Entry;
mod statistics;
use statistics::{Counts,Memory};

#[derive(Clone,Copy,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Analysis{
    pub threshold:u16,pub connect:u8,pub minimum:u64,pub exclude_border:bool,pub features:bool,
    pub merged:bool,pub gray:bool,pub histogram:bool,pub markers:bool,
}
impl Default for Analysis{
    fn default()->Self{Self{threshold:32896,connect:4,minimum:1,exclude_border:false,features:true,
        merged:true,gray:true,histogram:false,markers:false}}
}
#[derive(Clone,Copy,Debug)]
pub struct Gray{pub mean:f64,pub median:f64,pub min:u16,pub max:u16,pub sum:u64}
#[derive(Clone,Debug)]
pub struct Metric{
    pub origin:Point,pub size:Point,pub center:Point,pub pixels:u64,pub perimeter:u64,pub circularity:f64,
    pub depth:u8,pub gray:Option<Gray>,pub histogram:Option<Arc<Histogram>>,
}
pub struct Summary{
    pub total:Metric,pub features:Vec<Metric>,pub markers:Vec<Point>,pub count:u64,
}
#[derive(Default)]
struct Part{
    low:Coord,high:Coord,n:u64,edge:u64,x2:u64,y2:u64,data:Counts,
}
impl Part{
    fn include(&mut self,low:Coord,high:Coord){
        if self.n==0{self.low=low;self.high=high;return;}
        for i in [0,1]{
            self.low[i]=self.low[i].min(low[i]);self.high[i]=self.high[i].max(high[i]);
        }
    }
    fn cover(&mut self,from:u32,to:u32,y:u32,vertical:u32){
        let n=to-from;
        self.include([from,y],[to,y+1]);
        self.n+=u64::from(n);self.edge+=2*u64::from(n+1-vertical);
        self.x2+=u64::from(from+to)*u64::from(n);self.y2+=u64::from(y*2+1)*u64::from(n);
    }
    fn combine(&mut self,other:Self,mem:&mut Memory){
        self.include(other.low,other.high);
        self.n+=other.n;self.edge+=other.edge;self.x2+=other.x2;self.y2+=other.y2;
        self.data.merge(other.data,mem);
    }
    fn center(&self)->Point{Point::new(self.x2 as f64,self.y2 as f64)*(0.5/self.n as f64)}
    fn metric(&self,depth:u8,mem:&mut Memory)->Result<Metric>{
        let origin=Point::new(self.low[0]as f64,self.low[1]as f64);
        let size=Point::new(self.high[0]as f64,self.high[1]as f64)-origin;
        let circularity=4.*std::f64::consts::PI*self.n as f64/(self.edge as f64).powi(2);
        let (gray,histogram)=self.data.read(self.n,mem)?;
        Ok(Metric{origin,size,center:self.center(),pixels:self.n,perimeter:self.edge,circularity,depth,gray,histogram})
    }
}
struct Collector<'a>{
    options:Analysis,size:Coord,depth:u8,ctx:&'a Context,memory:Memory,
    count:u64,total:Part,features:Vec<Metric>,markers:Vec<Point>,
}
impl Collector<'_>{
    fn record(&mut self,part:Part)->Result<()>{
        let border=part.low.contains(&0)||(0..2).any(|i|part.high[i]==self.size[i]);
        if part.n<self.options.minimum||border&&self.options.exclude_border{
            self.memory.release(part.data.bytes());return Ok(());
        }
        self.count+=1;
        if self.options.markers{
            if self.markers.len()==MAX_POINTS{return Err("独立目标超过 40000 个，请提高最小面积".into());}
            self.memory.take(32)?;self.markers.push(part.center());
        }else if self.options.features{
            if self.features.len()+1>=MAX_ROWS{return Err("独立区域过多，请提高最小面积或只记录汇总".into());}
            self.memory.take(384)?;self.features.push(part.metric(self.depth,&mut self.memory)?);
        }
        self.total.combine(part,&mut self.memory);
        Ok(())
    }
    fn finish(mut self)->Result<Summary>{
        self.ctx.checkpoint()?;
        if self.count==0{return Err("没有满足不透明度与面积条件的区域".into());}
        self.features.sort_by(|a,b|a.origin.y.total_cmp(&b.origin.y).then(a.origin.x.total_cmp(&b.origin.x)));
        self.markers.sort_by(|a,b|a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
        Ok(Summary{total:self.total.metric(self.depth,&mut self.memory)?,features:self.features,markers:self.markers,count:self.count})
    }
}
#[derive(Clone,Copy)]
struct Run{start:u32,end:u32,label:usize}
#[derive(Default)]
struct Frontier{
    prior:Vec<Run>,next:Vec<Run>,parent:Vec<usize>,body:Vec<Option<Part>>,next_id:Vec<usize>,remaining:Vec<Part>,
}
impl Frontier{
    fn root(&mut self,mut i:usize)->usize{
        while self.parent[i]!=i{
            let j=self.parent[self.parent[i]];
            self.parent[i]=j;i=j;
        }
        i
    }
    fn join(&mut self,a:usize,b:usize,memory:&mut Memory)->usize{
        let mut a=self.root(a);let mut b=self.root(b);
        if a==b{return a;}
        if self.body[a].as_ref().unwrap().n<self.body[b].as_ref().unwrap().n{std::mem::swap(&mut a,&mut b);}
        let second=self.body[b].take().unwrap();
        self.body[a].as_mut().unwrap().combine(second,memory);
        self.parent[b]=a;a
    }
    fn add(&mut self,a:u32,b:u32){
        if let Some(prev)=self.next.last_mut()&&prev.end==a{prev.end=b;}
        else{self.next.push(Run{start:a,end:b,label:0});}
    }
    fn extract(&mut self,first:u32,n:usize,selected:impl Fn(usize)->bool){
        let mut i=0;
        while i<n{
            if !selected(i){i+=1;continue;}
            let begin=i;
            i+=1;
            while i<n&&selected(i){i+=1;}
            self.add(first+begin as u32,first+i as u32);
        }
    }
    fn scan(&mut self,y:u32,d:&Document,c:&mut Collector<'_>)->Result<()>{
        let gap=u32::from(c.options.connect==8);
        let mut first=0;
        for i in 0..self.next.len(){
            if i.is_multiple_of(1024){c.ctx.checkpoint()?;}
            let Run{start,end,..}=self.next[i];
            let mut label=None;
            let mut shared=0;
            while first<self.prior.len()&&self.prior[first].end+gap<=start{first+=1;}
            for j in first..self.prior.len(){
                let past=self.prior[j];
                if past.start>=end+gap{break;}
                shared+=past.end.min(end).saturating_sub(past.start.max(start));
                label=Some(match label{Some(k)=>self.join(k,past.label,&mut c.memory),None=>self.root(past.label)});
            }
            let k=label.unwrap_or_else(||{
                let j=self.body.len();self.parent.push(j);self.body.push(Some(Part::default()));j
            });
            self.next[i].label=k;
            let part=self.body[k].as_mut().unwrap();
            part.cover(start,end,y,shared);
            if c.options.gray||c.options.histogram{part.data.observe(d,y,start,end,c)?;}
        }
        self.next_id.clear();self.next_id.resize(self.body.len(),usize::MAX);
        for i in 0..self.next.len(){
            let k=self.root(self.next[i].label);
            if self.next_id[k]==usize::MAX{
                self.next_id[k]=self.remaining.len();
                self.remaining.push(self.body[k].take().unwrap());
            }
            self.next[i].label=self.next_id[k];
        }
        for finished in self.body.drain(..).flatten(){c.record(finished)?;}
        self.body.extend(self.remaining.drain(..).map(Some));
        self.parent.clear();self.parent.extend(0..self.body.len());
        std::mem::swap(&mut self.prior,&mut self.next);self.next.clear();
        Ok(())
    }
}
fn tiles_by_row(d:&Document,source:Source,threshold:u16)->Result<Vec<Vec<u32>>>{
    let mut bands=vec![Vec::new();d.height.div_ceil(tiles::EDGE)as usize];
    match source{
        Source::Layer=>{
            if d.active_layer().group{return Err("请选择带像素的图层".into());}
            for ([x,y],_) in d.active_layer().pixels.iter(){
                if x<d.width.div_ceil(tiles::EDGE)&&let Some(row)=bands.get_mut(y as usize){row.push(x);}
            }
        }
        Source::Selection=>{
            let s=d.selection.as_ref().ok_or("请先建立选区")?;
            if s.size()!=d.dimensions(){return Err(BAD.into());}
            if s.base()>=threshold{
                for band in &mut bands{band.extend(0..d.width.div_ceil(tiles::EDGE));}
            }else{
                for ([x,y],_) in s.iter(){bands[y as usize].push(x);}
            }
        }
        _=>return Err("请选择选区或图层不透明度".into()),
    }
    for band in &mut bands{band.sort_unstable();}
    Ok(bands)
}
pub fn analyze(d:&Document,source:Source,mut options:Analysis,budget:usize,ctx:&Context)->Result<Summary>{
    ctx.checkpoint()?;
    if !matches!(options.connect,4|8)||options.minimum<1{return Err("连通方式或最小面积无效".into());}
    if options.markers{options.histogram=false;options.gray=false;options.features=false;}
    let threshold=options.threshold.max(1);
    let mut c=Collector{size:d.dimensions(),depth:if d.depth==Depth::Sixteen{16}else{8},ctx,memory:Memory::new(budget),options,
        count:0,total:Part::default(),features:vec![],markers:vec![]};
    if source==Source::Selection&&!options.gray&&!options.histogram&&d.selection.as_ref().is_some_and(|s|s.bytes()==0&&s.base()>=threshold){
        let (w,h)=(d.width as u64,d.height as u64);
        c.record(Part{low:[0;2],high:d.dimensions(),n:w*h,edge:2*(w+h),x2:w*w*h,y2:w*h*h,data:Counts::default()})?;
        return c.finish();
    }
    let cols=d.width.div_ceil(tiles::EDGE)as usize;
    let rows=d.height.div_ceil(tiles::EDGE)as usize;
    c.memory.take(rows*(32+cols*8))?;
    let bands=tiles_by_row(d,source,threshold)?;
    let max=bands.iter().map(Vec::len).max().unwrap_or(0);
    c.memory.take((max*tiles::SIDE).min(d.width as usize)*448+8192)?;
    let mut active=Frontier::default();
    for (band,xs) in bands.iter().enumerate(){
        ctx.checkpoint()?;
        let first=band as u32*tiles::EDGE;
        if xs.is_empty(){
            if !active.prior.is_empty(){active.scan(first,d,&mut c)?;}
            continue;
        }
        for y in first..(first+tiles::EDGE).min(d.height){
            ctx.checkpoint()?;
            for &col in xs{
                let x=col*tiles::EDGE;
                if source==Source::Selection{
                    let mask=d.selection.as_ref().unwrap().row(x,y);
                    active.extract(x,mask.len(),|i|mask[i]>=threshold);
                }else{
                    let row=d.active_layer().pixels.row(x,y,d.width);
                    active.extract(x,row.len(),|i|row[i][3]>=threshold);
                }
            }
            active.scan(y,d,&mut c)?;
        }
    }
    active.scan(d.height,d,&mut c)?;
    c.finish()
}
