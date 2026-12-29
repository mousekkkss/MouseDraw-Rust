use super::*;
mod paste;
mod measure;
fn number(ui:&mut Ui,title:&str,n:&mut f64,min:f64,max:f64,speed:f64,unit:&str)->bool{
    ui.label(title);
    ui.add(egui::DragValue::new(n).speed(speed).range(min..=max).max_decimals(4).suffix(unit)).changed()
}
impl Panel{
    fn selector(&mut self,ui:&mut Ui,d:&Desk){
        let book=&self.history.edit.scene.book;
        let width=ui.available_width();
        let mut id=book.active.clone();
        let name=book.current().map_or("未创建平面",|p|p.name.as_str()).chars().take(16).collect::<String>();
        let mut add=false;let mut duplicate=false;let mut remove=false;
        ui.horizontal_centered(|ui|{
            ui.spacing_mut().item_spacing.x=4.;
            egui::ComboBox::from_id_salt("plane-choice").width((width-123.).max(59.)).selected_text(name).show_ui(ui,|ui|{
                for p in &book.items{
                    let prefix=if p.locked{"锁定 · "}else if !p.visible{"隐藏 · "}else{""};
                    ui.selectable_value(&mut id,p.id.clone(),format!("{prefix}{}",p.name));
                }
            });
            add=icon(ui,Icon::Plus,"新建正视平面",false,32.).clicked();
            ui.add_enabled_ui(book.current().is_some(),|ui|{
                duplicate=icon(ui,Icon::Copy,"复制当前平面",false,32.).clicked();
                remove=icon(ui,Icon::Trash2,"删除平面与其绘制",false,32.).clicked();
            });
        });
        if id!=book.active{self.history.edit.choose(id);self.corner=0;}
        let size=self.size;
        if add||duplicate{
            self.edit(d,|v|{
                if duplicate{v.scene.book.duplicate(size)?}else{v.scene.book.add(size,None)?}
                v.activate();Ok(())
            });
            if self.warning.is_empty(){self.select(Tool::Edit);}
        }
        if remove{self.edit(d,|v|v.delete(Page::Face));}
    }
    pub(super) fn controls(&mut self,ui:&mut Ui,d:&mut Desk){
        let bounds=ui.max_rect();
        let mut selector=section(ui,"plane-list",cell(bounds.left(),bounds.top(),bounds.width(),38.));
        self.selector(&mut selector,d);
        let mut tabs=section(ui,"plane-tabs",cell(bounds.left(),bounds.top()+40.,bounds.width(),33.));
        tabs.horizontal_centered(|ui|{
            ui.spacing_mut().item_spacing.x=3.;
            let width=(ui.available_width()-12.)/5.;
            for (page,title)in [(Page::Face,"平面"),(Page::Paste,"贴图"),(Page::Brush,"画笔"),(Page::Measure,"测量"),(Page::Output,"输出")]{
                let colors=Chrome::from_visuals(ui.visuals());
                let active=self.page==page;
                let text=egui::RichText::new(title).size(13.).color(if active{colors.accent}else{colors.text});
                let b=egui::Button::new(text).fill(if active{colors.pink}else{colors.mist}).stroke(Stroke::NONE);
                if ui.add_sized(vec2(width.min(78.),31.),b).clicked(){self.set_page(page)}
            }
        });
        let rest=Rect::from_min_max(pos2(bounds.left(),bounds.top()+77.),bounds.max);
        if rest.height()<14.{return}
        let mut body=section(ui,"plane-settings",rest);
        egui::ScrollArea::vertical().id_salt(("plane-page",self.page as u8)).auto_shrink([false,false]).show(&mut body,|ui|{
            ui.set_width(ui.available_width());
            ui.spacing_mut().interact_size.y=if d.android{35.}else{27.};
            ui.spacing_mut().item_spacing.y=7.;
            ui.spacing_mut().slider_width=(ui.available_width()-137.).clamp(69.,166.);
            match self.page{
                Page::Face=>self.face_controls(ui,d),
                Page::Paste=>self.paste_controls(ui,d),
                Page::Brush=>self.brush_controls(ui,d),
                Page::Measure=>self.measure_controls(ui,d),
                Page::Output=>self.output(ui,d),
            }
        });
    }
    fn face_controls(&mut self,ui:&mut Ui,d:&Desk){
        ui.horizontal_wrapped(|ui|{
            if ui.selectable_label(self.tool==Tool::Define,"四角建面").clicked(){self.select(Tool::Define);}
            if ui.button("铺满画布").clicked(){
                let [w,h]=self.size;
                let q=CORNERS.map(|pt|Point::new(pt.x*w as f64,pt.y*h as f64));
                self.edit(d,|v|{v.scene.book.add([w,h],Some(q))?;v.activate();Ok(())});
                if self.warning.is_empty(){self.select(Tool::Edit);}
            }
            if !self.pending.is_empty()&&ui.button("清除角点").clicked(){self.pending.clear();}
        });
        if self.tool==Tool::Define{
            ui.weak(format!("沿轮廓顺序放置四角，已标出 {} / 4",self.pending.len()));
        }
        let mut edit=self.history.edit.clone();
        let book=&mut edit.scene.book;
        let mut changed=false;
        ui.horizontal_wrapped(|ui|{
            changed|=ui.checkbox(&mut book.show_grid,"显示网格").changed();
            changed|=ui.checkbox(&mut book.show_gauges,"显示测量").changed();
        });
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut self.snap,"吸附网格");
            changed|=ui.checkbox(&mut book.link_grid,"联动间距").changed();
        });
        changed|=ui.checkbox(&mut book.multi,"允许跨面绘制和移动贴图").changed();
        let Some(mut face)=book.current().cloned()else{
            ui.separator();ui.strong("选择一块平面");
            ui.label("沿照片中的墙面、路面或画框依次点出四个角。也可使用上方加号创建居中的正视平面。");
            ui.weak("按住空格平移，滚轮缩放，按退格删除最后一个角点。");
            if changed{self.change(edit,None,d)}return
        };
        ui.separator();
        let mut target=None;
        ui.horizontal(|ui|{
            let mut rgb=face.tint();
            if ui.color_edit_button_srgb(&mut rgb).changed(){face.color=mousedraw_guides::hex(rgb);}
            let w=(ui.available_width()-77.).max(51.);
            ui.add(egui::TextEdit::singleline(&mut face.name).char_limit(88).desired_width(w));
            if icon(ui,if face.visible{Icon::Eye}else{Icon::EyeOff},"显示或隐藏平面",face.visible,27.).clicked(){face.visible=!face.visible}
            if icon(ui,Icon::Lock,"锁定平面",face.locked,27.).clicked(){face.locked=!face.locked}
        });
        ui.add_enabled_ui(face.visible&&!face.locked,|ui|{
            let linked=face.link.is_some();
            ui.horizontal_wrapped(|ui|{
                ui.add_enabled_ui(!linked,|ui|{number(ui,"宽",&mut face.width,0.01,1e6,0.5,"");});
                number(ui,"高",&mut face.height,0.01,1e6,0.5,"");
            });
            ui.horizontal_wrapped(|ui|{
                number(ui,"网格间距",&mut face.grid,0.125,1e6,0.25,"");
                if ui.add_enabled(!linked,egui::Button::new("估算比例")).clicked()&&let Err(e)=face.aspect(self.size){self.warning=e}
            });
            if let Some(link)=&mut face.link{
                let mut detach=false;
                ui.horizontal_wrapped(|ui|{
                    number(ui,"邻面折角",&mut link.angle,-178.,178.,0.5,"°");
                    detach=ui.button("取消关联").clicked();
                });
                if detach{face.link=None}
            }
            ui.separator();ui.strong("角点位置");
            ui.horizontal_wrapped(|ui|{
                for i in 0..4{ui.selectable_value(&mut self.corner,i,format!("角 {}",i+1));}
            });
            ui.add_enabled_ui(face.link.is_none(),|ui|{
                let pt=&mut face.points[self.corner];
                ui.horizontal_wrapped(|ui|{
                    number(ui,"X",&mut pt.x,-1e7,1e7,0.25," px");number(ui,"Y",&mut pt.y,-1e7,1e7,0.25," px");
                });
            });
            ui.separator();ui.strong("从边缘延伸");
            ui.horizontal_wrapped(|ui|{
                for (i,title) in ["上边","右边","下边","左边"].into_iter().enumerate(){
                    if ui.button(title).clicked(){target=Some(i)}
                }
            });
            ui.weak("拖动角点和边缘手柄调整透视。Ctrl 点按边缘手柄延伸邻面，Alt 拖动可复制平面。");
        });
        if book.current()!=Some(&face){
            if let Err(e)=book.update(face,self.size){self.warning=e;return}
            changed=true;
        }
        if let Some(edge)=target{
            if let Err(e)=book.extend(self.size,edge,None){self.warning=e;return}
            edit.activate();self.select(Tool::Edit);self.change(edit,None,d);
        }else if changed{self.change(edit,Some(1),d)}
    }
    fn brush_controls(&mut self,ui:&mut Ui,d:&Desk){
        ui.horizontal_wrapped(|ui|{
            for (tool,title) in [(Tool::Paint,"画笔"),(Tool::Erase,"擦除"),(Tool::Clone,"仿制图章")]{
                if ui.selectable_label(self.tool==tool,title).clicked(){self.select(tool)}
            }
        });
        let b=&mut self.pen;
        ui.horizontal_wrapped(|ui|{
            ui.label("颜色");ui.color_edit_button_srgb(&mut b.color);
            if ui.button("前景色").clicked(){b.color=d.color}
            if ui.button("背景色").clicked(){b.color=d.background}
        });
        ui.add(egui::Slider::new(&mut b.size,0.2..=1600.).logarithmic(true).text("直径").suffix(" px"));
        ui.add(egui::Slider::new(&mut b.hardness,0.0..=100.).text("硬度").suffix("%"));
        ui.add(egui::Slider::new(&mut b.opacity,1.0..=100.).text("不透明度").suffix("%"));
        ui.checkbox(&mut b.current,"使用当前笔刷笔尖和动态");
        ui.horizontal_wrapped(|ui|{ui.checkbox(&mut b.pressure,"压感大小");ui.checkbox(&mut b.stylus_only,"仅用笔绘制");});
        if self.tool!=Tool::Erase{
            ui.horizontal_wrapped(|ui|{
                ui.label("修复");
                pick(ui,"明度与颜色",&mut b.heal,&[(Healing::Off,"关闭"),(Healing::Luminosity,"明度"),(Healing::Full,"颜色与明度")]);
            });
        }
        if self.tool==Tool::Clone{
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                if ui.selectable_label(b.sampling,"重新取样").clicked(){b.sampling=!b.sampling}
                if ui.checkbox(&mut b.aligned,"对齐").changed()&&let Some(s)=&mut b.source{s.to=None}
            });
            ui.weak("按 Alt 或选择重新取样后在画面点按，可使用其他平面作为来源。");
        }else{ui.weak("按住 Shift 绘制直线。画笔下按 Alt 点按可吸色，擦除仅影响本次平面绘制。");}
        if self.history.edit.area.is_some()&&ui.button("取消平面选框").clicked(){self.edit(d,|e|{e.area=None;Ok(())});}
        if ui.button("清除本面笔迹").clicked(){
            self.edit(d,|e|{
                let id=e.editable()?.id.clone();
                e.scene.art.retain(|a|a.plane!=id||!matches!(&a.item,Item::Paint(_)));e.activate();Ok(())
            });
        }
    }
    fn output(&mut self,ui:&mut Ui,d:&mut Desk){
        ui.strong("投影到新图层");
        ui.horizontal_wrapped(|ui|{
            ui.label("插值");
            pick(ui,"投影质量",&mut self.settings.quality,&[
                (vp::Quality::Nearest,"最近邻"),(vp::Quality::Linear,"双线性"),(vp::Quality::Cubic,"双三次"),(vp::Quality::Detailed,"双三次 · 四次采样")]);
        });
        let old=self.settings.blend;
        ui.horizontal_wrapped(|ui|{ui.label("混合模式");crate::retouch::ui::blend(ui,&mut self.settings.blend,false);});
        let has=d.editor.doc().selection.is_some();
        let changed=ui.add_enabled(has,egui::Checkbox::new(&mut self.settings.clip,"用画布选区创建图层蒙版")).changed();
        if changed||old!=self.settings.blend{self.schedule(d.now)}
        ui.separator();ui.strong("辅助内容");
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut self.settings.grid,"渲染网格");ui.checkbox(&mut self.settings.gauges,"渲染测量线");
        });
        ui.checkbox(&mut self.ruler,"为当前面创建画布尺规");
        let scene=&self.history.edit.scene;let visible=scene.book.items.iter().filter(|p|p.visible).count();
        ui.weak(format!("{visible} 个可见平面 · {} 项绘制。平面和测量可重新编辑，绘制会合成为独立像素图层。",scene.art.len()));
        if scene.book.items.iter().any(|p|!p.visible&&scene.art.iter().any(|a|a.plane==p.id)){
            ui.weak("隐藏平面的绘制将另存为隐藏图层。");
        }
        ui.separator();ui.strong("导出平面数据");
        pick(ui,"平面导出格式",&mut self.format,&[(Format::Png,"正视贴图 · PNG"),(Format::Csv,"测量表格 · CSV"),(Format::Dxf,"画布线框 · DXF"),(Format::Zip,"全部正视图与测量 · ZIP")]);
        if matches!(self.format,Format::Png|Format::Zip){
            let sizes=[(1024,"最长边 1024 px"),(2048,"最长边 2048 px"),(4096,"最长边 4096 px")];
            pick(ui,"展开图像尺寸",&mut self.side,&sizes[..if d.android{2}else{3}]);
        }
        let can=match self.format{
            Format::Png=>scene.book.current().is_some_and(|p|p.visible),
            Format::Csv=>scene.book.items.iter().any(|p|p.visible&&!p.gauges.is_empty()),
            _=>visible>0,
        };
        if ui.add_enabled(can,egui::Button::new(if self.format==Format::Png{"导出当前面正视图"}else{"导出可见平面"})).clicked(){self.export(d)}
        if self.format==Format::Dxf{ui.weak("平面边界与测量线以像素为单位，坐标原点在画布左下角。");}
        if self.format==Format::Zip{ui.weak("包含可见平面的 PNG、画布线框、测量表与平面位置数据。");}
    }
}
