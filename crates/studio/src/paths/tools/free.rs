use super::*;
fn magnet(d:&Document,pts:&mut [Point],p:&Preferences,w:Work<'_>)->Result<(),String>{
    if !p.magnetic||pts.len()<3{return Ok(());}
    let mut cache=std::collections::BTreeMap::new();
    let reader=mask::Reader::new(d,mask::Source::Merged)?;
    let r=p.magnet.clamp(1.,64.)as i32;
    let interval=(25.-0.23*p.magnetic_frequency).max(1.)as f64;
    let mut last=pts[0];let mut previous=Point::ZERO;
    for i in 1..pts.len()-1{
        if i%64==0{w.check()?;}
        if (pts[i]-last).norm()<interval{pts[i]=pts[i]+previous;continue;}
        last=pts[i];
        if cache.len()>16{cache.clear();}
        let normal=(pts[i+1]-pts[i-1]).unit().perp();
        let mut sample=|a:Point|{
            if a.x<0.||a.y<0.||a.x>=d.width as f64||a.y>=d.height as f64{return [0.;2];}
            let (x,y)=(a.x as u32,a.y as u32);
            let key=tiles::coord(x,y);
            let px=cache.entry(key).or_insert_with(||reader.tile(key))[tiles::offset(x,y)];
            [mask::luma(px)as f64,px[3]as f64]
        };
        let mut best=p.magnetic_contrast as f64*257.;
        previous=Point::ZERO;
        for j in -r..=r{
            let shift=normal*(j as f64);
            let a=sample(last+shift-normal);let b=sample(last+shift+normal);
            let diff=(a[0]-b[0]).abs().max((a[1]-b[1]).abs());
            let score=diff/(1.+(j as f64/r as f64).powi(2));
            if score>best{previous=shift;best=score;}
        }
        pts[i]=last+previous;
    }
    Ok(())
}
fn width_profile(c:&mut Curve,raw:&[InkPoint]){
    let mut cursor=0;
    let mut widths=Vec::with_capacity(c.nodes.len());
    for n in &c.nodes{
        while cursor+1<raw.len()&&point(&raw[cursor])!=n.at{cursor+=1;}
        let pressure=raw[cursor].pressure.clamp(0.,1.);
        widths.push((0.07+0.93*pressure).clamp(0.01,1.));
    }
    c.rest.insert("mousedrawWidth".into(),serde_json::json!(widths));
}
fn keep_pressure(points:&[Point],raw:&[InkPoint],reduced:&[Point])->Result<Vec<Point>,String>{
    if points.len()<3{return Ok(reduced.to_vec());}
    let mut geometry=0;
    let mut out=Vec::new();
    let mut last=raw[0].pressure;
    for (i,&p) in points.iter().enumerate(){
        let anchor=reduced.get(geometry)==Some(&p);
        if anchor{geometry+=1;}
        let force=raw[i].pressure;
        if anchor||(force-last).abs()>=0.055||i+1==points.len(){
            if out.last()!=Some(&p){out.push(p);}
            last=force;
        }
    }
    if out.len()>path::MAX_INK_NODES{return Err("笔压节点过多，请缩短笔迹".into());}
    Ok(out)
}
impl Desk{
    pub(super) fn free_path(&mut self,drag:Drag)->Result<(),String>{
        let ink=drag.code==285;
        let target=if ink{Target::Layer(self.editor.doc().active)}else if self.paths.prefs.pen_shape{
            self.path_destination(Destination::Layer)
        }else{Target::Work};
        let prefs=self.paths.prefs.clone();
        let fg=self.path_rgb();
        let brush=self.brushes[0].clone();
        let zoom=self.view.zoom as f64;
        self.path_job(if ink{"矢量钢笔"}else{"自由钢笔"},move|d,w|{
            let mut pts=drag.points.iter().map(point).collect::<Vec<_>>();
            if !ink{magnet(d,&mut pts,&prefs,w)?;}
            let close=!ink&&pts.len()>3&&(pts[0]-*pts.last().unwrap()).norm()*zoom<8.;
            let mut simplified=path::reduce(&pts,prefs.tolerance)?;
            if ink&&prefs.pressure{simplified=keep_pressure(&pts,&drag.points,&simplified)?;}
            if close&&simplified.len()>=4{simplified.pop();}
            if simplified.len()<2{return Err("请拖动形成线条".into());}
            let mut curve=Curve::polyline("line",simplified,close);
            prefs.color_curve(&mut curve,fg,!close);
            if prefs.fit_nodes{curve.smooth();}
            if ink{
                curve.width=(brush.size as f64).clamp(0.1,2400.);
                curve.opacity=brush.opacity as f64;
                curve.style.align=Align::Center;
                if prefs.pressure{width_profile(&mut curve,&drag.points);}
            }
            let mut out=target;
            let mut v=match &out{
                Target::Layer(id) if ink=>{
                    let old=path::layer_vector(d.layer(*id).ok_or("原图层已删除")?)?;
                    if let Some(old)=old.filter(|v|v.ink){old}
                    else{out=Target::New(true);Vector{ink:true,..Default::default()}}
                }
                Target::Work=>path::work_path(d)?.unwrap_or_default(),
                Target::New(_)=>Vector::default(),
                _=>operations::source(d,&out)?,
            };
            if !ink&&!v.items.is_empty(){curve.style.op=prefs.combine;}
            v.push(curve)?;
            operations::install(d,out,v,w)
        });
        Ok(())
    }
}
