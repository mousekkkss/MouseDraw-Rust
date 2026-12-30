//! Apply document geometry to existing margins, preserving integer turns and
//! flips exactly. An ordinary layer transform can create additional margins.
use super::*;
const BLOCK:i32=32;
const INVALID:&str="图层复合的画布外区域无法完成变换，已保留原稿";

struct Samples{
    size:Coord,
    spans:BTreeMap<(i32,i32),Vec<Color>>,
    image:Option<Tiles>,
    base:Color,
    targets:BTreeSet<[i32;2]>,
    remaining:usize,
    work:usize,
}
impl Samples{
    fn include(&mut self,op:Matrix,target:Coord,rect:[i32;4],inside:bool)->Result<()>{
        let [l,t,r,b]=rect.map(f64::from);
        let mut min=[f64::INFINITY;2];
        let mut max=[f64::NEG_INFINITY;2];
        let mut side=None;
        for p in [[l,t],[r,t],[r,b],[l,b]]{
            let z=op.0[6]*p[0]+op.0[7]*p[1]+op.0[8];
            if z.abs()<1e-12||side.is_some_and(|v|v!=(z>0.)){return Err(INVALID.into());}
            side=Some(z>0.);
            for (i,n) in op.map(p).into_iter().enumerate(){
                if !n.is_finite()||n.abs()>30_000_000.{return Err(INVALID.into());}
                min[i]=min[i].min(n);max[i]=max[i].max(n);
            }
        }
        if inside&&min[0]>=0.&&min[1]>=0.&&max[0]<=f64::from(target[0])&&max[1]<=f64::from(target[1]){
            return Ok(());
        }
        let [x0,y0]=min.map(|v|(v.floor() as i32).div_euclid(BLOCK));
        let [x1,y1]=max.map(|v|(v.ceil() as i32-1).div_euclid(BLOCK));
        if x1<x0||y1<y0{return Ok(());}
        let count=(x1-x0+1)as usize;
        let count=count.checked_mul((y1-y0+1)as usize).ok_or(RANGE)?;
        self.work=self.work.checked_sub(count).ok_or(RANGE)?;
        if count>self.remaining/96{return Err(RANGE.into());}
        for by in y0..=y1{for bx in x0..=x1{
            if self.targets.insert([bx,by]){
                self.remaining=self.remaining.checked_sub(96).ok_or(RANGE)?;
                if self.targets.len()>262144{return Err(RANGE.into());}
            }
        }}
        Ok(())
    }
    fn inside(&self,x:i32,y:i32)->bool{x>=0&&y>=0&&x<self.size[0] as i32&&y<self.size[1] as i32}
    fn at(&self,x:i32,y:i32)->Color{
        if self.inside(x,y){
            let Some(image)=&self.image else{return self.base;};
            let [x,y]=[x,y].map(|v|v as u32);
            return image.tile(tiles::coord(x,y)).map_or(self.base,|p|p.span(tiles::offset(x,y),1)[0]);
        }
        let Some((&(row,left),span))=self.spans.range(..=(y,x)).next_back()else{return self.base;};
        if row!=y{return self.base;}
        span.get((x-left) as usize).copied().unwrap_or(self.base)
    }
    fn sample(&self,[px,py]:[f64;2])->Color{
        let mut x=px-0.5;
        let mut y=py-0.5;
        if self.image.is_none(){
            // Do not interpolate the exterior against an invented transparent
            // canvas. The workbench has already resampled the central plane.
            if px<0.{x=x.min(-1.);}
            if py<0.{y=y.min(-1.);}
            if px>=f64::from(self.size[0]){x=x.max(self.size[0] as f64);}
            if py>=f64::from(self.size[1]){y=y.max(self.size[1] as f64);}
        }
        let ix=x.floor()as i32;let iy=y.floor()as i32;
        let u=x-f64::from(ix);let v=y-f64::from(iy);
        let first=self.at(ix,iy);
        if u<1e-10&&v<1e-10{return first;}
        let samples=[first,self.at(ix+1,iy),self.at(ix,iy+1),self.at(ix+1,iy+1)];
        let mut premul=[0.;3];let mut rgb=[0.;3];let mut alpha=0.;
        for (p,w) in samples.into_iter().zip([(1.-u)*(1.-v),u*(1.-v),(1.-u)*v,u*v]){
            let a=w*f64::from(p[3]);alpha+=a;
            for i in 0..3{premul[i]+=f64::from(p[i])*a;rgb[i]+=f64::from(p[i])*w;}
        }
        let mut color=[0,0,0,alpha.round() as u16];
        for i in 0..3{color[i]=(if alpha>0.{premul[i]/alpha}else{rgb[i]}).round() as u16;}
        color
    }
    fn draw(&self,out:&mut Map,inverse:Matrix,ctx:&Context)->Result<()>{
        let mut line=[CLEAR;BLOCK as usize];
        for &[bx,by] in &self.targets{
            ctx.checkpoint()?;
            let x=bx*BLOCK;
            for y in by*BLOCK..(by+1)*BLOCK{
                let mut n=0;
                for i in 0..BLOCK{
                    let pos=inverse.map([(x+i)as f64+0.5,y as f64+0.5]);
                    let visible=x+i>=0&&y>=0&&x+i<out.size[0] as i32&&y<out.size[1] as i32;
                    let known=pos.iter().all(|v|v.is_finite()&&v.abs()<30_000_128.);
                    let inside=known&&self.inside(pos[0].floor()as i32,pos[1].floor()as i32);
                    if known&&(!inside||!visible&&self.image.is_some()){
                        line[n]=self.sample(pos);n+=1;
                    }else if n>0{
                        out.emit(x+i-n as i32,y,&line[..n])?;n=0;
                    }
                }
                if n>0{out.emit(x+BLOCK-n as i32,y,&line[..n])?;}
            }
        }
        Ok(())
    }
}
struct Geometry<'a>{
    source:Coord,
    original:Option<&'a Document>,
    op:Matrix,
    ctx:&'a Context,
    budget:usize,
}
impl Geometry<'_>{
    fn render(&mut self,d:&mut Document,id:u64,role:&str,data:Tiles,base:Color,from:Option<Tiles>)->Result<Tiles>{
        let key=format!("{EDGE_PREFIX}{role}");
        let has_edge=d.layer(id).ok_or(MISS)?.metadata.contains_key(&key);
        if !has_edge&&from.as_ref().is_none_or(Tiles::is_empty){return Ok(data);}
        let mut src=Samples{
            size:self.source,spans:BTreeMap::new(),image:from,base,targets:BTreeSet::new(),remaining:self.budget,
            work:(self.budget/8).min(16<<20),
        };
        let size=d.dimensions();
        if has_edge{
            decode(d,id,&key,self.source,self.ctx,|x,y,line|{
                src.remaining=src.remaining.checked_sub(96+line.len()*8).ok_or(RANGE)?;
                src.include(self.op,size,[x,y,x+line.len()as i32,y+1],false)?;
                if src.spans.insert((y,x),line.to_vec()).is_some(){return Err(CORRUPT.into());}
                Ok(())
            })?;
        }
        if let Some(image)=src.image.clone(){
            for ([u,v],_) in image.iter(){
                self.ctx.checkpoint()?;
                let x=u*EDGE;let y=v*EDGE;
                let r=(x+EDGE).min(self.source[0]);let b=(y+EDGE).min(self.source[1]);
                src.include(self.op,size,[x,y,r,b].map(|q|q as i32),true)?;
            }
        }
        if src.targets.is_empty(){
            d.layer_mut(id).ok_or(MISS)?.metadata.remove(&key);
            return Ok(data);
        }
        let wide=d.depth==Depth::Sixteen||role!="pixels";
        let mut out=Map::new(size,base,data,src.remaining,wide);
        src.draw(&mut out,self.op.inverse()?,self.ctx)?;
        let charge=src.remaining-out.free;
        let mut free=src.remaining;
        let pixels=out.finish(d,id,&key,&mut free,self.ctx)?;
        self.budget=self.budget.checked_sub(charge).ok_or(RANGE)?;
        Ok(pixels)
    }
    fn layer(&mut self,d:&mut Document,id:u64,mask:Option<bool>)->Result<()>{
        self.ctx.checkpoint()?;
        let layer=d.layer(id).ok_or(MISS)?;
        let only_mask=mask==Some(true)&&!layer.mask_linked;
        let move_mask=layer.mask.is_some()&&(mask!=Some(false)||layer.mask_linked);
        let smart=is_smart(layer);
        let source=self.original.and_then(|doc|doc.layer(id));
        if !only_mask&&!smart&&!layer.group{
            let data=layer.pixels.clone();
            let old=source.map(|l|l.pixels.clone());
            let pixels=self.render(d,id,"pixels",data,CLEAR,old)?;
            d.layer_mut(id).ok_or(MISS)?.pixels=pixels;
        }
        if move_mask{
            let l=d.layer(id).ok_or(MISS)?;
            let data=l.mask.clone().ok_or(MISS)?;
            let base=[0,0,0,l.mask_default];
            let old=source.and_then(|l|l.mask.clone());
            let pixels=self.render(d,id,"mask",data,base,old)?;
            d.layer_mut(id).ok_or(MISS)?.mask=Some(pixels);
        }
        if !only_mask{
            let prefix=effect::plane_prefix(id);
            let keys=d.planes.range(prefix.clone()..).take_while(|(name,_)|name.starts_with(&prefix))
                .map(|(key,_)|key.clone()).collect::<Vec<_>>();
            let vector=vector_mask::key(id);
            let linked=mask.is_none()||!mousedraw_paths::layer_mask(d.layer(id).ok_or(MISS)?)?.is_some_and(|m|!m.linked);
            for key in keys.into_iter().chain((linked&&d.planes.contains_key(&vector)).then_some(vector)){
                if smart&&key==effect::source_key(id){continue;}
                let role=key.strip_prefix(&prefix).map_or_else(||"vector".to_owned(),|name|format!("fx.{name}"));
                let data=d.planes.get(&key).ok_or(MISS)?.clone();
                let old=self.original.and_then(|doc|doc.planes.get(&key).cloned());
                let pixels=self.render(d,id,&role,data,vector_mask::base_for(d,&key),old)?;
                d.planes.insert(key,pixels);
            }
        }
        if mask.is_some(){
            let layer=d.layer_mut(id).ok_or(MISS)?;
            let at=model::origins(layer)?;
            let map=|p:Point|{let [x,y]=self.op.map([p.x,p.y]);Point{x,y}};
            let p=if only_mask{at[0]}else{map(at[0])};
            let m=if move_mask{map(at[1])}else{at[1]};
            model::set_origins(layer,[p,m])?;
        }
        Ok(())
    }
}
pub(in crate::comps) fn canvas_edges(d:&mut Document,source:Coord,matrix:[f64;9],budget:usize,ctx:&Context)->Result<usize>{
    let ids=d.layers.iter().filter(|l|has_edges(l)).map(|l|l.id).collect::<Vec<_>>();
    if ids.is_empty(){return Ok(0);}
    let mut job=Geometry{source,original:None,op:Matrix(matrix),ctx,budget};
    for id in ids{job.layer(d,id,None)?;}
    model::prune(d);
    Ok(budget-job.budget)
}
fn has_edges(l:&Layer)->bool{l.metadata.keys().any(|k|k.starts_with(EDGE_PREFIX))}
pub(in crate::comps) fn layer_edges(d:&mut Document,old:&Document,id:u64,mask:bool,matrix:[f64;9],budget:usize,ctx:&Context)->Result<usize>{
    if !model::present(old)&&!has_edges(d.layer(id).ok_or(MISS)?){return Ok(0);}
    let mut job=Geometry{source:old.dimensions(),original:Some(old),op:Matrix(matrix),ctx,budget};
    job.layer(d,id,Some(mask))?;
    model::prune(d);
    Ok(budget-job.budget)
}
