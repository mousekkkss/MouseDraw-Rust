use super::*;
use frame::{HANDLES,local};
use egui::{Align2,FontId,StrokeKind,Painter};
const BLUE:C=C::from_rgb(65,157,252);
const INK:C=C::from_rgb(29,75,127);
pub(super) fn guide(p:&Painter,line:[Pos2;2],label:bool){
    p.line_segment(line,Stroke::new(if label{2.5}else{1.75},C::from_black_alpha(if label{145}else{90})));
    p.line_segment(line,Stroke::new(if label{1.35}else{0.8},if label{BLUE}else{C::from_white_alpha(221)}));
}
fn curved_guide(p:&Painter,line:impl Iterator<Item=Pos2>,edge:bool){
    let path=line.collect::<Vec<_>>();
    p.add(egui::Shape::line(path.clone(),Stroke::new(if edge{2.5}else{1.9},C::from_black_alpha(if edge{145}else{100}))));
    p.add(egui::Shape::line(path,Stroke::new(if edge{1.35}else{0.85},if edge{BLUE}else{C::from_white_alpha(210)})));
}
pub(super) fn node(p:&Painter,at:Pos2,radius:f32,active:bool,round:bool){
    let fill=if active{BLUE}else{C::WHITE};let outline=Stroke::new(1.25,INK);
    if round{p.circle(at,radius,fill,outline);}
    else{p.rect(Rect::from_center_size(at,Vec2::splat(radius*2.)),1.,fill,outline,StrokeKind::Inside);}
}
pub(super) fn hint(p:&Painter,point:Pos2,text:&str){
    let ink=C::from_rgb(244,245,248);
    let layout=p.layout_no_wrap(text.into(),FontId::proportional(12.5),ink);
    let mut box_rect=Rect::from_min_size(point,layout.size()+vec2(18.,10.));
    let safe=p.clip_rect().shrink(5.);
    if box_rect.right()>safe.right(){box_rect=box_rect.translate(vec2(safe.right()-box_rect.right(),0.));}
    if box_rect.bottom()>safe.bottom(){box_rect=box_rect.translate(vec2(0.,safe.bottom()-box_rect.bottom()));}
    p.rect_filled(box_rect,4.,C::from_black_alpha(200));
    p.galley(box_rect.min+vec2(9.,5.),layout,ink);
}
impl Desk{
    pub(super) fn tick_pick_bounds(&mut self){
        let cfg=self.geometry.settings;
        if !cfg.outline||self.input.extra!=Some(264)||self.geometry.active(){
            self.geometry.outline=None;return;
        }
        let doc=self.editor.doc();
        let next=self.input.hover.filter(|&at|self.view.hit(at))
            .and_then(|at|input::hit_layer(doc,pt(self.view.document(at)),cfg));
        let Some(id)=next else{self.geometry.outline=None;return;};
        let version=(self.projects.current.key,self.editor.revision(),id);
        if self.geometry.outline.as_ref().is_none_or(|q|q.key!=version){
            let mut doc=doc.clone();doc.active=id;doc.selection=None;doc.edit_mask=false;
            let task=self.resources.queue().and_then(|q|q.submit(Priority::Interactive,256<<10,move|ctx|{
                let mut points=vec![];
                for l in &doc.layers{
                    if (l.id==id||doc.inside(l.id,id))&&!l.group&&l.visible
                        &&let Some(r)=metrics::bounds(&l.pixels,doc.dimensions(),&Work::new(ctx,256<<10))?{
                        points.extend(tx::rectangle(r.map(f64::from)));
                    }
                }
                if points.is_empty(){return Err("无内容".into());}
                Ok(tx::bbox(points))
            })).ok();
            self.geometry.outline=Some(Outline{key:version,task,bounds:None});
        }
        if let Some(a)=&mut self.geometry.outline&&let Some(reply)=a.task.as_mut().and_then(Ticket::try_take){
            a.bounds=reply.ok();a.task=None;
        }
    }
    pub fn geometry_overlay(&self,ui:&Ui){
        let view=&self.view;
        let p=ui.painter().with_clip_rect(view.rect);
        let screen=|v|view.screen(pos(v));
        let Some(s)=self.geometry.session.as_ref()else{
            if let Some(r)=self.geometry.outline.as_ref().and_then(|a|a.bounds){
                let points=tx::rectangle(r).map(screen);
                for i in 0..4{guide(&p,[points[i],points[(i+1)%4]],true);}
            }
            return;
        };
        if s.comparison||s.committing{return;}
        let f=&s.frame;
        let q=f.quad().map(screen);
        let compact=self.creative_active()&&creative::supported(f.mode,s.options.scope)&&!s.move_tool;
        let r=if compact{(8.*creative::scale(view.rect)).clamp(6.,13.)}else if self.android{5.2}else{4.};
        if !matches!(f.mode,Mode::Grid|Mode::Planes|Mode::Puppet){
            for i in 0..4{guide(&p,[q[i],q[(i+1)%4]],true);}
        }
        match f.mode{
            Mode::Free=>{
                let m=f.affine.matrix(f.rect);
                let draw=|uv|screen(m.map(local(uv,f.rect)));
                if !s.move_tool{
                    for (i,uv) in HANDLES.into_iter().enumerate(){
                        if compact&&i%2==1{continue;}
                        if i%2==1&&q[i/2].distance(q[(i/2+1)%4])<(6.*r+3.){continue;}
                        node(&p,draw(uv),r,s.drag.as_ref().is_some_and(|d|d.handle==Handle::Scale(i)),compact);
                    }
                    if self.geometry.settings.pivot&&!compact{
                        let center=draw(f.affine.pivot);
                        node(&p,center,r+2.,false,true);
                        for v in [vec2(9.,0.),vec2(0.,9.)]{p.line_segment([center-v,center+v],Stroke::new(1.2,INK));}
                    }
                }
            }
            Mode::Corner|Mode::Distort=>{
                if let Some(mesh)=s.mesh(){
                    let stride=mesh.columns+1;
                    let at=|i:usize,j:usize|screen(mesh.destination[j*stride+i]);
                    for i in [8,16,24]{
                        guide(&p,[at(i,0),at(i,32)],false);
                        guide(&p,[at(0,i),at(32,i)],false);
                    }
                }
                for (i,point) in q.into_iter().enumerate(){
                    if compact{
                        let middle=point.lerp(q[(i+1)%4],0.5);
                        node(&p,middle,r*0.83,s.drag.as_ref().is_some_and(|d|d.handle==Handle::Edge(i)),true);
                    }
                    node(&p,point,r+1.,s.selected==Some(i),compact);
                }
            }
            Mode::Grid|Mode::Planes|Mode::Puppet=>{
                if let Some(mesh)=s.mesh(){
                    let column_step=if f.mode==Mode::Puppet{mesh.columns.min(4)}else{mesh.columns/f.grid.columns};
                    let row_step=if f.mode==Mode::Puppet{mesh.rows.min(4)}else{mesh.rows/f.grid.rows};
                    let at=|i:usize,j:usize|screen(mesh.destination[j*(mesh.columns+1)+i]);
                    for i in (0..=mesh.columns).step_by(column_step.max(1)){
                        curved_guide(&p,(0..=mesh.rows).map(|j|at(i,j)),i==0||i==mesh.columns);
                    }
                    for j in (0..=mesh.rows).step_by(row_step.max(1)){
                        curved_guide(&p,(0..=mesh.columns).map(|i|at(i,j)),j==0||j==mesh.rows);
                    }
                }
                if f.mode==Mode::Puppet{
                    for (i,pin) in f.pins.iter().enumerate(){
                        let at=screen(pin.target);
                        if pin.origin!=pin.target{guide(&p,[screen(pin.origin),at],false);}
                        node(&p,at,r+3.,s.selected==Some(i),true);
                        p.circle_filled(at,2.,INK);
                    }
                    if f.pins.is_empty(){hint(&p,q[0]+vec2(12.,12.),"轻点添加图钉，拖动变形");}
                }else{
                    for (i,&v) in f.grid.destination.iter().enumerate(){node(&p,screen(v),r+0.7,s.selected==Some(i),true);}
                }
            }
        }
        if let Some(drag)=&s.drag&&let Some(at)=self.input.hover{
            let label=match drag.handle{
                Handle::Translate if f.mode==Mode::Free=>format!("X  {:+.1}    Y  {:+.1} px",f.affine.shift[0],f.affine.shift[1]),
                Handle::Rotate=>format!("{:.2}°",f.affine.turn),
                Handle::Scale(_)=>format!("{:.2}%    {:.2}%",f.affine.size[0]*100.,f.affine.size[1]*100.),
                _=>{let pos=view.document(at);format!("X  {:.1}    Y  {:.1}",pos.x,pos.y)}
            };
            hint(&p,at+vec2(20.,21.),&label);
        }
        if !s.error.is_empty(){
            let at=view.rect.center_bottom()-vec2(0.,24.);
            p.text(at,Align2::CENTER_CENTER,&s.error,FontId::proportional(14.),C::LIGHT_RED);
        }
    }
}
