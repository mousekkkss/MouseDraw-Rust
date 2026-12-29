use super::*;

pub(super) fn groups(ui:&mut Ui,book:&mut Book)->bool{
    let old=book.active.clone();
    let title=book.group().name.clone();
    ComboBox::from_id_salt("active-count").selected_text(title).width(121.).show_ui(ui,|ui|{
        for g in &book.groups{ui.selectable_value(&mut book.active,g.id.clone(),format!("{}  ·  {}",g.name,g.points.len()));}
    });
    old!=book.active
}
pub(super) fn side(ui:&mut Ui,n:&mut u32)->bool{
    let old=*n;
    ComboBox::from_id_salt("sample-side").selected_text(format!("{} × {}",n,n)).show_ui(ui,|ui|{
        for size in measure::SIZES{ui.selectable_value(n,size,format!("{size} × {size}"));}
    });old!=*n
}
pub(super) fn report_line(ui:&mut Ui,book:&Book,wrapped:bool){
    let Some(l)=book.line else{ui.weak("拖动绘制测量线");return;};
    let m=l.read(&book.scale);
    let show=|ui:&mut Ui|{
        for (name,n) in [("X",m.position.x),("Y",m.position.y),("W",m.delta.x),("H",m.delta.y),("A",m.angle),("D1",m.length)]{
            ui.weak(name);
            let unit=match name{"A"=>"°","D1"=>&book.scale.unit,_=>""};
            ui.strong(format!("{}{}",number(n),unit));
        }
        if let Some(n)=m.second{ui.weak("D2");ui.strong(format!("{}{}",number(n),book.scale.unit));}
    };
    if wrapped{ui.horizontal_wrapped(show);}else{show(ui);}
}
impl Panel{
    pub(super) fn controls(&mut self,ui:&mut Ui,d:&Desk){
        let doc=d.editor.doc();
        match self.tab{
            Tab::Ruler=>self.ruler(ui),
            Tab::Scale=>self.calibration(ui,doc),
            Tab::Count=>self.counts(ui,doc),
            Tab::Notes=>self.notes(ui),
            Tab::Samples=>self.samples(ui,d),
            Tab::Log=>{}
        }
    }
    fn ruler(&mut self,ui:&mut Ui){
        ui.checkbox(&mut self.book.show.ruler,"在画布显示测量线");
        ui.weak("拖动画线或移动端点。按住 Shift 可固定到 45° 方向。");
        let Some(mut l)=self.book.line else{return;};
        ui.separator();
        position(ui,"起点",&mut l.a);position(ui,"终点",&mut l.b);
        if let Some(q)=&mut l.c{position(ui,"第二边",&mut *q);}
        ui.horizontal_wrapped(|ui|{
            if l.c.is_some(){
                if ui.button("移除第二边").clicked(){l.c=None;self.leg=false;}
            }else{ui.toggle_value(&mut self.leg,"从端点量角");}
            if ui.button("交换端点").clicked(){std::mem::swap(&mut l.a,&mut l.b);}
        });
        self.book.line=Some(l);
        ui.separator();
        report_line(ui,&self.book,true);
        let q=l.read(&self.book.scale);
        ui.label(format!("拉直角度  {}°",number(q.straighten)));
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(l.valid()&&q.straighten.abs()>0.0001,egui::Button::new("拉直画布")).clicked(){self.action=Some(Action::Straighten);}
            if ui.button("设置比例").clicked(){self.select_page(Tab::Scale);}
            if ui.button("清除测量线").clicked(){self.book.line=None;self.leg=false;}
        });
        ui.weak("应用后旋转整幅画布，使第一条线靠近水平或垂直方向。");
    }
    fn calibration(&mut self,ui:&mut Ui,d:&Document){
        let original=self.book.scale.clone();
        let scale=&mut self.book.scale;
        if scale.recheck{
            ui.colored_label(widgets::color(ui).accent,"画面比例已变化，请重新核准。");
            if ui.button("已核准").clicked(){scale.recheck=false;}
        }
        ui.strong("校准长度");
        ui.horizontal_wrapped(|ui|{
            ui.add(DragValue::new(&mut scale.pixels).range(1e-6..=1e9).suffix(" px").speed(0.5).max_decimals(6));
            ui.label("=");
            ui.add(DragValue::new(&mut scale.units).range(1e-6..=1e9).speed(0.2).max_decimals(6));
            ui.add(egui::TextEdit::singleline(&mut scale.unit).char_limit(32).desired_width(62.));
        });
        if let Some(l)=self.book.line&&ui.button("采用测量线的像素长度").clicked(){scale.pixels=(l.b-l.a).norm();}
        ui.horizontal_wrapped(|ui|{
            ui.label("按 DPI");
            for name in ["px","mm","cm","in","pt","pc"]{
                if ui.button(name).clicked()&&let Some(v)=Scale::physical(name,d.dpi as f64){*scale=v;}
            }
        });
        let presets=&mut self.prefs.scales;
        ui.horizontal_wrapped(|ui|{
            ui.add(egui::TextEdit::singleline(&mut self.preset).hint_text("预设名称").char_limit(80).desired_width(110.));
            if ui.add_enabled(scale.valid()&&!self.preset.trim().is_empty()&&presets.len()<128,egui::Button::new("保存预设")).clicked(){
                presets.push((self.preset.trim().into(),scale.clone()));self.preset.clear();
            }
        });
        if !presets.is_empty(){
            let mut drop=None;
            ComboBox::from_id_salt("calibration-preset").selected_text("使用预设").show_ui(ui,|ui|{
                for (i,(title,v)) in presets.iter().enumerate(){
                    ui.horizontal(|ui|{
                        if ui.selectable_label(false,title).clicked(){*scale=v.clone();ui.close_menu();}
                        if ui.small_button("删除").clicked(){drop=Some(i);}
                    });
                }
            });
            if let Some(i)=drop{presets.remove(i);}
        }
        if original!=*scale&&scale.valid(){
            scale.recheck=false;self.marker=Marker::new(d.dimensions(),scale);
        }
        ui.separator();
        ui.strong("比例条");
        let m=&mut self.marker;
        ui.horizontal_wrapped(|ui|{
            ui.add(DragValue::new(&mut m.length).range(1e-6..=1e12).speed(0.1).suffix(format!(" {}",scale.unit)));
            ui.color_edit_button_srgb(&mut m.color);
            choose(ui,"scale-corner",&mut m.corner,&[(Corner::TopLeft,"左上"),(Corner::TopRight,"右上"),(Corner::BottomLeft,"左下"),(Corner::BottomRight,"右下")]);
        });
        ui.horizontal_wrapped(|ui|{
            ui.add(DragValue::new(&mut m.thickness).range(1..=4096).prefix("粗细  ").suffix(" px"));
            ui.add(DragValue::new(&mut m.margin).range(0..=32768).prefix("边距  ").suffix(" px"));
        });
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut m.label,"标签");
            if m.label{
                ui.checkbox(&mut m.below,"置于下方");
                ui.add(DragValue::new(&mut m.size).prefix("字号  ").range(1..=4096));
            }
        });
        match m.position(d.dimensions(),scale){
            Err(e)=>{ui.weak(e);}
            Ok(_)=>if ui.button("加入可编辑比例条").clicked(){self.action=Some(Action::Marker);},
        }
    }
    fn counts(&mut self,ui:&mut Ui,d:&Document){
        let b=&mut self.book;
        ui.checkbox(&mut b.show.counts,"显示计数标记");
        ui.horizontal_wrapped(|ui|{
            if groups(ui,b){self.focus.count=None;}
            if ui.button("新建组").clicked(){
                if let Err(e)=b.add_group(Vec::new()){self.error=e;}
                self.focus.count=None;
            }
        });
        ui.strong(format!("本组 {}    总计 {}",b.group().points.len(),b.count()));
        let g=b.group_mut();
        ui.horizontal(|ui|{
            edit_color(ui,&mut g.color);ui.checkbox(&mut g.visible,"可见");
            ui.add(egui::TextEdit::singleline(&mut g.name).desired_width(ui.available_width()).char_limit(128));
        });
        ui.add(Slider::new(&mut g.size,1..=10).text("标记大小"));
        ui.add(Slider::new(&mut g.label,8..=72).text("标签字号"));
        if let Some(i)=self.focus.count&&i<g.points.len(){
            let mut pt=g.points[i];
            position(ui,&format!("#{}",i+1),&mut pt);
            if pt!=g.points[i]{Arc::make_mut(&mut g.points)[i]=pt;}
            if ui.button("移除当前标记").clicked(){Arc::make_mut(&mut g.points).remove(i);self.focus.count=None;}
        }
        ui.horizontal_wrapped(|ui|{
            if ui.button("清空本组").clicked(){b.group_mut().points=Arc::default();self.focus.count=None;}
            if ui.add_enabled(b.groups.len()>1,egui::Button::new("删除本组")).clicked(){
                let i=b.active_index();b.groups.remove(i);b.active=b.groups[i.min(b.groups.len()-1)].id.clone();self.focus.count=None;
            }
        });
        ui.separator();
        ui.strong("自动计数");
        if !matches!(self.source,Source::Layer|Source::Selection){self.source=if d.selection.is_some(){Source::Selection}else{Source::Layer};}
        choose(ui,"count-source",&mut self.source,&[(Source::Selection,"选区"),(Source::Layer,"图层不透明度")]);
        self.analysis(ui,true);
        if ui.button("检测并添加到新组").clicked(){self.action=Some(Action::Auto);}
    }
    fn notes(&mut self,ui:&mut Ui){
        let b=&mut self.book;
        ui.checkbox(&mut b.show.notes,"显示注释图标");
        ui.horizontal_wrapped(|ui|{
            ui.color_edit_button_srgb(&mut self.prefs.note_color);
            ui.add(egui::TextEdit::singleline(&mut self.prefs.author).hint_text("新注释默认作者").desired_width(175.).char_limit(80));
        });
        ui.weak("在预览上单击新建注释，拖动图标可移动。");
        ScrollArea::vertical().id_salt("measure-note-list").max_height(126.).show_rows(ui,26.,b.notes.len(),|ui,range|{
            for i in range{
                let n=&b.notes[i];
                let title=if n.title.is_empty(){n.text.lines().next().unwrap_or("未命名注释")}else{&n.title};
                if ui.selectable_label(self.focus.note==Some(i),format!("{}  {}",i+1,title.chars().take(34).collect::<String>())).clicked(){self.focus.note=Some(i);}
            }
        });
        let Some(i)=self.focus.note else{return;};
        let Some(n)=b.notes.get_mut(i)else{return;};
        ui.horizontal(|ui|{
            edit_color(ui,&mut n.color);
            ui.add(egui::TextEdit::singleline(&mut n.title).hint_text("标题").char_limit(80).desired_width(ui.available_width()));
        });
        ui.add(egui::TextEdit::singleline(&mut n.author).hint_text("作者").char_limit(80).desired_width(ui.available_width()));
        ui.add(egui::TextEdit::multiline(&mut n.text).hint_text("注释内容").desired_rows(5).char_limit(8192).desired_width(ui.available_width()));
        position(ui,"",&mut n.at);
        ui.checkbox(&mut n.open,"选中时显示标题");
        ui.weak(&n.date);
        if ui.button("删除此注释").clicked(){
            b.notes.remove(i);self.focus.note=if b.notes.is_empty(){None}else{Some(i.min(b.notes.len()-1))};
        }
    }
    fn samples(&mut self,ui:&mut Ui,d:&Desk){
        let b=&mut self.book;
        let live=d.measures.sampling.as_ref();
        ui.checkbox(&mut b.show.samples,"显示取样点");
        ui.checkbox(&mut self.prefs.analysis.merged,"所有可见图层");
        ui.horizontal_wrapped(|ui|{
            ui.label("新增点范围");side(ui,&mut self.sample_side);
            ui.strong(format!("{} / 10",b.samples.len()+b.hidden_samples.len()));
        });
        ui.weak("单击预览添加取样点，拖动十字标记调整位置。");
        if let Some(s)=live{
            if !s.error.is_empty(){ui.colored_label(widgets::color(ui).accent,&s.error);}
            if s.result.is_empty()&&s.error.is_empty(){ui.spinner();}
        }
        let colors=live.filter(|s|s.spots==b.samples&&s.merged==self.prefs.analysis.merged);
        for (i,spot) in b.samples.iter().enumerate(){
            let color=colors.and_then(|s|s.result.get(i));
            ui.horizontal(|ui|{
                let (r,_)=ui.allocate_exact_size(vec2(19.,19.),Sense::hover());
                let tone=color.map_or(C::TRANSPARENT,|q|{let [r,g,b,a]=rgba8(*q);C::from_rgba_unmultiplied(r,g,b,a)});
                ui.painter().rect_filled(r,3.,tone);
                let label=format!("#{}   ({}, {})   {} × {}",i+1,spot.at.x.floor(),spot.at.y.floor(),spot.size,spot.size);
                if ui.selectable_label(self.focus.spot==Some(i),label).clicked(){self.focus.spot=Some(i);}
            });
        }
        let Some(i)=self.focus.spot.filter(|&i|i<b.samples.len())else{return;};
        let s=&mut b.samples[i];
        ui.separator();
        position(ui,"",&mut s.at);
        s.at=Point::new(s.at.x.floor().clamp(0.,(d.editor.doc().width-1)as f64)+0.5,s.at.y.floor().clamp(0.,(d.editor.doc().height-1)as f64)+0.5);
        ui.horizontal(|ui|{ui.label("取样大小");ui.push_id("spot-size",|ui|side(ui,&mut s.size));});
        if let Some([r,g,b,a])=colors.and_then(|s|s.result.get(i)).copied(){
            ui.label(format!("RGBA 16    {r}   {g}   {b}   {a}"));
            let [r,g,b,_]=rgba8([r,g,b,a]);let c=[r,g,b];
            ui.horizontal_wrapped(|ui|{
                ui.strong(hex(c));
                if ui.button("前景色").clicked(){self.action=Some(Action::Pick(c,false));}
                if ui.button("背景色").clicked(){self.action=Some(Action::Pick(c,true));}
            });
        }
        if ui.button("移除此点").clicked(){
            b.samples.remove(i);self.focus.spot=if b.samples.is_empty(){None}else{Some(i.min(b.samples.len()-1))};
        }
        if !b.hidden_samples.is_empty(){ui.weak(format!("裁剪范围外另有 {} 个点",b.hidden_samples.len()));}
    }
}
