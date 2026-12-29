use super::*;

fn units(ui:&mut Ui,unit:&mut Unit){
    let choices=[Unit::Px,Unit::Mm,Unit::Cm,Unit::In,Unit::Pt,Unit::Pc,Unit::Percent].map(|v|(v,v.suffix()));
    choose(ui,"ruler-units",unit,&choices);
}
fn length(ui:&mut Ui,n:&mut f64,factor:f64,label:&str,min:f64,max:f64){
    let mut x=*n/factor;
    if ui.add(DragValue::new(&mut x).prefix(label).range(min/factor..=max/factor).speed(0.5/factor).max_decimals(4)).changed(){
        *n=(x*factor).clamp(min,max);
    }
}
impl Dialog{
    pub(super) fn add_guide(&mut self,axis:Axis){
        let g=&mut self.state.guides;
        let n=g.items.len();
        let center=axis.coord(self.area.center());
        let mut line=Line{axis,at:center,color:core::hex(self.prefs.guide),..Default::default()};
        for j in 0..=n{
            line.at=center+16.*j as f64;
            match g.insert(line.clone()){
                Ok(true)=>{self.selected=n;self.prefs.show=true;return;}
                Ok(false)=>continue,
                Err(e)=>{self.invalid=Some(e);return;}
            }
        }
    }
    pub(super) fn lines(&mut self,ui:&mut Ui){
        let manage=self.code==225;
        if manage{
            ui.horizontal_wrapped(|ui|{
                ui.checkbox(&mut self.prefs.show,"显示参考线");
                ui.checkbox(&mut self.prefs.locked,"全部锁定");
            });
            ui.add_enabled_ui(!self.prefs.locked,|ui|{
                ui.horizontal_wrapped(|ui|{
                    if ui.button("＋ 垂直").clicked(){self.add_guide(Axis::X);}
                    if ui.button("＋ 水平").clicked(){self.add_guide(Axis::Y);}
                    if ui.button("清除未锁定").clicked(){self.state.guides.clear_unlocked();self.invalid=None;}
                });
            });
        }
        if self.prefs.locked{
            ui.weak("参考线已锁定，请先解除全部锁定。");return;
        }
        let g=&mut self.state.guides;
        if g.items.is_empty(){ui.weak("也可以直接从标尺拖出参考线。");return;}
        self.selected=self.selected.min(g.items.len()-1);
        if manage{
            ui.label(format!("参考线  ·  {} 条",g.items.len()));
            egui::Frame::group(ui.style()).show(ui,|ui|{
                ScrollArea::vertical().id_salt("line-list").max_height(158.).show_rows(ui,29.,g.items.len(),|ui,range|{
                    for i in range{
                        let l=&g.items[i];
                        let factor=g.unit.pixels(self.dpi,l.axis.coord(self.area.size()));
                        let v=(l.at-l.normal().dot(g.origin))/factor;
                        ui.horizontal(|ui|{
                            let (square,_)=ui.allocate_exact_size(vec2(10.,10.),Sense::hover());
                            ui.painter().rect_filled(square,2.,draw::color(core::rgb(&l.color).unwrap_or(self.prefs.guide)));
                            let lock=if l.locked{"  ·  锁定"}else{""};
                            let text=format!("{}  {}   {} {}{}",i+1,axis_name(l.axis),draw::number(v),g.unit.suffix(),lock);
                            ui.selectable_value(&mut self.selected,i,text);
                        });
                    }
                });
            });
        }
        let l=&mut g.items[self.selected];
        let mut drop=false;
        if manage{
            ui.horizontal(|ui|{
                ui.checkbox(&mut l.locked,"锁定此线");
                if ui.add_enabled(!l.locked,egui::Button::new("删除")).clicked(){drop=true;}
            });
        }
        ui.add_enabled_ui(!l.locked,|ui|{
            ui.horizontal_wrapped(|ui|{
                let prev=l.normal();
                if choose(ui,"guide-axis",&mut l.axis,&[(Axis::X,"垂直"),(Axis::Y,"水平")]){
                    let center=self.area.center();
                    l.at=l.normal().dot(center)+l.at-prev.dot(center);
                }
                units(ui,&mut g.unit);
                color_button(ui,&mut l.color);
            });
            let factor=g.unit.pixels(self.dpi,l.axis.coord(self.area.size()));
            let zero=l.normal().dot(g.origin);
            let mut loc=l.at-zero;
            length(ui,&mut loc,factor,"位置  ",-1e7-zero,1e7-zero);
            l.at=loc+zero;
            let pin=l.project(self.area.center());
            if ui.add(Slider::new(&mut l.angle,-90.0..=90.).text("角度").suffix("°")).changed(){l.at=l.normal().dot(pin);}
            ui.horizontal_wrapped(|ui|{
                for (t,label) in [(0.,"起点"),(0.5,"居中"),(1.,"终点")]{
                    if ui.button(label).clicked(){l.at=l.normal().dot(self.area.size()*t);}
                }
                if ui.button("正交").clicked(){let a=l.project(self.area.center());l.angle=0.;l.at=l.axis.coord(a);}
            });
        });
        if drop{g.items.remove(self.selected);self.selected=self.selected.saturating_sub(1);self.invalid=None;}
    }
    pub(super) fn rebuild_layout(&mut self){
        let area=if self.selected_area{self.selection.unwrap_or(self.area)}else{self.area};
        match self.base.with_layout(area,&self.layout){
            Ok(book)=>{self.state.guides=book;self.invalid=None;}
            Err(e)=>self.invalid=Some(e),
        }
    }
    pub(super) fn layout_options(&mut self,ui:&mut Ui){
        if self.prefs.locked{ui.weak("请先解除参考线锁定");return;}
        let before=(self.layout.clone(),self.selected_area);
        ui.horizontal_wrapped(|ui|{
            ui.selectable_value(&mut self.selected_area,false,"画布");
            ui.add_enabled_ui(self.selection.is_some(),|ui|{ui.selectable_value(&mut self.selected_area,true,"选区");});
            units(ui,&mut self.base.unit);
            self.state.guides.unit=self.base.unit;
            ui.color_edit_button_srgb(&mut self.layout.color);
        });
        let opt=&mut self.layout;
        for (i,title) in ["列","行"].into_iter().enumerate(){
            let factor=self.base.unit.pixels(self.dpi,self.size[i]as f64);
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                ui.strong(title);
                ui.add(DragValue::new(&mut opt.count[i]).range(0..=256).suffix(" 个"));
                length(ui,&mut opt.gap[i],factor,"间距  ",0.,1e6);
                length(ui,&mut opt.size[i],factor,if i==0{"列宽  "}else{"行高  "},0.,1e6);
            });
        }
        ui.weak("数量为零时跳过该方向。宽高为零时均分。");
        ui.separator();
        ui.checkbox(&mut opt.margins,"边距");
        if opt.margins{
            for (i,pair) in [["左  ","右  "],["上  ","下  "]].into_iter().enumerate(){
                let factor=self.base.unit.pixels(self.dpi,self.size[i]as f64);
                ui.horizontal_wrapped(|ui|{
                    length(ui,&mut opt.before[i],factor,pair[0],0.,1e6);
                    length(ui,&mut opt.after[i],factor,pair[1],0.,1e6);
                });
            }
        }
        ui.checkbox(&mut opt.center,"在可用空间内居中");
        ui.checkbox(&mut opt.replace,"替换未锁定的参考线");
        if before.0!=self.layout||before.1!=self.selected_area{self.rebuild_layout();}
    }
    pub(super) fn grid_options(&mut self,ui:&mut Ui){
        let g=&mut self.state.guides;
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut self.scales,"显示标尺");
            units(ui,&mut g.unit);
            ui.checkbox(&mut self.prefs.scaled,"刻度跟随网格");
        });
        ui.horizontal_wrapped(|ui|{
            ui.label("标尺原点  ·  px");
            if ui.button("重置").clicked(){g.origin=Point::ZERO;}
        });
        if let Some(p)=position(ui,g.origin){g.origin=p;}
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut self.grid,"网格");
            ui.checkbox(&mut self.prefs.pixel_grid,"像素网格");
            ui.checkbox(&mut self.prefs.snaps.grid,"吸附到网格");
        });
        let mut grid=g.grid.clone().unwrap_or_default();
        let old=grid.clone();
        ui.horizontal_wrapped(|ui|{
            length(ui,&mut grid.x,g.unit.pixels(self.dpi,self.size[0]as f64),"水平  ",0.125,1e6);
            length(ui,&mut grid.y,g.unit.pixels(self.dpi,self.size[1]as f64),"垂直  ",0.125,1e6);
        });
        ui.add(Slider::new(&mut grid.divisions,1..=64).text("细分"));
        ui.horizontal_wrapped(|ui|{
            color_button(ui,&mut grid.color);
            choose(ui,"grid-style",&mut grid.style,&[(Style::Solid,"实线"),(Style::Dashed,"虚线"),(Style::Dots,"点线")]);
        });
        ui.add(Slider::new(&mut grid.alpha,0.02..=1.).text("不透明度"));
        if grid!=old{g.grid=Some(grid);self.grid=true;}
        ui.separator();
        ui.horizontal(|ui|{ui.color_edit_button_srgb(&mut self.prefs.guide);ui.label("新增参考线颜色");});
        ui.weak("像素网格在 600% 及以上显示。");
    }
    pub(super) fn snap_options(&mut self,ui:&mut Ui){
        let p=&mut self.prefs;
        let s=&mut p.snaps;
        ui.horizontal_wrapped(|ui|{ui.checkbox(&mut s.enabled,"对齐吸附");ui.checkbox(&mut s.grid,"吸附到网格");});
        ui.horizontal_wrapped(|ui|{ui.checkbox(&mut p.smart,"智能参考线");ui.color_edit_button_srgb(&mut p.indicator);});
        ui.add(Slider::new(&mut s.radius,1.0..=64.).text("距离").suffix(" px"));
        ui.add(Slider::new(&mut s.strength,0.0..=100.).text("强度").suffix("%"));
        ui.separator();
        ui.strong("吸附目标");
        ui.add_enabled_ui(s.enabled,|ui|{
            egui::Grid::new("snap-categories").num_columns(2).spacing([18.,3.]).show(ui,|ui|{
                ui.checkbox(&mut s.canvas,"画布");ui.checkbox(&mut s.layers,"图层");ui.end_row();
                ui.checkbox(&mut s.selection,"选区");ui.checkbox(&mut s.guides,"参考线");ui.end_row();
                ui.checkbox(&mut s.text,"文字");ui.checkbox(&mut s.shapes,"形状");ui.end_row();
                ui.checkbox(&mut s.centers,"中心");ui.checkbox(&mut s.nodes,"路径节点");ui.end_row();
                ui.checkbox(&mut s.sizes,"等尺寸");ui.checkbox(&mut s.spacing,"等间距");ui.end_row();
                ui.checkbox(&mut s.artboards,"画板");ui.checkbox(&mut s.slices,"切片");ui.end_row();
                ui.checkbox(&mut s.angles,"15° 方向");ui.end_row();
            });
        });
        ui.weak("拖动布局对象时可按住 Ctrl 暂停吸附。普通笔迹只受尺规约束。");
        ui.horizontal_wrapped(|ui|{
            for (label,enable) in [("全部启用",true),("全部停用",false)]{
                if ui.button(label).clicked(){
                    let (radius,strength)=(s.radius,s.strength);
                    *s=Snap{enabled:enable,grid:enable,guides:enable,canvas:enable,layers:enable,selection:enable,
                        centers:enable,angles:enable,sizes:enable,spacing:enable,nodes:enable,text:enable,shapes:enable,
                        artboards:enable,slices:enable,radius,strength};
                }
            }
            if ui.button("恢复默认设置").clicked(){*s=Snap::default();p.smart=true;p.indicator=Preferences::default().indicator;}
        });
    }
}
