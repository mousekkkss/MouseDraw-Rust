use super::*;

impl Panel{
    pub(super) fn analysis(&mut self,ui:&mut Ui,auto:bool){
        let s=&mut self.prefs.analysis;
        ui.horizontal_wrapped(|ui|{
            ui.label("连通性");
            ui.selectable_value(&mut s.connect,4,"4 邻域");
            ui.selectable_value(&mut s.connect,8,"8 邻域");
        });
        ui.horizontal_wrapped(|ui|{
            ui.label("不透明度阈值");
            ui.add(DragValue::new(&mut s.threshold).range(0..=65535).speed(70.));
            ui.weak(format!("{:.1}%",s.threshold as f32/655.35));
        });
        ui.horizontal_wrapped(|ui|{
            ui.label("最小面积");
            ui.add(DragValue::new(&mut s.minimum).range(1..=(1u64<<32)).suffix(" px²"));
        });
        ui.checkbox(&mut s.exclude_border,"排除接触画布边界的区域");
        if !auto{
            ui.checkbox(&mut s.features,"同时记录各分区");
            ui.checkbox(&mut s.merged,"按所有可见图层统计颜色");
        }
    }
    fn fields(&mut self,ui:&mut Ui){
        let b=&mut self.book;
        ui.horizontal_wrapped(|ui|{
            if ui.button("标准").clicked(){b.columns=Column::standard();}
            if ui.button("全部").clicked(){b.columns=Column::ALL.to_vec();}
            if ui.button("清空").clicked(){b.columns.clear();}
            ui.add(egui::TextEdit::singleline(&mut self.field_name).char_limit(80).hint_text("预设名称").desired_width(110.));
            let presets=&mut self.prefs.fields;
            if ui.add_enabled(!b.columns.is_empty()&&!self.field_name.trim().is_empty()&&presets.len()<128,egui::Button::new("保存字段")).clicked(){
                presets.push((self.field_name.trim().into(),b.columns.clone()));self.field_name.clear();
            }
            if !presets.is_empty(){
                let mut drop=None;
                ComboBox::from_id_salt("measurement-columns").selected_text("字段预设").show_ui(ui,|ui|{
                    for (index,(name,cols)) in presets.iter().enumerate(){
                        ui.horizontal(|ui|{
                            if ui.selectable_label(false,name).clicked(){b.columns=cols.clone();ui.close_menu();}
                            if ui.small_button("删除").clicked(){drop=Some(index);}
                        });
                    }
                });
                if let Some(i)=drop{presets.remove(i);}
            }
        });
        ui.horizontal_wrapped(|ui|{
            for &col in Column::ALL{
                let mut enabled=b.columns.contains(&col);
                if ui.checkbox(&mut enabled,col.title()).changed(){
                    if enabled{b.columns.push(col);}else{b.columns.retain(|v|*v!=col);}
                }
            }
        });
    }
    fn matches(&self,i:usize)->bool{
        if !self.selection.is_empty(){return self.selection.contains(&i);}
        self.filter_matches(i)
    }
    fn filter_matches(&self,i:usize)->bool{
        let q=self.filter.trim();
        if q.is_empty(){return true;}
        let row=&self.book.log[i];
        row.label.contains(q)||row.file.contains(q)||row.source.label().contains(q)||row.date.contains(q)||row.number.to_string().contains(q)
    }
    pub(super) fn export_rows(&self)->Vec<Record>{
        self.book.log.iter().enumerate().filter(|(i,_)|self.matches(*i)).map(|(_,r)|r.clone()).collect()
    }
    fn histogram(&self,ui:&mut Ui,i:usize){
        let Some(row)=self.book.log.get(i)else{return;};
        let Some(matrix)=row.channels()else{return;};
        ui.strong(&row.label);
        let (area,hover)=ui.allocate_exact_size(vec2(ui.available_width(),120.),Sense::hover());
        let palette=widgets::color(ui);
        let p=ui.painter_at(area);
        p.rect_filled(area,4.,palette.field);
        let colors=[C::from_rgb(239,97,110),C::from_rgb(43,188,121),C::from_rgb(69,140,241),palette.sub,palette.text];
        let peak=(*matrix.iter().flatten().max().unwrap_or(&1)).max(1)as f32;
        for (channel,c) in matrix.iter().zip(colors){
            let vertices=channel.iter().enumerate().map(|(x,&n)|pos2(area.left()+area.width()*x as f32/255.,area.bottom()-2.-(area.height()-4.)*n as f32/peak)).collect();
            p.add(egui::Shape::line(vertices,Stroke::new(1.4,c)));
        }
        if let Some(q)=hover.hover_pos(){
            let bucket=((q.x-area.left())*255./area.width()).round().clamp(0.,255.)as usize;
            let [r,g,b,a,y]=matrix.map(|bins|bins[bucket]);
            p.vline(q.x,area.y_range(),Stroke::new(1.,palette.accent));
            hover.on_hover_text(format!("色阶 {bucket}   R {r}   G {g}   B {b}   A {a}   灰度 {y}"));
        }
    }
    fn table(&mut self,ui:&mut Ui,rows:&[usize],height:f32){
        if rows.is_empty(){ui.weak("暂无匹配记录。选择来源并点击记录测量。");return;}
        let color=widgets::color(ui);
        let width=|col:&Column|match col{
            Column::Number|Column::Count|Column::Depth=>62.,
            Column::File|Column::Label|Column::Scale=>166.,
            Column::Date=>185.,
            _=>105.,
        };
        let print=|ui:&mut Ui,text:String,w:f32,header:bool|{
            let label=egui::RichText::new(&text).color(if header{color.sub}else{color.text});
            ui.add_sized([w,27.],egui::Label::new(label).truncate()).on_hover_text(text)
        };
        let cols=&self.book.columns;
        let total=cols.iter().map(|c|width(c)+6.).sum::<f32>()+42.;
        ScrollArea::horizontal().id_salt("log-x").show(ui,|ui|{
            ui.set_min_width(total);
            ui.horizontal(|ui|{
                ui.add_space(37.);
                for col in cols{print(ui,col.title().into(),width(col),true);}
            });
            ui.separator();
            ScrollArea::vertical().id_salt("log-y").max_height(height).auto_shrink([false,false]).show_rows(ui,29.,rows.len(),|ui,range|{
                for row in &rows[range]{
                    let i=*row;let record=&self.book.log[i];
                    ui.push_id(i,|ui|ui.horizontal(|ui|{
                        let mut selected=self.selection.contains(&i);
                        if ui.add_sized([31.,27.],egui::Checkbox::without_text(&mut selected)).changed(){
                            if selected{self.selection.insert(i);}else{self.selection.remove(&i);}
                        }
                        for &col in cols{
                            let text=record.cell(col,true);
                            if col==Column::Histogram&&record.histogram.is_some(){
                                if ui.add_sized([width(&col),26.],egui::Button::new(text)).clicked(){
                                    self.hist=if self.hist==Some(i){None}else{Some(i)};
                                }
                            }else{print(ui,text,width(&col),false);}
                        }
                    }));
                }
            });
        });
    }
    pub(super) fn log(&mut self,ui:&mut Ui,height:f32){
        let matching=(0..self.book.log.len()).filter(|&i|self.filter_matches(i)).collect::<Vec<_>>();
        let base=height;
        let y0=ui.cursor().top();
        ScrollArea::vertical().id_salt("record-page").max_height(height).auto_shrink([false,false]).show(ui,|ui|{
            ui.horizontal_wrapped(|ui|{
                ui.label("来源");
                choose(ui,"log-source",&mut self.source,&Source::ALL.map(|s|(s,s.label())));
                if ui.add_enabled(!self.book.columns.is_empty(),egui::Button::new("记录测量")).clicked(){self.action=Some(Action::Record);}
                ui.weak(format!("共 {} 条",self.book.log.len()));
            });
            if matches!(self.source,Source::Selection|Source::Layer){
                ui.collapsing("区域测量选项",|ui|self.analysis(ui,false));
            }
            ui.collapsing("测量字段与直方图",|ui|self.fields(ui));
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                ui.add(egui::TextEdit::singleline(&mut self.filter).desired_width(160.).hint_text("筛选记录"));
                if ui.button("全选匹配").clicked(){self.selection=matching.iter().copied().collect();}
                if ui.button("取消选择").clicked(){self.selection.clear();}
                ui.weak(format!("已选 {}",self.selection.len()));
                if ui.add_enabled(!self.selection.is_empty(),egui::Button::new("删除所选")).clicked(){
                    let mut n=0;
                    Arc::make_mut(&mut self.book.log).retain(|_|{let keep=!self.selection.contains(&n);n+=1;keep});
                    self.selection.clear();self.hist=None;return;
                }
            });
            if matching.last().is_some_and(|&i|i>=self.book.log.len()){return;}
            let remaining=(base-(ui.cursor().top()-y0)-106.).clamp(110.,460.);
            self.table(ui,&matching,remaining);
            if self.selection.len()==1{
                let n=*self.selection.first().unwrap();
                let row=&self.book.log[n];let mut text=row.label.clone();
                ui.horizontal_wrapped(|ui|{
                    ui.label("标签");
                    if ui.add(egui::TextEdit::singleline(&mut text).char_limit(160).desired_width(180.)).changed(){
                        Arc::make_mut(&mut self.book.log)[n].label=text;
                    }
                    if self.book.log[n].histogram.is_some()&&ui.button("直方图").clicked(){self.hist=Some(n);}
                });
            }
            if let Some(i)=self.hist{self.histogram(ui,i);}
            ui.horizontal_wrapped(|ui|{
                choose(ui,"record-format",&mut self.format,&[(Format::Csv,"CSV · UTF-8"),(Format::Text,"制表文本 · UTF-16"),(Format::Zip,"记录与直方图 ZIP")]);
                let label=if self.selection.is_empty(){"导出匹配记录"}else{"导出所选记录"};
                if ui.add_enabled(!self.book.columns.is_empty()&&(!matching.is_empty()||!self.selection.is_empty()),egui::Button::new(label)).clicked(){
                    self.action=Some(Action::Export);
                }
            });
        });
    }
}
