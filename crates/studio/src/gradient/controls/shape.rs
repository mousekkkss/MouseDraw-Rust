use super::*;
pub(in crate::gradient)fn show_image(ui:&mut Ui,img:Option<&egui::TextureHandle>,size:Coord,height:f32)->(Rect,Response){
    let (r,res)=ui.allocate_exact_size(vec2(ui.available_width(),height),Sense::click_and_drag());
    let c=widgets::color(ui);
    ui.painter().rect_filled(r,6.,c.field);
    let dimensions=vec2(size[0]as f32,size[1]as f32);
    let zoom=((r.width()-22.)/dimensions.x).min((r.height()-22.)/dimensions.y).max(0.0001);
    let dest=Rect::from_center_size(r.center(),dimensions*zoom);
    if let Some(tex)=img{
        ui.painter().image(tex.id(),dest,Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)),C::WHITE);
    }else{
        ui.painter().text(r.center(),Align2::CENTER_CENTER,"正在预览…",FontId::proportional(12.5),c.sub);
    }
    (dest,res)
}
#[derive(Clone,Copy)]
enum Drag{Start,End,Move}
pub(in crate::gradient)struct Movement{a:Point,b:Point,axis:Point,at:Pos2,mode:Drag}
fn edit_transform(q:&mut Spec,pos:Pos2,s:f32,m:&Movement,shift:bool){
    q.start=m.a;q.end=m.b;q.axis=m.axis;
    let delta=(pos-m.at)/s;
    let (x,y)=(delta.x as f64,delta.y as f64);
    match m.mode{
        Drag::Move=>q.translate(x,y),
        Drag::Start|Drag::End=>{
            let (a,b)=match m.mode{
                Drag::Start=>(m.a.translated(x,y),m.b),
                _=>(m.a,m.b.translated(x,y)),
            };
            if a.distance(b)<0.1{return;}
            q.set_line(a,b,None);
            if shift{q.scale_angle(a.distance(b),(q.angle()/15.).round()*15.);}
        }
    }
}
impl Controls{
    pub(in crate::gradient) fn drag_image(&mut self,ui:&mut Ui,dst:Rect,res:&Response,q:&mut Spec,width:u32,pattern:bool,show_grid:bool){
        let scale=dst.width()/width as f32;
        let pos=|v:Point|dst.min+display(v).to_vec2()*scale;
        let (a,b)=(pos(q.start),pos(q.end));
        if res.drag_started()&&let Some(at)=ui.input(|i|i.pointer.press_origin()){
            let mode=if !pattern&&a.distance(at)<21.{Drag::Start}else if !pattern&&b.distance(at)<21.{Drag::End}else{Drag::Move};
            self.moving=Some(Movement{a:q.start,b:q.end,axis:q.axis,at,mode});
        }
        if let Some(m)=&self.moving&&let Some(cursor)=res.interact_pointer_pos(){
            edit_transform(q,cursor,scale,m,ui.input(|i|i.modifiers.shift));
        }
        if res.drag_stopped()||!ui.input(|i|i.pointer.primary_down()){self.moving=None;}
        if res.hovered()||res.dragged(){
            ui.ctx().set_cursor_icon(if res.dragged(){egui::CursorIcon::Grabbing}else{egui::CursorIcon::Grab});
            let scroll=ui.input(|i|i.smooth_scroll_delta.y);
            if scroll.abs()>0.&&ui.input(|i|i.modifiers.ctrl){
                q.scale_angle((q.start.distance(q.end)*(f64::from(scroll)*0.006).exp()).clamp(0.1,1e6),q.angle());
            }
        }
        let painter=ui.painter_at(res.rect);
        let base=Stroke::new(2.5,C::from_black_alpha(169));let top=Stroke::new(1.,C::WHITE);
        if pattern&&show_grid{
            let v=[q.start,q.end,q.location(1.,1.),q.axis,q.start].map(pos);
            if v.iter().all(|p|p.is_finite()&&p.distance(dst.center())<1e4){
                painter.add(Shape::line(v.to_vec(),base));
                painter.extend(Shape::dashed_line(&v,top,5.,4.));
                painter.circle_filled(v[0],4.,widgets::color(ui).accent);
            }
        }else if !pattern&&(res.hovered()||res.dragged()){
            let (a,b)=(pos(q.start),pos(q.end));
            painter.line_segment([a,b],base);
            painter.line_segment([a,b],top);
            painter.circle(a,5.,C::WHITE,base);
            painter.circle(b,5.,C::BLACK,top);
        }
    }
}
pub(in crate::gradient)fn geometry(ui:&mut Ui,q:&mut Spec,size:Coord,pattern:bool){
    let mut len=q.start.distance(q.end);
    let base=if let Some(Material::Pattern(ref p))=q.fill{p.tile.width}else{size[0]}as f64;
    let mut amount=len*100./base.max(1.);
    let mut angle=q.angle();
    let mut x=q.start.x;let mut y=q.start.y;
    let mut aspect=q.aspect().0*100.;
    let mut skew=q.aspect().1*100.;
    let w=ui.available_width();
    let columns=if w>440.{3}else{2};
    let cell=((w-8.*(columns-1)as f32)/columns as f32).max(76.);
    let item=|ui:&mut Ui,name:&str,n:&mut f64,lo:f64,hi:f64|{
        ui.vertical(|ui|{
            ui.set_width(cell);ui.weak(name);
            ui.add_sized(vec2(cell,29.),egui::DragValue::new(n).max_decimals(2).range(lo..=hi)
                .clamp_existing_to_range(false).speed(0.4)).changed()
        }).inner
    };
    let mut rotate=false;let mut resize=false;let mut move_start=false;let mut basis=false;
    let mut reset=false;
    egui::Grid::new("shape-numeric").num_columns(columns).spacing([8.,6.]).show(ui,|ui|{
        resize=item(ui,"缩放 %",&mut amount,0.01,100000.);
        rotate=item(ui,"角度 °",&mut angle,-360.,360.);
        if columns==3{basis=item(ui,"纵横比 %",&mut aspect,-10000.,10000.);}
        ui.end_row();
        move_start=item(ui,if pattern{"水平位移"}else{"起点 X"},&mut x,-1e6,1e6);
        move_start|=item(ui,if pattern{"垂直位移"}else{"起点 Y"},&mut y,-1e6,1e6);
        if columns==3{basis|=item(ui,"错切 %",&mut skew,-10000.,10000.);}
        ui.end_row();
        if columns==2{
            basis=item(ui,"纵横比 %",&mut aspect,-10000.,10000.);
            basis|=item(ui,"错切 %",&mut skew,-10000.,10000.);
            ui.end_row();
        }
    });
    if move_start{q.translate(x-q.start.x,y-q.start.y);}
    if resize{len=(amount*base/100.).max(0.00001);}
    if resize||rotate{q.scale_angle(len,angle);}
    if basis{
        let ratio=if aspect.abs()<0.01{0.0001f64.copysign(aspect)}else{aspect/100.};
        let (dx,dy)=(q.end.x-q.start.x,q.end.y-q.start.y);
        q.axis=q.start.translated(-dy*ratio+dx*skew/100.,dx*ratio+dy*skew/100.);
    }
    ui.horizontal_wrapped(|ui|{
        if ui.button("居中").clicked(){
            let c=if matches!(q.kind,Kind::Linear)&&!pattern{q.location(0.5,0.)}else{q.start};
            q.translate(size[0]as f64/2.-c.x,size[1]as f64/2.-c.y);
        }
        reset=ui.button("重置位置").clicked();
        if q.perspective.is_some()&&ui.button("去除透视").clicked(){q.perspective=None;}
    });
    if reset{
        let mut tmp=if let Some(Material::Pattern(p))=&q.fill{Spec::swatch(p.tile.clone())}else{Spec::new(size,Ramp::default())};
        if !pattern&&q.kind!=Kind::Linear{
            let c=Point{x:size[0]as f64/2.,y:size[1]as f64/2.};
            tmp.set_line(c,c.translated(c.x,0.),Some(1.));
        }
        q.start=tmp.start;q.end=tmp.end;q.axis=tmp.axis;q.perspective=None;
    }
}
