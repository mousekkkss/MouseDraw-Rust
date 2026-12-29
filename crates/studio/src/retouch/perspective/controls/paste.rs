use super::*;
impl Panel{
    fn source_choices(&mut self,ui:&mut Ui,d:&Desk){
        let mut rows=vec![(SourceChoice::Merged,"合并图像".to_owned())];
        if self.copied.is_some(){rows.push((SourceChoice::Copied,"平面剪贴板".into()));}
        if d.edits.clipboard().is_some(){rows.push((SourceChoice::Clipboard,"剪贴板".into()));}
        if d.editor.doc().selection.is_some(){rows.push((SourceChoice::Selection,"画布选区".into()));}
        if self.history.edit.area.is_some(){rows.push((SourceChoice::Marquee,"平面选框".into()));}
        if let Some(pattern)=d.current_pattern(){rows.push((SourceChoice::Pattern,format!("图案 · {}",pattern.name)));}
        for l in d.editor.doc().layers.iter().rev(){
            if !l.group&&!mousedraw_canvas::effect::adjustment(l){rows.push((SourceChoice::Layer(l.id),l.name.clone()));}
        }
        let short=|s:&str|s.chars().take(19).collect::<String>();
        if !rows.iter().any(|(key,_)|key==&self.source){self.source=SourceChoice::Merged}
        let name=rows.iter().find(|(key,_)|key==&self.source).map(|(_,s)|short(s)).unwrap_or_default();
        egui::ComboBox::from_id_salt("plane-source").width((ui.available_width()-6.).min(315.)).selected_text(name).show_ui(ui,|ui|{
            for (key,name) in rows{ui.selectable_value(&mut self.source,key,short(&name)).on_hover_text(name);}
        });
    }
    pub(in crate::retouch::perspective) fn duplicate_paste(&mut self,d:&Desk){
        self.edit(d,|v|{
            let index=v.selected.ok_or("请选择贴图")?;
            let mut stamp=v.scene.paste(index).ok_or("请选择贴图")?.clone();
            let step=(0..index).rev().find_map(|i|{
                let a=&v.scene.art[i];
                let old=v.scene.paste(i)?;
                (a.plane==v.scene.book.active&&old.texture.same_source(&stamp.texture)).then_some(stamp.center-old.center)
            }).unwrap_or(Point::new(0.05,0.05));
            stamp.center=stamp.center+step;
            v.selected=Some(v.scene.push(v.scene.book.active.clone(),Item::Paste(Box::new(stamp)))?);
            Ok(())
        })
    }
    pub(in crate::retouch::perspective) fn float_area(&mut self,d:&Desk)->Result<(),String>{
        let mut edit=self.history.edit.clone();
        let (id,area)=edit.area.clone().ok_or("请先建立平面选框")?;
        let input=edit.source()?;
        let texture=Texture::capture(d.editor.doc(),input,false,&mousedraw_workset::Context::standalone())?;
        edit.choose(id);edit.add_stamp(texture,Fit::Stretch)?;
        let item=edit.scene.paste_mut(edit.selected.unwrap()).unwrap();
        item.center=(area.min+area.max)*0.5;item.extent=area.max-area.min;
        edit.area=None;self.change(edit,None,d);self.select(Tool::Paste);Ok(())
    }
    pub(super) fn paste_controls(&mut self,ui:&mut Ui,d:&Desk){
        ui.strong("取样来源");
        self.source_choices(ui,d);
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut self.trim,"裁去透明边");
            pick(ui,"缩放方式",&mut self.fit,&[(Fit::Contain,"适合平面"),(Fit::Cover,"覆盖平面"),(Fit::Stretch,"拉伸满幅"),(Fit::Actual,"原始尺寸")]);
        });
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(self.history.edit.editable().is_ok(),egui::Button::new("放入贴图")).clicked()
                &&let Err(e)=self.acquire(d,self.source,false){self.warning=e}
            if ui.selectable_label(self.tool==Tool::Select,"平面选框").clicked(){self.select(Tool::Select)}
            if self.history.edit.area.is_some()&&ui.button("取消选框").clicked(){self.edit(d,|v|{v.area=None;Ok(())});}
        });
        if self.history.edit.area.is_some(){
            ui.horizontal_wrapped(|ui|{
                if ui.button("拷贝选框").clicked()&&let Err(e)=self.copy(d){self.warning=e}
                if ui.button("选框转贴图").clicked()&&let Err(e)=self.float_area(d){self.warning=e}
            });
        }
        ui.separator();
        let Ok(plane)=self.history.edit.plane().cloned()else{ui.weak("请先创建平面。");return};
        let mut selected=self.history.edit.selected;
        let choices=self.history.edit.scene.art.iter().enumerate().filter_map(|(i,a)|{
            if a.plane!=plane.id{return None}
            let t=self.history.edit.scene.paste(i)?;
            Some((i,format!("{} · {}",i+1,t.texture.name.chars().take(14).collect::<String>())))
        }).collect::<Vec<_>>();
        if !choices.is_empty(){
            let name=choices.iter().find(|(i,_)|Some(*i)==selected).map_or("当前贴图",|(_,s)|s);
            egui::ComboBox::from_id_salt("plane-stamp").selected_text(name).width(ui.available_width()-5.).show_ui(ui,|ui|{
                for (i,s)in &choices{ui.selectable_value(&mut selected,Some(*i),s);}
            });
            if selected!=self.history.edit.selected{self.history.edit.selected=selected;self.select(Tool::Paste)}
        }
        let Some(i)=selected else{ui.weak("选择来源后点按放入贴图，也可在平面上直接点按。");return};
        let Some(mut t)=self.history.edit.scene.paste(i).cloned()else{return};
        let mut changed=false;let mut copy=false;let mut remove=false;
        ui.add_enabled_ui(plane.visible&&!plane.locked,|ui|{
            ui.horizontal_wrapped(|ui|{
                if ui.button("重新适配").clicked(){t.fit(&plane,self.fit);changed=true;}
                copy=ui.button("复制贴图").clicked();remove=ui.button("移除贴图").clicked();
            });
            ui.horizontal_wrapped(|ui|{
                changed|=number(ui,"X",&mut t.center.x,-99.,99.,0.002,"");
                changed|=number(ui,"Y",&mut t.center.y,-99.,99.,0.002,"");
            });
            let mut size=plane.metric(t.extent);
            let mut resized=false;
            ui.horizontal_wrapped(|ui|{
                resized|=number(ui,"宽",&mut size.x,0.01,1e6,0.25,"");
                resized|=number(ui,"高",&mut size.y,0.01,1e6,0.25,"");
            });
            if resized{t.extent=plane.uv(size);changed=true;}
            ui.horizontal_wrapped(|ui|{
                changed|=number(ui,"角度",&mut t.angle,-360.,360.,0.25,"°");
                if ui.button("旋转 90°").clicked(){t.angle=(t.angle+90.).rem_euclid(360.);changed=true;}
            });
            let mut opacity=t.opacity*100.;
            if ui.add(egui::Slider::new(&mut opacity,0.0..=100.).text("不透明度").suffix("%")).changed(){t.opacity=opacity*0.01;changed=true}
            ui.horizontal_wrapped(|ui|{
                changed|=ui.checkbox(&mut t.flip[0],"水平翻转").changed();
                changed|=ui.checkbox(&mut t.flip[1],"垂直翻转").changed();
                changed|=ui.checkbox(&mut t.repeat,"平铺").changed();
            });
            ui.weak("拖动四角调整大小，顶部手柄旋转。按住 Shift 保持比例，Alt 拖动复制。");
        });
        if copy{self.duplicate_paste(d);}
        else if remove{self.edit(d,|e|e.delete(Page::Paste));}
        else if changed{
            let mut edit=self.history.edit.clone();*edit.scene.paste_mut(i).unwrap()=t;
            self.change(edit,Some(2),d);
        }
    }
}
