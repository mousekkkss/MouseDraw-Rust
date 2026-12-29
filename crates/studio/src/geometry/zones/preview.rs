//! Keep a reduced source texture for direct manipulation. After the last
//! edit, render the original precision document through the real mask and
//! smart-object pipeline. A matching proof can be accepted without resampling.
use super::*;
use egui::{ColorImage,Mesh,TextureHandle,TextureOptions};
use mousedraw_smart as smart;
type KeyPair=(picture::Spec,Contents);
struct Prepared{
    doc:Document,proxy:Option<([u32;2],ColorImage)>,
}
#[derive(Default)]
pub(super) struct Proof{
    desired:Option<KeyPair>,pending:Option<Ticket<Prepared>>,due:Option<f64>,
    pub(super) precise:Option<Document>,plane:Projection,base:Option<Document>,back:Projection,
    texture:Option<(Contents,[u32;2],TextureHandle)>,pub note:String,
}
impl Proof{
    pub(super) fn take(&mut self,spec:&picture::Spec,from:&Contents)->Option<Document>{
        if self.desired.as_ref().is_some_and(|(s,f)|s==spec&&f==from){self.precise.take()}else{None}
    }
    pub(super) fn failed(&self)->bool{self.pending.is_none()&&self.due.is_none()&&self.desired.is_some()&&self.precise.is_none()}
    pub(super) fn update(&mut self,d:&Desk,setup:&Setup,s:picture::Spec,source:&Contents,moving:bool){
        if self.desired.as_ref().is_none_or(|(key,a)|key!=&s||a!=source){
            if let Some(job)=self.pending.take(){job.cancel();}
            self.due=Some(d.now+if self.desired.is_none(){0.}else{0.114});
            let hide=setup.old.is_some()||s.hide_original;
            if self.desired.as_ref().is_none_or(|(p,_)|p.hide_original!=s.hide_original){
                self.base=None;self.back=Default::default();
                if hide{
                    let mut base=d.editor.doc().clone();
                    let id=base.active;
                    for l in &mut base.layers{
                        if if setup.old.is_some(){l.id==id}else{setup.selected.contains(&l.id)}{l.visible=false;}
                    }
                    self.base=Some(base);
                }
            }
            if self.texture.as_ref().is_some_and(|(key,_,_)|key!=source){self.texture=None;}
            self.desired=Some((s.clone(),source.clone()));
            self.precise=None;self.plane=Default::default();self.note.clear();
        }
        if moving{return;}
        if let Some(until)=self.due&&d.now>=until{
            self.due=None;
            let mut doc=d.editor.doc().clone();
            let bytes=d.resources.limits.bytes()/if d.low_memory(){4}else{2};
            let selected=setup.selected.clone();
            let content=source.resolve(&selected);
            let editing=setup.old.is_some();
            let want=self.texture.is_none()&&*source!=Contents::Empty;
            let lut=d.filters.display_lut(&doc);
            let task=d.resources.queue().and_then(|q|q.submit(Priority::Interactive,bytes,move|ctx|{
                let mut w=Work::new(ctx,bytes);
                picture::install(&mut doc,s,content,&selected,editing,&mut w)?;
                ctx.checkpoint()?;
                let mut budget=w.remaining();
                let mut proxy=None;
                if want&&budget>12*MIB&&let Ok(source)=smart::source(&doc,doc.active,budget/2,ctx){
                    let image=source.into_document();
                    let size=image.dimensions();
                    if let Ok(pixels)=draft::image(&image,None,tx::canvas(size),1024,&mut budget,ctx,lut.as_ref()){
                        proxy=Some((size,pixels));
                    }
                }
                ctx.checkpoint()?;
                Ok(Prepared{doc,proxy})
            }));
            match task{Ok(t)=>{self.pending=Some(t);self.note="生成图框预览…".into();},Err(e)=>self.note=e}
        }
        if let Some(result)=self.pending.as_mut().and_then(Ticket::try_take){
            self.pending=None;
            match result{
                Ok(ready)=>{
                    self.note.clear();
                    if let Some((size,img))=ready.proxy{
                        self.texture=Some((source.clone(),size,d.context.load_texture("图框内容",img,TextureOptions::LINEAR)));
                    }
                    self.precise=Some(ready.doc);
                }
                Err(e)=>self.note=e,
            }
            d.context.request_repaint();
        }
        if self.due.is_some()||self.pending.is_some(){d.context.request_repaint_after(Duration::from_millis(24));}
    }
}
fn initial(doc:&Document,setup:&Setup,style:&picture::Spec,src:&Contents)->Option<tx::Matrix>{
    let original=match *src{
        Contents::Layer(id)=>setup.layers.iter().find(|v|v.id==id)?.area,
        Contents::Group=>setup.extent,
        Contents::Existing=>{
            let mut m=tx::Matrix(smart::info(doc,doc.active).ok()?.matrix.0);
            if style.linked&&let Some(old)=&setup.old{
                let [x,y,a,b]=old.area.map(f64::from);
                let [l,t,r,h]=style.area.map(f64::from);
                m=m.then(tx::Matrix::translation([-x,-y])).then(tx::Matrix::scale([r/a,h/b])).then(tx::Matrix::translation([l,t]));
            }
            return Some(m);
        }
        _=>None,
    }?;
    Some(tx::Matrix::translation([original[0]as f64,original[1]as f64]))
}
fn outline(style:&picture::Spec)->Vec<Point>{
    let [x,y,w,h]=style.area.map(f64::from);
    let radius=style.radius.clamp(0.,w.min(h)*0.5);
    let [rx,ry]=if style.shape==picture::Shape::Ellipse{[w*0.5,h*0.5]}
        else if style.shape==picture::Shape::Rect&&radius>0.{[radius,radius]}
        else{return tx::rectangle(data::area(style.area)).to_vec();};
    let mut points=Vec::with_capacity(68);
    for (i,[a,b]) in [[x+w-rx,y+h-ry],[x+rx,y+h-ry],[x+rx,y+ry],[x+w-rx,y+ry]].into_iter().enumerate(){
        for n in 0..=16{
            let angle=(i*16+n)as f64*std::f64::consts::TAU/64.;
            points.push([a+angle.cos()*rx,b+angle.sin()*ry]);
        }
    }
    points
}
// Clip the preview polygon in source space, preventing stretched edge texels
// when a rotated or letterboxed image leaves empty space inside the frame.
fn clip(mut polygon:Vec<Point>,size:[u32;2])->Vec<Point>{
    for a in 0..2{
        for high in [false,true]{
            let Some(mut prev)=polygon.last().copied()else{return polygon;};
            let edge=if high{size[a]as f64}else{0.};
            let inside=|q:Point|if high{q[a]<=edge}else{q[a]>=edge};
            let mut out=Vec::with_capacity(polygon.len()+2);
            for v in polygon{
                if inside(prev)!=inside(v){out.push(tx::mix(prev,v,(edge-prev[a])/(v[a]-prev[a])));}
                if inside(v){out.push(v);}
                prev=v;
            }
            polygon=out;
        }
    }
    polygon
}
impl Panel{
    pub(super) fn paint_proof(&mut self,d:&mut Desk,ui:&Ui){
        let spec=self.draft.spec();
        if let Some(s)=&spec{
            self.proof.update(d,&self.setup,s.clone(),&self.draft.source,self.drag.is_some());
        }
        let budget=if d.gpu_enabled&&d.resources.limits.accelerated{d.resources.active_budget(d.low_memory())}else{0};
        let (plane,doc)=if let Some(proof)=self.proof.precise.as_ref(){(&mut self.proof.plane,proof)}
            else if let Some(base)=self.proof.base.as_ref(){(&mut self.proof.back,base)}
            else{(&mut d.projection,d.editor.doc())};
        let lut=d.filters.display_lut(doc);
        if !plane.draw(ui,doc,&self.view,budget,self.hover,lut.as_ref())&&d.resources.gpu.is_some(){d.resources.trim_gpu=true;}
        let Some(s)=spec else{return;};
        let outline=outline(&s);
        let screen=|q|self.view.screen(pos(q));
        if self.proof.precise.is_none()&&let Some((from,size,texture))=&self.proof.texture{
            let matrix=s.matrix(*size,initial(d.editor.doc(),&self.setup,&s,from));
            if let Ok(inv)=matrix.inverse(){
                let vertices=clip(outline.iter().map(|&q|inv.map(q)).collect(),*size);
                let mut mesh=Mesh::with_texture(texture.id());
                for (i,q) in vertices.iter().enumerate(){
                    let uv=pos([q[0]/size[0]as f64,q[1]/size[1]as f64]);
                    mesh.vertices.push(egui::epaint::Vertex{pos:screen(matrix.map(*q)),uv,color:C::WHITE});
                    if i>=2{mesh.add_triangle(0,i as u32-1,i as u32);}
                }
                if !mesh.indices.is_empty(){ui.painter().add(egui::Shape::mesh(mesh));}
            }
        }
        if matches!(s.shape,picture::Shape::Ellipse|picture::Shape::Rect){
            ui.painter().add(egui::Shape::closed_line(outline.into_iter().map(screen).collect(),Stroke::new(1.3,C::from_rgb(64,174,255))));
        }
    }
}
