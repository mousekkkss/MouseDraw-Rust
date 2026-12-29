use super::*;
use fx::{Band,Contour,Knot,Range};

#[derive(Clone,Copy)]
pub(super) struct Handle{
    under:bool,start:Range,index:usize,both:bool,offset:f32,
}
impl Handle{
    fn drag(self,level:f32)->Range{
        let mut values=self.start;
        let level=(level-self.offset).round().clamp(0.,255.)as u8;
        let index=self.index;
        if self.both{
            let a=index&2;
            let low=if a==0{0}else{values[1]};
            let high=if a==0{values[2]}else{255};
            let delta=(i16::from(level)-i16::from(values[index])).clamp(
                i16::from(low)-i16::from(values[a]),i16::from(high)-i16::from(values[a+1]));
            for v in &mut values[a..=a+1]{*v=(i16::from(*v)+delta)as u8;}
        }else{
            let i=if values[index]==values[index^1]{(index&2)+usize::from(level>values[index])}else{index};
            let low=if i==0{0}else{values[i-1]};let high=if i==3{255}else{values[i+1]};
            values[i]=level.clamp(low,high);
        }
        values
    }
}
fn caption(a:u8,b:u8)->String{if a==b{a.to_string()}else{format!("{a} / {b}")}}
fn track(ui:&mut Ui,key:&str,values:&mut Range,band:Band,split:bool,handle:&mut Option<Handle>,under:bool){
    let c=Chrome::from_visuals(ui.visuals());
    let id=ui.id().with(key);
    ui.push_id(key,|ui|{
        let (title,_)=ui.allocate_exact_size(vec2(ui.available_width(),33.),Sense::hover());
        let button=cell(title.right()-32.,title.top(),32.,32.);
        if c.icon(ui,button,&format!("复位{key}"),Icon::RotateCcw,14.,false).clicked(){
            *values=fx::OPEN;*handle=None;
        }
        let pen=ui.painter();
        pen.text(title.left_center(),Align2::LEFT_CENTER,key,FontId::proportional(13.),c.text);
        let a=pen.text(title.left_center()+vec2(62.,0.),Align2::LEFT_CENTER,caption(values[0],values[1]),FontId::proportional(12.),c.sub);
        let b=pen.text(button.left_center()-vec2(8.,0.),Align2::RIGHT_CENTER,caption(values[2],values[3]),FontId::proportional(12.),c.sub);
        if b.left()>a.right()+16.{pen.hline(a.right()+9.0..=b.left()-8.,title.center().y,Stroke::new(1.,c.edge));}
    });
    let (area,_)=ui.allocate_exact_size(vec2(ui.available_width(),54.),Sense::hover());
    let response=ui.interact(area,id,Sense::click_and_drag());
    let r=cell(area.left()+21.,area.top()+3.,(area.width()-42.).max(16.),17.);
    let x=|v:u8|r.left()+r.width()*v as f32/255.;
    let level=|at:f32|(at-r.left())/r.width()*255.;
    if response.drag_started()||response.clicked(){
        if let Some(point)=ui.input(|i|i.pointer.press_origin()).or_else(||response.interact_pointer_pos()){
            let mut best=0;
            let mut distance=f32::MAX;
            for (i,&value)in values.iter().enumerate(){
                let side=if point.y>r.bottom(){if i%2==0{-7.}else{7.}}else{0.};
                let d=(x(value)+side-point.x).abs();
                if d<distance{distance=d;best=i;}
            }
            let offset=if distance<16.&&point.y>=r.bottom(){level(point.x)-values[best]as f32}else{0.};
            *handle=Some(Handle{under,start:*values,index:best,both:!split&&!ui.input(|i|i.modifiers.alt),offset});
        }
    }
    if let Some(active)=*handle&&active.under==under{
        if crate::widgets::double(&response){*values=fx::OPEN;}
        else if (response.dragged()||response.clicked()||response.drag_stopped())&&let Some(point)=response.interact_pointer_pos(){
            *values=active.drag(level(point.x));
        }
        if response.drag_stopped()||response.clicked()||!ui.input(|i|i.pointer.primary_down()){*handle=None;}
    }
    let painter=ui.painter_at(area);
    let tint=match band{Band::Gray=>C::WHITE,Band::Red=>C::RED,Band::Green=>C::GREEN,Band::Blue=>C::BLUE};
    let mut mesh=egui::Mesh::default();
    for (at,color)in [(r.left(),C::BLACK),(r.right(),tint)]{
        mesh.colored_vertex(pos2(at,r.top()),color);mesh.colored_vertex(pos2(at,r.bottom()),color);
    }
    mesh.add_triangle(0,1,2);mesh.add_triangle(1,3,2);
    for (i,&value)in values.iter().enumerate(){
        let color=if i==1||i==2{c.accent}else{C::TRANSPARENT};
        for dy in [0.,3.]{mesh.colored_vertex(pos2(x(value),r.bottom()+dy),color);}
        if i>0{let n=(i+2)as u32*2;mesh.add_triangle(n-2,n-1,n);mesh.add_triangle(n-1,n+1,n);}
    }
    painter.add(egui::Shape::mesh(mesh));
    painter.rect_stroke(r,2.,Stroke::new(0.8,c.edge),egui::StrokeKind::Outside);
    for (n,&v)in values.iter().enumerate(){
        let xp=x(v);let y=r.bottom()+6.;
        let dx=if n%2==0{-14.}else{14.};
        let path=vec![pos2(xp,y),pos2(xp+dx,y+12.),pos2(xp+dx,y+24.),pos2(xp,y+24.)];
        let selected=handle.as_ref().is_some_and(|a|a.under==under&&a.index==n);
        painter.add(egui::Shape::convex_polygon(path,if n<2{C::from_gray(17)}else{C::WHITE},Stroke::new(1.,if selected{c.accent}else{c.sub})));
    }
    if split{
        ui.horizontal(|ui|{
            let width=(ui.available_width()-18.)/4.;
            ui.spacing_mut().item_spacing.x=6.;
            for (i,label)in ["暗部起点","暗部终点","亮部起点","亮部终点"].into_iter().enumerate(){
                let low=if i==0{0}else{values[i-1]};let high=if i==3{255}else{values[i+1]};
                ui.add_sized([width,43.],egui::DragValue::new(&mut values[i]).range(low..=high).speed(0.5)).on_hover_text(label);
            }
        });
    }
}
pub(super) fn gates(ui:&mut Ui,s:&mut Style,controls:&mut Controls){
    ui.horizontal(|ui|{
        chrome::prefix(ui,"混合颜色带",69.,ui.spacing().interact_size.y);
        egui::ComboBox::from_id_salt("blend-band").width((ui.available_width()-52.).max(72.)).selected_text(controls.band.name()).show_ui(ui,|ui|{
            for &b in Band::ALL{
                let star=if s.blend_if.get(&b).is_some_and(fx::Gate::active){" ·"}else{""};
                if ui.selectable_value(&mut controls.band,b,format!("{}{star}",b.name())).clicked(){controls.handle=None;}
            }
        });
        if chrome::tool(ui,Icon::RotateCcw,"复位全部混合颜色带",36.,false,true){
            for gate in s.blend_if.values_mut(){*gate=fx::Gate::default();}
            controls.handle=None;
        }
    });
    let gate=s.blend_if.entry(controls.band).or_default();
    track(ui,"本图层",&mut gate.source,controls.band,controls.split,&mut controls.handle,false);
    track(ui,"下一图层",&mut gate.under,controls.band,controls.split,&mut controls.handle,true);
    chrome::check(ui,&mut controls.split,"拆分滑块");
    ui.weak("拖动黑白滑块限定混合范围。按住 Alt 拆分，双击色带复位。");
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn drag_keeps_touch_offset_and_resolves_both_halves_of_a_joined_handle(){
        let point=Handle{start:[32,32,210,233],under:true,index:0,both:false,offset:9.};
        assert_eq!(point.drag(41.),point.start);
        assert_eq!(point.drag(20.),[11,32,210,233]);
        assert_eq!(point.drag(63.),[32,54,210,233]);
        assert_eq!(point.drag(256.),[32,210,210,233]);
        let group=Handle{both:true,index:3,..point};
        assert_eq!(group.drag(22.),[32,32,32,55]);
        assert_eq!(group.drag(277.),[32,32,232,255]);
        assert_eq!(group.drag(242.),group.start);
    }
}

mod editor;
pub(super) use editor::CurveState;
pub(super) fn contour(ui:&mut Ui,p:&mut Step,shape:bool,state:&mut CurveState){
    let (curve,key,aa)=if shape{(&mut p.shape_curve,&mut p.profile,&mut p.shape_antialias)}
        else{(&mut p.curve,&mut p.contour,&mut p.antialias)};
    let name=if shape{"形状等高线"}else if p.kind==Kind::Bevel{"光泽等高线"}else{"等高线"};
    ui.push_id(name,|ui|{
        let c=Chrome::from_visuals(ui.visuals());
        ui.horizontal_wrapped(|ui|{
            let w=ui.available_width();
            let h=ui.spacing().interact_size.y;
            let label_width=if name.chars().count()>3{68.}else{48.};
            chrome::prefix(ui,name,label_width,h);
            let (rect,toggle)=ui.allocate_exact_size(vec2(47.,h),Sense::click());
            ui.painter().rect(rect,4.,if state.open{c.pink}else{c.field},Stroke::new(1.,if state.open{c.accent}else{c.edge}),egui::StrokeKind::Inside);
            editor::paint(ui,rect.shrink2(vec2(7.,7.)),*key,curve.as_deref(),c.text);
            if toggle.on_hover_text(format!("编辑{name}")).clicked(){state.open=!state.open;}
            egui::ComboBox::from_id_salt("profile").width((w-label_width-169.).max(68.)).selected_text(if curve.is_some(){"自定义"}else{key.name()}).show_ui(ui,|ui|{
                for &value in Contour::ALL{
                    if ui.selectable_label(*key==value&&curve.is_none(),value.name()).clicked(){*key=value;*curve=None;let open=state.open;*state=CurveState::default();state.open=open;}
                }
            });
            chrome::check(ui,aa,"消除锯齿");
        });
        if state.open{state.show(ui,curve,*key);}
    });
}
