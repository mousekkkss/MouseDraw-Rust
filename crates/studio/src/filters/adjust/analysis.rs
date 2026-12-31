use super::*;
#[cfg(test)] mod pressure;
use mousedraw_workset::Context as Worker;
use mousedraw_tone::{Levels,Automatic};
pub(super) struct Study{
    pub chart:Vec<Vec<f32>>,
    pub auto:Levels,
    pub target:Option<Statistics>,pub source:Option<Statistics>
}
fn observe(d:&Document,visible:bool,source:Option<u64>,full:bool,ctx:&Worker)->Result<Study,String>{
    let l=d.active_layer();
    let mut target=Samples::default();let mut reference=Samples::default();
    let mut hist=Histogram::default();let mut light=vec![0u64;256];
    let source=source.and_then(|id|d.layer(id));
    let mut pages=if visible{d.content_coords()}else{l.pixels.iter().map(|(k,_)|k).collect()};
    if let Some(s)=source{pages.extend(s.pixels.iter().map(|(k,_)|k))}
    if d.edit_mask{
        pages.clear();
        for y in 0..d.height.div_ceil(EDGE){for x in 0..d.width.div_ceil(EDGE){pages.insert([x,y]);}}
    }
    let stride=if full{1}else{((pages.len() as f64*SIDE.pow(2) as f64/1_000_000.).sqrt().floor() as usize).clamp(1,64)};
    let mut row=[[0u16;4];SIDE];
    let mut comparison=[[0u16;4];SIDE];
    let mut alpha=[0;SIDE];
    for coord in pages{
        ctx.checkpoint()?;
        let [w,h]=d.tile_size(coord);
        let x=coord[0]*EDGE;
        for j in (0..h).step_by(stride){
            let y=coord[1]*EDGE+j;
            let line=&mut row[..w as usize];
            if visible{mousedraw_canvas::sample_span(d,x,y,false,line)}
            else if d.edit_mask{
                if let Some(page)=l.mask.as_ref().and_then(|t|t.tile(coord)){
                    page.copy_alpha_span(j as usize*SIDE,&mut alpha[..line.len()]);
                }else{alpha[..line.len()].fill(l.mask_default);}
                for (p,&v) in line.iter_mut().zip(&alpha){*p=[v,v,v,65535];}
            }else{l.pixels.copy_row_into(x,y,line)}
            let mask=d.selection.as_ref().map(|s|s.row(x,y));
            let reference_line=source.map(|l|l.pixels.scan_row(x,y,d.width,&mut comparison));
            for i in (0..line.len()).step_by(stride){
                let m=mask.map_or(65535,|q|q[i]);
                let p=line[i];target.add(p,m);
                if let Some(q)=reference_line{reference.add(q[i],m)}
                hist.add(p,m);
                light[(tone::word(tone::luma(p))>>8) as usize]+=u64::from(p[3])*u64::from(m);
            }
        }
    }
    let graph=|bins:&[u64]|{
        let peak=bins.iter().copied().max().unwrap_or(1).max(1) as f64;
        bins.iter().map(|&v|((v as f64/peak).sqrt()) as f32).collect::<Vec<_>>()
    };
    let mut chart=vec![graph(&light)];
    for bins in &hist.rgb{
        let small=bins.chunks_exact(256).map(|v|v.iter().sum::<u64>()).collect::<Vec<_>>();
        chart.push(graph(&small));
    }
    Ok(Study{chart,auto:hist.levels(Automatic::Tone).unwrap_or_default(),target:target.finish(),source:reference.finish()})
}
fn pixel(d:&Document,visible:bool,x:u32,y:u32)->Color{
    if visible{return mousedraw_canvas::sample(d,x,y,false)}
    let l=d.active_layer();
    if !d.edit_mask{return l.pixels.pixel(x,y)}
    let a=l.mask.as_ref().map_or(l.mask_default,|m|m.pixel_or(x,y,[0,0,0,l.mask_default])[3]);
    [a,a,a,65535]
}
impl Panel{
    pub(super) fn statistics(&mut self,d:&Desk){
        if !matches!(self.model.command,78|79|91|94){return}
        if let Some(done)=self.analysis.as_mut().and_then(Ticket::try_take){
            self.analysis=None;
            match done{
                Ok(study)=>{
                    if self.model.command==94&&self.source.is_some(){
                        self.model.source=study.source;self.model.target=study.target;
                        self.restart(false);
                        if study.source.is_none()||study.target.is_none(){self.error="来源或目标缺少可见颜色".into()}
                    }
                    self.study=Some(study)
                }
                Err(e)=>self.error=e
            }
        }
        if self.study.is_some()||self.analysis.is_some()||!self.error.is_empty(){return}
        let doc=self.scene(d);let visible=!self.direct;let source=self.source;let full=self.full_histogram;
        let result=d.resources.queue().and_then(|q|q.submit(Priority::Background,16<<20,move|ctx|observe(&doc,visible,source,full,ctx)));
        match result{Ok(t)=>self.analysis=Some(t),Err(e)=>self.error=e}
    }
    pub(super) fn pickers(&mut self,ui:&mut Ui){
        ScrollArea::horizontal().id_salt("tone-picker").show(ui,|ui|{
            ui.horizontal_centered(|ui|{
                if icon(ui,Icon::Hand,"平移预览",self.pick==Picker::Pan,30.).clicked(){self.pick=Picker::Pan}
                if self.model.command==95{
                    ui.selectable_value(&mut self.pick,Picker::Include,"添加样本");
                    ui.selectable_value(&mut self.pick,Picker::Exclude,"排除样本");
                }else if matches!(self.model.command,78|79){
                    for (pick,label) in [(Picker::Black,"黑场"),(Picker::Gray,"灰点"),(Picker::White,"白场"),(Picker::Target,"定向")]{
                        ui.selectable_value(&mut self.pick,pick,label);
                    }
                }else{return}
                let n=self.sample_radius*2+1;
                egui::ComboBox::from_id_salt("tone-area").selected_text(if n==1{"点取样".into()}else{format!("{n} × {n}")}).width(79.)
                    .show_ui(ui,|ui|{
                        for radius in [0,1,2,5,15]{
                            let size=radius*2+1;
                            ui.selectable_value(&mut self.sample_radius,radius,if size==1{"点取样".into()}else{format!("{size} × {size}")});
                        }
                    });
            });
        });
    }
    pub(super) fn pick_at(&mut self,d:&Desk,at:[f32;2]){
        if self.pick==Picker::Pan{return}
        let scene=self.scene(d);
        let [x,y]=std::array::from_fn(|i|((at[i]*scene.dimensions()[i] as f32) as u32).min(scene.dimensions()[i]-1));
        let radius=self.sample_radius;
        let mut sums=[0u64;3];let mut total=0u64;
        for j in y.saturating_sub(radius)..=(y+radius).min(scene.height-1){
            for i in x.saturating_sub(radius)..=(x+radius).min(scene.width-1){
                let p=pixel(&scene,!self.direct,i,j);total+=u64::from(p[3]);
                for k in 0..3{sums[k]+=u64::from(p[k])*u64::from(p[3])}
            }
        }
        if total==0{return}
        let color=sums.map(|n|((n+total/2)/total) as u16);
        if self.model.command==95{
            if self.model.samples.len()<32{self.model.samples.push(Sample{color,exclude:self.pick==Picker::Exclude})}
            return
        }
        if !matches!(self.model.command,78|79){return}
        let target=tone::word(tone::luma([color[0],color[1],color[2],65535]));
        if self.pick==Picker::Target{
            let n=if self.channel==0{target}else{color[self.channel-1]};
            if self.model.command==79{
                let line=&mut self.model.curves[self.channel];
                let out=tone::word(tone::curve(line,n as f64));
                self.point=curves::insert(line,n,out);
            }else{
                let k=self.channel*5;let v=&mut self.model.values;
                let low=v[k];let high=v[k+2];
                let t=((n as f64/257.-low)/(high-low)).clamp(0.001,0.999);
                v[k+1]=(-t.log2()).clamp(0.1,9.99)
            }
            return
        }
        for (i,n) in color.into_iter().enumerate(){
            if self.model.command==79{
                let out=match self.pick{Picker::Black=>0,Picker::White=>65535,_=>target};
                curves::insert(&mut self.model.curves[i+1],n,out);
            }else{
                let k=(i+1)*5;let v=&mut self.model.values;
                match self.pick{
                    Picker::Black=>v[k]=(n as f64/257.).min(v[k+2]-1./257.),
                    Picker::White=>v[k+2]=(n as f64/257.).max(v[k]+1./257.),
                    _=>{
                        let t=((n as f64/257.-v[k])/(v[k+2]-v[k])).clamp(0.001,0.999);
                        v[k+1]=(t.ln()/(target as f64/65535.).clamp(0.001,0.999).ln()).clamp(0.1,9.99)
                    }
                }
            }
        }
    }
}
