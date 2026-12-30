use super::*;

impl Dialog{
    fn title(&self)->&'static str{
        match self{
            Self::Modify(m)=>match m{Modify::Border=>"边界",Modify::Smooth=>"平滑",Modify::Contract=>"收缩",Modify::Expand=>"扩展",Modify::Feather=>"羽化"},
            Self::Transform=>"变换选区",Self::Load=>"载入选区",Self::Save=>"存储选区",Self::Launcher=>"自定义选区启动器",
            Self::Channel(c)=>if !c.id.is_empty(){"通道选项"}else if c.display==Display::Spot{"新建专色通道"}else{"新建通道"},
            Self::Remove(_)=>"删除通道",Self::Math(357)=>"应用图像",Self::Math(358)=>"计算",Self::Math(_)=>"合并通道",
            Self::Options=>"选区工具选项",Self::Quick=>"快速蒙版选项",
        }
    }
}

fn transform_fields(ui:&mut Ui,state:&mut Settings){
    let t=&mut state.transform;
    ui.horizontal_wrapped(|ui|{
        for (i,label) in ["水平移动","垂直移动"].into_iter().enumerate(){
            ui.label(label);ui.add(egui::DragValue::new(&mut t.offset[i]).speed(0.5).range(-65536.0..=65536.0).suffix(" px"));
        }
    });
    ui.horizontal_wrapped(|ui|{
        for (i,label) in ["宽度","高度"].into_iter().enumerate(){
            ui.label(label);
            let mut percent=t.scale[i]*100.;
            if ui.add(egui::DragValue::new(&mut percent).speed(0.5).range(-3200.0..=3200.0).suffix("%")).changed(){
                t.scale[i]=if percent.abs()<0.1{0.001}else{percent/100.};
                if state.link{t.scale[1-i]=t.scale[i];}
            }
        }
        ui.checkbox(&mut state.link,"锁定比例");
    });
    let mut angle=t.radians.to_degrees();
    if ui.add(egui::Slider::new(&mut angle,-180.0..=180.0).suffix("°").text("旋转")).changed(){t.radians=angle.to_radians();}
    ui.horizontal_wrapped(|ui|{
        if ui.button("水平翻转").clicked(){t.scale[0]*=-1.;}
        if ui.button("垂直翻转").clicked(){t.scale[1]*=-1.;}
        if ui.button("重置").clicked(){*t=Transform::default();}
    });
}
fn launcher(ui:&mut Ui,s:&mut Settings){
    ui.horizontal_wrapped(|ui|{
        ui.checkbox(&mut s.enabled,"显示启动器");
        ui.checkbox(&mut s.compact,"紧凑");
        ui.checkbox(&mut s.follow,"跟随选区");
        ui.checkbox(&mut s.below,"优先放在选区下方");
    });
    ui.separator();
    ui.label("显示顺序");
    let mut move_item=None;
    for (i,id) in s.launch.iter().enumerate(){
        let label=ACTIONS.iter().find(|(code,_)|code==id).map_or("",|(_,s)|*s);
        ui.push_id(id,|ui|ui.horizontal(|ui|{
            if widgets::icon(ui,Icon::ArrowUp,"上移",false,24.).clicked()&&i>0{move_item=Some((i,Some(i-1)));}
            if widgets::icon(ui,Icon::ArrowDown,"下移",false,24.).clicked()&&i+1<s.launch.len(){move_item=Some((i,Some(i+1)));}
            ui.label(label);
            ui.menu_button("外观",|ui|{
                let look=s.looks.entry(*id).or_default();
                ui.add(egui::TextEdit::singleline(&mut look.label).char_limit(32).hint_text(label).desired_width(148.));
                ui.horizontal_wrapped(|ui|{
                    for n in 0..=12{
                        if widgets::icon(ui,action_icon(*id,n),if n==0{"默认图标"}else{"更换图标"},look.symbol==n,24.).clicked(){look.symbol=n;}
                    }
                });
                if i>0{ui.checkbox(&mut look.group,"与上一项成组");}
                ui.checkbox(&mut look.divider,"在后面添加分隔线");
                let mut tint=look.fill.is_some();
                if ui.checkbox(&mut tint,"自定义背景").changed(){look.fill=tint.then_some([82,58,68]);}
                if let Some(color)=&mut look.fill{ui.color_edit_button_srgb(color);}
                if ui.button("清除样式").clicked(){*look=Default::default();}
            });
            if widgets::icon(ui,Icon::Minus,"移除",false,24.).clicked(){move_item=Some((i,None));}
        }));
    }
    if let Some((i,target))=move_item{if let Some(j)=target{s.launch.swap(i,j);}else{s.launch.remove(i);}}
    ui.separator();
    ui.horizontal_wrapped(|ui|{
        for &(code,label) in ACTIONS{
            if !s.launch.contains(&code)&&ui.button(format!("＋{label}")).clicked(){s.launch.push(code);}
        }
    });
    if ui.button("恢复默认").clicked(){
        let defaults=Settings::default();
        s.launch=defaults.launch;s.looks.clear();s.enabled=true;s.follow=true;s.below=true;s.compact=defaults.compact;
    }
}
fn options(ui:&mut Ui,o:&mut Options){
    ui.horizontal_wrapped(|ui|{
        ui.label("选区运算");modes(ui,&mut o.mode,29.);ui.checkbox(&mut o.aa,"消除锯齿");
    });
    ui.horizontal_wrapped(|ui|{
        number(ui,"羽化",&mut o.feather,512.," px");number(ui,"圆角半径",&mut o.radius,1200.," px");
    });
    ui.separator();ui.strong("魔棒与自动选择");
    ui.horizontal_wrapped(|ui|{
        number(ui,"容差",&mut o.tolerance,255.,"");ui.checkbox(&mut o.contiguous,"连续");ui.checkbox(&mut o.diagonal,"对角相连");
    });
    ui.horizontal_wrapped(|ui|{
        ui.checkbox(&mut o.all_layers,"所有图层");
        ui.add_enabled(o.all_layers,egui::Checkbox::new(&mut o.paper,"含纸张"));
        ui.label("取样半径");ui.add(egui::DragValue::new(&mut o.sample).range(0..=50).suffix(" px"));
        ui.label("闭合缺口");ui.add(egui::DragValue::new(&mut o.gap).range(0..=32).suffix(" px"));
    });
    ui.separator();ui.strong("选择笔");
    ui.horizontal_wrapped(|ui|{
        number(ui,"直径",&mut o.diameter,1200.," px");o.diameter=o.diameter.max(1.);
        ui.checkbox(&mut o.pressure,"压感大小");
    });
    widgets::fraction(ui,"硬度",&mut o.hardness);widgets::fraction(ui,"不透明度",&mut o.opacity);
    widgets::brush_slider(ui,"间距",&mut o.spacing,0.01,1.,"%",false);
    widgets::brush_slider(ui,"圆度",&mut o.roundness,0.05,1.,"%",false);
    widgets::brush_slider(ui,"角度",&mut o.angle,-std::f32::consts::PI,std::f32::consts::PI,"°",false);
    ui.separator();ui.strong("磁性套索");
    ui.horizontal_wrapped(|ui|{
        number(ui,"宽度",&mut o.magnet,256.," px");o.magnet=o.magnet.round().max(1.);
        number(ui,"对比度",&mut o.contrast,100.,"");number(ui,"频率",&mut o.frequency,100.,"");
    });
}
impl Desk{
    pub(in crate::selection) fn open_selection_dialog(&mut self,code:u16){
        let doc=self.editor.doc();
        if matches!(code,196..=200|203|207)&&self.current_mask().is_none(){self.message="请先建立选区".into();return;}
        let panel=&mut self.selections.channels;
        panel.refresh(doc);
        let s=&mut self.selections.settings;
        s.mode=Mode::Replace;
        let dialog=match code{
            196..=200=>Dialog::Modify([Modify::Border,Modify::Smooth,Modify::Expand,Modify::Contract,Modify::Feather][(code-196) as usize]),
            203=>{s.transform=Default::default();Dialog::Transform}
            206=>{
                s.previous=false;
                s.input=panel.edit.as_ref().or_else(||panel.rows.first()).map_or_else(Input::default,|c|Input::new(Source::Channel(c.plane),Component::Alpha));
                Dialog::Load
            }
            207=>{s.save=Destination::New;s.name=panel.next_name("Alpha");Dialog::Save}
            208=>Dialog::Launcher,
            357|358|360=>{
                s.calculator=channels::Calculator::new(code,doc,&panel.rows,panel.edit.as_ref());
                Dialog::Math(code)
            }
            _=>return,
        };
        self.selections.dialog=Some(dialog);
    }
    pub(super) fn selection_dialog_ui(&mut self,ctx:&Context,mut dialog:Dialog){
        let mut answer=None;
        let title=dialog.title();
        let doc=self.editor.doc();
        let rows=&self.selections.channels.rows;
        let s=&mut self.selections.settings;
        let options_state=&mut self.selections.options;
        let response=egui::Modal::new("selection-dialog".into()).show(ctx,|ui|{
            ui.set_width((ctx.screen_rect().width()-50.).clamp(192.,455.));
            ui.heading(title);ui.separator();
            egui::ScrollArea::vertical().max_height((ctx.screen_rect().height()-148.).max(95.)).show(ui,|ui|{
                ui.add_space(6.);
                match &mut dialog{
                    Dialog::Modify(which)=>{
                        let mut slider=egui::Slider::new(&mut s.amount,0.1..=512.).text(if *which==Modify::Border{"宽度"}else{"半径"}).suffix(" px").logarithmic(true);
                        if *which!=Modify::Feather{slider=slider.integer();}
                        ui.add(slider);
                        ui.checkbox(&mut s.keep,"保留画布边界");
                        if !matches!(which,Modify::Smooth|Modify::Feather){
                            ui.horizontal(|ui|{ui.label("拐角");ui.selectable_value(&mut s.corner,Corner::Sharp,"直角");ui.selectable_value(&mut s.corner,Corner::Round,"圆角");});
                        }
                    }
                    Dialog::Transform=>transform_fields(ui,s),
                    Dialog::Load=>{
                        if self.shell.last_selection.is_some(){ui.checkbox(&mut s.previous,"上一选区");}
                        if !s.previous{channels::input_ui(ui,"来源",&mut s.input,doc,rows,false);}
                        else{ui.checkbox(&mut s.input.invert,"反相");}
                        ui.horizontal(|ui|{ui.label("运算");modes(ui,&mut s.mode,30.);});
                    }
                    Dialog::Save=>{
                        let current=match s.save{
                            Destination::New=>"新建附加通道".to_owned(),
                            Destination::Extra(i)=>rows.iter().find(|v|v.plane==i).map_or_else(String::new,|c|c.name.clone()),
                            Destination::Layer(id)=>doc.layer(id).map_or_else(String::new,|l|format!("图层蒙版 · {}",l.name)),
                        };
                        egui::ComboBox::from_label("目标").width(220.).selected_text(current).show_ui(ui,|ui|{
                            ui.selectable_value(&mut s.save,Destination::New,"新建附加通道");
                            for row in rows{ui.selectable_value(&mut s.save,Destination::Extra(row.plane),&row.name);}
                            for layer in doc.layers.iter().rev(){
                                if doc.editable(layer.id)&&(layer.mask.is_some()||doc.active==layer.id){
                                    ui.selectable_value(&mut s.save,Destination::Layer(layer.id),format!("蒙版 · {}",layer.name));
                                }
                            }
                        });
                        if s.save==Destination::New{
                            ui.horizontal(|ui|{ui.label("名称");ui.text_edit_singleline(&mut s.name);});
                        }else{
                            ui.horizontal(|ui|{ui.label("写入方式");modes(ui,&mut s.mode,30.);});
                        }
                    }
                    Dialog::Launcher=>launcher(ui,s),
                    Dialog::Channel(c)=>{
                        ui.horizontal(|ui|{ui.label("名称");ui.text_edit_singleline(&mut c.name);});
                        ui.horizontal_wrapped(|ui|{
                            ui.label("指示区域");
                            if !c.selection_layer{ui.selectable_value(&mut c.display,Display::Masked,"被蒙版区域");}
                            ui.selectable_value(&mut c.display,Display::Selected,"所选区域");
                            if !c.selection_layer{ui.selectable_value(&mut c.display,Display::Spot,"专色");}
                        });
                        if c.display!=Display::Spot&&ui.checkbox(&mut c.selection_layer,"作为选区图层").changed()&&c.selection_layer{
                            c.display=Display::Selected;
                        }
                        ui.horizontal(|ui|{ui.label("颜色");ui.color_edit_button_srgb(&mut c.color);});
                        widgets::fraction(ui,if c.display==Display::Spot{"密度"}else{"不透明度"},&mut c.opacity);
                    }
                    Dialog::Remove(c)=>{ui.label(format!("从本工程中删除「{}」？可在历史记录中撤销。",c.name));}
                    Dialog::Math(code)=>s.calculator.show(ui,*code,doc,rows),
                    Dialog::Options=>options(ui,options_state),
                    Dialog::Quick=>{
                        ui.horizontal(|ui|{
                            ui.label("指示区域");ui.selectable_value(&mut s.quick_selected,false,"被蒙版区域");ui.selectable_value(&mut s.quick_selected,true,"所选区域");
                        });
                        ui.horizontal(|ui|{ui.label("颜色");ui.color_edit_button_srgb(&mut s.quick_color);});
                        widgets::fraction(ui,"不透明度",&mut s.quick_opacity);
                    }
                }
                ui.add_space(8.);
            });
            ui.separator();
            ui.horizontal(|ui|{
                ui.add_space((ui.available_width()-170.).max(0.));
                if ui.add_sized([76.,31.],egui::Button::new("取消")).clicked(){answer=Some(false);}
                if ui.add_sized([78.,31.],egui::Button::new(if matches!(dialog,Dialog::Remove(_)){"删除"}else{"确定"}).fill(ui.visuals().selection.bg_fill)).clicked(){answer=Some(true);}
            });
        });
        if response.should_close(){answer=Some(false);}
        else if !ctx.wants_keyboard_input()&&ctx.input(|i|i.key_pressed(egui::Key::Enter)){answer=Some(true);}
        match answer{
            Some(false)=>self.selections.revert_options(),
            Some(true)=>{
                self.selections.backup=None;
                if let Err(e)=self.confirm_dialog(dialog){self.message=e;}
            }
            None=>self.selections.dialog=Some(dialog),
        }
    }
    fn confirm_dialog(&mut self,dialog:Dialog)->Result<(),String>{
        let s=&self.selections.settings;
        match dialog{
            Dialog::Modify(kind)=>{
                let (amount,keep,corner)=(s.amount,s.keep,s.corner);
                let title=Dialog::Modify(kind).title();
                let action=self.action_morph(title,kind,amount,keep,corner);
                self.select_recorded(title,action,move|d,_,w|{
                    let old=d.selection.as_ref().ok_or("请先建立选区")?;
                    let new=mask::modify(old,kind,amount,keep,corner,w)?;
                    Ok(Answer::Selection(new.bounds().is_some().then_some(new)))
                });
            }
            Dialog::Transform=>{
                let mut t=s.transform;
                let action=self.action_move_selection(t,true);
                self.select_recorded("变换选区",action,move|d,_,w|{
                    let m=d.selection.as_ref().ok_or("请先建立选区")?;
                    let [a,b,c,e]=m.bounds().ok_or("选区为空")?;
                    t.center=[(a+c) as f32*0.5,(b+e) as f32*0.5];
                    let new=mask::transform(m,t,w)?;
                    Ok(Answer::Selection(Some(new)))
                });
            }
            Dialog::Load=>{
                let (input,mode)=(s.input,s.mode);
                if s.previous{
                    let mut old=self.shell.last_selection.clone().ok_or("没有可载入的上一选区")?;
                    self.select_job("载入上一选区",move|d,_,w|{
                        if old.size()!=d.dimensions(){return Err("上一选区的尺寸与当前画布不同".into());}
                        if input.invert{w.reserve(old.bytes())?;old.invert();}
                        Ok(Answer::Selection(Some(mask::combine(d.selection.as_ref(),&old,mode,w)?)))
                    });
                }else{self.load_source(input,mode);}
            }
            Dialog::Save=>{
                let dest=s.save.clone();
                let name=s.name.trim().to_owned();
                let mode=s.mode;
                let target=match dest{
                    Destination::New=>None,Destination::Extra(index)=>Some(Source::Channel(index)),Destination::Layer(id)=>Some(Source::Mask(id)),
                };
                let action=self.action_save_selection(target,&name,mode);
                self.select_recorded("存储选区",action,move|d,_,w|{
                    let active=d.selection.as_ref().ok_or("请先建立选区")?;
                    let mut next=d.clone();
                    match dest{
                        Destination::New=>{mask::add_channel(&mut next,Channel::new(name),mask::channel_tiles(active,w)?)?;}
                        Destination::Extra(index)=>{
                            let c=mask::channels(d)?.into_iter().find(|c|c.plane==index).ok_or("通道不存在")?;
                            let old=mask::extract(d,Input::new(Source::Channel(index),Component::Alpha),false,w)?;
                            let v=mask::combine(Some(&old),active,mode,w.reserve(old.bytes())?)?;
                            mask::set_pixels(&mut next,&c.id,mask::channel_tiles(&v,w.reserve(old.bytes()+v.bytes())?)?)?;
                        }
                        Destination::Layer(id)=>{
                            if !d.editable(id){return Err("请先解除图层锁定".into());}
                            let layer=next.layers.iter_mut().find(|l|l.id==id).ok_or("找不到图层")?;
                            let value=if layer.mask.is_some()&&mode!=Mode::Replace{
                                let old=mask::extract(d,Input::new(Source::Mask(id),Component::Alpha),false,w)?;
                                mask::combine(Some(&old),active,mode,w.reserve(old.bytes())?)?
                            }else{active.clone()};
                            w.reserve(value.bytes()*5)?;value.install_mask(layer);
                        }
                    }
                    Ok(Answer::Document(Box::new(next),None))
                });
            }
            Dialog::Channel(c)=>{
                if c.id.is_empty(){self.new_extra(c,false,false);}
                else{self.editor.edit("通道选项",|d|mask::patch_channel(d,&c))?;}
            }
            Dialog::Remove(c)=>self.editor.edit("删除通道",|d|mask::remove_channel(d,&c.id))?,
            Dialog::Math(code)=>self.calculate_channels(code,s.calculator.clone()),
            Dialog::Quick=>self.selections.overlay.invalidate(),
            Dialog::Options|Dialog::Launcher=>{}
        }
        Ok(())
    }
}
