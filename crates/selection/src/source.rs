use super::*;
use mousedraw_canvas::{Color,Document,Tiles,flatten_tile,sample,CLEAR};
use std::collections::BTreeSet;
#[derive(Clone,Copy,Debug,PartialEq,Eq,Default)]
pub enum Source{
    #[default] Merged, Visible, Layer(u64),Mask(u64),Channel(usize),Selection,
}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Default)]
pub enum Component{Rgb,#[default] Luma,Red,Green,Blue,Alpha}
pub fn luma(p:Color)->u16{
    ((2126*u32::from(p[0])+7152*u32::from(p[1])+722*u32::from(p[2])+5000)/10000) as u16
}
impl Component{
    pub fn value(self,p:Color)->u16{
        match self{
            Self::Rgb|Self::Luma=>luma(p),
            Self::Red=>p[0],Self::Green=>p[1],Self::Blue=>p[2],Self::Alpha=>p[3],
        }
    }
    pub fn covered(self,p:Color)->u16{
        match self{
            Self::Alpha=>p[3],
            Self::Rgb|Self::Luma=>{
                let n=2126*u64::from(p[0])+7152*u64::from(p[1])+722*u64::from(p[2]);
                ((n*u64::from(p[3])+327675000)/655350000) as u16
            }
            _=>mul(self.value(p),p[3]),
        }
    }
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq)]
pub struct Input{
    pub source:Source,pub component:Component,pub invert:bool,
}
impl Input{
    pub fn new(source:Source,component:Component)->Self{Self{source,component,invert:false}}
}
#[derive(Clone,Copy)]
enum Read<'a>{Merged(&'a Document,bool),Pixels(&'a Tiles),Mask(&'a Tiles),Selection(&'a Selection)}
#[derive(Clone,Copy)]
pub struct Reader<'a>{
    read:Read<'a>,size:Coord,base:Color,
}
impl<'a> Reader<'a>{
    pub fn new(doc:&'a Document,src:Source)->Result<Self>{
        let (read,base)=match src{
            Source::Visible|Source::Merged=>{
                let paper=src==Source::Visible;
                (Read::Merged(doc,paper),if paper{doc.paper.unwrap_or(CLEAR)}else{CLEAR})
            }
            Source::Layer(id)=>{
                let l=doc.layer(id).filter(|l|!l.group).ok_or("请指定像素图层")?;
                (Read::Pixels(&l.pixels),CLEAR)
            }
            Source::Mask(id)=>{
                let l=doc.layer(id).ok_or("找不到图层")?;
                (Read::Mask(l.mask.as_ref().ok_or("图层没有蒙版")?),[0,0,0,l.mask_default])
            }
            Source::Channel(index)=>{
                if !channels(doc)?.iter().any(|c|c.plane==index){return Err("找不到指定通道".into());}
                let pixels=doc.planes.get(&format!("mds1.plane.{index}")).ok_or(INVALID)?;
                (Read::Mask(pixels),CLEAR)
            }
            Source::Selection=>{
                let m=doc.selection.as_ref().ok_or("请先建立选区")?;
                (Read::Selection(m),[0,0,0,m.base()])
            }
        };
        Ok(Self{read,size:doc.dimensions(),base})
    }
    pub fn monochrome(self)->bool{matches!(self.read,Read::Mask(_)|Read::Selection(_))}
    pub fn size(self)->Coord{self.size}
    pub fn base(self)->Color{self.base}
    pub fn sample(self,p:Coord)->Color{
        if p[0]>=self.size[0]||p[1]>=self.size[1]{return CLEAR;}
        match self.read{
            Read::Merged(doc,paper)=>sample(doc,p[0],p[1],paper),
            Read::Pixels(tiles)=>tiles.pixel(p[0],p[1]),
            Read::Mask(tiles)=>tiles.tile(tiles::coord(p[0],p[1])).map_or(self.base,|t|[0,0,0,t.pixels()[tiles::offset(p[0],p[1])][3]]),
            Read::Selection(s)=>[0,0,0,s.value(p[0],p[1])],
        }
    }
    pub fn tile(self,key:Coord)->Vec<Color>{
        match self.read{
            Read::Merged(doc,paper)=>flatten_tile(doc,key,paper),
            Read::Pixels(tiles)=>tiles.tile(key).map_or_else(||vec![CLEAR;PIXELS],|t|t.pixels().to_vec()),
            Read::Mask(tiles)=>tiles.tile(key).map_or_else(||vec![self.base;PIXELS],
                |t|t.pixels().iter().map(|p|[0,0,0,p[3]]).collect()),
            Read::Selection(s)=>s.page(key).map_or_else(||vec![self.base;PIXELS],
                |v|v.iter().map(|&a|[0,0,0,a]).collect()),
        }
    }
    pub(crate) fn keys(self,work:Work<'_>)->Result<BTreeSet<Coord>>{
        let mut keys=BTreeSet::new();
        let mut add=|key|->Result<()>{
            keys.insert(key);
            work.reserve(keys.len()*64)?;
            if keys.len()%256==0{work.check()?;}
            Ok(())
        };
        match self.read{
            Read::Merged(doc,_)=>{
                for l in &doc.layers{
                    if !l.visible||l.group{continue;}
                    for (key,_) in l.pixels.iter(){add(key)?;}
                }
            }
            Read::Pixels(t)|Read::Mask(t)=>for (key,_) in t.iter(){add(key)?;},
            Read::Selection(s)=>for (key,_) in s.iter(){add(key)?;},
        }
        Ok(keys)
    }
    pub(crate) fn component(self,p:Color,component:Component,associated:bool)->u16{
        if self.monochrome(){p[3]}else if associated{component.covered(p)}else{component.value(p)}
    }
    pub(crate) fn plane(self,p:Color,input:Input)->Color{
        if input.component==Component::Rgb&&!self.monochrome(){
            if input.invert{[!p[0],!p[1],!p[2],p[3]]}else{p}
        }else{
            let a=self.component(p,input.component,false);
            let a=if input.invert{!a}else{a};
            [a,a,a,FULL]
        }
    }
}
pub fn extract(doc:&Document,input:Input,associated:bool,work:Work<'_>)->Result<Selection>{
    work.check()?;
    let read=Reader::new(doc,input.source)?;
    if let Read::Selection(s)=read.read && !input.invert{return Ok(s.clone());}
    let value=|p|{
        let a=read.component(p,input.component,associated);
        if input.invert{!a}else{a}
    };
    let base=value(read.base());
    let mut out=Selection::new(doc.dimensions(),base);
    let keys=read.keys(work)?;
    let work=work.reserve(keys.len()*64+tiles::BYTES)?;
    for key in keys{
        work.check()?;
        let tile=read.tile(key);
        let [w,h]=doc.tile_size(key);
        let mut page=vec![base;PIXELS];
        for y in 0..h as usize{
            for x in 0..w as usize{
                let i=y*SIDE+x;
                page[i]=value(tile[i]);
            }
        }
        work.write(&mut out,key,page)?;
    }
    Ok(out)
}

pub struct Histogram{pub counts:Vec<u64>}
#[derive(Default,Debug,Clone,Copy)]
pub struct Statistics{
    pub count:u64,pub mean:f64,pub median:u16,pub deviation:f64,pub first:u16,pub last:u16
}
impl Histogram{
    pub fn bars(&self)->[u64;256]{
        let mut bins=[0;256];
        for (bin,words) in bins.iter_mut().zip(self.counts.chunks(256)){*bin=words.iter().sum();}
        bins
    }
    pub fn range(&self,a:u16,b:u16)->Statistics{
        let mut stats=Statistics::default();
        let start=a.min(b) as usize;
        let values=&self.counts[start..=a.max(b) as usize];
        let (mut sum,mut square)=(0.,0.);
        for (k,&n) in values.iter().enumerate(){
            if n==0{continue;}
            let v=k+start;
            if stats.count==0{stats.first=v as u16;}
            stats.last=v as u16;
            stats.count+=n;
            sum+=v as f64*n as f64;
            square+=(v as f64).powi(2)*n as f64;
        }
        if stats.count>0{
            let mut middle=stats.count.div_ceil(2);
            for (k,&n) in values.iter().enumerate(){
                if n>=middle{stats.median=(k+start) as u16;break;}
                middle-=n;
            }
            stats.mean=sum/stats.count as f64;
            stats.deviation=(square/stats.count as f64-stats.mean*stats.mean).max(0.).sqrt();
        }
        stats
    }
}
pub fn histogram(doc:&Document,input:Input,work:Work<'_>)->Result<Histogram>{
    let reader=Reader::new(doc,input.source)?;
    let work=work.reserve(65536*8+tiles::BYTES)?;
    let mut counts=vec![0;65536];
    let mut tally=|p:Color,n:u64|{
        if p[3]!=0||reader.monochrome()||input.component==Component::Alpha{
            let word=reader.component(p,input.component,false);
            counts[(if input.invert{!word}else{word}) as usize]+=n;
        }
    };
    let mut untouched=u64::from(doc.width)*u64::from(doc.height);
    for key in reader.keys(work)?{
        work.check()?;
        let [w,h]=doc.tile_size(key);
        untouched-=u64::from(w)*u64::from(h);
        let pixels=reader.tile(key);
        for row in pixels.chunks_exact(SIDE).take(h as usize){for &p in &row[..w as usize]{tally(p,1);}}
    }
    tally(reader.base(),untouched);
    Ok(Histogram{counts})
}
