use super::*;

fn clipped([l,t,r,b]:Bounds,[x,y,u,v]:Bounds)->Option<Bounds>{
    let a=[l.max(x),t.max(y),r.min(u),b.min(v)];
    (a[0]<a[2]&&a[1]<a[3]).then_some(a)
}
fn tile_bounds([x,y]:Coord,margin:f64)->Bounds{
    let [l,t]=[x,y].map(|v|f64::from(v*EDGE));
    [l-margin,t-margin,l+EDGE as f64+margin,t+EDGE as f64+margin]
}
fn include(set:&mut BTreeSet<Coord>,bounds:Bounds,size:Coord,w:&mut Work<'_>)->Result<()>{
    let Some([l,t,r,b])=clipped(bounds,canvas(size)) else{return Ok(());};
    for y in t as u32/EDGE..(b.ceil() as u32).div_ceil(EDGE){
        for x in l as u32/EDGE..(r.ceil() as u32).div_ceil(EDGE){
            if set.insert([x,y]){w.reserve(48)?;}
        }
    }
    Ok(())
}
#[derive(Clone,Copy)]
pub(super) struct Surface<'a>{
    pub data:&'a Tiles,
    pub size:Coord,
    pub base:Color,
    pub selection:Option<&'a Selection>,
}
impl Surface<'_>{
    #[inline]
    pub fn sample(&self,x:u32,y:u32)->Color{
        let mut p=self.data.tile(tiles::coord(x,y)).map_or(self.base,|t|t.pixels()[tiles::offset(x,y)]);
        if let Some(mask)=self.selection{
            let v=mask.value(x,y);
            if v==0{return CLEAR;}
            p[3]=mul(p[3],v);
        }
        p
    }
}
struct Region<'a>{
    field:&'a Field,
    recent:usize,
    triangles:Vec<&'a Triangle>,
}
impl<'a> Region<'a>{
    fn new(field:&'a Field,key:Coord)->Self{
        let area=tile_bounds(key,0.);
        let triangles=field.triangles.iter().rev().filter(|t|intersects(area,t.bbox)).collect();
        Self{field,recent:0,triangles}
    }
    fn at(&mut self,p:Pt)->Option<Pt>{
        if let Some((_,inverse))=self.field.projection{
            if !contains(p,self.field.dest){return None;}
            let src=inverse.map(p);
            return contains(src,self.field.source).then_some(src);
        }
        if let Some(t)=self.triangles.get(self.recent)&&let Some(q)=t.at(p){return Some(q);}
        let (id,q)=self.triangles.iter().enumerate().find_map(|(i,t)|t.at(p).map(|q|(i,q)))?;
        self.recent=id;
        Some(q)
    }
}

fn sample<F:FnMut(u32,u32)->Color>(p:Pt,size:Coord,domain:Bounds,blank:Color,k:Kernel,mut get:F)->Color{
    let [x,y]=p;
    let [w,h]=size;
    let nearest=[x.floor() as i32,y.floor() as i32];
    let [ix,iy]=nearest;
    let read=|x:i32,y:i32,f:&mut F|{
        if x<0||x>=w as i32||y<0||y>=h as i32{return blank;}
        f(x as u32,y as u32)
    };
    let dx=x-ix as f64-0.5;
    let dy=y-iy as f64-0.5;
    if k==Kernel::Nearest||(dx.abs()<1e-9&&dy.abs()<1e-9){return read(ix,iy,&mut get);}
    let radius=k.radius() as i32;
    let start_x=(x-0.5).floor() as i32+1-radius;
    let start_y=(y-0.5).floor() as i32+1-radius;
    let mut xt=[0.;6];
    let mut yt=[0.;6];
    let mut total=[0.;2];
    for i in 0..2*radius{
        let ax=k.value(start_x as f64+i as f64+0.5-x);
        let ay=k.value(start_y as f64+i as f64+0.5-y);
        xt[i as usize]=ax;yt[i as usize]=ay;
        total[0]+=ax;total[1]+=ay;
    }
    let reciprocal=1./(total[0]*total[1]);
    let mut pixel=Accumulator::default();
    for j in 0..2*radius{
        let sy=start_y+j;
        let wy=yt[j as usize];
        if wy==0.{continue;}
        for i in 0..2*radius{
            let sx=start_x+i;
            let wx=xt[i as usize];
            if wx==0.{continue;}
            // Extend edge texels within the transformed object, but leave
            // samples outside the original document at the plane's default.
            let u=sx.clamp(domain[0].floor() as i32,(domain[2].ceil() as i32-1).max(domain[0].floor() as i32));
            let v=sy.clamp(domain[1].floor() as i32,(domain[3].ceil() as i32-1).max(domain[1].floor() as i32));
            pixel.add(read(u,v,&mut get),wx*wy*reciprocal);
        }
    }
    pixel.finish()
}
impl Field{
    fn candidates(&self,source:impl Iterator<Item=Coord>,size:Coord,k:Kernel,w:&mut Work<'_>)->Result<BTreeSet<Coord>>{
        let mut pages=BTreeSet::new();
        if let Some((forward,_))=self.projection{
            for key in source{
                let Some(part)=clipped(self.source,tile_bounds(key,k.radius()))else{continue;};
                let quad=rectangle(part).map(|p|forward.map(p));
                if quad.iter().any(|&p|!valid(p))||!convex(quad){
                    include(&mut pages,self.dest,size,w)?;break;
                }
                if let Some(bounds)=clipped(self.dest,bbox(quad)){include(&mut pages,bounds,size,w)?;}
            }
        }else{
            let occupied:BTreeSet<_>=source.collect();
            let mut lookups=0;
            for t in &self.triangles{
                let Some([l,top,r,b])=clipped(t.source,[-4.,-4.,(MAX_SIDE+4) as f64,(MAX_SIDE+4) as f64])else{continue;};
                let hits=(top as u32/EDGE).saturating_sub(1)..=(b as u32/EDGE+1);
                let mut selected=false;
                for y in hits{
                    for x in (l as u32/EDGE).saturating_sub(1)..=(r as u32/EDGE+1){
                        lookups+=1;
                        if lookups>1_000_000||occupied.contains(&[x,y]){selected=true;break;}
                    }
                    if selected{break;}
                }
                if selected{include(&mut pages,t.bbox,size,w)?;}
            }
        }
        Ok(pages)
    }
    fn page(&self,key:Coord,size:Coord,input:Coord,blank:Color,k:Kernel,w:&Work<'_>,mut source:impl FnMut(u32,u32)->Color)->Result<Vec<Color>>{
        let mut area=Region::new(self,key);
        let [x0,y0]=key.map(|n|n*EDGE);
        let mut result=vec![blank;PIXELS];
        for y in y0..(y0+EDGE).min(size[1]){
            if y%16==0{w.checkpoint()?;}
            for x in x0..(x0+EDGE).min(size[0]){
                if let Some(pos)=area.at([f64::from(x)+0.5,f64::from(y)+0.5]){
                    result[tiles::offset(x,y)]=sample(pos,input,self.source,blank,k,&mut source);
                }
            }
        }
        Ok(result)
    }
    pub(super) fn surface(&self,src:Surface<'_>,size:Coord,depth:Depth,k:Kernel,w:&mut Work<'_>)->Result<Tiles>{
        if src.data.is_empty(){return Ok(Tiles::default());}
        let keys=self.candidates(src.data.iter().map(|(k,_)|k),size,k,w)?;
        let mut result=Tiles::default();
        for key in keys{
            w.page()?;
            let mut page=self.page(key,size,src.size,src.base,k,w,|x,y|src.sample(x,y))?;
            if depth==Depth::Eight{for p in &mut page{*p=quantize(*p,depth);}}
            store(&mut result,key,page,src.base);
        }
        Ok(result)
    }
    pub fn transform_selection(&self,src:&Selection,size:Coord,k:Kernel,w:&mut Work<'_>)->Result<Selection>{
        let mut result=Selection::new(size,0);
        let pages=if src.base()!=0{
            let mut pages=BTreeSet::new();include(&mut pages,self.dest,size,w)?;pages
        }else{self.candidates(src.iter().map(|(k,_)|k),size,k,w)?};
        w.reserve(BYTES)?;
        for key in pages{
            w.reserve(PIXELS*2+96)?;
            let block=self.page(key,size,src.size(),CLEAR,k,w,|x,y|alpha(src.value(x,y)))?;
            result.set_page(key,block.into_iter().map(|p|p[3]).collect())?;
        }
        Ok(result)
    }
}
