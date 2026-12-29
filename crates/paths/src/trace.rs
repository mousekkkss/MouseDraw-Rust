//! Trace changed runs only. A full selection with one small hole takes
//! proportional work to the occupied pages, including the virtual border.
use super::*;
use std::collections::BTreeMap;
type Span=(u32,u32);
type Edge=(Coord,Coord);

fn sides(from:&[Span],other:&[Span],y:u32,reverse:bool,edges:&mut Vec<Edge>)->Result<()>{
    let mut j=0;
    for &(a,b) in from{
        let mut x=a;
        while j<other.len()&&other[j].1<=a{j+=1;}
        let mut add=|a,b|->Result<()>{
            if edges.len()>=MAX_EDGES{return Err(COMPLEX.into());}
            if a<b{
                let p=[a,y];let q=[b,y];edges.push(if reverse{(q,p)}else{(p,q)});
            }
            Ok(())
        };
        for &(lo,hi) in &other[j..]{
            if lo>=b{break;}
            add(x,lo)?;
            x=x.max(hi);
        }
        add(x,b)?;
    }
    Ok(())
}
fn heading(a:Coord,b:Coord)->u8{
    if a[0]<b[0]{0}else if a[1]<b[1]{1}else if a[0]>b[0]{2}else{3}
}
fn loop_points(edges:&[Edge],used:&mut [bool],start:usize)->Result<Vec<Point>>{
    let mut points=Vec::new();
    let mut i=start;
    let mut prev=4;
    loop{
        if used[i]{return Err(INVALID.into());}
        used[i]=true;
        let (a,b)=edges[i];
        let dir=heading(a,b);
        if dir!=prev{points.push(Point::new(a[0] as f64,a[1] as f64));}
        if b==edges[start].0{break;}
        prev=dir;
        let first=edges.partition_point(|(point,_)|*point<b);
        i=(first..edges.len()).take_while(|i|edges[*i].0==b).filter(|i|!used[*i])
            .min_by_key(|i|match (heading(b,edges[*i].1)+4-dir)%4{1=>0,0=>1,3=>2,_=>3})
            .ok_or(INVALID)?;
    }
    if points.len()<3{return Err(INVALID.into());}
    // Keep an unambiguous corner even if the sorted starting vertex split a line.
    let n=points.len();
    if (points[0]-points[n-1]).cross(points[1]-points[0]).abs()<1e-9{points.remove(0);}
    Ok(points)
}
pub fn trace(mask:&Selection,threshold:u16,tolerance:f64,work:Work<'_>)->Result<Paths>{
    if threshold==0||!tolerance.is_finite()||!(0.0..=128.).contains(&tolerance){return Err(INVALID.into());}
    let mut rows=BTreeMap::<u32,Vec<Span>>::new();
    let [width,height]=mask.size();
    let base=mask.base()>=threshold;
    let mut count=0;
    for ([x,y],page) in mask.iter(){
        work.check()?;
        let x=x*tiles::EDGE;
        let y=y*tiles::EDGE;
        let n=(width-x).min(tiles::EDGE) as usize;
        for (j,line) in page.chunks_exact(tiles::SIDE).take((height-y)as usize).enumerate(){
            let mut k=0;
            while k<n{
                if (line[k]>=threshold)==base{k+=1;continue;}
                let start=k;
                while k<n&&(line[k]>=threshold)!=base{k+=1;}
                count+=1;
                if count>MAX_EDGES{return Err(COMPLEX.into());}
                work.reserve(count*96)?;
                rows.entry(y+j as u32).or_default().push((x+start as u32,x+k as u32));
            }
        }
    }
    let mut out=Paths::default();
    if base{
        let rectangle=Primitive::new(Kind::Rect,Point::ZERO,Point::new(width as f64,height as f64));
        out.items.push(rectangle.build("border")?);
    }
    let work=work.reserve(count*96)?;
    for spans in rows.values_mut(){
        spans.sort_unstable();
        let mut written=0usize;
        for i in 0..spans.len(){
            let (a,b)=spans[i];
            if written!=0&&spans[written-1].1==a{spans[written-1].1=b;}
            else{spans[written]=(a,b);written+=1;}
        }
        spans.truncate(written);
    }
    let mut edges=Vec::new();
    for (&y,spans) in &rows{
        work.check()?;
        let before=rows.get(&y.wrapping_sub(1)).map_or(&[][..],Vec::as_slice);
        let after=rows.get(&(y+1)).map_or(&[][..],Vec::as_slice);
        if edges.len()+2*spans.len()>MAX_EDGES{return Err(COMPLEX.into());}
        for &(a,b) in spans{
            edges.push(([b,y],[b,y+1]));edges.push(([a,y+1],[a,y]));
        }
        sides(spans,before,y,false,&mut edges)?;
        sides(spans,after,y+1,true,&mut edges)?;
        work.reserve(edges.len()*104)?;
    }
    drop(rows);
    edges.sort_unstable();
    let mut used=vec![false;edges.len()];
    for i in 0..edges.len(){
        if used[i]{continue;}
        work.check()?;
        let mut points=loop_points(&edges,&mut used,i)?;
        if tolerance>0.&&points.len()>4{
            points.push(points[0]);
            let mut simple=reduce(&points,tolerance)?;
            points.pop();
            if simple.len()>=4{simple.pop();points=simple;}
        }
        let mut c=Curve::polyline(format!("edge-{i}"),points,true);
        if !out.items.is_empty(){c.style.op=Some(Op::Xor);}
        out.push(c)?;
    }
    if out.items.is_empty(){return Err("当前阈值未检测到选区边缘".into());}
    out.validate()?;Ok(out)
}
