//! Geometry-only boolean editing. Flattened contours are always separate
//! from the live source curves until the user confirms a merge.
use super::*;
use i_overlay::{float::single::SingleFloatOverlay,core::{overlay_rule::OverlayRule,fill_rule::FillRule}};

type Rings=Vec<Vec<[f64;2]>>;
fn limits(a:&Rings,b:&Rings,w:Work<'_>)->Result<()>{
    let count=a.iter().chain(b).map(Vec::len).sum::<usize>();
    if count>MAX_INK_NODES{return Err(COMPLEX.into());}
    let w=w.reserve(count*1024)?;
    // A sweep of conservative segment boxes bounds possible intersections
    // before passing untrusted polylines to the clipping implementation.
    let mut boxes=Vec::with_capacity(count);
    for row in a.iter().chain(b){
        if row.len()<3{return Err(INVALID.into());}
        let mut prev=*row.last().unwrap();
        for &p in row{
            if !Point::from(p).valid(){return Err(INVALID.into());}
            boxes.push(Bounds::new(prev.into(),p.into()));
            prev=p;
        }
    }
    boxes.sort_unstable_by(|p,q|p.min.x.total_cmp(&q.min.x));
    let mut active=Vec::<Bounds>::new();
    let mut overlaps=0;let mut effort=0;
    for (i,b) in boxes.into_iter().enumerate(){
        if i%256==0{w.check()?;}
        effort+=active.len();if effort>16_000_000{return Err(COMPLEX.into());}
        active.retain(|item|item.max.x>=b.min.x);
        overlaps+=active.iter().filter(|item|item.intersects(b)).count();
        if overlaps>100_000{return Err(COMPLEX.into());}
        active.push(b);
    }
    w.reserve(overlaps*320)?;
    Ok(())
}
fn join(a:Rings,b:Rings,op:Op,w:Work<'_>)->Result<Rings>{
    if a.is_empty(){return Ok(if matches!(op,Op::Add|Op::Xor){b}else{a});}
    if b.is_empty(){return Ok(if op==Op::Intersect{b}else{a});}
    let rule=match op{Op::Add=>OverlayRule::Union,Op::Subtract=>OverlayRule::Difference,
        Op::Intersect=>OverlayRule::Intersect,Op::Xor=>OverlayRule::Xor};
    limits(&a,&b,w)?;
    let result=a.overlay(&b,rule,FillRule::EvenOdd);
    w.check()?;
    let result:Rings=result.into_iter().flatten().filter(|ring|ring.len()>=3).collect();
    if result.len()>MAX_CURVES||result.iter().map(Vec::len).sum::<usize>()>MAX_NODES{return Err(RANGE.into());}
    Ok(result)
}
fn polygon(input:&Paths,tolerance:f64,w:Work<'_>)->Result<Rings>{
    input.validate()?;
    if input.items.len()>MAX_CURVES{return Err(COMPLEX.into());}
    let mut result=Rings::new();
    for (i,c) in input.items.iter().enumerate(){
        w.check()?;
        if !c.closed{return Err("组合形状需要闭合轮廓".into());}
        let pts=c.flatten(tolerance,MAX_INK_NODES)?;
        if pts.len()<3{return Err("曲线没有可合并的面积".into());}
        let rings=vec![pts.into_iter().map(Point::xy).collect()];
        result=join(result,rings,if i==0{Op::Add}else{c.style.op.unwrap_or_default()},w)?;
    }
    Ok(result)
}
pub fn merge(inputs:&[Paths],op:Op,tolerance:f64,w:Work<'_>)->Result<Paths>{
    if inputs.is_empty()||inputs.len()>MAX_CURVES||!(0.005..=20.).contains(&tolerance){return Err(INVALID.into());}
    let mut result=Rings::new();
    let mut total=0;
    for (i,src) in inputs.iter().enumerate(){
        total+=src.items.len();
        if total>MAX_CURVES{return Err(COMPLEX.into());}
        let next=polygon(src,tolerance,w)?;
        result=join(result,next,if i==0{Op::Add}else{op},w)?;
    }
    if result.is_empty(){return Err("运算结果为空，保留原形状".into());}
    let first=inputs[0].items.first().ok_or(INVALID)?;
    let mut out=Paths::default();
    for (i,ring) in result.into_iter().enumerate(){
        let mut c=Curve::polyline(format!("combined-{i}"),ring.into_iter().map(Point::from),true);
        c.fill.clone_from(&first.fill);c.color.clone_from(&first.color);
        c.opacity=first.opacity;c.style.clone_from(&first.style);
        c.style.rest.clear();c.style.arrow=None;c.style.op=if i==0{None}else{Some(Op::Xor)};
        c.style.rule=Rule::Evenodd;c.width=first.width;c.stroked=first.stroked;
        out.push(c)?;
    }
    Ok(out)
}
