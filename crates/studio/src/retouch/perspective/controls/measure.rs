use super::*;
impl Panel{
    pub(super) fn measure_controls(&mut self,ui:&mut Ui,d:&Desk){
        let mut edit=self.history.edit.clone();
        let Ok(mut plane)=edit.plane().cloned()else{ui.weak("请先定义一个平面。");return};
        let mut changed=false;let mut remove=false;let mut add=false;
        ui.add_enabled_ui(plane.visible&&!plane.locked,|ui|{
            ui.horizontal_wrapped(|ui|{
                ui.label("单位");
                egui::ComboBox::from_id_salt("plane-units").width(106.).selected_text(&plane.unit).show_ui(ui,|ui|{
                    for (unit,label)in vp::UNITS{
                        ui.selectable_value(&mut plane.unit,unit.into(),format!("{label}  {unit}"));
                    }
                });
                ui.checkbox(&mut self.snap,"吸附网格");
            });
            ui.horizontal_wrapped(|ui|{
                number(ui,"单位比例",&mut plane.factor,1e-8,1e8,0.001,"");
                if ui.button("重置").clicked(){plane.factor=1.;}
            });
            ui.weak(format!("展开尺寸 {:.3} × {:.3} {}",plane.width*plane.factor,plane.height*plane.factor,plane.unit));
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                add=ui.button("标注宽高").clicked();
                pick(ui,"拖动端点",&mut self.constraint,&[(Constraint::Free,"自由"),(Constraint::Length,"锁定长度"),(Constraint::Angle,"锁定角度")]);
            });
            if plane.gauges.is_empty(){
                ui.weak("在平面内拖出测量线。按住 Shift 可沿展开平面的横向或纵向测量。");
                return
            }
            let mut index=edit.gauge.filter(|i|*i<plane.gauges.len()).unwrap_or(0);
            let name=|i:usize|{
                let g=&plane.gauges[i];
                let n=if g.name.is_empty(){format!("测量 {}",i+1)}else{g.name.chars().take(12).collect()};
                format!("{n} · {:.3} {}",plane.measure(g)[0],plane.unit)
            };
            egui::ComboBox::from_id_salt("plane-measurements").width(ui.available_width()-4.).selected_text(name(index)).show_ui(ui,|ui|{
                for i in 0..plane.gauges.len(){ui.selectable_value(&mut index,i,name(i));}
            });
            if edit.gauge!=Some(index){edit.gauge=Some(index);self.history.edit.gauge=Some(index);}
            let [length,angle]=plane.measure(&plane.gauges[index]);
            ui.strong(format!("{length:.4} {}    {angle:.2}°",plane.unit));
            let mut line=plane.gauges[index].clone();
            ui.horizontal_wrapped(|ui|{
                ui.label("名称");
                ui.add(egui::TextEdit::singleline(&mut line.name).char_limit(88).desired_width((ui.available_width()-12.).max(60.)));
            });
            let mut calibrate=false;
            ui.horizontal_wrapped(|ui|{
                number(ui,"已知长度",&mut self.known,1e-6,1e10,0.1,&plane.unit);
                calibrate=ui.button("校准").clicked();
            });
            if calibrate&&let Err(e)=plane.calibrate(index,self.known){self.warning=e;}
            let size=plane.metric(CORNERS[2])*plane.factor;
            for (label,v) in [("起点",&mut line.a),("终点",&mut line.b)]{
                let mut point=plane.metric(*v)*plane.factor;
                let mut adjust=false;
                ui.horizontal_wrapped(|ui|{
                    ui.label(label);
                    adjust|=number(ui,"X",&mut point.x,0.,size.x,0.1,"");
                    adjust|=number(ui,"Y",&mut point.y,0.,size.y,0.1,"");
                });
                if adjust{*v=plane.uv(point*(1./plane.factor)).clamp()}
            }
            ui.horizontal_wrapped(|ui|{
                if ui.button("交换端点").clicked(){std::mem::swap(&mut line.a,&mut line.b);}
                remove=ui.button("删除测量线").clicked();
            });
            if line!=plane.gauges[index]{Arc::make_mut(&mut plane.gauges)[index]=line;}
        });
        if add{
            if plane.gauges.len()>254{self.warning="此平面的测量线已达上限".into();return}
            for (a,b,name) in [(Point::new(0.,0.93),Point::new(1.,0.93),"展开宽度"),(Point::new(0.06,0.),Point::new(0.06,1.),"展开高度")]{
                match plane.add_gauge(a,b){
                    Ok(i)=>{Arc::make_mut(&mut plane.gauges)[i].name=name.into();edit.gauge=Some(i);}
                    Err(e)=>{self.warning=e;return}
                }
            }
        }
        if edit.scene.book.current()!=Some(&plane){
            if let Err(e)=edit.scene.book.update(plane,self.size){self.warning=e;return}
            changed=true;
        }
        if remove{self.edit(d,|e|e.delete(Page::Measure));}
        else if changed{self.change(edit,if add{None}else{Some(3)},d);}
    }
}
