use super::*;
fn swatch(ui:&mut Ui,label:&str,color:&mut [u8;3]){
    ui.horizontal_wrapped(|ui|{
        ui.label(label);
        ui.color_edit_button_srgb(color);
        let [r,g,b]=*color;
        ui.monospace(format!("#{r:02X}{g:02X}{b:02X}"));
    });
}
pub(super) fn region(ui:&mut Ui,o:&mut Options){
    if o.mode!=Mode::Lasso{
        heading(ui,"着色条件");
        if o.mode==Mode::Point{
            ui.horizontal_wrapped(|ui|{
                ui.checkbox(&mut o.contiguous,"连续像素");
                ui.checkbox(&mut o.multi,"拖动填充多个区域");
            });
        }else{
            choose(ui,"fill-target",&mut o.target,Target::ALL,Target::name,(ui.available_width()-5.).min(290.));
            if matches!(o.target,Target::Color|Target::NotColor){swatch(ui,"目标颜色",&mut o.color);}
            if o.mode==Mode::Area{ui.checkbox(&mut o.closed,"仅填充封闭区域");}
        }
        ui.add(egui::Slider::new(&mut o.tolerance,0..=255).text("容差"));
        if o.mode==Mode::Missed{
            ui.add(egui::Slider::new(&mut o.diameter,1..=1200).suffix(" px").logarithmic(true).text("补漏笔直径"));
            ui.checkbox(&mut o.pressure,"压感控制大小");
        }
        if o.gaps(){
            ui.horizontal_wrapped(|ui|{
                ui.checkbox(&mut o.diagonal,"允许对角相连");
                if o.enclosed(){ui.checkbox(&mut o.border,"画布边缘作为边界");}
            });
            heading(ui,"关闭间隙");
            ui.add(egui::Slider::new(&mut o.gap,0..=64).suffix(" px").text("闭隙距离"));
            ui.add_enabled(o.gap!=0,egui::Checkbox::new(&mut o.narrow,"填充狭窄区域"));
            ui.weak("在断线处临时封口。狭窄区域只有在不会漏到外部时才补色。");
        }
    }
    heading(ui,"着色边界");
    ui.add(egui::Slider::new(&mut o.scale,-128..=128).suffix(" px").text("区域缩放"));
    ui.horizontal_wrapped(|ui|{
        ui.label("缩放方式");
        if o.mode==Mode::Lasso{
            let mut current=if o.expand==Expand::Line{Expand::Round}else{o.expand};
            let before=current;
            choose(ui,"lasso-offset",&mut current,&[Expand::Round,Expand::Rect],Expand::name,99.);
            if current!=before{o.expand=current;}
        }else{choose(ui,"fill-offset",&mut o.expand,Expand::ALL,Expand::name,118.);}
    });
    ui.checkbox(&mut o.aa,"消除锯齿");
    ui.weak(if o.mode==Mode::Lasso{"拖动围成边界。正值向外扩张，负值向内收缩。"}
        else{"正值扩张，负值收缩。沿线稿扩张会在线条最深或最不透明处停止。"});
}
impl Dialog{
    pub(super) fn references(&mut self,ui:&mut Ui,d:&Desk){
        let o=&mut self.settings.options;
        let doc=d.editor.doc();
        heading(ui,"取样范围");
        choose(ui,"fill-reference",&mut o.reference,Reference::ALL,Reference::name,(ui.available_width()-6.).min(310.));
        if o.reference==Reference::Layer||o.reference==Reference::Group&&doc.active_layer().parent.is_none(){
            ui.weak(if doc.edit_mask{"仅取样当前蒙版"}else{"仅取样编辑图层"});
        }else{
            heading(ui,"排除参照");
            ui.horizontal_wrapped(|ui|{
                ui.checkbox(&mut o.skip_paper,"纸张图层");
                ui.checkbox(&mut o.skip_draft,"草稿图层");
                ui.checkbox(&mut o.skip_text,"文字图层");
                ui.checkbox(&mut o.skip_locked,"锁定图层");
                ui.checkbox(&mut o.skip_active,"编辑图层");
            });
        }
        heading(ui,"矢量线稿");
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut o.vector,"填到矢量路径");
            ui.add_enabled(o.vector,egui::Checkbox::new(&mut o.include_path,"包含路径"));
        });
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            ui.strong(format!("指定参照层  {}",self.refs.len()));
            if ui.button("用已选图层").clicked(){
                self.refs=self.selected.iter().copied().collect();
                o.reference=Reference::Reference;
            }
            if ui.add_enabled(!self.refs.is_empty(),egui::Button::new("清空")).clicked(){self.refs.clear();}
        });
        let row_height=ui.spacing().interact_size.y+4.;
        egui::ScrollArea::vertical().id_salt("fill-reference-list").max_height(275.).min_scrolled_height(81.).show_rows(ui,row_height,doc.layers.len(),|ui,range|{
            for i in range{
                let l=&doc.layers[doc.layers.len()-1-i];
                let mut selected=self.refs.contains(&l.id);
                let mut name=l.name.clone();
                if l.id==doc.active{name.push_str("  ·  编辑中");}
                if !doc.effective_visible(l.id){name.push_str("  ·  隐藏");}
                if l.locked{name.push_str("  ·  锁定");}
                let limit=((ui.available_width()-40.)/14.).max(5.) as usize;
                let shown=if name.chars().count()>limit{format!("{}…",name.chars().take(limit).collect::<String>())}else{name.clone()};
                let response=ui.add_sized([ui.available_width(),row_height],egui::Checkbox::new(&mut selected,shown));
                if response.changed(){
                    if selected{self.refs.insert(l.id);o.reference=Reference::Reference;}
                    else{self.refs.remove(&l.id);}
                }
                response.on_hover_text(name);
            }
        });
    }
}
pub(super) fn ink(ui:&mut Ui,d:&Desk,o:&mut Options){
    heading(ui,"填充颜色");
    let width=((ui.available_width()-9.)*0.5).max(80.);
    for pair in Ink::ALL.chunks(2){
        ui.horizontal(|ui|{
            for &id in pair{
                let (_,rect)=ui.allocate_space(vec2(width,37.));
                let response=ui.interact(rect,ui.make_persistent_id(("fill-ink",id as u8)),Sense::click());
                if response.clicked(){o.ink=id;}
                let c=widgets::color(ui);
                let selected=o.ink==id;
                ui.painter().rect_filled(rect,4.,if selected{c.pink}else if response.hovered(){c.hover}else{c.field});
                let chip=Rect::from_center_size(pos2(rect.left()+15.,rect.center().y),Vec2::splat(18.));
                if id==Ink::Erase{
                    ui.painter().rect_filled(chip,2.,C::WHITE);
                    for pt in [chip.min,chip.center()]{
                        ui.painter().rect_filled(Rect::from_min_size(pt,Vec2::splat(9.)),1.,C::from_gray(188));
                    }
                }else{
                    let [r,g,b,_]=rgba8(pigment(d,&Options{ink:id,..*o}));
                    ui.painter().rect_filled(chip,2.,C::from_rgb(r,g,b));
                }
                ui.painter().text(pos2(chip.right()+6.,rect.center().y),egui::Align2::LEFT_CENTER,id.name(),
                    egui::FontId::proportional(13.),if selected{c.accent}else{c.text});
            }
        });
    }
    if o.ink==Ink::Custom{swatch(ui,"指定颜色",&mut o.custom);}
    opacity(ui,o);
    let mask=d.editor.doc().edit_mask;
    let locked=d.editor.doc().active_layer().alpha_lock;
    ui.add_enabled_ui(!mask&&!locked&&o.ink!=Ink::Erase,|ui|{
        ui.horizontal_wrapped(|ui|{
            ui.label("混合模式");
            egui::ComboBox::from_id_salt("fill-blend").width(131.).selected_text(o.blend.name()).show_ui(ui,|ui|{
                for mode in Blend::ALL.iter().copied().map(Mix::Color).chain([Mix::Behind,Mix::Preserve]){
                    ui.selectable_value(&mut o.blend,mode,mode.name());
                }
            });
        });
    });
    ui.weak(if mask{"蒙版上的浅色增加可见范围，深色减少可见范围。"}
        else if locked{"已锁定透明度，只会在已有颜色上着色。"}
        else if o.ink==Ink::Erase{"透明色按设定的不透明度擦除像素。"}
        else{"在单独的图层上铺色，可以保持原有线稿。"});
}
