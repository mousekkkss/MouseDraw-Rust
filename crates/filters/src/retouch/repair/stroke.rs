use super::*;

pub(in crate::retouch) struct RepairStroke{
    ink:Option<Stroke>,mask:Field,o:Repair,source:Option<Reference>,
    budget:usize,first:Option<InkPoint>,size:f32,opacity:u16,brush_opacity:u16,
}
impl RepairStroke{
    pub(in crate::retouch) fn new(brush:Brush,o:Repair,source:Option<Reference>,limits:(Coord,usize,usize),seed:u64,tint:u16)->Self{
        let size=brush.size;
        let brush_opacity=word(brush.opacity as f64*MAX);
        Self{ink:Some(Stroke::new(brush,Tool::Brush,[65535;4],seed)),mask:Field::new(limits.0,limits.1),
            o,source,budget:limits.2,first:None,size,opacity:tint,brush_opacity}
    }
    fn eyes(&mut self,up:InkPoint,doc:&Document)->Result<Selection,String>{
        if doc.edit_mask{return Err("红眼校正需要 RGB 图层".into())}
        let first=self.first.unwrap_or(up);
        let mut x=[first.x.min(up.x),first.x.max(up.x)];let mut y=[first.y.min(up.y),first.y.max(up.y)];
        if x[1]-x[0]<4.||y[1]-y[0]<4.{
            let r=self.size.max(6.)*0.5;x=[first.x-r,first.x+r];y=[first.y-r,first.y+r];
        }
        let from=[x[0].floor()as u32,y[0].floor()as u32];
        let to=[(x[1].ceil()as u32).min(doc.width),(y[1].ceil()as u32).min(doc.height)];
        let count=(to[0].saturating_sub(from[0])as usize).saturating_mul(to[1].saturating_sub(from[1])as usize);
        if count>4194304||count.saturating_mul(42)>self.budget{return Err("请缩小范围，每次只框选一个瞳孔".into())}
        self.o.range=Range::Current;
        self.o.opacity=mul(self.brush_opacity,self.o.opacity);
        let mut mask=Selection::rectangle(doc.dimensions(),from,to);
        if let Some(s)=&doc.selection{
            for y in from[1]..to[1]{
                let mut x=from[0];
                while x<to[0]{
                    let n=tiles::span(x,to[0]);
                    mask.row_mut(x,y)[..n].copy_from_slice(&s.row(x,y)[..n]);x+=n as u32;
                }
            }
        }
        Ok(mask)
    }
    fn paint(&mut self,points:&[InkPoint],up:Option<InkPoint>,ctx:&Context)->Result<(),String>{
        let mut scratch=Vec::new();
        for &p in points{
            ctx.checkpoint()?;
            self.ink.as_mut().ok_or("修复笔触已经结束")?.push_into(p,&mut self.mask,&mut scratch);scratch.clear();
            if self.mask.over{return Err(LIMIT.into())}
        }
        if let Some(p)=up&&let Some(ink)=self.ink.take(){
            ink.finish_at(p,&mut self.mask);
            if self.mask.over{return Err(LIMIT.into())}
        }
        Ok(())
    }
    fn coverage(&self,doc:&Document,ctx:&Context)->Result<Selection,String>{
        let mut out=Selection::new(doc.dimensions(),0);
        for (key,tile) in self.mask.tiles.iter(){
            ctx.checkpoint()?;
            let mut page=vec![0;PIXELS];
            let [w,h]=doc.tile_size(key);
            for y in 0..h{
                let selected=doc.selection.as_ref().map(|s|s.row(key[0]*EDGE,key[1]*EDGE+y));
                let idx=y as usize*SIDE;
                for x in 0..w as usize{
                    let alpha=tile.pixel(idx+x)[3];
                    page[idx+x]=selected.map_or(alpha,|v|mul(alpha,v[x]));
                }
            }
            out.set_page(key,page)?;
        }
        Ok(out)
    }
    fn preview(&mut self,t:&mut Target,ctx:&Context)->Result<Change,String>{
        if self.opacity==0{return Ok(Change::None)}
        for key in std::mem::take(&mut self.mask.dirty){
            ctx.checkpoint()?;t.mark(key)?;
            let source=t.base.tile(key);
            let Some(tile)=self.mask.tiles.tile(key)else{t.work.set(key,source.cloned());continue};
            let mut pixels=source.map_or_else(||vec![t.empty;PIXELS],|v|v.read_pixels().into_owned());
            let [w,h]=t.doc.tile_size(key);
            for y in 0..h{for x in 0..w{
                let i=y as usize*SIDE+x as usize;
                let a=mul(tile.pixel(i)[3],self.opacity);
                if a==0{continue}
                pixels[i]=if t.doc.edit_mask{
                    interpolate(pixels[i],[0,0,0,if pixels[i][3]>32767{0}else{65535}],a)
                }else{blend_at(pixels[i],[42740,10412,18504,65535],a,Blend::Normal,key[0]*EDGE+x,key[1]*EDGE+y)};
            }}
            set_page(&mut t.work,&t.base,key,pixels,t.empty);
        }
        t.publish(ctx)
    }
    pub(in crate::retouch) fn next(&mut self,points:&[InkPoint],up:Option<InkPoint>,t:&mut Target,ctx:&Context)->Result<Change,String>{
        if self.first.is_none(){self.first=points.first().copied();}
        if self.o.method!=Method::Eye{self.paint(points,up,ctx)?;}
        let Some(p)=up else{return self.preview(t,ctx)};
        let selected=if self.o.method==Method::Eye{self.eyes(p,&t.doc)?}else{self.coverage(&t.doc,ctx)?};
        self.mask.tiles=Tiles::default();t.work=t.base.clone();t.output=t.base.clone();
        self.o.output=Output::Current;
        let result=solve(&t.doc,self.o,&selected,None,self.source.take(),self.budget.saturating_sub(selected.bytes()),ctx)?;
        t.output=result.pixels;t.touched.extend(result.dirty);
        Ok(Change::Tiles(t.touched.clone()))
    }
}
