use super::*;
fn sorted(curve:&mut [Point],mut i:usize)->usize{
    while i>0&&curve[i].x<curve[i-1].x{curve.swap(i,i-1);i-=1;}
    while i+1<curve.len()&&curve[i].x>curve[i+1].x{curve.swap(i,i+1);i+=1;}
    i
}
impl Controls{
    pub(super)fn curve(&mut self,ui:&mut Ui,stop:&mut Stop){
        let c=widgets::color(ui);
        let (outer,_)=ui.allocate_exact_size(vec2(ui.available_width(),112.),Sense::hover());
        let r=cell(outer.left(),outer.top(),outer.width()-102.,outer.height()).shrink(1.);
        c.field(ui,r);
        let curve=&mut stop.curve;
        let pos=|p:Point|pos2(r.left()+r.width()*p.x as f32,r.bottom()-r.height()*p.y as f32);
        let nearest=|curve:&[Point],pt:Pos2|curve.iter().enumerate().map(|(i,&p)|(i,pos(p).distance(pt)))
            .filter(|(_,v)|*v<13.).min_by(|a,b|a.1.total_cmp(&b.1)).map(|(i,_)|i);
        let g=ui.interact(r,ui.make_persistent_id("mix-curve"),Sense::click_and_drag());
        let start=g.drag_started()||g.clicked();
        let key=ui.memory(|m|m.focused().is_none())&&ui.input(|i|i.key_pressed(egui::Key::Delete));
        let mut erase=false;
        if self.selected.is_some_and(|i|i>=curve.len()){self.selected=None;}
        if let Some(pt)=g.interact_pointer_pos(){
            let p=Point{x:((pt.x-r.left())/r.width()).clamp(0.001,0.999)as f64,
                y:((r.bottom()-pt.y)/r.height()).clamp(0.,1.)as f64};
            if start||g.secondary_clicked(){
                let from=ui.input(|i|i.pointer.press_origin()).unwrap_or(pt);
                self.selected=nearest(curve,from);
                if self.selected.is_some()&&(crate::widgets::double(&g)||g.secondary_clicked()){
                    erase=true;
                }else if !g.secondary_clicked(){
                    if self.selected.is_none()&&curve.len()<24{
                        curve.push(p);self.selected=Some(curve.len()-1);
                    }
                    self.graph_drag=true;
                }
            }
            if self.graph_drag&&let Some(i)=self.selected{
                if g.dragged()||g.drag_stopped(){curve[i]=p;}
                self.selected=Some(sorted(curve,i));
                if g.drag_stopped()&&!r.expand(24.).contains(pt){erase=true;}
            }
        }
        if g.drag_stopped()||!ui.input(|i|i.pointer.primary_down()){self.graph_drag=false;}
        let mut fields=crate::dock::chrome::section(ui,"mix-numeric",cell(r.right()+9.,outer.top(),93.,112.));
        fields.spacing_mut().item_spacing=vec2(4.,5.);
        fields.add_enabled_ui(self.selected.is_some(),|ui|{
            let mut pt=self.selected.map_or(Point::default(),|i|curve[i]);
            for (name,value,bounds) in [("输入",&mut pt.x,0.1..=99.9),("输出",&mut pt.y,0.0..=100.)]{
                ui.horizontal(|ui|{
                    ui.weak(name);
                    let mut percent=*value*100.;
                    if ui.add_sized([50.,27.],egui::DragValue::new(&mut percent).range(bounds).speed(0.2).max_decimals(1)).changed(){
                        *value=percent/100.;
                    }
                });
            }
            if let Some(i)=self.selected{curve[i]=pt;self.selected=Some(sorted(curve,i));}
        });
        fields.horizontal(|ui|{
            ui.add_enabled_ui(self.selected.is_some(),|ui|{erase|=icon(ui,Icon::Trash2,"删除节点",false,29.).clicked();});
            if icon(ui,Icon::RotateCcw,"还原线性曲线",false,29.).clicked(){curve.clear();self.selected=None;}
        });
        if (erase||key)&&let Some(i)=self.selected.take(){curve.remove(i);}
        let painter=ui.painter_at(r.expand(2.));
        for i in 1..4{
            let f=i as f32/4.;
            painter.hline(r.x_range(),r.top()+r.height()*f,Stroke::new(1.,c.edge));
            painter.vline(r.left()+r.width()*f,r.y_range(),Stroke::new(1.,c.edge));
        }
        painter.extend(Shape::dashed_line(&[r.left_bottom(),r.right_top()],Stroke::new(1.,c.sub),4.,7.));
        let mut line=vec![r.left_bottom()];
        line.extend(curve.iter().copied().map(pos));line.push(r.right_top());
        painter.add(Shape::line(line,Stroke::new(1.8,c.accent)));
        for (i,&p) in curve.iter().enumerate(){
            painter.circle(pos(p),if self.selected==Some(i){5.4}else{4.3},c.accent,Stroke::new(1.,c.field));
        }
        g.on_hover_text("点击增加节点，拖动调整混合率，双击或向外拖动可删除");
    }
}
