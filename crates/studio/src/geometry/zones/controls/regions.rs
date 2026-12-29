use super::*;
impl Panel{
    fn list(&mut self,ui:&mut Ui){
        let slices=self.draft.book.kind==Kind::Slices;
        let count=self.draft.book.items.len();
        if count>0{
            let h=ui.spacing().interact_size.y;
            ScrollArea::vertical().id_salt("board-list").max_height((h+3.)*4.5).show_rows(ui,h,count,|ui,rows|{
                for row in rows{
                    ui.push_id(row,|ui|{
                        let active=self.draft.selected.contains(&row);
                        let side=h.max(26.);
                        ui.horizontal(|ui|{
                            let item=&mut self.draft.book.items[row];
                            if !slices&&icon(ui,Icon::Eye,"在画布上显示此画板边框",!item.hidden,side).clicked(){
                                item.hidden=!item.hidden;
                            }
                            let text=format!("{:02}   {}",row+1,item.name);
                            let meta=if item.linked.is_some(){"与图层边界联动".into()}else{format!("{} × {} px",item.area[2],item.area[3])};
                            let btn=egui::Button::new(text).selected(active).truncate();
                            if ui.add_sized([ui.available_width(),h],btn).on_hover_text(meta).clicked(){
                                if ui.input(|i|i.modifiers.command||i.modifiers.shift){self.draft.toggle(row);}
                                else{self.draft.select(Some(row));}
                            }
                        });
                    });
                }
            });
        }else{ui.weak(format!("尚无{}",self.draft.book.kind.noun()));}
        let editable=!self.draft.book.locked;
        ui.horizontal_wrapped(|ui|{
            if ui.button(if self.draft.selected.len()==count&&count>0{"取消全选"}else{"全选"}).clicked(){self.draft.all();}
            if enabled(ui,"上移",editable&&self.draft.focus.is_some_and(|i|i>0)){self.draft.reorder(-1);}
            if enabled(ui,"下移",editable&&self.draft.focus.is_some_and(|i|i+1<count)){self.draft.reorder(1);}
            if enabled(ui,"复制",editable&&self.draft.focus.is_some())&&let Err(e)=self.draft.duplicate(self.size){self.message=e;}
            if enabled(ui,"删除",editable&&self.draft.focus.is_some()){self.draft.remove();}
        });
    }
    pub(super) fn area_options(&mut self,ui:&mut Ui){
        let slices=self.draft.book.kind==Kind::Slices;
        ui.horizontal_wrapped(|ui|{
            ui.selectable_value(&mut self.tool,LayoutTool::Draw,"绘制");
            ui.selectable_value(&mut self.tool,LayoutTool::Select,"选择");
            ui.checkbox(&mut self.snap,"吸附");
            if slices{ui.checkbox(&mut self.draft.book.locked,"锁定");}
        });
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut self.draft.book.visible,if slices{"画布显示切片"}else{"画布显示画板"});
            if slices{ui.checkbox(&mut self.draft.book.automatic,"自动补齐空隙");}
        });
        ui.separator();self.list(ui);
        let editable=!self.draft.book.locked;
        ui.add_enabled_ui(editable,|ui|{
            if self.draft.current().is_some(){
                ui.separator();
                title(ui,if slices{"切片名称"}else{"画板名称"});
                self.dimensions(ui);
                if let Some(item)=self.draft.current_mut()&&item.linked.is_some(){
                    ui.small("与图层边界联动");
                    if ui.button("转换为普通切片").clicked(){item.linked=None;}
                }
                if !slices{
                    ui.horizontal_wrapped(|ui|{
                        for (name,id,exists) in [("适合图层",4,self.setup.extent.is_some()),("适合选区",5,self.setup.selection.is_some())]{
                            if enabled(ui,name,exists)&&let Err(e)=self.new_from(id){self.message=e;}
                        }
                    });
                }
            }
            ui.separator();title(ui,"新建来源");
            ui.horizontal_wrapped(|ui|{
                for (id,name,ok) in [(0,"整个画布",true),(1,"从选区建立",self.setup.selection.is_some()),(2,"从图层建立",self.setup.extent.is_some()),(3,"所有画板",!self.setup.boards.items.is_empty())]{
                    if !slices&&id==3{continue;}
                    if enabled(ui,name,ok)&&let Err(e)=self.new_from(id){self.message=e;}
                }
            });
            if slices{ui.small("图层切片随内容更新。点按灰色区域可将自动切片转为普通切片。");}
            else{ui.small("移动画板只改变取景范围，图层保持原位。");}
        });
    }
    pub(super) fn arrangement(&mut self,ui:&mut Ui){
        let count=self.draft.selected.len();
        if self.draft.book.locked{ui.label("切片已锁定");return;}
        title(ui,"均匀分割");
        ui.horizontal_wrapped(|ui|{
            ui.selectable_value(&mut self.scale.pixels,false,"按行列");
            ui.selectable_value(&mut self.scale.pixels,true,"按像素");
        });
        let s=&mut self.scale;
        let px=s.pixels;
        for (label,value,min) in [(if px{"宽度"}else{"列数"},&mut s.columns,1),(if px{"高度"}else{"行数"},&mut s.rows,1),("间距",&mut s.gap,0),("边距",&mut s.margin,0)]{
            let units=px||min==0;
            ui.horizontal(|ui|{
                ui.label(label);
                ui.add(DragValue::new(value).range(min..=if units{131072}else{512}).suffix(if units{" px"}else{""}));
            });
        }
        ui.horizontal_wrapped(|ui|{
            if ui.button("分割画布").clicked()&&let Err(e)=self.split(false){self.message=e;}
            if enabled(ui,"分割所选",count>0)&&let Err(e)=self.split(true){self.message=e;}
        });
        ui.separator();
        title(ui,"对齐与分布");
        let names=["左对齐","水平居中","右对齐","顶对齐","垂直居中","底对齐","水平分布","垂直分布"];
        ComboBox::from_id_salt("arrange").width(ui.available_width()).selected_text(names[self.align]).show_ui(ui,|ui|{
            for (i,n) in names.into_iter().enumerate(){ui.selectable_value(&mut self.align,i,n);}
        });
        ui.horizontal_wrapped(|ui|{
            if enabled(ui,"应用排列",count>0)&&let Err(e)=data::distribute(&mut self.draft.book.items,&self.draft.selected,self.size,self.align){self.message=e;}
            if enabled(ui,"合并所选",count>=2)&&let Some(b)=self.draft.selection_bounds()&&let Some(mut item)=self.draft.current().cloned(){
                self.draft.remove();item.area=b;item.linked=None;
                match self.draft.book.push(item){Ok(i)=>self.draft.select(Some(i)),Err(e)=>self.message=e}
            }
        });
        ui.small("单个区域按画布对齐，多个区域按共同边界对齐。均匀分布至少需要三个区域。");
    }
    pub(super) fn layers(&mut self,ui:&mut Ui){
        let Some(item)=self.draft.current_mut()else{ui.label("请先选择画板");return;};
        title(ui,"画板包含的图层");
        let mut custom=item.layers.is_some();
        ui.horizontal_wrapped(|ui|{
            ui.selectable_value(&mut custom,false,"全部图层");
            ui.selectable_value(&mut custom,true,"指定图层");
        });
        if !custom{item.layers=None;}
        ui.small("遵循图层可见性。分层格式会保留隐藏状态。");
        if !custom{return;}
        let layers=&self.setup.layers;
        let choices=item.layers.get_or_insert_with(||layers.iter().map(|l|l.key.clone()).collect());
        ui.horizontal_wrapped(|ui|{
            if ui.button("全选").clicked(){*choices=layers.iter().map(|l|l.key.clone()).collect();}
            if ui.button("当前所选").clicked(){
                *choices=layers.iter().filter(|l|self.setup.selected.contains(&l.id)).map(|l|l.key.clone()).collect();
            }
            if ui.button("清空").clicked(){choices.clear();}
        });
        let row=ui.spacing().interact_size.y.max(26.);
        ScrollArea::vertical().id_salt("board-layers").max_height(480.).show_rows(ui,row,layers.len(),|ui,range|{
            for n in range{
                let entry=&layers[layers.len()-1-n];
                ui.horizontal(|ui|{
                    ui.add_space((entry.indent.min(7)*11)as f32);
                    let mut on=choices.contains(&entry.key);
                    if ui.checkbox(&mut on,&entry.name).changed(){
                        if on{choices.push(entry.key.clone());}else{choices.retain(|x|*x!=entry.key);}
                    }
                    if entry.hidden{ui.weak("隐藏");}
                });
            }
        });
    }
    pub(super) fn output_options(&mut self,d:&mut Desk,ui:&mut Ui){
        let slices=self.draft.book.kind==Kind::Slices;
        let count=self.draft.selected.len();
        ui.horizontal_wrapped(|ui|{
            if enabled(ui,"导出所选",count>0)&&let Err(e)=self.export(d,false){self.message=e;}
            if enabled(ui,"全部打包",!self.draft.book.items.is_empty())&&let Err(e)=self.export(d,true){self.message=e;}
        });
        ui.small("导出只生成文件。应用后才写入工程。打包文件包含位置清单。");
        ui.separator();
        let Some(original)=self.draft.current().cloned()else{ui.label("请选择区域");return;};
        let mut entry=original.clone();
        title(ui,"输出设置");
        if count>1{ui.small(format!("同时调整 {count} 个区域"));}
        ui.horizontal_wrapped(|ui|{
            ui.label("格式");
            ComboBox::from_id_salt("region-format").selected_text(if entry.format=="none"{"无图像".into()}else{entry.format.to_ascii_uppercase()}).show_ui(ui,|ui|{
                for f in output::Format::ALL{
                    ui.selectable_value(&mut entry.format,f.extension().into(),f.label());
                }
                if slices{ui.selectable_value(&mut entry.format,"none".into(),"无图像");}
            });
        });
        if entry.format!="none"{
            ui.horizontal_wrapped(|ui|{
                ui.label("倍率");
                ui.add(DragValue::new(&mut entry.scale).speed(0.05).range(0.05..=8.).suffix(" ×"));
                for n in [1,2,3]{if ui.button(format!("{n}×")).clicked(){entry.scale=n as f32;}}
            });
            if matches!(entry.format.as_str(),"jpg"|"webp"){
                ui.add(egui::Slider::new(&mut entry.quality,1..=100).text("图像质量"));
            }
            ui.horizontal_wrapped(|ui|{
                let mut custom=entry.background.is_some();
                ui.checkbox(&mut custom,"指定底色");
                if custom{ui.color_edit_button_srgb(entry.background.get_or_insert([255;3]));}else{entry.background=None;}
                if !slices{ui.label("出血");ui.add(DragValue::new(&mut entry.bleed).range(0..=512).suffix(" px"));}
            });
            let [_,_,w,h]=entry.export_area();
            ui.label(format!("当前输出　{:.0} × {:.0} px",w as f32*entry.scale,h as f32*entry.scale));
        }
        for &i in &self.draft.selected{
            let dst=&mut self.draft.book.items[i];
            if original.format!=entry.format{dst.format=entry.format.clone();}
            if original.quality!=entry.quality{dst.quality=entry.quality;}
            if original.scale!=entry.scale{dst.scale=entry.scale;}
            if original.background!=entry.background{dst.background=entry.background;}
            if original.bleed!=entry.bleed{dst.bleed=entry.bleed;}
        }
        if slices&&let Some(item)=self.draft.current_mut(){
            ui.separator();
            for (label,text,limit) in [("替代文字",&mut item.alt,512),("链接地址",&mut item.url,2048),
                ("链接目标",&mut item.target,64),("消息",&mut item.message,512),("单元格文字",&mut item.text,1024)]{
                ui.label(label);ui.add(egui::TextEdit::singleline(text).char_limit(limit));
            }
        }
        if ui.button("在导出工作台中预览").clicked(){self.advanced=true;}
    }
}
