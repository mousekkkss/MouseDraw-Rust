use super::*;
use mousedraw_canvas::{Color,Document,CLEAR};
use std::collections::HashSet;

#[derive(Clone,Copy,Debug)]
pub struct Match {
    pub source:Source,
    pub tolerance:f32,
    pub contiguous:bool,
    pub diagonal:bool,
    pub sample_radius:u8,
    pub antialias:bool,
    pub gap:u8,
}
impl Default for Match{
    fn default()->Self{Self{source:Source::Merged,tolerance:32.,contiguous:true,diagonal:false,sample_radius:0,antialias:true,gap:0}}
}
impl Match{
    fn threshold(self)->Result<u16>{
        if !(0.0..=255.0).contains(&self.tolerance)||self.sample_radius>50||self.gap>32{return Err(INVALID.into());}
        Ok(word(257.*f64::from(self.tolerance)))
    }
}

fn distance(p:Color,q:Color)->u16{
    let mut d=p[3].abs_diff(q[3]);
    if p[3]!=0&&q[3]!=0{for i in 0..3{d=d.max(p[i].abs_diff(q[i]));}}
    d
}
fn canonical(p:Color)->Color{if p[3]==0{CLEAR}else{p}}

// A median partition indexes exact 16-bit color samples. Neither high
// palette cardinality nor a small tolerance can collapse neighboring words.
struct Palette {values:Vec<Color>,clear:bool,min_alpha:u16}
impl Palette{
    fn build(mut set:HashSet<Color>,work:Work<'_>)->Result<Self>{
        let clear=set.remove(&CLEAR);
        let min_alpha=if clear{0}else{set.iter().map(|v|v[3]).min().unwrap_or(FULL)};
        let mut values:Vec<_>=set.into_iter().collect();
        fn split(v:&mut [Color],axis:usize,work:Work<'_>)->Result<()>{
            if v.len()<=16{return Ok(());}
            if v.len()>4096{work.check()?;}
            let (lo,_,hi)=v.select_nth_unstable_by_key(v.len()/2,|p|p[axis]);
            split(lo,(axis+1)%4,work)?;
            split(hi,(axis+1)%4,work)
        }
        split(&mut values,0,work)?;
        Ok(Self{values,clear,min_alpha})
    }
    fn nearest(&self,p:Color,stop:u16,limit:u16)->u16{
        fn search(data:&[Color],axis:usize,p:Color,stop:u16,best:&mut u16){
            if *best<=stop{return;}
            if data.len()<=16{
                for &q in data{*best=(*best).min(distance(p,q));if *best<=stop{return;}}
                return;
            }
            let n=data.len()/2;
            let mid=data[n];
            *best=(*best).min(distance(p,mid));
            if *best<=stop{return;}
            let (l,r)=(&data[..n],&data[n+1..]);
            let (near,far)=if p[axis]<mid[axis]{(l,r)}else{(r,l)};
            search(near,(axis+1)%4,p,stop,best);
            if p[axis].abs_diff(mid[axis])<*best{search(far,(axis+1)%4,p,stop,best);}
        }
        if p[3]==0{return self.min_alpha;}
        let mut best=if self.clear{p[3].min(limit)}else{limit};
        search(&self.values,0,p,stop,&mut best);
        best
    }
}

fn match_field(read:Reader<'_>,palette:&Palette,opt:Match,soft:bool,work:Work<'_>)->Result<Selection>{
    let tolerance=opt.threshold()?;
    let radius=if soft{tolerance.saturating_mul(2)}else if opt.antialias&&tolerance>0{tolerance.saturating_add(257)}else{tolerance};
    let score=|p|{
        let d=palette.nearest(p,tolerance,radius.saturating_add(1));
        if d<=tolerance{FULL}
        else if d>=radius{0}
        else{word(65535.*f64::from(radius-d)/f64::from(radius-tolerance))}
    };
    let base=score(read.base());
    let mut out=Selection::new(read.size(),base);
    let keys=read.keys(work)?;
    let work=work.reserve(keys.len()*64+tiles::BYTES+PAGE_BYTES)?;
    let [width,height]=read.size();
    for key in keys{
        work.check()?;
        let pixels=read.tile(key);
        let mut page=vec![base;PIXELS];
        let w=(width-key[0]*EDGE).min(EDGE) as usize;
        let h=(height-key[1]*EDGE).min(EDGE) as usize;
        for y in 0..h{
            for i in y*SIDE..y*SIDE+w{page[i]=score(pixels[i]);}
        }
        work.write(&mut out,key,page)?;
    }
    Ok(out)
}
pub fn color_range(doc:&Document,samples:&[Color],opt:Match,work:Work<'_>)->Result<Selection>{
    if samples.is_empty()||samples.len()>65536{return Err("请指定有效的取样颜色".into());}
    let work=work.reserve(samples.len()*64)?;
    let palette=Palette::build(samples.iter().copied().map(canonical).collect(),work)?;
    match_field(Reader::new(doc,opt.source)?,&palette,opt,true,work)
}
fn sample_average(read:Reader<'_>,[x,y]:Coord,r:u32)->(Color,Coord){
    if r==0{return (read.sample([x,y]),[x,y]);}
    let [w,h]=read.size();
    let xx=x.saturating_sub(r)..=(x+r).min(w-1);
    let yy=y.saturating_sub(r)..=(y+r).min(h-1);
    let mut sums=[0u64;4];
    let mut n=0u64;
    for j in yy.clone(){for i in xx.clone(){
        let p=canonical(read.sample([i,j]));
        for k in 0..4{sums[k]+=u64::from(p[k]);}
        n+=1;
    }}
    let target=sums.map(|s|((s+n/2)/n) as u16);
    let mut best=(FULL,u32::MAX);
    let mut pos=[x,y];
    for j in yy{for i in xx.clone(){
        let cost=(distance(target,read.sample([i,j])),x.abs_diff(i)+y.abs_diff(j));
        if cost<best{best=cost;pos=[i,j];}
    }}
    (target,pos)
}
fn retain(field:&Selection,seeds:&[Coord],scope:Option<&Selection>,opt:Match,work:Work<'_>)->Result<Selection>{
    if opt.gap==0{return connected(field,seeds,scope,opt.diagonal,work);}
    let radius=f32::from(opt.gap);
    let core=modify(field,Modify::Contract,radius,true,Corner::Round,work)?;
    let mut marks=scope.cloned().unwrap_or_else(||Selection::new(field.size(),0));
    for &[x,y] in seeds{
        if marks.page(tiles::coord(x,y)).is_none(){work.reserve(marks.bytes()+PAGE_BYTES)?;}
        marks.row_mut(x,y)[0]=FULL;
    }
    let local=work.reserve(core.bytes()+marks.bytes())?;
    let grown=modify(&marks,Modify::Expand,radius,true,Corner::Round,local)?;
    let region=connected(&core,&[],Some(&grown),opt.diagonal,local.reserve(grown.bytes())?)?;
    if region.bounds().is_none(){return connected(field,seeds,scope,opt.diagonal,work);}
    drop(core);drop(grown);drop(marks);
    let restored=modify(&region,Modify::Expand,radius,true,Corner::Round,work.reserve(region.bytes())?)?;
    combine(Some(field),&restored,Mode::Intersect,work.reserve(restored.bytes()+region.bytes())?)
}
pub fn wand(doc:&Document,points:&[Coord],opt:Match,work:Work<'_>)->Result<Selection>{
    opt.threshold()?;
    if points.is_empty()||points.len()>262144{return Err(INVALID.into());}
    let read=Reader::new(doc,opt.source)?;
    let work=work.reserve(points.len()*64)?;
    let mut seeds=Vec::new();
    let mut samples=HashSet::new();
    for (i,&pos) in points.iter().enumerate(){
        if i%64==0{work.check()?;}
        if pos[0]>=doc.width||pos[1]>=doc.height{continue;}
        let (p,seed)=sample_average(read,pos,u32::from(opt.sample_radius));
        samples.insert(canonical(p));
        seeds.push(seed);
    }
    if seeds.is_empty(){return Err("取样点超出画布".into());}
    let colors=Palette::build(samples,work)?;
    let mask=match_field(read,&colors,opt,false,work)?;
    if !opt.contiguous{return Ok(mask);}
    retain(&mask,&seeds,None,opt,work.reserve(mask.bytes())?)
}

pub fn similar(doc:&Document,opt:Match,work:Work<'_>)->Result<Selection>{
    let old=doc.selection.as_ref().ok_or("请先建立选区")?;
    let reader=Reader::new(doc,opt.source)?;
    let cutoff=if old.base()>=32768||old.iter().any(|(_,p)|p.iter().any(|&a|a>=32768)){32768}else{1};
    let mut keys=reader.keys(work)?;
    keys.extend(old.iter().map(|(k,_)|k));
    let local=work.reserve(keys.len()*64+tiles::BYTES)?;
    let mut palette=HashSet::new();
    let count=doc.width.div_ceil(EDGE) as usize*doc.height.div_ceil(EDGE) as usize;
    if old.base()>=cutoff&&keys.len()<count{palette.insert(canonical(reader.base()));}
    for key in keys{
        work.check()?;
        if old.page(key).is_none()&&old.base()<cutoff{continue;}
        let pixels=reader.tile(key);
        let [w,h]=doc.tile_size(key);
        let page=old.page(key);
        for y in 0..h as usize {
            for i in y*SIDE..y*SIDE+w as usize {
                if page.map_or(old.base(),|p|p[i])>=cutoff{
                    palette.insert(canonical(pixels[i]));
                }
            }
            local.reserve(palette.len()*48)?;
        }
    }
    if palette.is_empty(){return Ok(old.clone());}
    let palette=Palette::build(palette,work)?;
    let local=work.reserve(palette.values.len()*8)?;
    let field=match_field(reader,&palette,Match{antialias:false,..opt},false,local)?;
    let selected=if opt.contiguous{
        let seeds=remap(old,|v|if v>=cutoff{FULL}else{0},local.reserve(field.bytes())?)?;
        retain(&field,&[],Some(&seeds),opt,local.reserve(field.bytes()+seeds.bytes())?)?
    }else{field};
    let mut out=selected;
    // Existing partial boundaries must not be strengthened by this command.
    let work=work.reserve(old.bytes())?;
    if old.base()==0{
        for ([cx,cy],page) in old.iter(){
            work.check()?;
            let width=(doc.width-cx*EDGE).min(EDGE) as usize;
            let height=(doc.height-cy*EDGE).min(EDGE) as usize;
            for y in 0..height{
                if out.page([cx,cy]).is_none(){work.reserve(out.bytes()+PAGE_BYTES)?;}
                let row=out.row_mut(cx*EDGE,cy*EDGE+y as u32);
                for x in 0..width{let v=page[y*SIDE+x];if v>0{row[x]=v;}}
            }
        }
        out.trim();
    }else{
        let mut merged=old.clone();
        for (key,page) in old.iter(){
            work.check()?;
            let other=out.page(key);
            let values=page.iter().enumerate().map(|(i,&v)|if v>0{v}else{other.map_or(out.base(),|q|q[i])}).collect();
            work.write(&mut merged,key,values)?;
        }
        out=merged;
    }
    Ok(out)
}
