use super::*;
use mousedraw_canvas::{Blend,Color,blend,Tile,PIXELS,CLEAR};
mod stroke;

fn polygon_mask(size:Coord,pts:&[Point],aa:bool,w:Work<'_>)->Result<Selection>{
    if pts.len()>MAX_EDGES{return Err(COMPLEX.into());}
    mask::rasterize(size,&mask::Shape::Polygon(pts.iter().map(|p|p.coord()).collect()),aa,w.reserve(pts.len()*8)?)
}
fn area(c:&Curve,size:Coord,aa:bool,w:Work<'_>)->Result<Selection>{
    if let Some(g)=&c.shape{
        let [sx,b,d,sy,_,_]=g.matrix.0;
        if b==0.&&d==0.{
            let a=g.matrix.map(Point::ZERO).coord();
            let end=g.matrix.map(Point::new(g.w,g.h)).coord();
            if g.kind==Kind::Rect&&g.corners.iter().all(|r|*r==g.corners[0])
                &&(g.corners[0]==0.||sx.abs()==sy.abs()){
                let radius=(g.corners[0]*sx.abs())as f32;
                return mask::rasterize(size,&mask::Shape::Rect{a,b:end,radius},aa,w);
            }
            if g.kind==Kind::Ellipse{return mask::rasterize(size,&mask::Shape::Ellipse{a,b:end},aa,w);}
        }
    }
    let pts=c.flatten(0.03125,MAX_EDGES)?;
    polygon_mask(size,&pts,aa,w.reserve(pts.len()*16)?)
}
fn parity(a:&Selection,b:&Selection,w:Work<'_>)->Result<Selection>{
    let xor=|x:u16,y:u16|mul(x,!y).saturating_add(mul(y,!x));
    let mut dst=Selection::new(a.size(),xor(a.base(),b.base()));
    for key in a.iter().map(|(k,_)|k).chain(b.iter().map(|(k,_)|k).filter(|k|a.page(*k).is_none())){
        w.check()?;
        w.reserve(dst.bytes()+mask::PAGE_BYTES)?;
        let x=a.page(key);let y=b.page(key);
        dst.set_page(key,(0..PIXELS).map(|i|xor(x.map_or(a.base(),|p|p[i]),y.map_or(b.base(),|p|p[i]))).collect())?;
    }
    Ok(dst)
}
pub fn coverage(paths:&Paths,size:Coord,aa:bool,w:Work<'_>)->Result<Selection>{
    paths.validate()?;
    let mut result=Selection::new(size,0);
    for (i,c) in paths.items.iter().enumerate(){
        w.check()?;
        let w=w.reserve(result.bytes())?;
        let mut next=if c.closed||c.filled{area(c,size,aa,w)?}else{stroke::stroke(c,size,None,aa,w)?};
        if c.opacity<1.{
            let opacity=clamp16(c.opacity*65535.);
            next=mask::remap(&next,|v|mul(v,opacity),w.reserve(next.bytes())?)?;
        }
        if i==0{result=next;continue;}
        let w=w.reserve(next.bytes())?;
        result=match c.style.op.unwrap_or_default(){
            Op::Add=>mask::combine(Some(&result),&next,Mode::Add,w)?,
            Op::Subtract=>mask::combine(Some(&result),&next,Mode::Subtract,w)?,
            Op::Intersect=>mask::combine(Some(&result),&next,Mode::Intersect,w)?,
            Op::Xor=>parity(&result,&next,w)?,
        };
    }
    Ok(result)
}

struct Pigment{
    base:Rgb,second:Rgb,outline:Rgb,anchor:Point,center:Point,axis:Point,length:f64,
    kind:Fill,period:f64,
}
impl Pigment{
    fn from(c:&Curve)->Result<Self>{
        let b=c.bounds().ok_or(INVALID)?;
        let axis=Point::from_angle(c.style.angle.to_radians());
        let extent=b.size();
        let length=if c.style.ink==Fill::Radial{extent.norm()}else{axis.x.abs()*extent.x+axis.y.abs()*extent.y};
        Ok(Self{base:exact(&c.fill,c.style.fill16),second:exact(&c.style.second,c.style.second16),
            outline:exact(&c.color,c.style.stroke16),anchor:c.nodes[0].at,center:b.center(),axis,
            length:length.max(1e-5),kind:c.style.ink,period:c.style.scale.max(2.)})
    }
    fn sample(&self,p:Point)->Rgb{
        let t=match self.kind{
            Fill::Solid=>return self.base,
            Fill::Linear=>0.5+(p-self.center).dot(self.axis)/self.length,
            Fill::Radial=>2.*(p-self.center).norm()/self.length,
            Fill::Hatch|Fill::Dots=>{
                let a=p-self.anchor;
                let local=|x:f64|x.rem_euclid(self.period)-0.5*self.period;
                let u=a.dot(self.axis);
                let v=a.dot(self.axis.perp());
                if self.kind==Fill::Dots{local(u).hypot(local(v))-0.23*self.period+0.5}
                else{local(u+v).abs()*std::f64::consts::FRAC_1_SQRT_2-(0.11*self.period).max(0.5)+0.5}
            }
        }.clamp(0.,1.);
        std::array::from_fn(|i|clamp16(self.base[i]as f64*(1.-t)+self.second[i]as f64*t))
    }
    fn color(&self,p:Point,f:u16,s:u16,align:Align)->Color{
        let [r,g,b]=self.outline;
        if f==0{return [r,g,b,s];}
        let [a,b0,c]=self.sample(p);
        if s==0{return [a,b0,c,f];}
        let alpha=match align{
            Align::Center=>mul(f,!s),Align::Inside=>f.saturating_sub(s),Align::Outside=>f.min(!s),
        };
        let total=alpha.saturating_add(s);
        if total==0{return CLEAR;}
        let channel=|x:u16,y:u16|((x as u32*alpha as u32+y as u32*s as u32+total as u32/2)/total as u32)as u16;
        [channel(a,r),channel(b0,g),channel(c,b),total]
    }
}
fn merge(dst:Color,src:Color,opacity:u16,op:Op)->Color{
    let a=mul(src[3],opacity);
    match op{
        Op::Add=>blend(dst,src,opacity,Blend::Normal),
        Op::Subtract|Op::Intersect=>{
            let alpha=mul(dst[3],if op==Op::Intersect{a}else{!a});
            if alpha==0{CLEAR}else{[dst[0],dst[1],dst[2],alpha]}
        }
        Op::Xor=>{
            let x=mul(dst[3],!a)as u32;
            let y=mul(a,!dst[3])as u32;
            let total=x+y;
            if total==0{return CLEAR;}
            let value=|i:usize|((x*dst[i]as u32+y*src[i]as u32+total/2)/total)as u16;
            [value(0),value(1),value(2),total as u16]
        }
    }
}
fn keys(keys:&mut BTreeSet<Coord>,s:&Selection,w:Work<'_>)->Result<()>{
    if s.base()!=0{
        let [x,y]=s.size().map(|v|v.div_ceil(tiles::EDGE));
        w.reserve(x as usize*y as usize*tiles::BYTES)?;
        for i in 0..x{for j in 0..y{keys.insert([i,j]);}}
    }else{keys.extend(s.iter().map(|(key,_)|key));}
    Ok(())
}
pub fn project(paths:&Paths,size:Coord,w:Work<'_>)->Result<Tiles>{
    paths.validate()?;
    let [width,height]=size;
    let mut dst=Tiles::default();
    for (i,c) in paths.items.iter().enumerate(){
        w.check()?;
        let op=if i==0{Op::Add}else{c.style.op.unwrap_or_default()};
        let w=w.reserve(dst.len()*tiles::BYTES)?;
        let align=if c.closed{c.style.align}else{Align::Center};
        let area=if c.filled||align!=Align::Center{area(c,size,true,w)?}else{Selection::new(size,0)};
        let w=w.reserve(area.bytes())?;
        let line=if c.stroked{stroke::stroke(c,size,Some(&area),true,w)?}else{Selection::new(size,0)};
        let w=w.reserve(line.bytes())?;
        let mut parts=BTreeSet::new();
        if matches!(op,Op::Intersect|Op::Subtract){parts.extend(dst.iter().map(|(k,_)|k));}
        else{
            if c.filled{keys(&mut parts,&area,w)?;}
            keys(&mut parts,&line,w)?;
        }
        w.reserve(parts.len()*tiles::BYTES)?;
        let pigment=Pigment::from(c)?;
        let opacity=clamp16(c.opacity*65535.);
        for key in parts{
            w.check()?;
            let mut pixels=dst.tile(key).map_or_else(||vec![CLEAR;PIXELS],|t|t.read_pixels().into_owned());
            let x=key[0]*tiles::EDGE;let y=key[1]*tiles::EDGE;
            let cols=(width-x).min(tiles::EDGE)as usize;
            for dy in 0..(height-y).min(tiles::EDGE){
                let row=&mut pixels[dy as usize*tiles::SIDE..][..cols];
                let fill=area.row(x,y+dy);let stroke=line.row(x,y+dy);
                for (dx,px) in row.iter_mut().enumerate(){
                    let f=if c.filled{fill[dx]}else{0};let s=stroke[dx];
                    if s==0&&f==0{if op==Op::Intersect{*px=CLEAR;}continue;}
                    let pt=Point::new(x as f64+dx as f64+0.5,(y+dy)as f64+0.5);
                    *px=merge(*px,pigment.color(pt,f,s,align),opacity,op);
                }
            }
            let tile=Tile::from_pixels(pixels).ok_or(INVALID)?;
            let value=if tile.is_empty(){None}else{Some(std::sync::Arc::new(tile))};
            dst.set(key,value);
        }
    }
    Ok(dst)
}
