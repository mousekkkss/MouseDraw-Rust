use super::*;

fn camera(r:&Ruler)->Camera{
    r.camera.clone().unwrap_or_else(||Camera{fov:if r.kind==Kind::Fisheye{192.}else{68.},..Default::default()})
}
impl Dialog{
    pub(super) fn current_ruler(&mut self){
        let rs=&self.state.rulers;
        self.node=0;self.handle=None;self.error=None;
        if let Some(i)=rs.current(){
            self.kind=rs.items[i].kind;
            self.cam=camera(&rs.items[i]);
        }
        self.pan=Vec2::ZERO;self.zoom=1.;
    }
    fn camera_options(&mut self,ui:&mut Ui,i:usize){
        let r=&mut self.state.rulers.items[i];
        let fish=r.kind==Kind::Fisheye;
        if !r.kind.perspective()&&!fish{ui.weak("请先在尺规页选择透视尺。");return;}
        ui.strong(r.kind.title());
        let before=self.cam.clone();
        let cam=&mut self.cam;
        ui.add_enabled_ui(!r.locked,|ui|{
            if fish{
                choose(ui,"projection",&mut cam.projection,&[(Projection::Equidistant,"等距投影"),(Projection::Equisolid,"等立体角投影"),(Projection::Stereo,"立体投影")]);
            }
            if r.kind!=Kind::Perspective1{
                ui.add(Slider::new(&mut cam.fov,8.0..=if fish{312.}else{178.}).suffix("°").text("视角"));
                ui.add(Slider::new(&mut cam.yaw,-180.0..=180.).suffix("°").text("偏航"));
            }
            if fish||r.kind==Kind::Perspective3{
                ui.add(Slider::new(&mut cam.pitch,-89.0..=89.).suffix("°").text("俯仰"));
            }
            ui.add(Slider::new(&mut cam.roll,-180.0..=180.).suffix("°").text("旋转"));
            ui.add(Slider::new(&mut cam.shift_x,-500.0..=500.).suffix("%").text("水平偏移"));
            ui.add(Slider::new(&mut cam.shift_y,-500.0..=500.).suffix("%").text("垂直偏移"));
            ui.horizontal_wrapped(|ui|{
                let reset=ui.button("重置相机").clicked();
                if reset{*cam=Camera{fov:if fish{192.}else{68.},..Default::default()};}
                if ui.button("从相机重新校准").clicked()||reset||before!=*cam{
                    self.error=cam.apply(r,self.size).err();
                }
            });
        });
        if r.locked{ui.weak("请先解锁尺规。");}
    }
    fn symmetry_controls(&mut self,ui:&mut Ui){
        let p=&mut self.prefs;
        let sx=self.size[0]as f32;
        let sy=self.size[1]as f32;
        ui.strong("画笔对称");
        let (_,span,mirror,clip)=self.symmetry.detail();
        ui.horizontal_wrapped(|ui|{
            for (v,name) in [(Symmetry::None,"关闭"),(Symmetry::X,"左右"),(Symmetry::Y,"上下"),(Symmetry::XY,"双轴"),(Symmetry::Radial(self.arms),"旋转")]{
                if ui.selectable_label(self.symmetry.base()==v,name).clicked()&&v!=self.symmetry.base(){self.symmetry=v.clipped(clip);}
            }
        });
        if matches!(self.symmetry.base(),Symmetry::Radial(_))
            &&ui.add(Slider::new(&mut self.arms,2..=if mirror{12}else{24}).text("份数")).changed(){
            self.symmetry=Symmetry::fan(self.arms,span,mirror,clip);
        }
        ui.separator();
        ui.checkbox(&mut p.symmetry_axis,"显示对称轴");
        ui.label("中心  ·  px");
        let [x,y]=p.symmetry_origin.unwrap_or([0.5;2]);
        if let Some(q)=position(ui,Point::from([x*sx,y*sy])){
            p.symmetry_origin=Some([(q.x as f32/sx).clamp(0.,1.),(q.y as f32/sy).clamp(0.,1.)]);
        }
        if !matches!(self.symmetry.base(),Symmetry::Radial(_)){
            ui.add(Slider::new(&mut p.angle,0.0..=360.).suffix("°").text("旋转角度"));
        }
        if ui.button("恢复画布中心").clicked(){p.symmetry_origin=None;p.angle=0.;}
        ui.weak("在预览中拖动中心。切换工程时按画布宽高比例定位。");
    }
    fn options(&mut self,ui:&mut Ui){
        let rs=&mut self.state.rulers;
        ui.checkbox(&mut rs.visible,"显示所有尺规");
        ui.checkbox(&mut rs.snap,"启用尺规吸附");
        ui.separator();
        ui.checkbox(&mut rs.ordinary,"普通尺规");
        ui.checkbox(&mut rs.special,"特殊尺规");
        ui.checkbox(&mut rs.grid,"网格交点");
        ui.checkbox(&mut rs.reset_direction,"回到起点后重新选择方向");
        ui.add(Slider::new(&mut rs.radius,1.0..=80.).suffix(" px").text("吸附范围"));
        ui.add(Slider::new(&mut rs.opacity,0.04..=1.).text("不透明度"));
        ui.weak("普通尺规靠近线条吸附。特殊尺规沿笔锋方向确定轨道。");
    }
    fn edit_controls(&mut self,ui:&mut Ui,i:usize){
        let r=&mut self.state.rulers.items[i];
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut r.visible,"显示");
            ui.checkbox(&mut r.snap,"吸附");
            ui.checkbox(&mut r.locked,"锁定");
        });
        ui.add_enabled_ui(!r.locked,|ui|{
            ui.horizontal(|ui|{
                color_button(ui,&mut r.color);
                ui.add(egui::TextEdit::singleline(&mut r.name).char_limit(80).desired_width(ui.available_width()));
            });
            let mut local=r.layer.is_some();
            ui.horizontal_wrapped(|ui|{
                if ui.checkbox(&mut local,"仅适用指定图层").changed(){r.layer=local.then(||self.layer.clone());}
                if local&&!r.belongs_to(&self.layer)&&ui.button("改为当前图层").clicked(){r.layer=Some(self.layer.clone());}
            });
            ui.separator();
            let mut n=self.node.min(r.points.len()-1);
            let labels=r.kind.labels();
            ui.horizontal_wrapped(|ui|{
                ComboBox::from_id_salt("node-name").selected_text(labels[n]).show_ui(ui,|ui|{
                    for (j,&name) in labels.iter().enumerate(){ui.selectable_value(&mut n,j,name);}
                });
                let mut fixed=r.fixed.contains(&n);
                if ui.checkbox(&mut fixed,"锁定点").changed(){
                    if fixed{r.fixed.push(n);}else{r.fixed.retain(|&j|j!=n);}
                }
            });
            self.node=n;
            ui.add_enabled_ui(!r.fixed.contains(&n),|ui|{
                if let Some(q)=position(ui,r.points[n]){self.error=r.change(n,q,false).err();}
            });
            ui.separator();
            let kind=r.kind;
            if kind==Kind::Line{ui.checkbox(&mut r.extend,"延长直线");}
            if kind.perspective(){ui.checkbox(&mut r.horizon_lock,"锁定水平视平线");}
            let planes=kind.perspective()||kind==Kind::Isometric;
            if planes||matches!(kind,Kind::Grid|Kind::Fisheye){
                ui.horizontal_wrapped(|ui|{
                    ui.label("方向");
                    for (i,name) in ["X","Y","Z"].into_iter().enumerate().take(if kind==Kind::Grid{2}else{3}){ui.checkbox(&mut r.axes[i],name);}
                });
            }
            if planes{
                ui.horizontal_wrapped(|ui|{
                    ui.label("平面");
                    for (i,name) in ["XY","YZ","XZ"].into_iter().enumerate(){ui.checkbox(&mut r.planes[i],name);}
                });
            }
            if planes||matches!(kind,Kind::Grid|Kind::Parallel){
                ui.horizontal_wrapped(|ui|{
                    ui.add(DragValue::new(&mut r.spacing).range(1.0..=8192.).prefix("间距  ").suffix(" px"));
                    ui.add(DragValue::new(&mut r.divisions).range(1..=10).prefix("细分  "));
                });
                if kind!=Kind::Parallel{ui.checkbox(&mut r.grid_snap,"起笔时吸附到网格");}
            }
            if kind.perspective()||matches!(kind,Kind::Radial|Kind::Fisheye){
                ui.add(Slider::new(&mut r.rays,2..=if kind==Kind::Fisheye{12}else{64}).text("辅助线数量"));
            }
            if kind.class()==Class::Ordinary{ui.weak("在尺规附近落笔。按住 Shift 拖动手柄可约束方向。");}
        });
    }
    pub(super) fn rulers(&mut self,ui:&mut Ui){
        ui.horizontal_wrapped(|ui|{
            for (tab,title) in [(Tab::Edit,"尺规"),(Tab::Camera,"相机"),(Tab::Symmetry,"对称"),(Tab::Options,"设置")]{
                if ui.selectable_value(&mut self.tab,tab,title).changed(){self.handle=None;self.error=None;}
            }
        });
        ui.separator();
        if self.tab==Tab::Symmetry{return self.symmetry_controls(ui);}
        if self.tab==Tab::Options{return self.options(ui);}
        if self.tab==Tab::Edit{
            ui.horizontal_wrapped(|ui|{
                ComboBox::from_id_salt("new-ruler").selected_text(self.kind.title()).show_ui(ui,|ui|{
                    for k in Kind::ALL{ui.selectable_value(&mut self.kind,k,k.title());}
                });
                if ui.button("＋ 新建").clicked(){
                    match self.state.rulers.add(Ruler::new(self.kind,self.size)){
                        Ok(())=>self.current_ruler(),Err(e)=>self.error=Some(e),
                    }
                }
            });
        }
        let rs=&mut self.state.rulers;
        let Some(i)=rs.current()else{ui.weak("选择一种尺规并新建。可在预览上调整控制点。");return;};
        let mut next=i;
        let mut drop=false;let mut copy=false;
        ui.horizontal_wrapped(|ui|{
            ComboBox::from_id_salt("active-ruler").width(144.).selected_text(format!("{}   {}",i+1,rs.items[i].name)).show_ui(ui,|ui|{
                for (j,r) in rs.items.iter().enumerate(){ui.selectable_value(&mut next,j,format!("{}   {}",j+1,r.name));}
            });
            if self.tab==Tab::Edit{
                copy=widgets::icon(ui,Icon::Copy,"复制尺规",false,30.).clicked();
                drop=ui.add_enabled(!rs.items[i].locked,egui::Button::new("删除")).clicked();
            }
        });
        if drop{
            rs.items.remove(i);rs.active=rs.items.get(i).map(|r|r.id.clone()).unwrap_or_default();self.current_ruler();return;
        }
        if copy{
            let mut clone=rs.items[i].clone();
            clone.locked=false;clone.name=format!("{} 副本",clone.name.chars().take(76).collect::<String>());
            match rs.add(clone){Ok(())=>self.current_ruler(),Err(e)=>self.error=Some(e)}
            return;
        }
        if next!=i{rs.active=rs.items[next].id.clone();self.current_ruler();return;}
        match self.tab{Tab::Camera=>self.camera_options(ui,i),Tab::Edit=>self.edit_controls(ui,i),_=>{}}
    }
}
