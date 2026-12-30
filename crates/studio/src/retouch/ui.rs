use super::*;

pub(super) fn blend(ui:&mut Ui,mode:&mut Blend,overlay:bool){
    let choices:&[Blend]=if overlay{
        &[Blend::Normal,Blend::Difference,Blend::Multiply,Blend::Screen,Blend::Darken,Blend::Lighten]
    }else{Blend::ALL};
    egui::ComboBox::from_id_salt(("rt-mode",overlay)).width(91.).selected_text(mode.name()).show_ui(ui,|ui|{
        for &b in choices{ui.selectable_value(mode,b,b.name());}
    });
}
pub(super) fn range(ui:&mut Ui,r:&mut Range){
    egui::ComboBox::from_id_salt("rt-source").width(123.).selected_text(r.name()).show_ui(ui,|ui|{
        for v in [Range::Current,Range::Below,Range::All]{ui.selectable_value(r,v,v.name());}
    });
}
pub(super) fn number(ui:&mut Ui,title:&str,value:&mut f32,min:f32,max:f32,unit:&str){
    ui.label(title);ui.add(egui::DragValue::new(value).speed(0.5).range(min..=max).max_decimals(1).suffix(unit));
}
fn align(ui:&mut Ui,s:&mut Sources){
    if ui.checkbox(&mut s.aligned,"对齐").changed()&&!s.aligned&&let Some(a)=&mut s.slots[s.index]{a.destination=None;}
}
pub(super) fn brush(ui:&mut Ui,tip:&mut Tip,kind:Kind){
    ui.menu_button(if tip.current{"当前笔刷"}else{"笔尖"},|ui|{
        ui.set_width(236.);
        if kind.stamp() && ui.checkbox(&mut tip.current,"使用当前画笔的笔尖和动态").changed(){
            tip.linked_size=None;tip.linked_hardness=None;
        }
        ui.add_enabled_ui(!tip.current,|ui|{
            ui.horizontal(|ui|number(ui,"直径",&mut tip.diameter,1.,1200.," px"));
            ui.horizontal(|ui|number(ui,"硬度",&mut tip.hardness,0.,100.,"%"));
            ui.horizontal(|ui|number(ui,"间距",&mut tip.spacing,1.,300.,"%"));
            ui.horizontal(|ui|number(ui,"圆度",&mut tip.ratio,1.,100.,"%"));
            ui.horizontal(|ui|number(ui,"角度",&mut tip.angle,-180.,180.,"°"));
            ui.checkbox(&mut tip.pressure,"压感控制大小");
            ui.checkbox(&mut tip.fade,"压感控制不透明度");
        });
        ui.horizontal(|ui|number(ui,"流量",&mut tip.flow,1.,100.,"%"));
    });
    if !tip.current{number(ui,"大小",&mut tip.diameter,1.,1200.," px");}
}
impl Desk{
    pub fn retouch_options(&mut self,ui:&mut Ui){
        let Some(code)=self.input.extra.filter(|c|Self::retouch_tool(*c))else{return};
        if code==281{self.patch_options(ui);return}
        if code==279||code==280{self.healing_options(ui,code);return}
        let Some(kind)=Kind::command(code)else{return};
        let mobile=self.android||self.shell.active_layout!=crate::shell::Mode::Desktop;
        let side=if mobile{37.}else{26.};
        let mut open=false;let mut pick=false;
        ui.scope(|ui|{
            if mobile{ui.spacing_mut().interact_size.y=side;}
            let rt=&mut self.retouch;
            let tip=&mut rt.tips[tip_index(code)];
            if kind==Kind::Clone{
                open=icon(ui,Icon::SlidersHorizontal,"仿制源",rt.source_dialog.is_some(),side).clicked();
                if icon(ui,Icon::Pipette,"在画布上点按取样，也可按住 Alt 点按",rt.sources.pick,side).clicked(){rt.sources.pick=!rt.sources.pick;}
            }
            if kind==Kind::Pattern{pick=icon(ui,Icon::Image,"选择图案",false,side).clicked();}
            brush(ui,tip,kind);
            if !kind.stamp(){number(ui,if matches!(kind,Kind::Dodge|Kind::Burn){"曝光度"}else{"强度"},&mut tip.amount,0.,100.,"%");}
            if kind.stamp(){blend(ui,&mut rt.blend,false);}
            number(ui,"不透明度",&mut tip.opacity,1.,100.,"%");
            if kind.stamp(){number(ui,"流量",&mut tip.flow,1.,100.,"%");}
            match kind{
                Kind::Clone=>{
                    let s=&mut rt.sources;align(ui,s);range(ui,&mut s.range);
                    ui.checkbox(&mut s.ignore,"忽略调整层");
                    ui.checkbox(&mut s.freeze,"冻结取样");
                }
                Kind::Pattern=>{
                    let t=&mut rt.pattern;
                    ui.label("缩放");ui.add(egui::DragValue::new(&mut t.scale).range(1.0..=1600.).suffix("%"));
                    ui.label("角度");ui.add(egui::DragValue::new(&mut t.angle).range(-180.0..=180.).suffix("°"));
                    ui.checkbox(&mut t.aligned,"对齐");ui.checkbox(&mut t.smooth,"平滑");ui.checkbox(&mut t.impression,"印象派");
                }
                _=>{ui.checkbox(&mut tip.pressure,"压感");}
            }
        });
        if open{self.retouch_command(296);}
        if pick{self.pick_pattern();}
    }
}
fn dimensions(ui:&mut Ui,a:&mut Anchor){
    let m=&mut a.mapping;
    ui.horizontal_wrapped(|ui|{
        ui.label("位移");
        for (k,label) in ["X","Y"].into_iter().enumerate(){
            ui.label(label);ui.add(egui::DragValue::new(&mut m.offset[k]).range(-65536.0..=65536.).speed(0.5).suffix(" px"));
        }
    });
    ui.horizontal_wrapped(|ui|{
        for (k,label) in ["宽度","高度"].into_iter().enumerate(){
            let mut v=m.scale[k]*100.;
            ui.label(label);
            if ui.add(egui::DragValue::new(&mut v).speed(0.5).range(1.0..=1600.).suffix("%")).changed(){
                if a.linked{m.scale[1-k]=(m.scale[1-k]*v*0.01/m.scale[k]).clamp(0.01,16.);}
                m.scale[k]=v*0.01;
            }
        }
        ui.checkbox(&mut a.linked,"保持比例");
    });
    ui.horizontal_wrapped(|ui|{
        ui.label("旋转");ui.add(egui::DragValue::new(&mut m.angle).speed(0.25).range(-360.0..=360.).suffix("°"));
        ui.checkbox(&mut m.flip[0],"水平翻转");ui.checkbox(&mut m.flip[1],"垂直翻转");
        if ui.button("复位变换").clicked(){*m=Map::default();a.linked=true;}
    });
}
fn body(ui:&mut Ui,d:&Desk,s:&mut Sources,pick:&mut bool)->Result<(),String>{
    ui.horizontal_wrapped(|ui|{
        for i in 0..5{
            let name=format!("{} {}",if s.slots[i].is_some(){"●"}else{"○"},i+1);
            ui.selectable_value(&mut s.index,i,name);
        }
        if ui.button("取样").on_hover_text("关闭面板，在画布上点按选择来源").clicked(){*pick=true;}
        if icon(ui,Icon::Trash2,"清除当前来源",false,29.).clicked(){s.slots[s.index]=None;}
        if ui.button("清除全部").clicked(){s.slots=Default::default();}
    });
    let mut pin=false;
    if let Some(a)=&s.slots[s.index]{
        ui.horizontal_wrapped(|ui|{
            ui.strong(&a.name);ui.small(format!("X {:.1}  Y {:.1}",a.point[0],a.point[1]));
            if a.fixed.is_some(){ui.label("已固定");}
            else{pin=ui.button("固定此源").clicked();}
            if a.mask{ui.small("蒙版");}
        });
    }else{ui.weak("此槽位尚未取样。可按住 Alt 点按画布设置来源。");}
    if pin{
        let a=s.active().unwrap();
        let frozen=Reference::from_doc(d.editor.doc(),a.layer,a.mask,s.range,s.ignore)?;
        let total=s.slots.iter().flatten().filter_map(|q|q.fixed.as_ref()).fold(frozen.bytes(),|n,r|n.saturating_add(r.bytes()));
        if total>d.resources.limits.bytes()/3{return Err("固定仿制源已达到可用内存上限".into())}
        s.slots[s.index].as_mut().unwrap().fixed=Some(frozen);
    }
    ui.separator();
    ui.horizontal_wrapped(|ui|{ui.label("取样");range(ui,&mut s.range);align(ui,s);ui.checkbox(&mut s.freeze,"冻结下次取样");});
    ui.checkbox(&mut s.ignore,"取样时忽略调整图层");
    ui.separator();
    if let Some(a)=&mut s.slots[s.index]{dimensions(ui,a);}
    ui.separator();
    ui.horizontal_wrapped(|ui|{
        ui.checkbox(&mut s.show,"显示叠加");ui.checkbox(&mut s.clip,"剪切到笔尖");ui.checkbox(&mut s.hide,"绘制时隐藏");
    });
    ui.horizontal_wrapped(|ui|{
        number(ui,"不透明度",&mut s.opacity,0.,100.,"%");blend(ui,&mut s.overlay,true);ui.checkbox(&mut s.invert,"反相");
    });
    Ok(())
}
impl Desk{
    pub fn retouch_windows(&mut self,ctx:&Context){
        if self.retouch.plane.is_some(){self.plane_window(ctx);return}
        if self.retouch.lab.is_some(){self.repair_lab_window(ctx);return}
        if self.retouch.patch.modal(){self.patch_window(ctx);return}
        let Some(mut s)=self.retouch.source_dialog.take()else{return};
        let mobile=self.android||self.shell.active_layout!=crate::shell::Mode::Desktop;
        let mut close=false;let mut apply=false;let mut pick=false;
        let response=egui::Modal::new("retouch-sources".into()).show(ctx,|ui|{
            ui.set_width((ctx.screen_rect().width()-42.).clamp(207.,466.));
            if mobile{ui.spacing_mut().interact_size.y=34.;}
            ui.horizontal(|ui|{
                ui.heading("仿制源");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    close=icon(ui,Icon::X,"取消",false,30.).clicked();
                });
            });
            ui.separator();
            egui::ScrollArea::vertical().max_height((ctx.screen_rect().height()-166.).max(68.)).show(ui,|ui|{
                if let Err(e)=body(ui,self,&mut s,&mut pick){self.message=e;}
            });
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                if ui.button("恢复默认").clicked(){let old=std::mem::take(&mut s);s.index=old.index;s.slots=old.slots;}
                if ui.button("取消").clicked(){close=true}
                if ui.button("确定").clicked(){apply=true}
            });
        });
        if close||response.should_close(){return}
        if pick||apply{
            s.pick=pick;self.retouch.sources=s;
            self.retouch.overlay=Default::default();
            if pick{
                let id=if self.input.extra==Some(280){280}else{275};
                self.selection_tool_reset();self.input.clear_tools();self.input.extra=Some(id);
                self.message="点按画布选取仿制源".into();
            }
        }else{self.retouch.source_dialog=Some(s)}
    }
}
