use super::*;
use grid::Lattice;
use std::collections::BTreeMap;

pub(crate) struct Reader<'a>{
    pages:Vec<Option<&'a Tile>>,cols:usize,w:i32,h:i32,
}
impl<'a> Reader<'a>{
    pub fn new(doc:&'a Document,cap:&mut Budget)->Result<Self>{
        let cols=doc.width.div_ceil(EDGE)as usize;
        let count=cols*doc.height.div_ceil(EDGE)as usize;
        cap.take(count*size_of::<Option<&Tile>>())?;
        let mut pages=vec![None;count];
        for ([x,y],tile) in doc.active_layer().pixels.iter(){
            let at=y as usize*cols+x as usize;
            if at>=count||x as usize>=cols{return Err(INVALID.into());}
            pages[at]=Some(tile.as_ref());
        }
        Ok(Self{pages,cols,w:doc.width as i32,h:doc.height as i32})
    }
    #[inline]
    pub fn get(&self,x:i32,y:i32)->Color{
        if x<0||x>=self.w||y<0||y>=self.h{return CLEAR;}
        let (x,y)=(x as usize,y as usize);
        self.pages[y/SIDE*self.cols+x/SIDE].map_or(CLEAR,|p|p.pixel((y%SIDE)*SIDE+x%SIDE))
    }
    fn accumulate(&self,[x,y]:Point,w:f64,out:&mut[f64;4]){
        let (x,y)=(x-0.5,y-0.5);
        let u=x.floor()as i32;
        let v=y.floor()as i32;
        let fx=x-u as f64;
        let fy=y-v as f64;
        for (i,j,fac) in [(u,v,(1.-fx)*(1.-fy)),(u+1,v,fx*(1.-fy)),
            (u,v+1,(1.-fx)*fy),(u+1,v+1,fx*fy)]{
            if fac<=0.{continue;}
            let p=self.get(i,j);
            let alpha=fac*w*f64::from(p[3]);
            for k in 0..3{out[k]+=alpha*f64::from(p[k]);}
            out[3]+=alpha;
        }
    }
    #[inline]
    fn copy(&self,stamp:Stamp,x:i32,y:i32)->Color{
        let q=stamp.quadrature();
        let mut sum=[0.;4];
        if q==1{
            let p=stamp.inverse([x as f64+0.5,y as f64+0.5]);
            if (p[0]-0.5).fract()==0.&&(p[1]-0.5).fract()==0.{
                return self.get(p[0].floor()as i32,p[1].floor()as i32);
            }
            self.accumulate(p,1.,&mut sum);
        }else{
            let step=1./f64::from(q);
            for j in 0..q{
                for i in 0..q{
                    let p=stamp.inverse([f64::from(x)+(i as f64+0.5)*step,
                        f64::from(y)+(j as f64+0.5)*step]);
                    self.accumulate(p,step*step,&mut sum);
                }
            }
        }
        if sum[3]<0.5{return CLEAR;}
        [(sum[0]/sum[3]).round()as u16,(sum[1]/sum[3]).round()as u16,
            (sum[2]/sum[3]).round()as u16,sum[3].round()as u16]
    }
}
fn combine(back:Color,front:Color)->Color{
    if front[3]==0{return back;}
    if back[3]==0||front[3]==FULL{return front;}
    blend(back,front,FULL,Blend::Normal)
}
fn publish(old:Color,front:Color,amount:u16,locked:bool,depth:Depth)->Color{
    if amount==0||front[3]==0||locked&&old[3]==0{return old;}
    let mut base=old;
    if locked{base[3]=FULL;}
    let mut result=if amount==FULL{combine(base,front)}else{blend(base,front,amount,Blend::Normal)};
    if locked{result[3]=old[3];}
    let result=quantize(result,depth);
    // A tiny source/selection product may round to no coverage at the
    // working depth. Never replace the hidden colour or allocate a new
    // destination page when this copy deposited nothing.
    if old[3]==0&&result[3]==0{old}else{result}
}

struct Job<'a>{
    doc:&'a Document,ctx:&'a Context,
    reader:Reader<'a>,cap:Budget,clip:Rect,tiles:Tiles,changed:bool,
    scratch:Vec<Color>,
}
impl Job<'_>{
    fn page(
        &mut self,key:Coord,ids:&[usize],stamps:&[Stamp],grid:Option<Lattice>,
    )->Result<()>{
        self.ctx.checkpoint()?;
        let Some(rect)=intersect(self.clip,page(key))else{return Ok(());};
        let l=self.doc.active_layer();
        let old=l.pixels.tile(key);
        if l.alpha_lock&&old.is_none(){return Ok(());}
        let selection=self.doc.selection.as_ref();
        let alpha=selection.map_or(FULL,Selection::base);
        let coverage=selection.and_then(|sel|sel.page(key));
        if alpha==0&&coverage.is_none(){return Ok(());}
        let index=|x:i32,y:i32|tiles::offset(x as u32,y as u32);
        let front=&mut self.scratch;
        front.fill(CLEAR);
        if let Some(g)=grid{
            self.cap.spend(area(rect).saturating_mul(g.cost()))?;
            for y in rect[1]..rect[3]{
                if y%16==0||g.cost()>64{self.ctx.checkpoint()?;}
                for x in rect[0]..rect[2]{
                    front[index(x,y)]=g.sample(x,y,|u,v|self.reader.get(u,v));
                }
            }
        }else{
            for &id in ids{
                let stamp=stamps[id];
                let Some(clip)=intersect(rect,stamp.region())else{continue;};
                self.cap.spend(area(clip)*u64::from(stamp.quadrature().pow(2)))?;
                self.ctx.checkpoint()?;
                for y in clip[1]..clip[3]{
                    for x in clip[0]..clip[2]{
                        let p=&mut front[index(x,y)];
                        *p=combine(*p,self.reader.copy(stamp,x,y));
                    }
                }
            }
        }
        let mut next:Option<Vec<Color>>=None;
        for y in rect[1]..rect[3]{
            for x in rect[0]..rect[2]{
                let i=index(x,y);
                if front[i][3]==0{continue;}
                let before=old.map_or(CLEAR,|t|t.pixel(i));
                let weight=coverage.map_or(alpha,|m|m[i]);
                let after=publish(before,front[i],weight,l.alpha_lock,self.doc.depth);
                if before==after{continue;}
                if next.is_none(){
                    self.cap.take(tiles::BYTES+512)?;
                    next=Some(old.map_or_else(||vec![CLEAR;PIXELS],|v|v.read_pixels().into_owned()));
                }
                if let Some(data)=&mut next{data[i]=after;}
            }
        }
        if let Some(values)=next{
            self.tiles.set(key,Tile::from_pixels(values).map(Arc::new));
            self.changed=true;
        }
        Ok(())
    }

    // Assign bounded page ranges per instance. For a sparse source, use
    // its occupied pages instead of scanning a large empty rectangle.
    fn copies(&mut self,source:&Source,s:&Spec)->Result<()>{
        let stamps=placements(source,s)?;
        let mut index=BTreeMap::<Coord,Vec<usize>>::new();
        let src=&self.doc.active_layer().pixels;
        let sparse=area(source.bounds)>4*src.len()as u64*PIXELS as u64;
        let ctx=self.ctx;
        let mut visits=0usize;
        for (i,stamp) in stamps.iter().enumerate(){
            self.ctx.checkpoint()?;
            let mut append=|bounds:Rect|->Result<()>{
                let Some(part)=intersect(bounds,self.clip)else{return Ok(());};
                for key in keys(part){
                    visits+=1;
                    if visits.is_multiple_of(1024){ctx.checkpoint()?;}
                    let bucket=index.entry(key).or_default();
                    if bucket.last()==Some(&i){continue;}
                    if bucket.is_empty(){self.cap.take(160)?;}
                    self.cap.take(16)?;
                    bucket.push(i);
                }
                Ok(())
            };
            if sparse{
                for (slot,(key,_)) in src.iter().enumerate(){
                    if slot.is_multiple_of(1024){ctx.checkpoint()?;}
                    if let Some(bounds)=intersect(source.bounds,page(key)){append(stamp.cover(bounds))?;}
                }
            }else{append(stamp.region())?;}
        }
        for (key,ids) in index{self.page(key,&ids,&stamps,None)?;}
        Ok(())
    }
}
/// Apply all copies to a COW result. Only the final assignment publishes
/// pixels. Returns false when all copies are clipped or visually identical.
pub fn apply(doc:&mut Document,source:&Source,s:&Spec,budget:usize,ctx:&Context)->Result<bool>{
    ctx.checkpoint()?;
    source.validate(doc,s)?;
    let mut clip=source.page();
    if let Some(mask)=&doc.selection{
        let Some(bounds)=mask.bounds()else{return Ok(false);};
        let Some(c)=intersect(clip,bounds.map(|v|v as i32))else{return Ok(false);};
        clip=c;
    }
    let mut cap=Budget{remaining:budget,work:MAX_WORK};
    cap.take(tiles::BYTES+65536+doc.active_layer().pixels.len()*64)?;
    let reader=Reader::new(doc,&mut cap)?;
    let mut job=Job{doc,ctx,reader,cap,clip,tiles:doc.active_layer().pixels.clone(),changed:false,
        scratch:vec![CLEAR;PIXELS]};
    if matches!(s.kind,Kind::Stitch|Kind::Tile){
        let g=Lattice::new(source,s)?;
        if g.cost()>4096{return Err(COMPLEX.into());}
        let Some(c)=intersect(clip,g.clip)else{return Ok(false);};
        job.clip=c;
        if area(c).saturating_mul(g.cost())>MAX_WORK&&doc.selection.is_none(){return Err(COMPLEX.into());}
        for key in keys(c){job.page(key,&[],&[],Some(g))?;}
    }else{
        job.copies(source,s)?;
    }
    ctx.checkpoint()?;
    if !job.changed{return Ok(false);}
    let pixels=job.tiles;
    doc.active_mut().pixels=pixels;
    Ok(true)
}

/// Fast overlay for direct manipulation. Sampling is bounded by the
/// display, and the returned patch contains only additional instances.
pub fn preview(
    doc:&Document,source:&Source,s:&Spec,edge:u32,budget:usize,ctx:&Context,
)->Result<Patch>{
    ctx.checkpoint()?;
    source.validate(doc,s)?;
    let grid=matches!(s.kind,Kind::Stitch|Kind::Tile).then(||Lattice::new(source,s)).transpose()?;
    let copies=if grid.is_none(){placements(source,s)?}else{vec![]};
    let count=grid.map_or(copies.len()as u64,Lattice::cost).max(1);
    if count>4096{return Err(COMPLEX.into());}
    let limit=(8_000_000f64/count as f64).sqrt().clamp(32.,f64::from(edge.clamp(32,1536)))as u32;
    let long=doc.width.max(doc.height);
    let size=source.size.map(|n|((u64::from(n)*u64::from(limit.min(long))+u64::from(long/2))/u64::from(long)).max(1)as u32);
    let [w,h]=size;
    let mut cap=Budget{remaining:budget,work:MAX_WORK};
    cap.take(w.div_ceil(EDGE)as usize*h.div_ceil(EDGE)as usize*(tiles::BYTES+512)+8*w as usize)?;
    let reader=Reader::new(doc,&mut cap)?;
    let mut pixels=Tiles::default();
    let mut line=vec![CLEAR;w as usize];
    let layer=doc.active_layer();
    let opacity=mousedraw_canvas::mul(layer.opacity,layer.fill_opacity);
    let center=|v:u32,d:u32,n:u32|(((2*v+1)as u64*u64::from(d))/u64::from(n*2))as i32;
    for j in 0..h{
        ctx.checkpoint()?;
        let y=center(j,doc.height,h);
        for (i,p) in line.iter_mut().enumerate(){
            let x=center(i as u32,doc.width,w);
            *p=CLEAR;
            if layer.alpha_lock&&reader.get(x,y)[3]==0{continue;}
            if let Some(g)=grid{
                if inside([x,y],g.clip){*p=g.sample(x,y,|a,b|reader.get(a,b));}
            }else{
                for &stamp in &copies{
                    if inside([x,y],stamp.region()){
                        *p=combine(*p,reader.copy(stamp,x,y));
                    }
                }
            }
            if p[3]>0{
                let selection=doc.selection.as_ref().map_or(FULL,|m|m.value(x as u32,y as u32));
                let masked=mousedraw_canvas::vector_mask::weight(doc,layer,x as u32,y as u32);
                p[3]=mousedraw_canvas::mul(mousedraw_canvas::mul(p[3],opacity),mousedraw_canvas::mul(masked,selection));
            }
        }
        pixels.blit([0,j],[w,1],&line,w);
    }
    Ok(Patch{size,pixels})
}
fn inside([x,y]:[i32;2],a:Rect)->bool{x>=a[0]&&x<a[2]&&y>=a[1]&&y<a[3]}
