//! A shape keeps the captured pressure/tilt trace as it is moved, resized
//! and rotated. Geometry vertices and sensor reports are merged on the same
//! arclength axis, preserving both a hard corner and every measured pressure.
use super::*;
use mousedraw_canvas::{Depth,rgba8};
use mousedraw_ink::{Dab,PreviewSampler};

fn lengths(points:&[Pos2])->Vec<f64>{
    let mut out=Vec::with_capacity(points.len());
    let mut sum=0.;
    out.push(0.);
    for p in points.windows(2){
        sum+=f64::from(p[0].distance(p[1]));
        out.push(sum);
    }
    out
}
fn sensor_stops(d:&Draft,points:&[Pos2],dist:&[f64],length:f64)->Vec<(f64,InkPoint)>{
    let first=d.sensors.first().copied().unwrap_or_else(||InkPoint::new(0.,0.,1.,1));
    let mut stops=vec![(0.,first)];
    if !d.nodes.is_empty(){
        let mut index=0;
        for (node,&sensor) in d.nodes.iter().zip(&d.sensors).skip(1){
            let Some(step)=points[index+1..].iter().position(|&p|p==node.at)else{break;};
            index+=1+step;
            stops.push((dist[index],sensor));
        }
        if d.closed{
            let (at,last)=*stops.last().unwrap();
            let dt=last.time_us.saturating_sub(first.time_us);
            let duration=(dt as f64*(length-at)/at.max(1e-6)).clamp(1.,1e7)as u64;
            stops.push((length,InkPoint{time_us:last.time_us.saturating_add(duration),..first}));
        }
    }else if let Some(last)=d.sensors.last(){
        let axis=lengths(&d.sensors.iter().map(|v|pos2(v.x,v.y)).collect::<Vec<_>>());
        let span=axis.last().copied().unwrap_or(0.);
        let looped=d.block.is_some()||d.ring.is_some();
        let extent=if looped{length*0.5}else{length};
        for (i,&sensor) in d.sensors.iter().enumerate().skip(1){
            let fraction=if span>1e-5{axis[i]/span}else{i as f64/(d.sensors.len()-1)as f64};
            stops.push((extent*fraction,sensor));
        }
        if looped{
            for i in (0..stops.len()-1).rev(){
                let (s,mut sensor)=stops[i];
                sensor.time_us=last.time_us.saturating_add(last.time_us.saturating_sub(sensor.time_us));
                stops.push((length-s,sensor));
            }
        }
    }
    if let Some(&(at,last))=stops.last()&&at<length{stops.push((length,last));}
    stops
}

pub(super) fn samples(d:&Draft,points:&[Pos2])->Vec<InkPoint>{
    if points.len()<2{return Vec::new();}
    let dist=lengths(points);
    let total=*dist.last().unwrap();
    if !total.is_finite()||!(1e-5..=1_048_576.).contains(&total){return Vec::new();}
    let stops=sensor_stops(d,points,&dist,total);
    let mut out=Vec::with_capacity(points.len()+stops.len());
    let mut j=1;
    out.push(InkPoint{x:points[0].x,y:points[0].y,..stops[0].1});
    for i in 1..dist.len(){
        let start=dist[i-1];
        let end=dist[i];
        if end-start<1e-8{continue;}
        while j<stops.len()&&stops[j].0<=end{
            let (s,v)=stops[j];
            let t=((s-start)/(end-start)).clamp(0.,1.);
            let q=if t==1.{points[i]}else{points[i-1].lerp(points[i],t as f32)};
            out.push(InkPoint{x:q.x,y:q.y,..v});
            j+=1;
        }
        let (a,v)=stops[j-1];
        if end>a+1e-8{
            let (b,w)=stops.get(j).copied().unwrap_or((end,v));
            out.push(track::interpolate(v,w,points[i],(end-a)/(b-a).max(1e-8)));
        }
    }
    out
}

pub(super) struct Preview{
    draft:Draft,
    spec:StrokeSpec,
    size:[u32;2],
    dabs:Vec<Dab>,
}
impl Preview{
    fn same(&self,draft:&Draft,spec:&StrokeSpec,size:[u32;2])->bool{
        self.draft==*draft&&self.size==size&&self.spec.tool==spec.tool&&self.spec.seed==spec.seed&&
            self.spec.color==spec.color&&self.spec.brush==spec.brush
    }
    fn prepare(draft:&Draft,points:&[Pos2],spec:StrokeSpec,size:[u32;2])->Self{
        let dabs=Self::sample(&spec,draft,points,size);
        Self{draft:draft.clone(),spec,size,dabs}
    }
    fn sample(spec:&StrokeSpec,draft:&Draft,points:&[Pos2],size:[u32;2])->Vec<Dab>{
        let brush=&spec.brush;
        let limit=if brush.continuous(spec.tool){8192}else{3072};
        let mut dabs=Vec::new();
        let samples=samples(draft,points);
        let Some((&up,contacts))=samples.split_last()else{return dabs;};
        if contacts.len()>limit{return dabs;}
        // Do not put a large texture or particle pass in the UI thread. Its
        // editable outline remains usable and stamping retains full quality.
        let length:f32=points.windows(2).map(|w|w[0].distance(w[1])).sum();
        if !brush.continuous(spec.tool)&&length*(brush.count as f32)>limit as f32*0.4{
            return dabs;
        }
        let mut sampler=PreviewSampler::new(brush.clone(),spec.tool,spec.color,spec.seed,size);
        for &point in contacts{
            sampler.push_into(point,&mut dabs);
            if dabs.len()>limit{return Vec::new();}
        }
        sampler.finish_at_into(up,&mut dabs);
        if dabs.len()>limit{Vec::new()}else{dabs}
    }
}

impl Desk{
    fn drafting_spec(&self)->StrokeSpec{
        let mut brush=self.brush().clone();
        brush.symmetry=self.shell.options.symmetry;
        self.guide_brush(&mut brush);
        if self.shell.transparent&&self.tool==Tool::Brush{
            brush.paint_mode=mousedraw_ink::PaintMode::Clear;
        }
        brush.background=self.background.map(|v|u16::from(v)*257);
        brush.document_per_pixel=1./(self.view.zoom*self.ppp);
        // Geometry already supplies the exact trajectory. A second spatial
        // stabilizer would round its corners or stop short of the first node.
        brush.stabilization=0.;
        brush.adaptive_stabilization=false;
        brush.airbrush_hz=0.;
        let brush=brush.at_contact(self.tool,self.editor.doc().depth==Depth::Sixteen);
        StrokeSpec{brush,tool:self.tool,color:self.color16(),seed:self.seed.wrapping_add(1)}
    }
    pub(super) fn drafting_stamp(&mut self,confirm:bool)->bool{
        let sheet=&self.drafting.sheet;
        if !sheet.already_stamped(){
            let vertices=sheet.draft.points(0.18);
            let samples=samples(&sheet.draft,&vertices);
            if samples.len()<2{self.message="形状过短或轮廓超过绘制范围".into();return false;}
            let spec=self.drafting_spec();
            let seed=spec.seed;
            self.message.clear();
            if !self.start_history_ink(spec,samples[0]){
                if self.message.is_empty(){self.message="当前层不可绘制，请检查图层或蒙版".into();}
                return false;
            }
            self.seed=seed;
            self.paint.constrain_preview();
            for &point in &samples[1..samples.len()-1]{self.paint.point(&mut self.editor,point);}
            self.paint.release_at(&mut self.editor,*samples.last().unwrap(),std::time::Instant::now());
            self.drafting.sheet.stamped=Some(self.drafting.sheet.draft.clone());
        }
        if confirm{self.drafting.sheet.replace(Draft::default());}
        self.drafting.cache=None;
        self.context.request_repaint();
        true
    }
    pub(super) fn drafting_preview(&mut self,painter:&egui::Painter,path:&[Pos2]){
        let doc=self.editor.doc();
        let layer=doc.active_layer();
        if self.input.extra.is_some()||doc.edit_mask||doc.selection.is_some()||layer.parent.is_some()||
            layer.mask.is_some()||layer.clip||mousedraw_canvas::style::active(layer)||
            mousedraw_canvas::vector_mask::for_layer(doc,layer).is_some()||
            layer.blend!=mousedraw_canvas::Blend::Normal||
            doc.layers.iter().rev().find(|l|l.visible).is_none_or(|l|l.id!=doc.active){return;}
        let mut spec=self.drafting_spec();
        if (spec.brush.has_procedural() || spec.brush.has_head_profile()) && !spec.brush.attach_prepared(){return;}
        // Keep the editable outline for two independent masks. A primary
        // dab alone cannot represent this stroke. Stamping uses both tips.
        if spec.brush.path_geometry(spec.tool) || spec.brush.moving_paper() || spec.brush.prepared_paper_required() || spec.brush.independent_dual() || spec.brush.symmetry!=mousedraw_ink::Symmetry::None{return;}
        let lut=self.filters.display_lut(doc);
        let wet=spec.tool!=Tool::Brush||layer.alpha_lock||spec.brush.ink_mode()!=Default::default()||
            spec.brush.wetness>0.||spec.brush.dilution>0.||spec.brush.color_pickup>0.;
        if lut.is_some()&&(wet||!spec.brush.continuous(spec.tool)){return;}
        let d=&self.drafting.sheet.draft;
        let size=doc.dimensions();
        let cache=&mut self.drafting.cache;
        if cache.as_ref().is_none_or(|v|!v.same(d,&spec,size)){
            *cache=Some(Preview::prepare(d,path,spec,size));
        }
        let Some(preview)=cache else{return;};
        if preview.dabs.is_empty(){return;}
        let spec=&preview.spec;
        let brush=&spec.brush;
        let v=&self.view;
        let corners=v.corners(Pos2::ZERO,v.size.to_pos2());
        if wet{
            mousedraw_preview::paint_liquid(painter,spec,doc,corners,&[],&preview.dabs,&[]);
        }else if brush.continuous(spec.tool){
            let mut color=rgba8(crate::display::in_proof(spec.color,lut.as_ref()));
            color[3]=(color[3]as f32*brush.opacity*(layer.opacity as f32/65535.)*
                (layer.fill_opacity as f32/65535.)).round()as u8;
            let points:Vec<_>=preview.dabs.iter().map(|d|{
                let p=v.screen(pos2(d.x,d.y));
                mousedraw_preview::Point{x:p.x,y:p.y,radius:d.radius*v.zoom,
                    opacity:(d.opacity/brush.opacity.max(0.00001)).clamp(0.,1.)}
            }).collect();
            mousedraw_preview::paint_clipped(painter,&points,color,brush.hardness,corners);
        }else{
            mousedraw_preview::paint_dabs(painter,spec,doc,corners,&[],&preview.dabs,&[]);
        }
    }
}
