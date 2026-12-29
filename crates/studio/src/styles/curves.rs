use super::*;
use fx::{Band,Contour,Knot,Range};

fn track(ui:&mut Ui,key:&str,values:&mut Range,band:Band,split:bool,handle:&mut Option<(bool,usize)>,under:bool){
    let c=Chrome::from_visuals(ui.visuals());
    let id=ui.id().with(key);
    ui.horizontal_wrapped(|ui|{
        ui.label(key);
        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
            for i in (0..4).rev(){
                let low=if i==0{0}else{values[i-1]};
                let high=if i==3{255}else{values[i+1]};
                ui.add(egui::DragValue::new(&mut values[i]).range(low..=high).speed(0.5));
            }
        });
    });
    let area=ui.allocate_exact_size(vec2(ui.available_width(),38.),Sense::hover()).0;
    let response=ui.interact(area,id,Sense::click_and_drag());
    let r=Rect::from_min_max(area.left_top()+vec2(7.,4.),area.right_bottom()-vec2(7.,15.));
    let painter=ui.painter();
    for i in 0..96{
        let n=(i*255/95)as u8;
        let ink=match band{Band::Gray=>C::from_gray(n),Band::Red=>C::from_rgb(n,0,0),Band::Green=>C::from_rgb(0,n,0),Band::Blue=>C::from_rgb(0,0,n)};
        painter.rect_filled(cell(r.left()+r.width()*i as f32/96.,r.top(),r.width()/96.+1.,r.height()),0.,ink);
    }
    let x=|v:u8|r.left()+r.width()*v as f32/255.;
    let separate=split||ui.input(|i|i.modifiers.alt);
    if let Some(point)=response.interact_pointer_pos(){
        let level=((point.x-r.left())/r.width()*255.).round().clamp(0.,255.)as u8;
        if response.drag_started()||response.clicked(){
            let start=ui.input(|i|i.pointer.press_origin()).unwrap_or(point);
            let mut best=0;
            for i in 1..4{if (x(values[i])-start.x).abs()<(x(values[best])-start.x).abs(){best=i;}}
            let left=best&!1;
            if values[left]==values[left+1]&&separate{
                best=left+usize::from(start.x>=x(values[left])||left==0&&level>values[left]);
                if left==2&&level<values[left]{best=2}
            }
            *handle=Some((under,best));
        }
        if let Some((side,index))=*handle&&side==under&&(response.dragged()||response.clicked()){
            if separate{
                let min=if index==0{0}else{values[index-1]};let max=if index==3{255}else{values[index+1]};
                values[index]=level.clamp(min,max);
            }else{
                let a=index&!1;
                let delta=(level as i16-values[index]as i16).clamp(
                    if a==0{-(values[a]as i16)}else{values[1]as i16-values[a]as i16},
                    if a==0{values[2]as i16-values[1]as i16}else{255-values[3]as i16});
                values[a]=(values[a]as i16+delta)as u8;values[a+1]=(values[a+1]as i16+delta)as u8;
            }
        }
    }
    if response.double_clicked(){*values=fx::OPEN}
    if response.drag_stopped(){*handle=None}
    for (n,&v)in values.iter().enumerate(){
        let xp=x(v);let y=r.bottom();
        let dx=if n%2==0{-6.}else{6.};
        let path=vec![pos2(xp,y-2.),pos2(xp+dx,y+4.),pos2(xp+dx,y+12.),pos2(xp,y+12.)];
        painter.add(egui::Shape::convex_polygon(path,if n<2{C::BLACK}else{C::WHITE},Stroke::new(1.,c.sub)));
    }
}
pub(super) fn gates(ui:&mut Ui,s:&mut Style,controls:&mut Controls){
    ui.horizontal_wrapped(|ui|{
        ui.strong("混合颜色带");
        egui::ComboBox::from_id_salt("blend-band").width(72.).selected_text(controls.band.name()).show_ui(ui,|ui|{
            for &b in Band::ALL{ui.selectable_value(&mut controls.band,b,b.name());}
        });
        if icon(ui,Icon::RotateCcw,"复位全部混合颜色带",false,26.).clicked(){
            for gate in s.blend_if.values_mut(){*gate=fx::Gate::default();}
        }
    });
    let gate=s.blend_if.entry(controls.band).or_default();
    ui.checkbox(&mut controls.split,"拆分滑块");
    track(ui,"本图层",&mut gate.source,controls.band,controls.split,&mut controls.handle,false);
    track(ui,"下一图层",&mut gate.under,controls.band,controls.split,&mut controls.handle,true);
    ui.weak("拖动黑白滑块限定混合范围。按住 Alt 拆分，双击色带复位。");
}

pub(super) fn contour(ui:&mut Ui,p:&mut Step,shape:bool,selected:&mut usize){
    let (curve,key,aa)=if shape{(&mut p.shape_curve,&mut p.profile,&mut p.shape_antialias)}
        else{(&mut p.curve,&mut p.contour,&mut p.antialias)};
    let name=if shape{"形状等高线"}else if p.kind==Kind::Bevel{"光泽等高线"}else{"等高线"};
    ui.push_id(name,|ui|{
        ui.horizontal_wrapped(|ui|{
            ui.label(name);
            egui::ComboBox::from_id_salt("profile").width(78.).selected_text(if curve.is_some(){"自定义"}else{key.name()}).show_ui(ui,|ui|{
                for &value in Contour::ALL{
                    if ui.selectable_label(*key==value&&curve.is_none(),value.name()).clicked(){*key=value;*curve=None;*selected=0;}
                }
            });
            ui.checkbox(aa,"消除锯齿");
        });
        let c=Chrome::from_visuals(ui.visuals());
        let (area,response)=ui.allocate_exact_size(vec2(ui.available_width(),108.),Sense::click_and_drag());
        ui.painter().rect_filled(area,5.,c.field);
        let r=area.shrink(8.);
        let pos=|x:f64,y:f64|pos2(r.left()+x as f32*r.width(),r.bottom()-y as f32*r.height());
        for n in 0..=4{
            let u=n as f64*0.25;
            ui.painter().line_segment([pos(u,0.),pos(u,1.)],Stroke::new(1.,c.edge));
            ui.painter().line_segment([pos(0.,u),pos(1.,u)],Stroke::new(1.,c.edge));
        }
        let points=(0..=100).map(|i|{let x=i as f64/100.;pos(x,fx::evaluate(*key,curve.as_deref(),x))}).collect::<Vec<_>>();
        ui.painter().add(egui::Shape::line(points,Stroke::new(1.8,c.accent)));
        if let Some(point)=response.interact_pointer_pos()&&(response.dragged()||response.clicked()){
            let x=((point.x-r.left())/r.width()).clamp(0.,1.)as f64;
            let y=((r.bottom()-point.y)/r.height()).clamp(0.,1.)as f64;
            let list=curve.get_or_insert_with(||{
                let n=if *key==Contour::Linear{1}else{8};
                (0..=n).map(|i|{let x=i as f64/n as f64;Knot{x,y:fx::evaluate(*key,None,x),curved:true}}).collect()
            });
            if response.drag_started()||response.clicked(){
                let start=ui.input(|i|i.pointer.press_origin()).unwrap_or(point);
                *selected=list.iter().enumerate().min_by(|(_,a),(_,b)|
                    pos(a.x,a.y).distance_sq(start).total_cmp(&pos(b.x,b.y).distance_sq(start))).map_or(0,|(i,_)|i);
                let near=list[*selected];
                if list.len()<32&&pos(near.x,near.y).distance(start)>10.&&list.iter().all(|p|(p.x-x).abs()>1./65535.)&&x>0.&&x<1.{
                    let i=list.partition_point(|p|p.x<x);
                    list.insert(i,Knot{x,y,curved:true});*selected=i;
                }
            }
            let i=(*selected).min(list.len()-1);
            if i!=0&&i+1<list.len(){
                let low=list[i-1].x+1./65536.;let high=list[i+1].x-1./65536.;
                if low<=high{list[i].x=x.clamp(low,high);}
            }
            list[i].y=y;
        }
        if let Some(list)=curve{
            *selected=(*selected).min(list.len()-1);
            for (i,n)in list.iter().enumerate(){
                ui.painter().circle_filled(pos(n.x,n.y),if i==*selected{4.8}else{3.2},if i==*selected{c.accent}else{c.text});
            }
            let i=*selected;let mut erase=false;
            ui.horizontal_wrapped(|ui|{
                let left=if i==0{0.}else{list[i-1].x+1./65536.};
                let right=if i+1==list.len(){1.}else{list[i+1].x-1./65536.};
                ui.label("输入");
                if i>0&&i+1<list.len()&&left<=right{ui.add(egui::DragValue::new(&mut list[i].x).range(left..=right).speed(0.002));}
                else{ui.monospace(format!("{:.2}",list[i].x));}
                ui.label("输出");ui.add(egui::DragValue::new(&mut list[i].y).range(0.0..=1.).speed(0.002));
                ui.checkbox(&mut list[i].curved,"平滑");
                if ui.add_enabled(i>0&&i+1<list.len(),egui::Button::new("删除点")).clicked(){list.remove(i);*selected=i-1;}
                erase=ui.button("复位").clicked();
            });
            if erase{*curve=None;}
        }else{ui.weak("点击曲线添加控制点，拖动可调整。");}
    });
}
