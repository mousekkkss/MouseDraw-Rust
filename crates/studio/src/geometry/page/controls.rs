use super::*;
use model::{UNITS,GRIDS,RATIOS,FILLS,MAX};
use egui::{ComboBox,DragValue,Layout,Align,ScrollArea};

fn combo(ui:&mut Ui,name:&str,index:&mut usize,labels:&[&str],width:f32)->bool{
    let old=*index;
    ComboBox::from_id_salt(name).width(width).selected_text(labels[*index]).show_ui(ui,|ui|{
        for (i,s) in labels.iter().enumerate(){ui.selectable_value(index,i,*s);}
    }).response.on_hover_text(name);
    *index!=old
}
fn pair(ui:&mut Ui,values:&mut Pt,names:[&str;2],unit:&str,min:f64,max:f64,step:f64)->Option<usize>{
    let mut hit=None;
    ui.horizontal_wrapped(|ui|{
        ui.spacing_mut().item_spacing.x=5.;
        for (i,title) in names.into_iter().enumerate(){
            ui.label(title);
            if ui.add(DragValue::new(&mut values[i]).speed(step).range(min..=max).max_decimals(2)).changed(){hit=Some(i);}
        }
        ui.small(unit);
    });hit
}
impl Model{
    fn ratio_options(&mut self,ui:&mut Ui){
        ui.horizontal(|ui|{
            ui.label("比例");
            let mut r=self.ratio;
            if combo(ui,"裁剪比例",&mut r,&RATIOS,129.){self.select_ratio(r);}
            if icon(ui,Icon::ArrowLeftRight,"交换裁剪宽高",false,30.).clicked(){self.swap();}
        });
        if self.ratio!=0{
            if pair(ui,&mut self.aspect,["宽比","高比"],"比例",0.01,MAX,0.01).is_some(){self.ratio=11;self.constrain();}
        }
    }
    fn size_inputs(&mut self,ui:&mut Ui,output:bool,unit:bool){
        let base=if self.relative&&self.kind==Kind::Canvas{self.size}else{[0.;2]};
        let unit_value=if unit{[self.unit_scale(0),self.unit_scale(1)]}else{[1.;2]};
        let size=if output{self.output.unwrap_or_else(||self.natural())}else{dimensions(self.rect)};
        let n=if unit{self.unit}else{0};
        ui.horizontal_wrapped(|ui|{
            ui.spacing_mut().item_spacing.x=4.;
            for (i,name) in ["宽","高"].into_iter().enumerate(){
                let mut v=(size[i]-base[i])/unit_value[i];
                ui.label(name);
                let range=(1.-base[i])/unit_value[i]..=(MAX-base[i])/unit_value[i];
                let precision=if n==0{0}else{2};
                if ui.add(DragValue::new(&mut v).range(range).speed(if n==0{1.}else{0.05}).max_decimals(precision)).changed(){
                    self.set_dimensions(i,v*unit_value[i]+base[i],output);
                }
            }
            ui.small(["px","mm","cm","in","%"][n]);
            if !output&&self.kind!=Kind::Canvas{
                let locked=self.ratio!=0;
                if icon(ui,if locked{Icon::Link2}else{Icon::Unlink2},"锁定宽高比",locked,28.).clicked(){
                    self.ratio=if locked{0}else{11};self.aspect=dimensions(self.rect);
                }
            }
        });
    }
    fn position(&mut self,ui:&mut Ui,rev:bool){
        let sign=if rev{-1.}else{1.};
        let old=[self.rect[0]*sign,self.rect[1]*sign];
        let mut at=old;
        if pair(ui,&mut at,["X","Y"],"px",-MAX,MAX,1.).is_some(){
            self.translate(tx::scale(sub(at,old),sign));
        }
    }
    fn measurement(&mut self,ui:&mut Ui){
        ui.horizontal(|ui|{
            ui.label("分辨率");
            ui.add(DragValue::new(&mut self.dpi).range(1.0..=2400.).speed(1.).suffix(" DPI"));
        });
        ui.horizontal(|ui|{
            ui.label("重新采样");
            super::super::ui::interpolation(ui,&mut self.kernel,self.kind==Kind::Resize);
        });
    }
    fn trim_settings(&mut self,ui:&mut Ui){
        ui.strong("边缘检测");
        ComboBox::from_id_salt("trim-source").width(ui.available_width()).selected_text(
            match self.trim.reference{crop::Reference::Transparent=>"透明像素",crop::Reference::First=>"左上角像素颜色",crop::Reference::Last=>"右下角像素颜色"}
        ).show_ui(ui,|ui|{
            for (key,name) in [(crop::Reference::Transparent,"透明像素"),(crop::Reference::First,"左上角像素颜色"),(crop::Reference::Last,"右下角像素颜色")]{
                ui.selectable_value(&mut self.trim.reference,key,name);
            }
        });
        ui.add(egui::Slider::new(&mut self.trim.threshold,0..=254).text("修边容差"));
        ui.checkbox(&mut self.trim.current,"仅按当前图层检测");
        ui.separator();
        ui.strong("修剪方向");
        ui.horizontal(|ui|for (v,name) in self.trim.sides.iter_mut().zip(["上","右","下","左"]){ui.checkbox(v,name);});
        ui.horizontal(|ui|{
            ui.label("保留边距");
            ui.add(DragValue::new(&mut self.trim.padding).range(0..=canvas::MAX_SIDE).suffix(" px"));
        });
        ui.small("整行或整列都符合条件时才会移除。提高容差可忽略颜色或透明度的细微差异。");
    }
    fn canvas_settings(&mut self,ui:&mut Ui){
        ui.strong("画布尺寸");
        ui.horizontal(|ui|{
            ui.checkbox(&mut self.relative,"相对尺寸");
            combo(ui,"画布单位",&mut self.unit,&UNITS,110.);
        });
        self.size_inputs(ui,false,true);
        ui.horizontal(|ui|{
            let mut point=self.anchor.unwrap_or([-1.,-1.]);
            let before=point;
            super::super::ui::anchor(ui,&mut point,92.);
            if before!=point{self.anchor=Some(point);self.normalize();}
            ui.vertical(|ui|{
                ui.strong("固定原图位置");
                ui.label("选择固定点，或拖动画布上的白框精确定位。");
            });
        });
        ui.label("原图偏移");
        self.position(ui,true);
    }
}

impl Page{
    pub(super) fn settings(&mut self,d:&Desk,ui:&mut Ui,touch:bool){
        let c=color(ui);
        ui.spacing_mut().item_spacing=vec2(7.,if touch{9.}else{7.});
        ui.spacing_mut().slider_width=(ui.available_width()-128.).clamp(65.,260.);
        ui.spacing_mut().interact_size.y=if touch{32.}else{26.};
        if self.m.kind!=Kind::Resize{
            ui.horizontal_wrapped(|ui|{
                ui.spacing_mut().item_spacing.x=3.;
                for (kind,name) in [(Kind::Crop,"裁剪"),(Kind::Perspective,"透视"),(Kind::Level,"拉直"),(Kind::Canvas,"画布"),(Kind::Trim,"修边")]{
                    if ui.selectable_label(self.m.kind==kind,name).clicked()&&self.m.kind!=kind{
                        let old=self.m;
                        self.m=Model::new(kind,d.editor.doc());
                        self.m.remove=old.remove;self.m.shade=old.shade;
                        if old.kind.frame()&&kind.frame(){
                            self.m.rect=if old.kind==Kind::Perspective{tx::bbox(old.quad)}else{old.rect};
                            self.m.quad=old.crop_quad();
                            self.m.outside=old.outside;
                            if kind!=Kind::Perspective&&old.kind!=Kind::Perspective{self.m.angle=old.angle;}
                        }
                        self.draw=false;self.fit=true;
                    }
                }
            });
            ui.separator();
        }
        ScrollArea::vertical().id_salt("crop-settings").auto_shrink([false,false]).show(ui,|ui|{
            ui.set_width(ui.available_width().max(100.));
            let m=&mut self.m;
            match m.kind{
                Kind::Trim=>m.trim_settings(ui),
                Kind::Canvas=>m.canvas_settings(ui),
                Kind::Resize=>{
                    ui.strong("图像尺寸");
                    ui.horizontal(|ui|{
                        ui.label("单位");
                        combo(ui,"图像单位",&mut m.unit,&UNITS,108.);
                        if icon(ui,Icon::ArrowLeftRight,"交换宽高",false,28.).clicked(){m.swap();}
                    });
                    m.size_inputs(ui,false,true);m.measurement(ui);
                    ui.separator();
                    let [w,h]=m.result();
                    ui.strong(format!("{w} × {h} px"));
                    let cm=2.54/m.dpi;
                    ui.label(format!("{:.2} × {:.2} cm",cm*w as f32,cm*h as f32));
                    let deep=d.editor.doc().depth==Depth::Sixteen;
                    ui.small(format!("RGB / {} 位　单层 {:.1} MiB",if deep{16}else{8},
                        f64::from(w)*f64::from(h)*if deep{8.}else{4.}/1048576.));
                }
                _=>{
                    m.ratio_options(ui);
                    if m.kind==Kind::Perspective{
                        ui.strong("角点坐标");
                        ui.horizontal_wrapped(|ui|for (i,name) in ["左上","右上","右下","左下"].into_iter().enumerate(){ui.selectable_value(&mut self.corner,i,name);});
                        let mut at=m.quad[self.corner];
                        if pair(ui,&mut at,["X","Y"],"px",-MAX,2.*MAX,0.1).is_some(){m.quad[self.corner]=m.bound(at);}
                        if !tx::convex(m.quad){ui.colored_label(c.accent,"角点不能交叉或重叠");}
                    }else{
                        m.size_inputs(ui,false,false);
                        m.position(ui,false);
                        let mut angle=m.angle as f32;
                        if ui.add(egui::Slider::new(&mut angle,-180.0..=180.).step_by(0.1).suffix("°").text("拉直角度")).changed(){
                            m.angle=angle as f64;m.line=None;
                        }
                    }
                    ui.horizontal(|ui|{
                        ui.label("构图线");combo(ui,"裁剪构图线",&mut m.grid,&GRIDS,121.);
                        if matches!(m.grid,2|4)&&icon(ui,Icon::FlipHorizontal2,"切换构图线方向",false,28.).clicked(){m.variant=(m.variant+1)%4;}
                    });
                    ui.checkbox(&mut m.outside,"允许超出画布");
                    let mut specify=m.output.is_some();
                    if ui.checkbox(&mut specify,"指定输出尺寸").changed(){m.output=specify.then(||m.natural());}
                    if specify{m.size_inputs(ui,true,false);}
                    m.measurement(ui);
                }
            }
            if m.outside{
                ui.separator();
                ui.horizontal(|ui|{
                    ui.label("扩展底色");
                    combo(ui,"扩展底色",&mut m.tint,&FILLS,108.);
                    if m.tint==5{ui.color_edit_button_srgb(&mut m.custom);}
                });
            }
            if m.kind!=Kind::Resize{
                ui.separator();
                ui.checkbox(&mut m.remove,"删除裁剪的像素");
                if m.remove{ui.colored_label(c.accent,"只保留本次撤销记录，不保留裁剪原稿。");}
                else if m.kind==Kind::Perspective||m.angle!=0.||m.output.is_some(){
                    ui.small("会将完整原稿保存在工程中。透视裁剪后，文字按栅格化外观显示，可从原稿恢复。");
                }else{ui.small("裁去的像素保存在工程中，可用「显示全部像素」展开并保留后续绘画。");}
                ui.add(egui::Slider::new(&mut m.shade,0.0..=1.).show_value(false).text("暗区浓度"));
            }
            ui.horizontal_wrapped(|ui|{
                if m.kind.frame()&&ui.add_enabled(d.editor.doc().selection.is_some(),egui::Button::new("匹配选区")).clicked(){m.to_selection(d.editor.doc());}
                if ui.button("还原设置").clicked(){*m=Model::new(m.kind,d.editor.doc());self.fit=true;}
            });
            if !self.error.is_empty(){
                ui.colored_label(c.accent,&self.error);
                if m.kind==Kind::Trim&&ui.button("重新检测").clicked(){self.requested=None;ui.ctx().request_repaint();}
            }
        });
    }
    pub(super) fn header(&mut self,d:&Desk,ui:&mut Ui,touch:bool,close:&mut bool,history:&mut Option<bool>){
        let side=if touch{40.}else{30.};
        let w=ui.available_width();
        let c=color(ui);
        ui.spacing_mut().item_spacing.x=5.;
        ui.horizontal_centered(|ui|{
            if w>=510.{
                let (r,_)=ui.allocate_exact_size(Vec2::splat(side),Sense::hover());
                glyph(ui,r,if self.m.kind==Kind::Resize{Icon::Maximize2}else{Icon::Crop},20.,c.accent);
                ui.strong(self.m.kind.label());sep(ui,22.);
            }
            let bar=(ui.available_width()-side*3.-24.).max(55.);
            ScrollArea::horizontal().id_salt("crop-actions").max_width(bar)
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui,|ui|{
                    ui.horizontal_centered(|ui|{
                        ui.add_enabled_ui(!self.past.is_empty(),|ui|if icon(ui,Icon::Undo2,"撤销调整",false,side).clicked(){*history=Some(false);});
                        ui.add_enabled_ui(!self.future.is_empty(),|ui|if icon(ui,Icon::Redo2,"重做调整",false,side).clicked(){*history=Some(true);});
                        sep(ui,21.);
                        if icon(ui,Icon::Hand,"平移画布",self.hand,side).clicked(){self.hand=!self.hand;}
                        if self.m.kind!=Kind::Trim{
                            if self.m.kind!=Kind::Resize&&icon(ui,Icon::Magnet,"磁力吸附",self.snap,side).clicked(){self.snap=!self.snap;}
                            if self.m.kind!=Kind::Canvas&&icon(ui,Icon::ArrowLeftRight,"交换宽高",false,side).clicked(){self.m.swap();}
                            if self.m.kind.frame(){
                                if icon(ui,Icon::SquareDashed,"重新框选",self.draw,side).clicked(){self.draw=!self.draw;self.hand=false;}
                                if icon(ui,Icon::Grid3x3,"切换构图线   O",self.m.grid!=6,side).clicked(){self.m.grid=(self.m.grid+1)%GRIDS.len();}
                            }
                        }
                        if icon(ui,Icon::RotateCcw,"重置",false,side).clicked(){self.m=Model::new(self.m.kind,d.editor.doc());self.fit=true;}
                        if crop::can_reveal(d.editor.doc())&&icon(ui,Icon::Scan,"显示全部像素",false,side).clicked(){self.accept_source=true;}
                        if !touch&&self.inspector&&icon(ui,Icon::PanelLeft,"交换设置面板位置",self.left,side).clicked(){self.left=!self.left;}
                        if w>920.{
                            sep(ui,22.);
                            let [x,y]=self.m.result();
                            ui.label(format!("{} × {}　→　{x} × {y} px",self.m.size[0],self.m.size[1]));
                        }
                    });
                });
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                ui.add_enabled_ui(self.allowed(),|ui|if icon(ui,Icon::Check,"应用   Enter",true,side).clicked(){self.confirm=true;});
                if icon(ui,Icon::X,"取消   Esc",false,side).clicked(){*close=true;}
                if icon(ui,Icon::Settings2,"显示设置",self.inspector,side).clicked(){self.inspector=!self.inspector;self.fit=true;}
            });
        });
    }
    pub(super) fn footer(&mut self,ui:&mut Ui,touch:bool){
        ui.spacing_mut().item_spacing.x=6.;
        let side=if touch{36.}else{27.};
        ui.horizontal_centered(|ui|{
            let center=self.view.rect.center();
            if icon(ui,Icon::Minus,"缩小",false,side).clicked(){self.view.gesture(center,center,0.8,0.);}
            if ui.button(format!("{:.1}%",self.view.zoom*100.)).on_hover_text("实际像素").clicked(){
                self.view.gesture(center,center,1./(self.view.zoom*ui.ctx().pixels_per_point()),0.);
            }
            if icon(ui,Icon::Plus,"放大",false,side).clicked(){self.view.gesture(center,center,1.25,0.);}
            if icon(ui,Icon::Maximize,"适应窗口",false,side).clicked(){self.fit=true;ui.ctx().request_repaint();}
            let [x,y]=self.m.result();
            ui.label(format!("{x} × {y} px"));
            if ui.available_width()>246.{
                let label=match self.m.kind{
                    Kind::Level=>"沿画面水平线或垂直线拖动",
                    Kind::Perspective=>"拖动四角调整透视",
                    Kind::Trim=>"按所选边缘检测内容范围",
                    Kind::Canvas=>"拖动白框调整原图位置",
                    Kind::Resize=>"拖动手柄调整图像大小",
                    _ if self.draw=>"拖动重新框选裁剪范围",
                    _=>"拖动边角调整范围，框外拖动旋转",
                };
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{ui.small(if self.error.is_empty(){label}else{self.error.as_str()});});
            }
        });
    }
}
