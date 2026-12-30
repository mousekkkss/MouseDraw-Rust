use super::*;

fn line(p:&Painter,edge:[Pos2;2],weight:f32){
    p.line_segment(edge,Stroke::new(weight+1.,C::from_black_alpha(145)));
    p.line_segment(edge,Stroke::new(weight,C::WHITE));
}
fn guide(p:&Painter,edge:[Pos2;2],strong:bool){
    let ink=if strong{C::from_white_alpha(218)}else{C::from_white_alpha(136)};
    let weight=if strong{1.4}else{0.9};
    p.line_segment(edge,Stroke::new(weight+0.9,C::from_black_alpha(105)));
    p.line_segment(edge,Stroke::new(weight,ink));
}
fn guides(p:&Painter,quad:[Pos2;4],count:usize){
    let [a,b,c,d]=quad;
    for i in 1..count{
        let u=i as f32/count as f32;
        let major=i*2==count;
        guide(p,[a.lerp(b,u),d.lerp(c,u)],major);
        guide(p,[a.lerp(d,u),b.lerp(c,u)],major);
    }
}
// A single ring shares all eight vertices. Independently antialiased
// polygons would leave faint seams along the extended crop edges.
fn shade(p:&Painter,inner:[Pos2;4],opacity:u8){
    let r=p.clip_rect();
    let reach=r.size().length()+inner[0].lerp(inner[2],0.5).distance(r.center())+2.;
    let x=(inner[1]-inner[0]).normalized()*reach;
    let y=(inner[3]-inner[0]).normalized()*reach;
    if x.length_sq()==0.||y.length_sq()==0.{
        p.rect_filled(r,0.,C::from_black_alpha(opacity));
        return;
    }
    let outer=[inner[0]-x-y,inner[1]+x-y,inner[2]+x+y,inner[3]-x+y];
    let mut mesh=egui::Mesh::default();
    for v in inner.into_iter().chain(outer){
        mesh.colored_vertex(v,C::from_black_alpha(opacity));
    }
    for i in 0..4{
        let j=(i+1)%4;
        mesh.add_triangle(i,i+4,j+4);
        mesh.add_triangle(i,j+4,j);
    }
    p.add(egui::Shape::mesh(mesh));
}
fn brackets(p:&Painter,corners:[Pos2;4],touch:bool,locked:bool){
    let length=if touch{20.}else{15.};
    for i in 0..4{
        let a=corners[i];let b=corners[(i+1)%4];
        line(p,[a,b],1.);
        if locked{continue;}
        let axis=b-a;
        let arm=axis.normalized()*(axis.length()*0.17).min(length);
        line(p,[a,a+arm],3.4);line(p,[b,b-arm],3.4);
        let middle=a.lerp(b,0.5);
        line(p,[middle-arm*0.54,middle+arm*0.54],3.4);
    }
}

impl Page{
    pub(super) fn sketch_board(&mut self,d:&mut Desk,ui:&mut Ui,area:Rect,touch:bool){
        let body=section(ui,"sketch-canvas",area);
        let painter=body.painter_at(area);
        let level=self.m.kind==Kind::Level;
        painter.rect_filled(area,0.,if level{C::from_rgb(53,54,57)}else{C::from_gray(75)});
        if self.fit||self.view.rect==Rect::NOTHING{
            let [w,h]=if self.m.kind==Kind::Resize{self.m.result()}else{self.m.size.map(|v|v as u32)};
            self.view=View::new([w,h]);
            self.view.rect=area;
            self.view.fitted=false;
            let inset=(area.width().min(area.height())*0.085).clamp(14.,82.);
            self.view.zoom=((area.width()-inset)/w as f32).min((area.height()-inset)/h as f32).clamp(0.005,64.);
            self.fit=false;
        }
        self.view.rect=area;
        if self.m.kind==Kind::Resize{self.view.size=pos(dimensions(self.m.rect)).to_vec2();}
        let toolbar=self.sketch.as_ref().map_or(Rect::NOTHING,|s|s.bar);
        if let Some(point)=ui.input(|i|i.pointer.hover_pos()).filter(|&v|area.contains(v)&&!toolbar.contains(v)){
            let scroll=ui.input(|i|i.raw_scroll_delta.y.clamp(-300.,300.));
            if scroll!=0.&&self.drag.is_none(){self.view.gesture(point,point,(scroll*0.0016).exp(),0.);}
            let hit=self.drag.as_ref().map_or_else(||self.hit(point,touch,false),|d|d.hit);
            let cursor=match hit{
                Hit::Hand if self.drag.is_some()=>CursorIcon::Grabbing,
                Hit::Hand=>CursorIcon::Grab,
                Hit::Handle(0|4)=>CursorIcon::ResizeNwSe,
                Hit::Handle(2|6)=>CursorIcon::ResizeNeSw,
                Hit::Handle(1|5)=>CursorIcon::ResizeVertical,
                Hit::Handle(_)=>CursorIcon::ResizeHorizontal,
                Hit::Move=>CursorIcon::Move,
                _=>CursorIcon::Crosshair,
            };
            ui.ctx().set_cursor_icon(cursor);
        }
        let display=self.m.preview_view(self.view);
        let budget=if d.gpu_enabled&&d.resources.limits.accelerated{d.resources.active_budget(d.low_memory())}else{0};
        let doc=d.editor.doc();
        let lut=d.filters.display_lut(doc);
        let used=d.projection.draw(&body,doc,&display,budget,self.hover,lut.as_ref());
        if !used&&d.resources.gpu.is_some(){d.resources.trim_gpu=true;}
        let rect=rectangle(self.m.rect).map(|q|self.view.screen(pos(q)));
        if level{
            shade(&painter,rect,117);
            guides(&painter,[area.left_top(),area.right_top(),area.right_bottom(),area.left_bottom()],16);
            for i in 0..4{line(&painter,[rect[i],rect[(i+1)%4]],1.);}
            if let Some(drag)=self.drag.as_ref().filter(|d|d.hit==Hit::Line){
                let segment=[drag.start,drag.last];
                line(&painter,segment,2.);
                for p in segment{painter.circle_filled(p,3.,C::WHITE);}
            }
        }else{
            if self.m.kind==Kind::Crop{
                shade(&painter,rect,179);
                guides(&painter,rect,3);
            }
            let locked=self.sketch.as_ref().is_some_and(|v|v.locked);
            brackets(&painter,rect,touch,locked);
            if let Some(s)=&self.tip&&let Some(drag)=&self.drag{
                overlay::hint(&painter,drag.last+vec2(16.,18.),s);
            }
        }
    }
}
