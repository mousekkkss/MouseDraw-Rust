use super::*;
pub(super) fn coverage_mask(size:Coord,op:&Stroke,w:Work<'_>)->Result<Selection>{
    if matches!(op.pen,Pen::Lasso|Pen::Cut){
        let polygon=Shape::Polygon(op.points.clone());
        let mask=rasterize(size,&polygon,true,w)?;
        return if op.opacity>=1.{Ok(mask)}else{remap(&mask,|v|mul(v,coverage(op.opacity)),w.reserve(mask.bytes())?)};
    }
    let mut out=Selection::new(size,0);
    let r=(op.diameter*0.5).max(0.5);
    let mut distance=0f32;
    for (n,&b) in op.points.iter().enumerate(){
        let a=op.points[n.saturating_sub(1)];
        let d=[b[0]-a[0],b[1]-a[1]];
        let len=d[0].hypot(d[1]);
        if n>0&&len<0.001{continue;}
        if n%128==0{w.check()?;}
        distance+=len;
        if distance>8_388_608.{return Err("选区笔迹过长".into());}
        let steps=(len/r.max(2.)).ceil().max(1.) as usize;
        for i in 0..steps{
            let at=|k:usize|[a[0]+d[0]*(k as f32/steps as f32),a[1]+d[1]*(k as f32/steps as f32)];
            let (p,q)=(at(i),at(i+1));
            let v=[q[0]-p[0],q[1]-p[1]];
            let norm=(v[0]*v[0]+v[1]*v[1]).max(1e-10);
            let x0=(p[0].min(q[0])-r-1.) as u32;
            let x1=((p[0].max(q[0])+r+1.).ceil() as u32).min(size[0]);
            let y0=(p[1].min(q[1])-r-1.) as u32;
            let y1=((p[1].max(q[1])+r+1.).ceil() as u32).min(size[1]);
            for y in y0..y1{
                if y%64==0{w.check()?;}
                let mut x=x0;
                while x<x1{
                    if out.page(tiles::coord(x,y)).is_none(){w.reserve(out.bytes()+PAGE_BYTES)?;}
                    let row=out.row_mut(x,y);
                    let n=row.len().min((x1-x) as usize);
                    for (j,pixel) in row[..n].iter_mut().enumerate(){
                        let u=(x+j as u32) as f32+0.5-p[0];
                        let z=y as f32+0.5-p[1];
                        let t=((u*v[0]+z*v[1])/norm).clamp(0.,1.);
                        let distance=(u-t*v[0]).hypot(z-t*v[1]);
                        let alpha=coverage(smooth(r+0.5,(r*op.hardness-0.5).max(0.),distance)*op.opacity);
                        *pixel=(*pixel).max(alpha);
                    }
                    x+=n as u32;
                }
            }
        }
    }
    out.trim();
    Ok(out)
}
