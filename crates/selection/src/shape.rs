use super::*;

#[derive(Clone,Debug)]
pub enum Shape {
    Rect{a:Point,b:Point,radius:f32},
    Ellipse{a:Point,b:Point},
    Polygon(Vec<Point>),
}
impl Shape {
    pub fn rect(a:Point,b:Point)->Self{Self::Rect{a,b,radius:0.}}
}
fn valid(p:Point)->bool{p.iter().all(|a|a.is_finite() && a.abs()<=16_777_216.)}
fn coverage(v:f64,aa:bool)->u16 {
    if aa{word(v*65535.)}else if v>=0.5{FULL}else{0}
}
pub fn rasterize(size:Coord, shape:&Shape, aa:bool, work:Work<'_>)->Result<Selection>{
    valid_size(size)?;
    work.check()?;
    let (a,b,radius)=match shape {
        Shape::Polygon(points)=>return polygon(size,points,aa,work),
        Shape::Rect{a,b,radius} if radius.is_finite()=>(*a,*b,Some(*radius)),
        Shape::Ellipse{a,b}=>(*a,*b,None),
        _=>return Err(INVALID.into()),
    };
    if !valid(a)||!valid(b){return Err(INVALID.into());}
    let [x0,y0]=[a[0].min(b[0]) as f64,a[1].min(b[1]) as f64];
    let [x1,y1]=[a[0].max(b[0]) as f64,a[1].max(b[1]) as f64];
    let mut out=Selection::new(size,0);
    if x0>=x1||y0>=y1||x1<=0.||y1<=0.||x0>=size[0] as f64||y0>=size[1] as f64{return Ok(out);}
    let half_x=(x1-x0)*0.5;
    let half_y=(y1-y0)*0.5;
    let (rx,ry)=if let Some(r)=radius{
        let r=(r.max(0.) as f64).min(half_x).min(half_y);
        (r,r)
    }else{(half_x,half_y)};
    if rx==0. && x0<=0.&&y0<=0.&&x1>=size[0] as f64&&y1>=size[1] as f64 {
        return Ok(Selection::new(size,FULL));
    }
    let left=(x0.floor() as u32).min(size[0]);
    let right=(x1.ceil() as u32).min(size[0]);
    let first=y0.floor() as u32;
    let last=(y1.ceil() as u32).min(size[1]);
    let cx=(x0+x1)*0.5;
    let cy=(y0+y1)*0.5;
    let inner=half_x-rx;
    for y in first..last {
        if y%32==0{work.check()?;}
        let lo=(y as f64).max(y0);
        let hi=(y as f64+1.).min(y1);
        let height=hi-lo;
        let r=|py:f64|if ry==0.{inner}else{
            let t=((py-cy).abs()-(half_y-ry)).max(0.)/ry;
            inner+rx*(1.-t*t).max(0.).sqrt()
        };
        let narrow=r(lo).min(r(hi));
        let wide=r(cy.clamp(lo,hi));
        let start=((cx-wide).floor() as u32).max(left).min(right);
        let end=((cx+wide).ceil() as u32).min(right).max(start);
        let a=((cx-narrow).ceil() as u32).clamp(start,end);
        let b=((cx+narrow).floor() as u32).clamp(a,end);
        put(&mut out,a,y,b,coverage(height,aa),work)?;
        if a==start && b==end{continue;}
        // Integrate the right and left boundaries against the vertical
        // edges of the pixel, including the curved caps of rounded boxes.
        let positive=|offset:f64|{
            if ry==0. { return height*offset.max(0.); }
            let top=y0+ry;
            let bottom=y1-ry;
            let flat=(hi.min(bottom)-lo.max(top)).max(0.)*(offset+rx).max(0.);
            let cap=|from:f64,to:f64|{
                let start=from.max(0.)/ry;
                let end=(to/ry).min(1.);
                if end<=start || offset<=-rx {return 0.;}
                let end=if offset<0.{end.min((1.-(offset/rx).powi(2)).max(0.).sqrt())}else{end};
                if end<=start{return 0.;}
                let primitive=|t:f64|0.5*(t*(1.-t*t).max(0.).sqrt()+t.asin());
                ry*((end-start)*offset+rx*(primitive(end)-primitive(start)))
            };
            flat+cap(top-hi,top-lo)+cap(lo-bottom,hi-bottom)
        };
        let slice=|x:f64|positive(cx+inner-x)-positive(x-cx+inner)+height*x;
        for x in (start..a).chain(b..end){
            let value=coverage(slice(x as f64)-slice(x as f64+1.),aa);
            put(&mut out,x,y,x+1,value,work)?;
        }
    }
    Ok(out)
}

#[derive(Clone,Copy)]
struct Edge { top:f64,bottom:f64,x:f64,slope:f64 }
impl Edge {
    fn at(&self,y:f64)->f64{self.x+(y-self.top)*self.slope}
}
// Integral of a clipped, linearly moving edge in a unit-width pixel.
fn fraction(a:f64,b:f64)->f64 {
    let (lo,hi)=(a.min(b),a.max(b));
    if hi<=0.{return 0.;}
    if lo>=1.{return 1.;}
    if lo>=0.&&hi<=1.{return (lo+hi)*0.5;}
    let pos=lo.max(0.);
    let end=hi.min(1.);
    ((end-pos)*(end+pos)*0.5+(hi-1.).max(0.))/(hi-lo)
}

fn polygon(size:Coord, points:&[Point], aa:bool, work:Work<'_>)->Result<Selection>{
    if points.len()>262144 || points.iter().any(|&p|!valid(p)){return Err(INVALID.into());}
    let mut out=Selection::new(size,0);
    if points.len()<3{return Ok(out);}
    let work=work.reserve(points.len()*size_of::<Edge>()*2)?;
    let mut edges=Vec::with_capacity(points.len());
    let mut xmin=size[0];
    let mut xmax=0;
    for (p,q) in points.iter().zip(points.iter().cycle().skip(1)){
        let (a,b)=if p[1]<q[1]{(p,q)}else{(q,p)};
        if a[1]==b[1]||b[1]<=0.||a[1]>=size[1] as f32{continue;}
        xmin=xmin.min(a[0].min(b[0]).floor() as u32);
        xmax=xmax.max((a[0].max(b[0]).ceil() as u32).min(size[0]));
        let [x,top]=a.map(f64::from);
        let bottom=b[1] as f64;
        edges.push(Edge{top,bottom,x,slope:(b[0] as f64-x)/(bottom-top)});
    }
    if edges.is_empty()||xmin>=xmax{return Ok(out);}
    let w=(xmax-xmin) as usize;
    let work=work.reserve((w+1)*18)?;
    edges.sort_unstable_by(|a,b|a.top.total_cmp(&b.top));
    let mut active=Vec::<Edge>::with_capacity(edges.len());
    let mut cursor=0;
    let mut cells=vec![0.;w];
    let mut runs=vec![0.;w+1];
    let mut words=vec![0;w];
    let mut events=0;
    let last=(edges.iter().map(|e|e.bottom).fold(0.,f64::max).ceil() as u32).min(size[1]);
    for y in edges[0].top.floor() as u32..last {
        work.check()?;
        let mut line=y as f64;
        cells.fill(0.);
        runs.fill(0.);
        let mut first=w;
        let mut end=0;
        while line<y as f64+1. {
            events+=1;
            if events>4_000_000{return Err("选区轮廓过于复杂".into());}
            if events%256==0{work.check()?;}
            active.retain(|e|e.bottom>line);
            while let Some(e)=edges.get(cursor).filter(|e|e.top<=line){
                if e.bottom>line{active.push(*e);}
                cursor+=1;
            }
            let mut next=y as f64+1.;
            if let Some(e)=edges.get(cursor){next=next.min(e.top);}
            for edge in &active{next=next.min(edge.bottom);}
            // Split also at crossings. The pairing stays valid between
            // adjacent events, even for self-intersecting lasso paths.
            let probe=line+1e-9_f64.min((next-line)*0.5);
            active.sort_unstable_by(|a,b|a.at(probe).total_cmp(&b.at(probe)).then(a.slope.total_cmp(&b.slope)));
            for pair in active.windows(2){
                let difference=pair[0].slope-pair[1].slope;
                if difference>0. {
                    let at=line+(pair[1].at(line)-pair[0].at(line))/difference;
                    if at>probe {next=next.min(at);}
                }
            }
            for pair in active.chunks_exact(2){
                let l0=pair[0].at(line)-xmin as f64;
                let l1=pair[0].at(next)-xmin as f64;
                let r0=pair[1].at(line)-xmin as f64;
                let r1=pair[1].at(next)-xmin as f64;
                let start=(l0.min(l1).floor() as usize).min(w);
                let stop=(r0.max(r1).ceil() as usize).min(w);
                if stop<=start{continue;}
                first=first.min(start);
                end=end.max(stop);
                let a=(l0.max(l1).ceil() as usize).clamp(start,stop);
                let b=(r0.min(r1).floor() as usize).clamp(a,stop);
                runs[a]+=next-line;
                runs[b]-=next-line;
                for x in (start..a).chain(b..stop){
                    let k=x as f64;
                    cells[x]+=(next-line)*(fraction(r0-k,r1-k)-fraction(l0-k,l1-k));
                }
            }
            line=next;
        }
        if first<end{
            let mut run=0.;
            for x in first..end{
                run+=runs[x];
                words[x]=coverage(run+cells[x],aa);
            }
            put_row(&mut out,xmin+first as u32,y,&words[first..end],work)?;
        }
    }
    Ok(out)
}

#[derive(Clone,Copy,Debug)]
pub struct Transform {
    pub center:Point, pub offset:Point, pub scale:Point, pub radians:f32,
}
impl Default for Transform {
    fn default()->Self{Self{center:[0.;2],offset:[0.;2],scale:[1.;2],radians:0.}}
}
impl Transform {
    pub fn map(&self,p:Point)->Point{
        let x=(p[0]-self.center[0])*self.scale[0];
        let y=(p[1]-self.center[1])*self.scale[1];
        let (s,c)=self.radians.sin_cos();
        [x*c-y*s+self.center[0]+self.offset[0],x*s+y*c+self.center[1]+self.offset[1]]
    }
}
pub fn transform(mask:&Selection,t:Transform,work:Work<'_>)->Result<Selection>{
    let size=mask.size();
    valid_size(size)?;
    if !valid(t.offset)||!valid(t.center)||!valid(t.scale)||!t.radians.is_finite()
        || t.scale.iter().any(|n|!(0.0001..=65536.).contains(&n.abs())){return Err(INVALID.into());}
    work.check()?;
    if t.scale==[1.;2] && t.radians==0. && t.offset.iter().all(|n|n.fract()==0.) {
        return shift(mask,t.offset.map(|n|n as i32),work);
    }
    let mut out=Selection::new(size,0);
    let Some([x0,y0,x1,y1])=mask.bounds() else{return Ok(out);};
    let mut lo=size;
    let mut hi=[0;2];
    for x in [x0 as f32-0.5,x1 as f32+0.5]{
        for y in [y0 as f32-0.5,y1 as f32+0.5]{
            let p=t.map([x,y]);
            for i in 0..2{
                lo[i]=lo[i].min(p[i].floor() as u32);
                hi[i]=hi[i].max((p[i].ceil() as u32).min(size[i]));
            }
        }
    }
    if lo[0]>=hi[0]||lo[1]>=hi[1]{return Ok(out);}
    let w=(hi[0]-lo[0]) as usize;
    let work=work.reserve(w*2)?;
    let mut words=vec![0;w];
    let (s,c)=(t.radians as f64).sin_cos();
    let [cx,cy]=t.center.map(f64::from);
    let val=|x:i64,y:i64|if x>=0&&y>=0&&x<size[0] as i64&&y<size[1] as i64{f64::from(mask.value(x as u32,y as u32))}else{0.};
    for y in lo[1]..hi[1] {
        work.check()?;
        let v=y as f64+0.5-cy-t.offset[1] as f64;
        for (x,o) in (lo[0]..hi[0]).zip(&mut words){
            let u=x as f64+0.5-cx-t.offset[0] as f64;
            let a=(u*c+v*s)/t.scale[0] as f64+cx-0.5;
            let b=(v*c-u*s)/t.scale[1] as f64+cy-0.5;
            let (i,j)=(a.floor() as i64,b.floor() as i64);
            let (fx,fy)=(a-i as f64,b-j as f64);
            *o=word((1.-fy)*((1.-fx)*val(i,j)+fx*val(i+1,j))+fy*((1.-fx)*val(i,j+1)+fx*val(i+1,j+1)));
        }
        put_row(&mut out,lo[0],y,&words,work)?;
    }
    Ok(out)
}
fn shift(mask:&Selection,[dx,dy]:[i32;2],work:Work<'_>)->Result<Selection>{
    if dx==0&&dy==0{return Ok(mask.clone());}
    let [w,h]=mask.size().map(|n|n as i32);
    if dx.abs()>=w||dy.abs()>=h{return Ok(Selection::new(mask.size(),0));}
    let [left,right,top,bottom]=[dx.max(0),(w+dx).min(w),dy.max(0),(h+dy).min(h)].map(|n|n as u32);
    let keep=(right-left) as u64*(bottom-top) as u64*2>=(w as u64*h as u64);
    let mut out=Selection::new(mask.size(),if keep{mask.base()}else{0});
    if mask.base()!=0{
        for y in 0..h as u32{
            if y%64==0{work.check()?;}
            if (top..bottom).contains(&y){
                if keep{
                    put(&mut out,0,y,left,0,work)?;
                    put(&mut out,right,y,w as u32,0,work)?;
                }else{put(&mut out,left,y,right,mask.base(),work)?;}
            }else if keep{put(&mut out,0,y,w as u32,0,work)?;}
        }
    }
    for ([cx,cy],src) in mask.iter(){
        work.check()?;
        let x=(cx*EDGE) as i32+dx;
        let first=left.max(x.max(0) as u32);
        let end=right.min((x+EDGE as i32).max(0) as u32);
        if first>=end{continue;}
        for row in 0..SIDE {
            let y=(cy*EDGE) as i32+row as i32+dy;
            if y<top as i32 || y>=bottom as i32{continue;}
            let start=row*SIDE+(first as i32-x) as usize;
            put_row(&mut out,first,y as u32,&src[start..start+(end-first) as usize],work)?;
        }
    }
    out.trim();
    Ok(out)
}
