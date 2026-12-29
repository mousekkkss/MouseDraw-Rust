//! Parameter controls use the same values as the compositor. Percentages
//! are presentation units only. Numeric colour fields retain all 16 bits.
use super::*;
use fx::{Paint,Pattern,Kind::*};
use jobs::Asset;
use crate::workbench;
#[derive(Default)]
pub(super) struct Controls{
    pub band:fx::Band,pub split:bool,pub handle:Option<curves::Handle>,
    pub assets:Vec<Asset>,node:curves::CurveState,shape:curves::CurveState,gradient:ramp::Editor,
}
pub(super) enum Action{Asset(bool),Pattern(crate::fills::Pattern),Layer}
fn choice<T:Copy+PartialEq>(ui:&mut Ui,title:&str,value:&mut T,items:&[T],name:fn(T)->&'static str){
    ui.horizontal(|ui|{
        chrome::prefix(ui,title,if title.chars().count()>5{91.}else{69.},ui.spacing().interact_size.y);
        egui::ComboBox::from_id_salt(title).width((ui.available_width()-2.).max(78.)).selected_text(name(*value)).show_ui(ui,|ui|{
            for &item in items{ui.selectable_value(value,item,name(item));}
        });
    });
}
fn pair(ui:&mut Ui,title:&str,value:&mut bool,labels:&[&str;2]){
    let height=ui.spacing().interact_size.y+4.;
    let (r,_)=ui.allocate_exact_size(vec2(ui.available_width(),height),Sense::hover());
    let color=Chrome::from_visuals(ui.visuals()).sub;
    ui.painter().text(r.left_center(),Align2::LEFT_CENTER,title,FontId::proportional(12.5),color);
    let tabs=Rect::from_min_max(r.left_top()+vec2(76.,0.),r.right_bottom());
    *value=workbench::tabs(ui,tabs,labels,usize::from(*value))==1;
}
fn slide(ui:&mut Ui,title:&str,v:&mut f64,lo:f64,hi:f64,scale:f64,suffix:&str){
    let unit=suffix.trim();
    let factor=if unit=="°"{std::f64::consts::PI/180.}else if unit=="%"{0.01}else{1.};
    let mut slider=(*v*scale*factor)as f32;
    let (a,b)=((lo*factor)as f32,(hi*factor)as f32);
    let changed=if b>a{
        if ui.spacing().interact_size.y>40.{
            let (rect,_)=ui.allocate_exact_size(vec2(ui.available_width(),47.),Sense::hover());
            crate::widgets::control(ui,rect,title,&mut slider,(a,b),unit,false).changed()
        }else{workbench::slider(ui,title,&mut slider,a,b,unit).changed()}
    }else{false};
    if changed{*v=(f64::from(slider)/(scale*factor)).clamp(lo/scale,hi/scale);}
}
fn percent(ui:&mut Ui,title:&str,v:&mut f64){slide(ui,title,v,0.,100.,100.,"%")}
fn number(ui:&mut Ui,title:&str,v:&mut f64,lo:f64,hi:f64){slide(ui,title,v,lo,hi,1.,"px")}
fn degrees(ui:&mut Ui,title:&str,v:&mut f64){slide(ui,title,v,-360.,360.,1.,"°")}
fn size(ui:&mut Ui,p:&mut Step){
    let min=if matches!(p.kind,Bevel|Stroke|Watercolor){1.}else{0.};
    number(ui,if p.kind==Watercolor{"边缘宽度"}else{"大小"},&mut p.size,min,512.);
}
fn heading(ui:&mut Ui,title:&str){ui.add_space(6.);workbench::divider(ui,title);}
fn color_chip(ui:&mut Ui,rgb:&mut[u16;3],d:&Desk){
    let id=ui.make_persistent_id("color-chip");
    let mut low=rgb.map(|v|((v as u32+128)/257)as u8);
    let mut hex=if ui.memory(|m|m.has_focus(id)){ui.data_mut(|s|s.get_temp::<String>(id)).unwrap_or_else(||fx::hex(*rgb))}
        else{fx::hex(*rgb)};
    let swatch=ui.color_edit_button_srgb(&mut low);
    if swatch.changed(){*rgb=low.map(|v|v as u16*257);hex=fx::hex(*rgb);}
    swatch.context_menu(|ui|{
        if ui.button("采用前景色").clicked(){*rgb=d.color.map(|v|v as u16*257);ui.close_menu();}
        if ui.button("采用背景色").clicked(){*rgb=d.background.map(|v|v as u16*257);ui.close_menu();}
    });
    let typed=ui.add(egui::TextEdit::singleline(&mut hex).id(id).char_limit(7).desired_width(71.));
    if typed.changed(){
        let normalized=format!("#{}",hex.trim().trim_start_matches('#'));
        if let Some(v)=fx::words(&normalized,None){*rgb=v;}
        ui.data_mut(|s|s.insert_temp(id,hex));
    }
}
fn color(ui:&mut Ui,title:&str,p:&mut Step,second:bool,d:&Desk){
    let mut rgb=p.color_words(second);
    ui.push_id(title,|ui|ui.horizontal_wrapped(|ui|{
        chrome::prefix(ui,title,73.,ui.spacing().interact_size.y);
        color_chip(ui,&mut rgb,d);
        if ui.available_width()>113.{
            if ui.button("前景").clicked(){rgb=d.color.map(|v|v as u16*257)}
            if ui.button("背景").clicked(){rgb=d.background.map(|v|v as u16*257)}
        }
    }));
    if rgb!=p.color_words(second){p.set_color(second,rgb);}
}
fn precise_rgb(ui:&mut Ui,p:&mut Step,second:bool){
    let mut words=p.color_words(second);
    ui.horizontal(|ui|{
        let gap=if ui.available_width()<307.{3.}else{6.};
        ui.spacing_mut().item_spacing.x=gap;
        let w=((ui.available_width()-36.-3.*15.-6.*gap)/3.).max(45.);
        chrome::prefix(ui,"16 位",35.,33.);
        for (word,letter)in words.iter_mut().zip(["R","G","B"]){
            chrome::prefix(ui,letter,13.,33.);
            ui.add_sized([w,35.],egui::DragValue::new(word).range(0..=65535).speed(24.));
        }
    });
    if words!=p.color_words(second){p.set_color(second,words);}
}
fn precise_word(ui:&mut Ui,label:&str,word:&mut u16){
    ui.horizontal(|ui|{
        let width=(ui.available_width()*0.33).clamp(65.,106.);
        chrome::prefix(ui,label,(ui.available_width()-width-73.).max(68.),35.);
        ui.add_sized([width,36.],egui::DragValue::new(word).range(0..=65535).speed(27.));
        ui.weak("/ 65535");
    });
}
fn precise_alpha(ui:&mut Ui,label:&str,value:&mut f64){
    let mut word=(*value*65535.).round()as u16;let prev=word;
    precise_word(ui,label,&mut word);
    if word!=prev{*value=f64::from(word)/65535.;}
}
fn precise(ui:&mut Ui,p:&mut Step){
    let both=matches!(p.kind,Bevel|LayerColor)||matches!(p.kind,PatternOverlay|Tone|LineExtract|Expression)&&!p.transparent;
    let color=p.kind!=GradientOverlay&&p.paint!=Paint::Gradient&&!(p.pattern==Pattern::Custom&&matches!(p.paint,Paint::Pattern));
    ui.collapsing(if color{"16 位精确颜色"}else{"16 位精确不透明度"},|ui|{
        if color{
            if both{ui.strong(if p.kind==Bevel{"阴影"}else{"主色"});}
            precise_rgb(ui,p,false);
        }
        precise_alpha(ui,if p.kind==Bevel{"阴影不透明度"}else{"效果不透明度"},&mut p.opacity);
        if both{
            ui.strong(if p.kind==Bevel{"高光"}else{"副色"});precise_rgb(ui,p,true);
            if p.kind==Bevel{precise_alpha(ui,"高光不透明度",&mut p.highlight);}
        }
    });
}
fn angle(ui:&mut Ui,v:&mut f64,global:Option<&mut bool>,altitude:Option<&mut f64>,link:Option<(&mut bool,usize)>){
    let c=Chrome::from_visuals(ui.visuals());
    ui.separator();
    ui.horizontal(|ui|{
        let side=if ui.available_width()<334.{55.}else{68.};
        let (area,response)=ui.allocate_exact_size(Vec2::splat(side),Sense::click_and_drag());
        let center=area.center();let radius=side*0.5-2.;
        if (response.dragged()||response.clicked())&&let Some(p)=response.interact_pointer_pos(){
            let vector=p-center;
            if vector.length_sq()>=9.{let a=(-vector.y).atan2(vector.x).to_degrees();
            *v=if ui.input(|i|i.modifiers.shift){(a/15.).round()as f64*15.}else{a.round()as f64};}
            response.request_focus();
        }
        if response.has_focus(){
            if ui.input(|i|i.key_pressed(Key::ArrowLeft)){*v=(*v+179.).rem_euclid(360.)-180.;}
            if ui.input(|i|i.key_pressed(Key::ArrowRight)){*v=(*v+181.).rem_euclid(360.)-180.;}
        }
        let painter=ui.painter();painter.circle_filled(center,radius,c.field);
        painter.circle_stroke(center,radius,egui::Stroke::new(1.,c.edge));
        for d in [Vec2::X,Vec2::Y]{painter.line_segment([center-d*radius,center+d*radius],egui::Stroke::new(1.,c.edge));}
        let end=center+Vec2::angled((-*v as f32).to_radians())*(radius-4.);
        painter.line_segment([center,end],egui::Stroke::new(2.,c.accent));painter.circle_filled(end,4.,c.accent);
        painter.circle_filled(center,2.5,c.accent);
        ui.add_space(if side>60.{6.}else{1.});
        ui.vertical(|ui|{
            let linked=global.is_some();
            ui.horizontal_wrapped(|ui|{
                ui.spacing_mut().item_spacing.x=5.;
                chrome::prefix(ui,"角度",30.,34.);
                ui.add_sized([53.,34.],egui::DragValue::new(v).speed(1.).range(-360.0..=360.));
                ui.weak("°");
                if let Some(on)=global{chrome::check(ui,on,"使用全局光");}
            });
            if let Some(height)=altitude{slide(ui,"高度",height,0.,90.,1.,"°");}
            if let Some((on,count))=link{chrome::check(ui,on,&format!("联动其他图层和组（{count}）"));}
            if !linked{ui.horizontal(|ui|{
                let w=((ui.available_width()-16.)/5.).max(25.);
                ui.spacing_mut().item_spacing.x=3.;ui.spacing_mut().button_padding=vec2(2.,3.);
                for n in [0,45,90,135,-90]{
                    if ui.add_sized([w,27.],egui::Button::new(format!("{n}°")).selected(*v==n as f64)).clicked(){*v=n as f64;}
                }
            });}
        });
    });
    ui.separator();
}
fn channels(ui:&mut Ui,bits:&mut[bool;3]){
    let c=Chrome::from_visuals(ui.visuals());
    ui.horizontal(|ui|{
        let w=((ui.available_width()-69.-21.)/3.).max(43.);
        let h=ui.spacing().interact_size.y;
        chrome::prefix(ui,"通道",69.,h);
        for (on,(name,dot))in bits.iter_mut().zip([("红 R",C::from_rgb(209,53,58)),("绿 G",C::from_rgb(33,147,102)),("蓝 B",C::from_rgb(50,103,192))]){
            let (r,res)=ui.allocate_exact_size(vec2(w,h),Sense::click());
            if res.clicked(){*on=!*on;}
            ui.painter().rect(r,4.,if res.hovered(){c.hover}else if *on{c.field}else{c.mist},egui::Stroke::new(1.,c.edge),egui::StrokeKind::Inside);
            let center=r.center()-vec2(if *on{6.}else{0.},0.);
            if w>59.{ui.painter().circle_filled(center-vec2(18.,0.),3.6,dot);}
            ui.painter_at(r).text(center,Align2::CENTER_CENTER,name,FontId::proportional(12.),if *on{c.text}else{c.sub});
            if *on{crate::dock::chrome::glyph(ui,Rect::from_center_size(center+vec2(20.,0.),Vec2::splat(12.)),Icon::Check,12.,c.text);}
        }
    });
}
fn phase(ui:&mut Ui,p:&mut Step,pattern:bool){
    if let Some(offset)=&mut p.phase{
        ui.horizontal_wrapped(|ui|{
            ui.label("水平");ui.add(egui::DragValue::new(&mut offset.x).speed(0.15).range(-65536.0..=65536.).suffix(" px"));
            ui.label("垂直");ui.add(egui::DragValue::new(&mut offset.y).speed(0.15).range(-65536.0..=65536.).suffix(" px"));
        });
        if ui.button("以百分比重新定位").clicked(){p.phase=None;p.x=0.;p.y=0.;}
    }else{
        slide(ui,"水平偏移",&mut p.x,-200.,200.,100.,"%");slide(ui,"垂直偏移",&mut p.y,-200.,200.,100.,"%");
        if pattern&&ui.button("以像素为单位重新定位").clicked(){p.phase=Some(fx::Phase::default());p.x=0.;p.y=0.;}
    }
    chrome::check(ui,&mut p.align,"与图层对齐");
}
fn common(ui:&mut Ui,p:&mut Step,d:&Desk,light:bool){
    let bevel=p.kind==Bevel;
    let named=if light{"高光模式"}else if bevel{"阴影模式"}else{"混合模式"};
    let chip=matches!(p.kind,Bevel|DropShadow|InnerShadow|ColorOverlay|Satin|Watercolor)
        ||matches!(p.kind,Stroke|InnerGlow|OuterGlow)&&p.paint==Paint::Solid;
    let mut rgb=p.color_words(light);
    ui.push_id(named,|ui|{
        ui.horizontal_wrapped(|ui|{
            let mode=if light{&mut p.light_blend}else{&mut p.blend};
            let w=(ui.available_width()-if chip{148.}else{0.}).max(106.);
            egui::ComboBox::from_id_salt("mode").width(w).selected_text(mode.name()).show_ui(ui,|ui|{
                for &item in Blend::ALL{ui.selectable_value(mode,item,item.name());}
            });
            if chip{color_chip(ui,&mut rgb,d);}
        });
    });
    if chip&&rgb!=p.color_words(light){p.set_color(light,rgb);}
    if light{percent(ui,"高光不透明度",&mut p.highlight);}
    else{percent(ui,if bevel{"阴影不透明度"}else{"效果不透明度"},&mut p.opacity);}
}
impl Controls{
    pub fn reset_focus(&mut self){self.node=Default::default();self.shape=Default::default();self.handle=None;self.gradient.reset();}
    pub fn focus_curve(&self,ctx:&Context)->bool{self.node.focused(ctx)||self.shape.focused(ctx)}
    pub fn blend(&mut self,ui:&mut Ui,edit:&mut Edit){
        let draft=&mut edit.draft;
        choice(ui,"混合模式",&mut draft.blend,Blend::ALL,Blend::name);
        for (label,v) in [("不透明度",&mut draft.opacity),("填充",&mut draft.fill)]{
            let mut amount=*v as f64/65535.;let before=amount;
            percent(ui,label,&mut amount);
            if amount!=before{*v=(amount*65535.).round()as u16}
        }
        ui.collapsing("16 位精确不透明度",|ui|{
            precise_word(ui,"图层不透明度",&mut draft.opacity);
            precise_word(ui,"填充不透明度",&mut draft.fill);
        });
        ui.weak("填充控制图层内容，不透明度同时影响内容和效果。");
        let s=&mut draft.style;
        if !s.items.is_empty(){
            slide(ui,"缩放效果",&mut s.effect_scale,1.,1000.,100.,"%");
            ui.horizontal(|ui|{
                for n in [50,100,200]{
                    if ui.button(format!("{n}%")).clicked(){s.effect_scale=n as f64/100.;}
                }
            });
        }
        heading(ui,"高级混合");
        choice(ui,"挖空",&mut s.knockout,fx::Knockout::ALL,fx::Knockout::name);
        if s.knockout!=fx::Knockout::None{ui.weak("降低填充以显露组的下方或画布背景。");}
        ui.horizontal_wrapped(|ui|{
            ui.spacing_mut().item_spacing=vec2(8.,2.);
            for (v,label)in [
                (&mut s.interior_as_group,"将内部效果混合成组"),
                (&mut s.backdrop_effects,"外部效果与背景混合"),
                (&mut s.clipped_as_group,"将剪贴图层混合成组"),
                (&mut s.transparency_shapes,"透明形状图层"),
                (&mut s.mask_hides_effects,"图层蒙版隐藏效果"),
                (&mut s.vector_hides_effects,"矢量蒙版隐藏效果"),
            ]{chrome::check(ui,v,label);}
        });
        channels(ui,&mut s.channels);
        curves::gates(ui,s,self);
    }
    fn assets(&mut self,ui:&mut Ui,d:&Desk,p:&mut Step,ramp:bool,action:&mut Option<Action>){
        ui.horizontal_wrapped(|ui|{
            if ui.button(if ramp{"载入 GRD"}else{"载入图案 / PAT"}).clicked(){*action=Some(Action::Asset(ramp))}
            if !ramp{
                egui::ComboBox::from_id_salt("local-style-pattern").width(112.).selected_text("图案预设").show_ui(ui,|ui|{
                    let stock=crate::patterns::builtins();
                    ui.weak("内置图案");
                    for (i,tile)in stock.iter().chain(d.patterns.list()).enumerate(){
                        if i==stock.len(){ui.separator();ui.weak("本机图案");}
                        let label=format!("{}   {} × {}",tile.name,tile.width,tile.height);
                        if ui.selectable_label(false,label).clicked(){*action=Some(Action::Pattern(tile.clone()));}
                    }
                });
                if let Some(current)=d.current_pattern()&&ui.button("当前图案").on_hover_text(&current.name).clicked(){*action=Some(Action::Pattern(current))}
                if !d.editor.doc().active_layer().group&&ui.button(if d.editor.doc().selection.is_some(){"采样选区"}else{"采样本层"}).clicked(){*action=Some(Action::Layer)}
            }
            if self.assets.iter().any(|v|v.is_ramp()==ramp){
                egui::ComboBox::from_id_salt("imported-style-sheet").selected_text("已载入预设").show_ui(ui,|ui|{
                    for item in self.assets.iter().filter(|v|v.is_ramp()==ramp){
                        if ui.selectable_label(false,item.name()).clicked(){item.install(p);if let Err(e)=ramp::freeze(p,d){ui.weak(e);}}
                    }
                });
            }
        });
    }
    fn pattern(&mut self,ui:&mut Ui,d:&Desk,p:&mut Step,action:&mut Option<Action>){
        let tone=p.kind==Tone;
        if tone{choice(ui,"浓度来源",&mut p.tone_source,fx::ToneSource::ALL,fx::ToneSource::name)}
        let list=if p.swatch.is_none(){&Pattern::ALL[..Pattern::ALL.len()-1]}else{Pattern::ALL};
        choice(ui,if tone{"网点形状"}else{"图案"},&mut p.pattern,list,Pattern::name);
        self.assets(ui,d,p,false,action);
        if p.pattern==Pattern::Custom&&let Some(tile)=&p.swatch{
            ui.weak(format!("色样 {} × {} px · {} 位",tile.width,tile.height,if tile.rgba16.is_some(){16}else{8}));
        }else{
            color(ui,"图案颜色",p,false,d);
            if !p.transparent{color(ui,"底色",p,true,d);}
            chrome::check(ui,&mut p.transparent,"透明底色");
            if p.pattern!=Pattern::Check&&(!tone||p.tone_source!=fx::ToneSource::Alpha){percent(ui,"浓度",&mut p.density);}
        }
        if tone{let mut n=f64::from(p.levels);slide(ui,"网点色阶",&mut n,0.,32.,1.,"");p.levels=n.round()as u16;}
        chrome::check(ui,&mut p.antialias,"消除锯齿");
        let separate=matches!(p.kind,Stroke|Bevel)||p.pattern_size.is_some();
        let mut width=if separate{p.pattern_size.unwrap_or_else(||p.swatch.as_ref().map_or(16.,|v|v.width as f64))}else{p.size};
        let before=width;
        number(ui,if tone{"网点间距"}else{"图案大小"},&mut width,1.,512.);
        if width!=before{if separate{p.pattern_size=Some(width);}else{p.size=width;}}
        degrees(ui,"角度",&mut p.angle);
        slide(ui,"缩放",&mut p.scale,1.,2000.,100.,"%");phase(ui,p,true);
    }
    fn gradient(&mut self,ui:&mut Ui,d:&Desk,p:&mut Step,glow:bool,action:&mut Option<Action>){
        self.gradient.show(ui,d,p);
        ui.collapsing("渐变预设与文件",|ui|{
            self.assets(ui,d,p,true,action);
            if let Some(name)=p.ramp.as_ref().and_then(|r|r.get("name")?.as_str()){
                ui.weak(format!("当前渐变  {name}"));
            }
            if ui.button("重置为首尾双色渐变").clicked(){self.gradient.pair(p);}
        });
        if !glow{
            choice(ui,"样式",&mut p.gradient,fx::Gradient::ALL,fx::Gradient::name);
            angle(ui,&mut p.angle,None,None,None);let max=500f64.max(p.scale*100.);
            slide(ui,"缩放",&mut p.scale,1.,max,100.,"%");
            ui.horizontal_wrapped(|ui|{chrome::check(ui,&mut p.dither,"仿色");chrome::check(ui,&mut p.invert,"反向");});
            ui.collapsing("位置",|ui|phase(ui,p,false));
        }else{
            percent(ui,"抖动",&mut p.jitter);
            chrome::check(ui,&mut p.invert,"反向");
        }
    }
    pub fn effect(&mut self,ui:&mut Ui,d:&Desk,edit:&mut Edit,i:usize,lights:usize)->Option<Action>{
        let mut action=None;
        let s=&mut edit.draft.style;
        let has_stroke=s.items.iter().any(|p|p.kind==Stroke&&p.enabled&&p.opacity>0.);
        let p=&mut s.items[i];let k=p.kind;
        let glow=matches!(k,InnerGlow|OuterGlow);let shadow=matches!(k,DropShadow|InnerShadow);
        if k==Bevel{
            choice(ui,"样式",&mut p.bevel,fx::Bevel::ALL,fx::Bevel::name);
            choice(ui,"方法",&mut p.technique,fx::Technique::ALL,fx::Technique::name);
            if p.technique==fx::Technique::Smooth{chrome::check(ui,&mut p.smooth_normals,"平滑法线");}
            if p.bevel==fx::Bevel::Stroke&&!has_stroke{ui.weak("请先添加并启用描边，浮雕将沿描边轮廓起伏。");}
            slide(ui,"深度",&mut p.depth,1.,1000.,100.,"%");pair(ui,"方向",&mut p.invert,&["上","下"]);
            size(ui,p);number(ui,"柔化",&mut p.soften,0.,64.);
            heading(ui,"阴影");
        }else{common(ui,p,d,false);}
        if k==Stroke{
            size(ui,p);
            choice(ui,"位置",&mut p.side,fx::Side::ALL,fx::Side::name);
            if p.paint!=Paint::Pattern{chrome::check(ui,&mut p.antialias,"消除锯齿");}
        }
        if glow||k==Stroke{
            let items=if glow{&Paint::ALL[..2]}else{Paint::ALL};
            choice(ui,"填充类型",&mut p.paint,items,Paint::name);
        }
        if matches!(k,Bevel|DropShadow|InnerShadow|Satin){
            let global=p.global&&k!=Satin;
            let dir=if global{&mut s.angle}else{&mut p.angle};
            let height=if k!=Bevel{None}else if global{Some(&mut s.altitude)}else{Some(&mut p.altitude)};
            let link=(global&&lights>0).then_some((&mut edit.link,lights));
            angle(ui,dir,(k!=Satin).then_some(&mut p.global),height,link);
        }
        if shadow||k==Satin{
            let max=300f64.max(p.distance);number(ui,"距离",&mut p.distance,0.,max);
        }
        if glow{
            pair(ui,"方法",&mut p.precise,&["柔和","精确"]);
            if k==InnerGlow{
                let mut edge=p.source==fx::Source::Edge;
                pair(ui,"源",&mut edge,&["居中","边缘"]);
                p.source=if edge{fx::Source::Edge}else{fx::Source::Center};
            }
        }
        if shadow||glow||k==Satin{
            if k!=Satin{percent(ui,if matches!(k,InnerShadow|InnerGlow){"阻塞"}else{"扩展"},&mut p.spread);}
            size(ui,p);curves::contour(ui,p,false,&mut self.node);
            if glow{slide(ui,"范围",&mut p.range,1.,100.,100.,"%");}
            percent(ui,"杂色",&mut p.noise);
            if k==DropShadow{chrome::check(ui,&mut p.knockout,"图层挖空投影");}
            if k==Satin{chrome::check(ui,&mut p.invert,"反相");}
        }
        match k{
            Bevel=>{
                curves::contour(ui,p,false,&mut self.node);
                common(ui,p,d,true);common(ui,p,d,false);
                chrome::check(ui,&mut p.shape_enabled,"自定义斜面轮廓");
                if p.shape_enabled{curves::contour(ui,p,true,&mut self.shape);slide(ui,"轮廓范围",&mut p.range,1.,100.,100.,"%");}
                heading(ui,"纹理");
                self.assets(ui,d,p,false,&mut action);
                if let Some(tile)=&p.swatch{
                    ui.weak(format!("当前纹理  {} × {} px · {} 位",tile.width,tile.height,if tile.rgba16.is_some(){16}else{8}));
                    ui.horizontal_wrapped(|ui|{chrome::check(ui,&mut p.relief,"启用纹理");chrome::check(ui,&mut p.texture_invert,"反相纹理");});
                    slide(ui,"纹理缩放",&mut p.scale,1.,2000.,100.,"%");
                    slide(ui,"纹理深度",&mut p.texture_depth,-1000.,1000.,100.,"%");
                    ui.collapsing("纹理位置",|ui|phase(ui,p,true));
                }else{ui.weak("选择图案或采样本层，为浮雕加入纹理。");}
                percent(ui,"颗粒强度",&mut p.texture);
            }
            Watercolor=>{
                size(ui,p);number(ui,"柔化",&mut p.soften,0.,64.);
                percent(ui,"着色强度",&mut p.density);percent(ui,"杂色",&mut p.noise);
                ui.weak("降低着色强度可保留原图色彩。增加杂色可产生不均匀的积色。");
            }
            LayerColor=>{
                color(ui,"图层颜色",p,false,d);color(ui,"辅助颜色",p,true,d);
                ui.horizontal_wrapped(|ui|{
                    if ui.button("交换颜色").clicked(){
                        std::mem::swap(&mut p.color,&mut p.color2);std::mem::swap(&mut p.rgb16,&mut p.secondary16);
                    }
                    if ui.button("采用前景色").clicked(){p.set_color(false,d.color.map(|v|u16::from(v)*257));}
                });
                ui.weak("图层颜色对应黑色，辅助颜色对应白色，其他亮度在两者之间过渡。");
            }
            LineExtract|Expression=>{
                if k==LineExtract{
                    choice(ui,"提取方式",&mut p.line_mode,fx::LineMode::ALL,fx::LineMode::name);
                    if p.line_mode!=fx::LineMode::Ink{number(ui,"检测半径",&mut p.size,1.,32.);slide(ui,"边缘阈值",&mut p.range,1.,100.,100.,"%")}
                    if p.line_mode!=fx::LineMode::Edge{percent(ui,"黑色填充阈值",&mut p.density);}
                    chrome::check(ui,&mut p.antialias,"消除锯齿");if p.antialias{slide(ui,"线条强度",&mut p.depth,0.01,10.,1.,"×");}
                }else{
                    choice(ui,"表现色",&mut p.expression,fx::Expression::ALL,fx::Expression::name);
                    if p.expression==fx::Expression::Mono{percent(ui,"颜色阈值",&mut p.density)}
                    if p.expression==fx::Expression::Poster{
                        let max=f64::from(p.levels).max(64.);let mut n=f64::from(p.levels);
                        slide(ui,"色阶数量",&mut n,2.,max,1.,"");p.levels=n.round()as u16;
                    }
                    percent(ui,"透明度阈值",&mut p.spread);
                }
                color(ui,"主色",p,false,d);chrome::check(ui,&mut p.transparent,"去除纸色");
                if !p.transparent{color(ui,"纸色",p,true,d);}
            }
            GradientOverlay=>self.gradient(ui,d,p,false,&mut action),
            Tone|PatternOverlay=>self.pattern(ui,d,p,&mut action),
            InnerGlow|OuterGlow|Stroke|ColorOverlay=>{
                match p.paint{
                    Paint::Solid=>if k==ColorOverlay{
                        ui.horizontal_wrapped(|ui|{
                            for (label,rgb)in [("采用前景色",d.color),("采用背景色",d.background)]{
                                if ui.button(label).clicked(){p.set_color(false,rgb.map(|v|u16::from(v)*257));}
                            }
                        });
                    },
                    Paint::Gradient=>self.gradient(ui,d,p,glow,&mut action),
                    Paint::Pattern=>self.pattern(ui,d,p,&mut action),
                }
            }
            _=>{}
        }
        if d.editor.doc().depth==canvas::Depth::Sixteen{precise(ui,p);}
        action
    }
}
