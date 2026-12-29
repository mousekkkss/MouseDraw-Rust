use super::*;
use text::{Baseline,Caps,Flow,Latin,VerticalAlign,Align,Justify,Envelope,Axis,PathMode,TextPath};

#[derive(Default)]
pub(super) struct Controls{
    pub scope:library::Scope,
    pub name:String,
    query:String,
    font_name:String,
    ruby:String,
    ratio:f32,
    ruby_range:Option<Range>,
    chosen:usize,
    pub selection:Option<Range>,
    pub notice:String,
}
fn section(ui:&mut Ui,label:&str){ui.add_space(2.);ui.separator();ui.strong(label);}
fn toggle<T:Copy+PartialEq>(ui:&mut Ui,label:&str,var:&mut T,values:&[(T,&str)]){
    ui.horizontal_wrapped(|ui|{
        ui.label(label);
        for &(v,caption) in values{ui.selectable_value(var,v,caption);}
    });
}
fn slider(ui:&mut Ui,label:&str,value:&mut f32,lo:f32,hi:f32,unit:&str){
    let width=ui.available_width().max(118.);
    let (rect,_)=ui.allocate_exact_size(vec2(width,28.),Sense::hover());
    widgets::control(ui,rect,label,value,(lo,hi),unit,false);
    *value=value.clamp(lo,hi);
}
fn degrees(ui:&mut Ui,label:&str,value:&mut f32,lo:f32,hi:f32){
    let mut rad=value.to_radians();
    let (rect,_)=ui.allocate_exact_size(vec2(ui.available_width(),28.),Sense::hover());
    if widgets::control(ui,rect,label,&mut rad,(lo.to_radians(),hi.to_radians()),"°",false).changed(){
        *value=rad.to_degrees().clamp(lo,hi);
    }
}
fn number(ui:&mut Ui,label:&str,value:&mut f32,lo:f32,hi:f32){
    ui.label(label);
    ui.add(egui::DragValue::new(value).range(lo..=hi).speed(0.5).max_decimals(1).suffix(" px"));
}
fn color(ui:&mut Ui,value:&mut String,title:&str){
    let mut col=text::rgb(value).unwrap_or([0;3]);
    if ui.color_edit_button_srgb(&mut col).on_hover_text(title).changed(){*value=text::hex(col);}
}
impl Controls{
    pub fn show(&mut self,d:&mut Desk,ui:&mut Ui,s:&mut Spec,range:Range,tab:&mut usize,fixed:bool,paths:&[preview::Curve],catalog:&mut library::Library){
        ui.spacing_mut().item_spacing=vec2(6.,if ui.max_rect().width()>350.{10.}else{7.});
        ui.spacing_mut().interact_size.y=27.;
        match *tab{
            0=>self.character(ui,s,range,tab,catalog),
            1=>self.paragraph(ui,s,range),
            2=>self.pose(ui,s,fixed),
            3=>self.path(ui,s,paths),
            4=>catalog.styles_ui(d,ui,s,range,&mut self.scope,&mut self.name),
            _=>catalog.fonts_ui(d,ui,s,range,&mut self.query),
        }
        if !self.notice.is_empty(){ui.colored_label(ui.visuals().error_fg_color,&self.notice);}
    }
    fn character(&mut self,ui:&mut Ui,s:&mut Spec,r:Range,tab:&mut usize,catalog:&library::Library){
        let old=s.selected_character(r);let before=s.selected_paragraph(r);
        let mut c=old.clone();let mut paragraph=before.clone();
        ui.horizontal(|ui|{
            let label=catalog.name(&c.font).chars().take(15).collect::<String>();
            egui::ComboBox::from_id_salt("font-family").width((ui.available_width()-128.).max(78.))
                .selected_text(label).show_ui(ui,|ui|{
                    ui.selectable_value(&mut c.font,"sans-serif".into(),"默认黑体");
                    ui.selectable_value(&mut c.font,"monospace".into(),"等宽");
                    for f in catalog.files.iter().take(160){
                        ui.selectable_value(&mut c.font,f.key.clone(),&f.name);
                    }
                    if catalog.files.len()>160&&ui.button("显示全部字体…").clicked(){*tab=5;}
                });
            color(ui,&mut c.color,"文字颜色");
            if ui.button("管理字体").clicked(){*tab=5;}
        });
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut c.weight,"粗体");
            ui.checkbox(&mut c.italic,"斜体");
            ui.checkbox(&mut c.underline,"下划线");
            ui.checkbox(&mut c.strike,"删除线");
        });
        let max=c.size.ceil().max(700.);
        slider(ui,"字号",&mut c.size,1.,max,"px");
        let max=c.tracking.max(1000.);
        slider(ui,"字距",&mut c.tracking,-1000.,max,"");
        slider(ui,"行距",&mut paragraph.spacing,0.1,10.,"");
        slider(ui,"不透明度",&mut c.opacity,0.,1.,"%");
        ui.horizontal(|ui|{
            let width=(ui.available_width()-44.).max(120.);
            let (rect,_)=ui.allocate_exact_size(vec2(width,28.),Sense::hover());
            let max=c.stroke.max(70.);
            widgets::control(ui,rect,"描边",&mut c.stroke,(0.,max),"px",false);
            c.stroke=c.stroke.clamp(0.,512.);
            color(ui,&mut c.outline,"描边色");
        });
        section(ui,"字形");
        toggle(ui,"上下标",&mut c.baseline,&[(Baseline::Normal,"常规"),(Baseline::Super,"上标"),(Baseline::Sub,"下标")]);
        toggle(ui,"大小写",&mut c.caps,&[(Caps::None,"原始大小写"),(Caps::All,"全部大写"),(Caps::Small,"小型大写")]);
        let limit=c.size.max(180.).max(c.shift.abs());
        slider(ui,"基线位移",&mut c.shift,-limit,limit,"px");
        let max=c.stretch_x.max(3.);
        slider(ui,"字符宽度",&mut c.stretch_x,0.03,max,"%");
        let max=c.stretch_y.max(3.);
        slider(ui,"字符高度",&mut c.stretch_y,0.03,max,"%");
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut c.kerning,"自动字偶距");
            ui.checkbox(&mut c.no_break,"禁止断行");
        });
        ui.small("字距以千分之一字号计，行距以字号倍数计。选取部分文字后可单独调整。");
        ui.horizontal_wrapped(|ui|{
            ui.add(egui::TextEdit::singleline(&mut self.font_name).hint_text("输入已读取的字体名称…").char_limit(120)
                .desired_width((ui.available_width()-80.).max(90.)));
            if ui.button("使用").clicked(){
                let name=self.font_name.trim();
                if let Some(record)=catalog.files.iter().find(|f|f.name.eq_ignore_ascii_case(name)||f.key.eq_ignore_ascii_case(name)){
                    c.font=record.key.clone();self.notice.clear();
                }else{self.notice="请先在字体页读取本机字体，或导入所需字体。".into();}
            }
        });
        if c!=old{s.set_character(r,CharacterPatch::between(&old,&c));}
        if paragraph!=before{s.set_paragraph(r,ParagraphPatch::between(&before,&paragraph));}
    }
    fn paragraph(&mut self,ui:&mut Ui,s:&mut Spec,r:Range){
        let old=s.selected_paragraph(r);let mut p=old.clone();
        toggle(ui,"排版方向",&mut s.vertical,&[(false,"横排"),(true,"竖排")]);
        if s.vertical{
            toggle(ui,"列顺序",&mut s.flow,&[(Flow::Rtl,"从右向左"),(Flow::Ltr,"从左向右")]);
            toggle(ui,"竖排西文",&mut s.latin,&[(Latin::Rotate,"旋转"),(Latin::Upright,"直立"),(Latin::Pair,"两位数字并排")]);
        }
        if p.align==Align::Start{p.align=Align::Left;}
        if p.align==Align::End{p.align=Align::Right;}
        let align=p.align;
        toggle(ui,"对齐",&mut p.align,&[(Align::Left,"起始"),(Align::Center,"居中"),(Align::Right,"结束")]);
        if align==p.align{p.align=old.align;}
        toggle(ui,"两端对齐",&mut p.justify,&[(Justify::None,"关闭"),(Justify::ExceptLast,"末行除外"),(Justify::All,"全部")]);
        section(ui,"文字框");
        ui.horizontal_wrapped(|ui|{
            number(ui,"宽",&mut s.box_width,0.,65536.);
            number(ui,"高",&mut s.box_height,0.,65536.);
            if ui.button("自动").clicked(){s.box_width=0.;s.box_height=0.;}
        });
        toggle(ui,"框内位置",&mut s.valign,&[(VerticalAlign::Top,"起始"),(VerticalAlign::Center,"居中"),(VerticalAlign::Bottom,"末尾")]);
        ui.checkbox(&mut s.clip_box,"裁去框外内容");
        ui.small("尺寸为 0 时随内容变化。拖动预览右侧或下侧圆点可以改变框宽或框高。");
        self.readings(ui,s,r);
        section(ui,"行距与缩进");
        slider(ui,"行距",&mut p.spacing,0.1,10.,"");
        for (label,value,lo) in [
            ("首行",&mut p.first_indent,-8192.),("起始边",&mut p.start_indent,0.),
            ("结束边",&mut p.end_indent,0.),("段前",&mut p.before,0.),("段后",&mut p.after,0.),
        ]{
            ui.horizontal(|ui|{
                let range=if lo<0.{(-500f32).min(*value)}else{0.}..=500f32.max(*value);
                ui.add_sized([57.,26.],egui::Label::new(label));
                ui.spacing_mut().slider_width=(ui.available_width()-80.).max(65.);
                ui.add(egui::Slider::new(value,range).show_value(false).step_by(0.5));
                ui.add(egui::DragValue::new(value).range(lo..=8192.).suffix(" px").speed(1.).max_decimals(1));
            });
        }
        if p!=old{s.set_paragraph(r,ParagraphPatch::between(&old,&p));}
    }
    fn readings(&mut self,ui:&mut Ui,s:&mut Spec,r:Range){
        section(ui,"注音与旁注");
        let found=s.ruby.iter().find(|entry|entry.start==r.start&&entry.end==r.end);
        let exists=found.is_some();
        if self.ruby_range!=Some(r){
            self.ruby_range=Some(r);
            self.ratio=found.map_or(0.46,|v|v.size);
            self.ruby=found.map_or_else(String::new,|v|v.text.clone());
        }
        let slice=r.slice(&s.value);
        let enabled=!slice.trim().is_empty()&&!slice.contains('\n');
        let mut save=false;let mut remove=false;
        ui.horizontal_wrapped(|ui|{
            let field=egui::TextEdit::singleline(&mut self.ruby).desired_width((ui.available_width()-132.).max(90.))
                .char_limit(128).hint_text(if enabled{"输入注音"}else{"先选取同一段中的文字"});
            let response=ui.add_enabled(enabled,field);
            let apply=enabled&&!self.ruby.trim().is_empty();
            if response.lost_focus()&&apply&&ui.input(|i|i.key_pressed(Key::Enter)){save=true;}
            if ui.add_enabled(apply,egui::Button::new(if exists{"更新注音"}else{"添加注音"})).clicked(){save=true;}
            if exists&&widgets::icon(ui,Icon::Eraser,"移除所选注音",false,27.).clicked(){remove=true;}
        });
        slider(ui,"注音大小",&mut self.ratio,0.15,1.,"%");
        if save||remove{
            s.set_ruby(r,if remove{""}else{&self.ruby},self.ratio);
            self.ruby_range=None;
        }
        if !s.ruby.is_empty(){
            ui.horizontal_wrapped(|ui|{
                for entry in &s.ruby{
                    let area=Range::new(entry.start,entry.end);
                    let label=format!("{} · {}",area.slice(&s.value).chars().take(18).collect::<String>(),entry.text);
                    if ui.small_button(label).clicked(){self.selection=Some(area);}
                }
            });
        }
    }
    fn pose(&mut self,ui:&mut Ui,t:&mut Spec,fixed:bool){
        ui.add_enabled_ui(!fixed,|ui|{
            ui.horizontal_wrapped(|ui|{
                number(ui,"X",&mut t.x,-1e7,1e7);
                number(ui,"Y",&mut t.y,-1e7,1e7);
            });
            let before=t.pose();let mut pose=before;
            ui.horizontal_wrapped(|ui|{
                if widgets::icon(ui,Icon::RotateCcw,"向左旋转 90°",false,31.).clicked(){pose.angle-=90.;}
                if widgets::icon(ui,Icon::RotateCw,"向右旋转 90°",false,31.).clicked(){pose.angle+=90.;}
                if ui.button("水平翻转").clicked(){pose.sx=-pose.sx;}
                if ui.button("垂直翻转").clicked(){pose.sy=-pose.sy;}
                if ui.button("重置变换").clicked(){t.matrix=[1.,0.,0.,1.];}
            });
            degrees(ui,"旋转",&mut pose.angle,-180.,180.);
            let mut x=pose.sx.abs();let mut y=pose.sy.abs();
            let max=x.max(5.);slider(ui,"横向缩放",&mut x,0.01,max,"%");
            let max=y.max(5.);slider(ui,"纵向缩放",&mut y,0.01,max,"%");
            pose.sx=x*pose.sx.signum();pose.sy=y*pose.sy.signum();
            degrees(ui,"倾斜",&mut pose.shear,-80.,80.);
            if pose!=before{t.matrix=pose.matrix();}
        });
        if fixed{ui.small("图层位置已锁定。");}
        section(ui,"文字变形");
        egui::ComboBox::from_id_salt("shape-choice").selected_text(t.warp.style.label()).width(ui.available_width()).show_ui(ui,|ui|{
            for kind in Envelope::ALL{ui.selectable_value(&mut t.warp.style,kind,kind.label());}
        });
        if t.warp.style!=Envelope::None{
            toggle(ui,"变形轴",&mut t.warp.axis,&[(Axis::Horizontal,"水平"),(Axis::Vertical,"垂直")]);
            slider(ui,"弯曲",&mut t.warp.bend,-1.,1.,"%");
            slider(ui,"水平扭曲",&mut t.warp.horizontal,-1.,1.,"%");
            slider(ui,"垂直扭曲",&mut t.warp.vertical,-1.,1.,"%");
            if ui.button("清除文字变形").clicked(){t.warp=Default::default();}
        }
        ui.small("拖动预览四角可缩放，拖动上方蓝点可旋转。按住 Shift 以 15° 为步长旋转。");
    }
    fn path(&mut self,ui:&mut Ui,t:&mut Spec,paths:&[preview::Curve]){
        ui.horizontal_wrapped(|ui|{
            let mode=t.path.as_ref().map(|p|p.mode);
            if ui.selectable_label(mode.is_none(),"关闭路径").clicked(){t.path=None;}
            if ui.selectable_label(mode==Some(PathMode::Curve),"弧线").clicked(){t.path=Some(TextPath::new(t.character.size,false));}
            if ui.selectable_label(mode==Some(PathMode::Ellipse),"椭圆").clicked(){t.path=Some(TextPath::new(t.character.size,true));}
        });
        if !paths.is_empty(){
            section(ui,"工程路径");
            self.chosen=self.chosen.min(paths.len()-1);
            egui::ComboBox::from_id_salt("path-choice").selected_text(paths[self.chosen].name.chars().take(24).collect::<String>())
                .width(ui.available_width()).show_ui(ui,|ui|{
                    for (i,path) in paths.iter().enumerate(){ui.selectable_value(&mut self.chosen,i,&path.name);}
                });
            if ui.button("沿路径排列").clicked(){
                match paths[self.chosen].snapshot(t){
                    Ok(path)=>{t.path=Some(path);self.notice.clear();}
                    Err(e)=>self.notice=e,
                }
            }
            ui.small("仅复制当前轮廓。编辑原路径不会改变已经排版的文字。");
        }
        if let Some(path)=&mut t.path{
            section(ui,"路径文字");
            if path.mode==PathMode::Snapshot{ui.label(&path.name);}else{
                ui.horizontal_wrapped(|ui|{
                    number(ui,"宽",&mut path.width,1.,65536.);
                    number(ui,"高",&mut path.height,if path.mode==PathMode::Ellipse{1.}else{-65536.},65536.);
                });
            }
            slider(ui,"起点",&mut path.start,0.,1.,"%");
            ui.horizontal(|ui|{number(ui,"基线偏移",&mut path.offset,-65536.,65536.);});
            ui.checkbox(&mut path.reverse,"反向");
            ui.checkbox(&mut path.fit,"伸缩填满");
        }
        ui.small("拖动绿色圆点移动排字起点，手动换行沿平行路径继续。曲率较大时可减小字号或放大轮廓。");
    }
}
