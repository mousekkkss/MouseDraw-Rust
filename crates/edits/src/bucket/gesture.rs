use super::*;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(super) struct Area{pub lo:Coord,pub hi:Coord}
impl Area{
    pub fn width(self)->u32{self.hi[0]-self.lo[0]}
    pub fn height(self)->u32{self.hi[1]-self.lo[1]}
    pub fn len(self)->usize{self.width() as usize*self.height() as usize}
    pub fn grow(self,full:Self,n:u32)->Self{
        Self{lo:std::array::from_fn(|i|self.lo[i].saturating_sub(n).max(full.lo[i])),
            hi:std::array::from_fn(|i|self.hi[i].saturating_add(n).min(full.hi[i]))}
    }
    pub fn around(path:&[Dot],full:Self,margin:u32)->Result<Self>{
        let mut lo=[f32::INFINITY;2];let mut hi=[f32::NEG_INFINITY;2];
        for p in path{
            lo=[lo[0].min(p.x),lo[1].min(p.y)];hi=[hi[0].max(p.x),hi[1].max(p.y)];
        }
        let bounds=Self{lo:lo.map(|v|(v.floor()-margin as f32)as u32),hi:hi.map(|v|(v.floor()+1.+margin as f32)as u32)}.grow(full,0);
        if (0..2).any(|i|bounds.lo[i]>=bounds.hi[i]){return Err(EMPTY.into());}
        Ok(bounds)
    }
    pub fn domain(d:&Document,req:&Request)->Result<Self>{
        let o=&req.options;
        let full=Self{lo:[0,0],hi:d.dimensions()};
        let pad=u32::from(o.gap)+u32::from(o.scale.unsigned_abs())+3;
        let mut domain=full;
        if let Some(s)=&d.selection{
            let [l,t,r,b]=s.bounds().ok_or(EMPTY)?;
            domain=Self{lo:[l,t],hi:[r,b]}.grow(full,pad);
        }
        if o.mode==Mode::Point{
            let p=req.points[0];
            if p.x<0.||p.y<0.||p.x>=d.width as f32||p.y>=d.height as f32||
                d.selection.as_ref().is_some_and(|s|s.value(p.x as u32,p.y as u32)==0){return Err("落点在画布或选区外".into());}
        }
        if o.mode==Mode::Missed||o.polygon(){
            let extra=if o.mode==Mode::Missed{u32::from(o.diameter).div_ceil(2)}else{0};
            domain=Self::around(&req.points,domain,pad+extra)?;
        }
        Ok(domain)
    }
}
pub(super) fn polygon(req:&Request,w:&Work<'_>)->Result<Selection>{
    let shape=sel::Shape::Polygon(req.points.iter().map(|p|[p.x,p.y]).collect());
    sel::rasterize(req.size,&shape,req.options.aa,work(w))
}

impl Grid{
    /// The swept disk uses distance to a segment with an interpolated radius.
    /// Taking the maximum makes coverage independent of input sampling density.
    pub(super) fn sweep(&mut self,req:&Request,w:&Work<'_>)->Result<()>{
        let mut previous=req.points[0];
        let mut tests=0usize;
        let left=self.area.lo[0]as f32;let top=self.area.lo[1]as f32;
        for (i,&dot) in req.points.iter().enumerate(){
            if i.is_multiple_of(128){w.checkpoint()?;}
            let a=previous;previous=dot;
            let dx=dot.x-a.x;let dy=dot.y-a.y;
            let lensq=dx*dx+dy*dy;
            let ra=a.radius(&req.options);let rb=dot.radius(&req.options);
            let radius=ra.max(rb)+1.;
            let x0=(a.x.min(dot.x)-left-radius)as usize;
            let y0=(a.y.min(dot.y)-top-radius)as usize;
            let x1=((a.x.max(dot.x)-left+radius).ceil()as usize).min(self.cols);
            let y1=((a.y.max(dot.y)-top+radius).ceil()as usize).min(self.rows);
            tests=tests.saturating_add(x1.saturating_sub(x0).saturating_mul(y1.saturating_sub(y0)));
            if tests>480_000_000{return Err("补漏范围过大，请缩短笔迹或减小笔径".into());}
            for y in y0..y1{
                if y.is_multiple_of(128){w.checkpoint()?;}
                for x in x0..x1{
                    let u=left+x as f32+0.5-a.x;let v=top+y as f32+0.5-a.y;
                    let t=if lensq<=1e-8{1.}else{((u*dx+v*dy)/lensq).clamp(0.,1.)};
                    if (u-t*dx).hypot(v-t*dy)<=ra+(rb-ra)*t{
                        self.cells[y*self.cols+x].alpha=FULL;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn mark_seeds(&mut self,req:&Request,w:&Work<'_>)->Result<()>{
        let mut before=req.points[0];
        let mut total=0usize;
        let width=self.cols as f32;let height=self.rows as f32;
        for &p in &req.points{
            let dx=p.x-before.x;let dy=p.y-before.y;
            let steps=(dx.abs().max(dy.abs()).ceil()as usize).max(1);
            total+=steps;
            if total>12_000_000{return Err("填充手势过长，请分段操作".into());}
            if total%8192<=steps{w.checkpoint()?;}
            for j in 0..=steps{
                let t=j as f32/steps as f32;
                let x=before.x+t*dx-self.area.lo[0] as f32;
                let y=before.y+t*dy-self.area.lo[1] as f32;
                if x>=0.&&y>=0.&&x<width&&y<height{self.cells[y as usize*self.cols+x as usize].seed=true;}
            }
            if !req.options.multi{break;}
            before=p;
        }
        Ok(())
    }
}
