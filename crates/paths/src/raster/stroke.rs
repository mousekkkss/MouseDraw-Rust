use super::*;
use std::f64::consts::PI;

fn arc(out:&mut Vec<Point>,center:Point,ray:Point,sweep:f64){
    let r=ray.norm();
    let count=((sweep.abs()*r.sqrt()*2.0).ceil() as usize).clamp(2,192);
    let start=ray.y.atan2(ray.x);
    for i in 1..=count{out.push(center+Point::from_angle(start+sweep*i as f64/count as f64)*r);}
}

fn offset(points:&[Point],closed:bool,join:Join,radius:f64,profile:&[f64])->Result<Vec<Point>>{
    let mut out=Vec::new();
    let n=points.len();
    for i in 0..n{
        if out.len()>MAX_EDGES/2{return Err(COMPLEX.into());}
        let p=points[i];
        let side=radius*profile.get(i).copied().unwrap_or(1.);
        let u=(p-points[(i+n-1)%n]).unit();
        let v=(points[(i+1)%n]-p).unit();
        let (a,b)=(u.perp()*side,v.perp()*side);
        if i==0&&!closed{out.push(p+b);continue;}
        if i+1==n&&!closed{out.push(p+a);continue;}
        let k=1.+u.dot(v);
        let miter=(a+b)*k.max(1e-9).recip();
        let outer=u.cross(v)*side<0.;
        if k<1e-7{out.extend([p+a,p+b]);}
        else if (!outer||join==Join::Miter)&&miter.norm()<=side.abs()*8.{out.push(p+miter);}
        else if outer&&join==Join::Round{
            out.push(p+a);
            arc(&mut out,p,a,u.cross(v).atan2(u.dot(v)));
        }else{out.extend([p+a,p+b]);}
    }
    if closed{out.push(out[0]);}
    Ok(out)
}
fn profile(c:&Curve,points:&[Point])->Vec<f64>{
    if c.closed||c.style.dash!=Dash::Solid||!c.style.extra.is_empty(){return vec![];}
    let Some(nodes)=c.rest.get("mousedrawWidth").and_then(Value::as_array).filter(|v|v.len()==c.nodes.len())else{return vec![];};
    let value=|i:usize|nodes[i].as_f64().unwrap_or(1.).clamp(0.01,8.);
    let mut output=vec![1.;points.len()];
    let mut cursor=0;
    for (i,node) in c.nodes.iter().enumerate().skip(1){
        let start=cursor;
        while cursor<points.len()&&points[cursor]!=node.at{cursor+=1;}
        if cursor>=points.len(){return vec![];}
        let a=value(i-1);let b=value(i);
        let size=(cursor-start).max(1)as f64;
        for (j,v) in output[start..=cursor].iter_mut().enumerate(){*v=a+(b-a)*j as f64/size;}
    }
    output
}
fn outline(points:&[Point],closed:bool,style:&Style,r:f64,cap:Cap,widths:&[f64])->Result<Vec<Point>>{
    let mut a=offset(points,closed,style.join,r,widths)?;
    let mut b=offset(points,closed,style.join,-r,widths)?;
    let last=points.len()-1;
    if !closed&&cap==Cap::Square{
        let start=(points[0]-points[1]).unit()*(r*widths.first().copied().unwrap_or(1.));
        let end=(points[last]-points[last-1]).unit()*(r*widths.last().copied().unwrap_or(1.));
        for v in [&mut a,&mut b]{
            v[0]=v[0]+start;v[last]=v[last]+end;
        }
    }
    if !closed&&cap==Cap::Round{
        let ray=*a.last().unwrap()-points[last];
        arc(&mut a,points[last],ray,-PI);
    }
    a.extend(b.into_iter().rev());
    if !closed&&cap==Cap::Round{
        let ray=*a.last().unwrap()-points[0];
        arc(&mut a,points[0],ray,-PI);
    }
    Ok(a)
}
fn dash(src:&[Point],closed:bool,style:&Style,width:f64,mut emit:impl FnMut(&[Point],bool,Cap)->Result<()>)->Result<()>{
    if src.len()<2{return Ok(());}
    if style.dash==Dash::Solid&&style.extra.is_empty(){return emit(src,closed,style.cap);}
    let dot=style.dash==Dash::Dot;
    let step=|v:f64|(v*width).max(0.05);
    let mut cycle=if dot{
        // Round caps should form discrete dots even if a saved dash gap
        // is shorter than a cap. A one-sided outline is clipped afterwards.
        let diameter=if closed&&style.align!=Align::Center{2.*width}else{width};
        vec![0.001,step(style.gap).max(diameter)]
    }else{
        let mut pieces=vec![step(style.length),step(style.gap)];
        pieces.extend(style.extra.iter().map(|&v|step(v)));
        pieces
    };
    if cycle.len()%2==1{cycle.extend_from_within(..);}
    // MDS stores signed offset, lengths and gaps in multiples of the
    // original stroke width. Convert once before wrapping a compound cycle.
    let mut phase=(style.offset*width).rem_euclid(cycle.iter().sum());
    let mut k=0;
    while phase>=cycle[k]{phase-=cycle[k];k=(k+1)%cycle.len();}
    let mut remaining=cycle[k]-phase;
    let mut run=Vec::new();let mut effort=0usize;
    let cap=if dot{Cap::Round}else{style.cap};
    for i in 0..src.len()-usize::from(!closed){
        let mut a=src[i];let b=src[(i+1)%src.len()];
        while (b-a).norm()>1e-8{
            effort+=1;if effort>MAX_EDGES{return Err(COMPLEX.into());}
            let len=(b-a).norm();
            let f=(remaining/len).min(1.);
            let next=a.lerp(b,f);
            if k.is_multiple_of(2){if run.is_empty(){run.push(a);}run.push(next);}
            a=next;
            remaining-=len*f;
            if remaining<1e-8{
                if run.len()>=2{emit(&run,false,cap)?;run.clear();}
                k=(k+1)%cycle.len();remaining=cycle[k];
            }
        }
    }
    if run.len()>=2{emit(&run,false,cap)?;}
    Ok(())
}

fn arrow(tip:Point,prev:Point,a:&Arrow,width:f64,limit:f64)->Vec<Point>{
    let scale=if a.unit==Unit::Stroke{width}else{1.};
    let length=(a.length*scale).min(limit);
    let ray=(prev-tip).unit();
    let v=ray.perp()*(a.width*scale*0.5);
    let end=tip+ray*length;
    vec![tip,end+v,tip+ray*(length*(1.-a.concavity/100.)),end-v]
}

pub(super) fn stroke(c:&Curve,size:Coord,inside:Option<&Selection>,aa:bool,w:Work<'_>)->Result<Selection>{
    let src=c.flatten(0.05,MAX_EDGES)?;
    let w=w.reserve(src.len()*96)?;
    let align=if c.closed{c.style.align}else{Align::Center};
    let r=if align==Align::Center{c.width*0.5}else{c.width};
    let mut out=Selection::new(size,0);
    let mut pieces=0;
    let mut add=|polygon:Vec<Point>|->Result<()>{
        pieces+=1;
        if pieces>16384{return Err(COMPLEX.into());}
        let work=w.reserve(out.bytes()+polygon.len()*32)?;
        let part=polygon_mask(size,&polygon,aa,work)?;
        if out.bytes()==0&&out.base()==0{out=part;}
        else{
            // Dashes are short and usually disjoint. Touch only their pages.
            for (key,pixels) in part.iter(){
                let old=out.page(key);
                if old.is_none(){work.reserve(part.bytes()+mask::PAGE_BYTES)?;}
                let values=pixels.iter().enumerate().map(|(i,v)|old.map_or(*v,|old|(*v).max(old[i]))).collect();
                out.set_page(key,values)?;
            }
        }
        Ok(())
    };
    let widths=profile(c,&src);
    dash(&src,c.closed,&c.style,c.width,|points,closed,cap|add(outline(points,closed,&c.style,r,cap,&widths)?))?;
    if !c.closed&&src.len()>=2&&let Some(a)=&c.style.arrow{
        let end=src.len()-1;
        let limit=(src[end]-src[0]).norm()*if a.at==At::Both{0.5}else{1.};
        if a.at!=At::End{add(arrow(src[0],src[1],a,c.width,limit))?;}
        if a.at!=At::Start{add(arrow(src[end],src[end-1],a,c.width,limit))?;}
    }
    if let Some(fill)=inside&&align!=Align::Center{
        let op=if align==Align::Inside{Mode::Intersect}else{Mode::Subtract};
        out=mask::combine(Some(&out),fill,op,w.reserve(out.bytes())?)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests{
    use super::*;
    fn marks(style:&Style,width:f64,closed:bool)->Vec<[f64;2]>{
        let mut runs=vec![];
        dash(&[Point::ZERO,Point::new(96.,0.)],closed,style,width,|points,_,_|{
            runs.push([points[0].x,points.last().unwrap().x]);
            Ok(())
        }).unwrap();
        runs
    }
    #[test]
    fn signed_width_multiples_wrap_the_whole_dash_cycle(){
        let mut style=Style{dash:Dash::Dash,offset:1.5,..Default::default()};
        let normal=marks(&style,4.,false);
        assert_eq!(&normal[..2],&[[0.,10.],[18.,34.]]);
        assert_eq!(marks(&style,8.,false)[0],[0.,20.]);
        style.offset=7.5;
        assert_eq!(marks(&style,4.,false),normal);
        style.offset=-0.5;
        assert_eq!(marks(&style,4.,false)[0],[2.,18.]);
        style.extra=vec![2.];
        style.offset=7.;
        assert_eq!(&marks(&style,4.,false)[..2],&[[0.,4.],[20.,28.]]);
    }
    #[test]
    fn dot_caps_keep_their_spacing_without_doubling_the_offset(){
        let style=Style{dash:Dash::Dot,align:Align::Inside,gap:0.25,offset:0.5,..Default::default()};
        let open=marks(&style,4.,false);
        let closed=marks(&style,4.,true);
        assert!((open[0][0]-2.001).abs()<1e-8);
        assert!((closed[0][0]-6.001).abs()<1e-8);
    }
}
