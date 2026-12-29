use super::*;
fn swatch(ui:&mut Ui,label:&str,color:&mut [u8;3]){
    ui.horizontal_wrapped(|ui|{
        ui.label(label);
        ui.color_edit_button_srgb(color);
        let [r,g,b]=*color;
        ui.monospace(format!("#{r:02X}{g:02X}{b:02X}"));
    });
}
type Toggle<'a>=(&'static str,&'a mut bool,bool);

fn checks(ui:&mut Ui,left:Toggle<'_>,right:Option<Toggle<'_>>){
    let c=widgets::color(ui);
    let compact=ui.available_width()<300.;
    let gap=if compact{5.}else{10.};
    let (row,_)=ui.allocate_exact_size(vec2(ui.available_width(),38.),Sense::hover());
    let width=if right.is_some(){(row.width()-gap)*0.5}else{row.width()};
    for (i,(name,checked,enabled)) in [Some(left),right].into_iter().flatten().enumerate(){
        let rect=Rect::from_min_size(row.min+vec2((width+gap)*i as f32,0.),vec2(width,row.height()));
        let response=ui.interact(rect,ui.make_persistent_id(("fill-check",name)),
            if enabled{Sense::click()}else{Sense::hover()});
        if enabled&&response.clicked(){*checked=!*checked;}
        let flag=Rect::from_center_size(rect.left_center()+vec2(7.5,0.),Vec2::splat(15.));
        let bg=if !enabled{c.edge}else if *checked{C::from_rgb(225,78,96)}else{c.sheet};
        let edge=if enabled&&response.hovered(){c.accent}else if *checked{bg}else{c.grip};
        ui.painter().rect(flag,2.,bg,Stroke::new(1.,edge),egui::StrokeKind::Inside);
        if *checked{
            let color=if enabled{C::WHITE}else{c.mist};
            let mid=flag.center();
            ui.painter().add(egui::Shape::line(vec![mid+vec2(-4.,0.),mid+vec2(-1.,3.),
                mid+vec2(5.,-4.)],Stroke::new(2.2,color)));
        }
        let ink=if enabled{c.text}else{c.sub};
        ui.painter_at(rect).text(pos2(flag.right()+6.,rect.center().y),egui::Align2::LEFT_CENTER,
            name,egui::FontId::proportional(if compact{12.}else{13.}),ink);
        if rect.width()<118.{response.on_hover_text(name);}
    }
}

fn choice<T:Copy+PartialEq>(ui:&mut Ui,title:&str,key:&str,value:&mut T,items:&[T],name:impl Fn(T)->&'static str){
    let c=widgets::color(ui);
    let (rect,_)=ui.allocate_exact_size(vec2(ui.available_width(),38.),Sense::hover());
    ui.painter().text(rect.left_center(),egui::Align2::LEFT_CENTER,title,egui::FontId::proportional(13.),c.sub);
    let select=Rect::from_min_max(rect.min+vec2(72.,0.),rect.max);
    let mut row=section(ui,key,select);
    row.spacing_mut().combo_width=select.width();
    row.visuals_mut().widgets.inactive.weak_bg_fill=c.mist;
    choose(&mut row,key,value,items,name,select.width());
}

fn number(ui:&mut Ui,label:&str,n:i32,low:i32,high:i32,unit:&str)->i32{
    let mut v=n as f32;
    workbench::slider(ui,label,&mut v,low as f32,high as f32,unit);
    (v.round() as i32).clamp(low,high)
}

fn tip(ui:&mut Ui,title:&str){
    let c=widgets::color(ui);
    ui.add(egui::Label::new(RichText::new(title).size(12.25).color(c.sub)).wrap());
}
pub(super) fn region(ui:&mut Ui,o:&mut Options){
    if o.mode!=Mode::Lasso{
        if o.mode!=Mode::Point{
            choice(ui,"目标颜色","fill-target",&mut o.target,Target::ALL,Target::name);
            if matches!(o.target,Target::Color|Target::NotColor){swatch(ui,"指定颜色",&mut o.color);}
            if o.mode==Mode::Area{checks(ui,("仅填充封闭区域",&mut o.closed,true),None);}
        }
        o.tolerance=number(ui,"颜色容差",o.tolerance.into(),0,255,"") as u8;
        if o.mode==Mode::Point{
            checks(ui,("仅相邻像素",&mut o.contiguous,true),Some(("拖动连续填充",&mut o.multi,true)));
        }
        if o.mode==Mode::Missed{
            o.diameter=number(ui,"补漏笔直径",o.diameter.into(),1,1200,"px") as u16;
            checks(ui,("压感控制大小",&mut o.pressure,true),None);
        }
        if o.gaps(){
            let enclosed=o.enclosed();
            checks(ui,("允许对角相连",&mut o.diagonal,true),
                enclosed.then_some(("画布边缘作为边界",&mut o.border,true)));
            heading(ui,"线稿闭合");
            o.gap=number(ui,"关闭间隙",o.gap.into(),0,64,"px") as u8;
            checks(ui,("填充狭窄区域",&mut o.narrow,o.gap!=0),None);
            tip(ui,"指定可跨越的最大断口。填充狭窄区域可补回闭合线稿时被挡住的细缝。");
        }
    }
    heading(ui,"着色边界");
    o.scale=number(ui,"区域缩放",o.scale.into(),-128,128,"px") as i16;
    if o.mode==Mode::Lasso{
        let mut current=if o.expand==Expand::Line{Expand::Round}else{o.expand};
        let before=current;
        choice(ui,"缩放方式","lasso-offset",&mut current,&[Expand::Round,Expand::Rect],Expand::name);
        if current!=before{o.expand=current;}
    }else{choice(ui,"缩放方式","fill-offset",&mut o.expand,Expand::ALL,Expand::name);}
    checks(ui,("消除锯齿",&mut o.aa,true),None);
    tip(ui,if o.mode==Mode::Lasso{"拖动围成边界。正值向外扩张，负值向内收缩。"}
        else{"正值扩张，负值收缩。沿线稿扩张会在线条最深或最不透明处停止。"});
}
impl Dialog{
    pub(super) fn references(&mut self,ui:&mut Ui,d:&Desk){
        let o=&mut self.settings.options;
        let doc=d.editor.doc();
        choice(ui,"取样范围","fill-reference",&mut o.reference,Reference::ALL,Reference::name);
        if o.reference==Reference::Layer||o.reference==Reference::Group&&doc.active_layer().parent.is_none(){
            tip(ui,if doc.edit_mask{"仅取样当前蒙版。"}else{"仅取样编辑图层。"});
        }else{
            tip(ui,&format!("已指定 {} 个参照层。多层取样忽略隐藏图层，未分组时同组取样只读取编辑图层。",self.refs.len()));
            heading(ui,"排除参照");
            checks(ui,("纸张图层",&mut o.skip_paper,true),Some(("草稿图层",&mut o.skip_draft,true)));
            checks(ui,("文字图层",&mut o.skip_text,true),Some(("锁定图层",&mut o.skip_locked,true)));
            checks(ui,("编辑图层",&mut o.skip_active,true),None);
        }
        heading(ui,"矢量线稿");
        checks(ui,("填到矢量路径",&mut o.vector,true),None);
        checks(ui,("包含路径",&mut o.include_path,o.vector),None);
        heading(ui,"指定参照层");
        ui.horizontal_wrapped(|ui|{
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
    let c=widgets::color(ui);
    let (grid,_)=ui.allocate_exact_size(vec2(ui.available_width(),87.),Sense::hover());
    let width=(grid.width()-10.)*0.5;
    for (index,&id) in Ink::ALL.iter().enumerate(){
        let offset=vec2((index%2)as f32*(width+10.),(index/2)as f32*46.);
        let rect=Rect::from_min_size(grid.min+offset,vec2(width,41.));
        let response=ui.interact(rect,ui.make_persistent_id(("fill-ink",id as u8)),Sense::click());
        if response.clicked(){o.ink=id;}
        let selected=o.ink==id;
        let bg=if selected{c.pink}else if response.hovered(){c.hover}else{c.sheet};
        ui.painter().rect(rect,5.,bg,Stroke::new(1.,if selected{c.accent}else{c.edge}),egui::StrokeKind::Inside);
        let chip=Rect::from_center_size(pos2(rect.left()+20.5,rect.center().y),Vec2::splat(23.));
        if id==Ink::Erase{
            ui.painter().rect_filled(chip,4.,C::WHITE);
            let step=chip.width()/4.;
            for j in 0..4{
                for i in (j%2..4).step_by(2){
                    let tile=Rect::from_min_size(chip.min+vec2(i as f32,j as f32)*step,Vec2::splat(step));
                    ui.painter().rect_filled(tile,0.,C::from_gray(201));
                }
            }
        }else{
            let [r,g,b,_]=rgba8(pigment(d,&Options{ink:id,..*o}));
            ui.painter().rect_filled(chip,4.,C::from_rgb(r,g,b));
        }
        ui.painter().rect_stroke(chip,4.,Stroke::new(1.,C::from_white_alpha(36)),egui::StrokeKind::Inside);
        ui.painter_at(rect).text(pos2(chip.right()+9.,rect.center().y),egui::Align2::LEFT_CENTER,id.name(),
            egui::FontId::proportional(13.),if selected{c.accent}else{c.text});
    }
    if o.ink==Ink::Custom{swatch(ui,"指定颜色",&mut o.custom);}
    let mut amount=f32::from(o.opacity)/65535.;
    if workbench::slider(ui,"填充不透明度",&mut amount,0.,1.,"%").changed(){
        o.opacity=(amount*65535.).round()as u16;
    }
    let mask=d.editor.doc().edit_mask;
    let locked=d.editor.doc().active_layer().alpha_lock;
    ui.add_enabled_ui(!mask&&!locked&&o.ink!=Ink::Erase,|ui|{
        let (rect,_)=ui.allocate_exact_size(vec2(ui.available_width(),38.),Sense::hover());
        ui.painter().text(rect.left_center(),egui::Align2::LEFT_CENTER,"混合模式",egui::FontId::proportional(13.),c.sub);
        let select=Rect::from_min_max(rect.min+vec2(72.,0.),rect.max);
        let mut row=section(ui,"fill-blend",select);
        row.visuals_mut().widgets.inactive.weak_bg_fill=c.mist;
        egui::ComboBox::from_id_salt("fill-blend-mode").width(select.width()).selected_text(o.blend.name()).show_ui(&mut row,|ui|{
            for mode in Blend::ALL.iter().copied().map(Mix::Color).chain([Mix::Behind,Mix::Preserve]){
                ui.selectable_value(&mut o.blend,mode,mode.name());
            }
        });
    });
    tip(ui,if mask{"蒙版上的浅色增加可见范围，深色减少可见范围。"}
        else if locked{"已锁定透明度，只会在已有颜色上着色。"}
        else if o.ink==Ink::Erase{"透明色按设定的不透明度擦除像素。"}
        else{"可单独设置填充不透明度。在线稿下方的独立图层铺色，可以保留线条原色。"});
}
