//! Label horizontal spans. Blank runs, including a 65536-pixel wide row,
//! have constant cost; no canvas-sized bitmap or recursive flood is used.
use super::*;
use std::collections::BTreeMap;
#[derive(Clone,Copy)]
struct Span{x0:u32,x1:u32,y:u32,parent:u32,hit:bool}

fn root(nodes:&mut [Span],mut index:usize)->usize{
    while nodes[index].parent as usize!=index{
        let parent=nodes[index].parent as usize;
        nodes[index].parent=nodes[parent].parent;
        index=parent;
    }
    index
}
fn join(nodes:&mut [Span],i:usize,j:usize){
    let a=root(nodes,i);
    let b=root(nodes,j);
    if a!=b{
        let (low,high)=(a.min(b),a.max(b));
        nodes[low].hit|=nodes[high].hit;
        nodes[high].parent=low as u32;
    }
}
struct Rows<'a>{mask:&'a Selection,by_row:BTreeMap<u32,Vec<(u32,&'a [u16])>>}
impl<'a> Rows<'a>{
    fn new(mask:&'a Selection)->Self{
        let mut by_row=BTreeMap::<u32,Vec<(u32,&[u16])>>::new();
        for ([x,y],page) in mask.iter(){by_row.entry(y).or_default().push((x*EDGE,page));}
        Self{mask,by_row}
    }
    fn each(&self,y:u32,cut:u16,mut f:impl FnMut(u32,u32)->Result<()>)->Result<()>{
        let width=self.mask.size()[0];
        let mut start=None;
        let mut span=|x:u32,on:bool|->Result<()>{
            if on {if start.is_none(){start=Some(x);}}
            else if let Some(a)=start.take() && x>a{f(a,x)?;}
            Ok(())
        };
        let mut previous=0;
        if let Some(pages)=self.by_row.get(&(y/EDGE)){
            let row=y as usize%SIDE*SIDE;
            for &(x,page) in pages{
                if x>previous{span(previous,self.mask.base()>=cut)?;}
                previous=width.min(x+EDGE);
                let mut last=None;
                for (i,&a) in page[row..row+(previous-x) as usize].iter().enumerate(){
                    let on=a>=cut;
                    if last!=Some(on){span(x+i as u32,on)?;last=Some(on);}
                }
            }
        }
        if previous<width{span(previous,self.mask.base()>=cut)?;}
        span(width,false)
    }
}
fn label(mask:&Selection,seeds:&[Coord],seed_mask:Option<&Selection>,diagonal:bool,cutoff:u16,work:Work<'_>)->Result<(Vec<Span>,u64)>{
    valid_size(mask.size())?;
    work.check()?;
    if seed_mask.is_some_and(|s|s.size()!=mask.size()){return Err(INVALID.into());}
    let index_bytes=(mask.bytes()+seed_mask.map_or(0,Selection::bytes))/PAGE_BYTES*128+seeds.len()*32;
    let work=work.reserve(index_bytes)?;
    let rows=Rows::new(mask);
    let chosen=seed_mask.map(Rows::new);
    let mut seeds=seeds.to_vec();
    seeds.sort_unstable_by_key(|p|(p[1],p[0]));
    let mut seed_index=0;
    let mut nodes=Vec::<Span>::new();
    let mut previous=0..0;
    let mut row_hits=Vec::new();
    let guard=u32::from(diagonal);
    let h=mask.size()[1];
    let mut populated=0u64;
    for y in 0..h{
        if y%16==0{work.check()?;}
        row_hits.clear();
        if let Some(src)=&chosen{
            src.each(y,32768,|x,x1|{row_hits.push((x,x1));Ok(())})?;
        }
        while seed_index<seeds.len()&&seeds[seed_index][1]<y{seed_index+=1;}
        let mut hit_index=0;
        let start=nodes.len();
        let mut left=previous.start;
        rows.each(y,cutoff.max(1),|x0,x1|{
            work.reserve((nodes.len()+1)*size_of::<Span>()*2+row_hits.len()*16)?;
            if nodes.len()>=u32::MAX as usize{return Err(LIMITED.into());}
            while hit_index<row_hits.len()&&row_hits[hit_index].1<=x0{hit_index+=1;}
            while seed_index<seeds.len()&&seeds[seed_index][1]==y&&seeds[seed_index][0]<x0{seed_index+=1;}
            let hit=row_hits.get(hit_index).is_some_and(|&(a,_)|a<x1)||
                seeds.get(seed_index).is_some_and(|p|p[1]==y&&p[0]<x1);
            let here=nodes.len();
            nodes.push(Span{x0,x1,y,parent:here as u32,hit});
            populated+=u64::from(x1-x0);
            while left<previous.end&&nodes[left].x1+guard<=x0{left+=1;}
            for i in left..previous.end{
                if nodes[i].x0>=x1+guard{break;}
                join(&mut nodes,here,i);
            }
            Ok(())
        })?;
        previous=start..nodes.len();
    }
    Ok((nodes,populated))
}
pub fn connected(mask:&Selection,seeds:&[Coord],seed_mask:Option<&Selection>,diagonal:bool,work:Work<'_>)->Result<Selection>{
    let [w,h]=mask.size();
    valid_size(mask.size())?;
    work.check()?;
    if mask.bytes()==0 && seed_mask.is_none() {
        if seeds.iter().any(|p|p[0]<w&&p[1]<h){return Ok(mask.clone());}
        return Ok(Selection::new(mask.size(),0));
    }
    let (mut nodes,populated)=label(mask,seeds,seed_mask,diagonal,1,work)?;
    let mut selected=0u64;
    for i in 0..nodes.len(){
        if i%8192==0{work.check()?;}
        let k=root(&mut nodes,i);
        nodes[i].hit=nodes[k].hit;
        if nodes[i].hit{selected+=u64::from(nodes[i].x1-nodes[i].x0);}
    }
    if selected==0{return Ok(Selection::new(mask.size(),0));}
    if selected==populated{return Ok(mask.clone());}
    let work=work.reserve(nodes.capacity()*size_of::<Span>())?;
    let keep=mask.base()!=0 && 2*selected>=u64::from(w)*u64::from(h);
    let mut out=if keep{mask.clone()}else{Selection::new(mask.size(),0)};
    for (index,n) in nodes.into_iter().enumerate(){
        if index%512==0{work.check()?;}
        if n.hit==keep{continue;}
        if keep{
            put(&mut out,n.x0,n.y,n.x1,0,work)?;
        }else{
            let mut x=n.x0;
            while x<n.x1{
                let source=mask.row(x,n.y);
                let len=source.len().min((n.x1-x) as usize);
                put_row(&mut out,x,n.y,&source[..len],work)?;
                x+=len as u32;
            }
        }
    }
    out.trim();
    Ok(out)
}

#[derive(Clone)]
pub struct Object{
    pub mask:Selection,pub bounds:[u32;4],pub pixels:u64,
}
pub fn objects(mask:&Selection,minimum:u64,cutoff:u16,diagonal:bool,largest:bool,work:Work<'_>)->Result<Vec<Object>>{
    let (mut spans,_)=label(mask,&[],None,diagonal,cutoff,work)?;
    let local=work.reserve(spans.capacity()*size_of::<Span>()+spans.len()*16)?;
    let mut sizes=vec![0u64;spans.len()];
    for i in 0..spans.len(){
        if i%8192==0{work.check()?;}
        let k=root(&mut spans,i);
        spans[i].parent=k as u32;
        sizes[k]+=u64::from(spans[i].x1-spans[i].x0);
    }
    let single=if largest{sizes.iter().copied().enumerate().max_by_key(|(_,size)|*size).map(|(i,_)|i)}else{None};
    let mut ids=vec![usize::MAX;spans.len()];
    let mut result=Vec::new();
    for (id,n) in sizes.into_iter().enumerate(){
        if n<minimum.max(1)||single.is_some_and(|key|key!=id){continue;}
        if result.len()==128{return Err("对象超过 128 个，请提高最小面积或缩小范围".into());}
        let [w,h]=mask.size();
        let m=if n==u64::from(w)*u64::from(h){mask.clone()}else{Selection::new(mask.size(),0)};
        ids[id]=result.len();result.push(Object{mask:m,bounds:[w,h,0,0],pixels:n});
    }
    let mut held=0;
    for (i,span) in spans.into_iter().enumerate(){
        if i%1024==0{work.check()?;}
        let Some(obj)=result.get_mut(ids[span.parent as usize])else{continue;};
        let b=&mut obj.bounds;
        b[0]=b[0].min(span.x0);b[1]=b[1].min(span.y);b[2]=b[2].max(span.x1);b[3]=b[3].max(span.y+1);
        if obj.mask.same(mask){continue;}
        let before=obj.mask.bytes();
        let current=local.reserve(held-before)?;
        let mut x=span.x0;
        while x<span.x1{
            let row=mask.row(x,span.y);
            let n=row.len().min((span.x1-x) as usize);
            put_row(&mut obj.mask,x,span.y,&row[..n],current)?;
            x+=n as u32;
        }
        held+=obj.mask.bytes()-before;
    }
    result.sort_by_key(|o|(o.bounds[1],o.bounds[0]));
    Ok(result)
}
