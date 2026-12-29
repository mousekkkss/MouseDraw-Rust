//! Parameter controls use the same values as the compositor. Percentages
//! are presentation units only. Numeric colour fields retain all 16 bits.
use super::*;
use fx::{Paint,Pattern,Kind::*};
use jobs::Asset;
#[derive(Default)]
pub(super) struct Controls{
    pub band:fx::Band,pub split:bool,pub handle:Option<(bool,usize)>,
    pub assets:Vec<Asset>,node:usize,shape:usize,stop:usize,
}
pub(super) enum Action{Asset(bool),Pattern(crate::fills::Pattern),Layer}
fn choice<T:Copy+PartialEq>(ui:&mut Ui,title:&str,value:&mut T,items:&[T],name:fn(T)->&'static str){
    ui.horizontal_wrapped(|ui|{
        ui.add_sized([87.,27.],egui::Label::new(title));
        egui::ComboBox::from_id_salt(title).width((ui.available_width()-10.).clamp(85.,216.)).selected_text(name(*value)).show_ui(ui,|ui|{
            for &item in items{ui.selectable_value(value,item,name(item));}
        });
    });
}
fn slide(ui:&mut Ui,title:&str,v:&mut f64,lo:f64,hi:f64,scale:f64,suffix:&str){
    ui.horizontal_wrapped(|ui|{
        let w=ui.available_width();let text=(w*0.32).clamp(75.,105.);
        ui.add_sized([text,27.],egui::Label::new(title));
        let mut value=*v*scale;
        ui.spacing_mut().slider_width=(w-text-86.).clamp(36.,257.);
        if ui.add(egui::Slider::new(&mut value,lo..=hi).max_decimals(2).suffix(suffix)).changed(){*v=(value/scale).clamp(lo/scale,hi/scale)}
    });
}
fn percent(ui:&mut Ui,title:&str,v:&mut f64){slide(ui,title,v,0.,100.,100.,"%")}
fn number(ui:&mut Ui,title:&str,v:&mut f64,lo:f64,hi:f64){slide(ui,title,v,lo,hi,1.," px")}
fn degrees(ui:&mut Ui,title:&str,v:&mut f64){slide(ui,title,v,-360.,360.,1.,"°")}
fn size(ui:&mut Ui,p:&mut Step){number(ui,"大小",&mut p.size,0.,512.)}
fn heading(ui:&mut Ui,title:&str){ui.add_space(4.);ui.separator();ui.strong(title);}
fn exact(ui:&mut Ui,title:&str,rgb:&mut[u16;3],d:&Desk){
    ui.push_id(title,|ui|{
        ui.horizontal_wrapped(|ui|{
            ui.label(title);let mut low=rgb.map(|v|((v as u32+128)/257)as u8);
            if ui.color_edit_button_srgb(&mut low).changed(){*rgb=low.map(|v|v as u16*257)}
            ui.monospace(fx::hex(*rgb));
            if ui.small_button("前景").clicked(){*rgb=d.color.map(|v|v as u16*257)}
            if ui.small_button("背景").clicked(){*rgb=d.background.map(|v|v as u16*257)}
        });
        ui.collapsing("精确颜色 · 16 位",|ui|{
            ui.horizontal_wrapped(|ui|{
                for (c,n)in rgb.iter_mut().zip(["R","G","B"]){ui.label(n);ui.add(egui::DragValue::new(c).range(0..=65535).speed(30.));}
            });
        });
    });
}
fn color(ui:&mut Ui,title:&str,p:&mut Step,second:bool,d:&Desk){
    let mut rgb=p.color_words(second);
    exact(ui,title,&mut rgb,d);
    if rgb!=p.color_words(second){p.set_color(second,rgb);}
}
fn angle(ui:&mut Ui,v:&mut f64){
    ui.horizontal(|ui|{
        let (area,response)=ui.allocate_exact_size(vec2(56.,56.),Sense::click_and_drag());
        let c=Chrome::from_visuals(ui.visuals());let center=area.center();
        if (response.dragged()||response.clicked())&&let Some(p)=response.interact_pointer_pos(){
            let vector=p-center;*v=(-vector.y).atan2(vector.x).to_degrees().round()as f64;
        }
        let painter=ui.painter();painter.circle_filled(center,23.,c.field);painter.circle_stroke(center,23.,egui::Stroke::new(1.,c.edge));
        for i in 0..12{
            let a=Vec2::angled(i as f32*std::f32::consts::TAU/12.);
            painter.line_segment([center+a*19.,center+a*23.],egui::Stroke::new(1.,c.sub));
        }
        let end=center+Vec2::angled((-*v as f32).to_radians())*19.;
        painter.line_segment([center,end],egui::Stroke::new(1.6,c.accent));painter.circle_filled(end,3.4,c.accent);
        ui.label("角度");ui.add(egui::DragValue::new(v).speed(1.).range(-360.0..=360.).suffix("°"));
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
    ui.checkbox(&mut p.align,"与图层对齐");
}
fn common(ui:&mut Ui,p:&mut Step){
    choice(ui,if p.kind==Bevel{"阴影模式"}else{"混合模式"},&mut p.blend,Blend::ALL,Blend::name);
    percent(ui,if p.kind==Bevel{"阴影不透明度"}else{"不透明度"},&mut p.opacity);
}
impl Controls{
    pub fn reset_focus(&mut self){self.node=0;self.shape=0;self.stop=0;self.handle=None;}
    pub fn blend(&mut self,ui:&mut Ui,edit:&mut Edit){
        let draft=&mut edit.draft;
        choice(ui,"混合模式",&mut draft.blend,Blend::ALL,Blend::name);
        for (label,v) in [("不透明度",&mut draft.opacity),("填充",&mut draft.fill)]{
            let mut amount=*v as f64/65535.;let before=amount;
            percent(ui,label,&mut amount);
            if amount!=before{*v=(amount*65535.).round()as u16}
        }
        ui.horizontal_wrapped(|ui|{
            ui.weak("16 位数值");ui.label("不透明度");ui.add(egui::DragValue::new(&mut draft.opacity).range(0..=65535).speed(32.));
            ui.label("填充");ui.add(egui::DragValue::new(&mut draft.fill).range(0..=65535).speed(32.));
        });
        ui.weak("填充控制图层内容，不透明度同时影响内容和效果。");
        let s=&mut draft.style;
        slide(ui,"缩放效果",&mut s.effect_scale,1.,1000.,100.,"%");
        heading(ui,"高级混合");
        choice(ui,"挖空",&mut s.knockout,fx::Knockout::ALL,fx::Knockout::name);
        if s.knockout!=fx::Knockout::None{ui.weak("降低填充以显露组的下方或画布背景。");}
        ui.checkbox(&mut s.interior_as_group,"将内部效果混合成组");
        ui.checkbox(&mut s.backdrop_effects,"外部效果与背景混合");
        ui.checkbox(&mut s.clipped_as_group,"将剪贴图层混合成组");
        ui.checkbox(&mut s.transparency_shapes,"透明形状图层");
        ui.checkbox(&mut s.mask_hides_effects,"图层蒙版隐藏效果");
        ui.checkbox(&mut s.vector_hides_effects,"矢量蒙版隐藏效果");
        ui.horizontal_wrapped(|ui|{
            ui.label("通道");for (on,name)in s.channels.iter_mut().zip(["红 R","绿 G","蓝 B"]){ui.checkbox(on,name);}
        });
        ui.separator();curves::gates(ui,s,self);
    }
    fn assets(&mut self,ui:&mut Ui,d:&Desk,p:&mut Step,ramp:bool,action:&mut Option<Action>){
        ui.horizontal_wrapped(|ui|{
            if ui.button(if ramp{"载入 GRD"}else{"载入图案 / PAT"}).clicked(){*action=Some(Action::Asset(ramp))}
            if !ramp{
                if let Some(current)=d.current_pattern()&&ui.button("当前图案").on_hover_text(&current.name).clicked(){*action=Some(Action::Pattern(current))}
                if !d.editor.doc().active_layer().group&&ui.button(if d.editor.doc().selection.is_some(){"采样选区"}else{"采样本层"}).clicked(){*action=Some(Action::Layer)}
            }
            if self.assets.iter().any(|v|v.is_ramp()==ramp){
                egui::ComboBox::from_id_salt("imported-style-sheet").selected_text("已载入预设").show_ui(ui,|ui|{
                    for item in self.assets.iter().filter(|v|v.is_ramp()==ramp){
                        if ui.selectable_label(false,item.name()).clicked(){item.install(p);}
                    }
                });
            }
        });
    }
    fn pattern(&mut self,ui:&mut Ui,d:&Desk,p:&mut Step,action:&mut Option<Action>){
        let tone=p.kind==Tone;let relief=p.kind==Bevel;
        if tone{choice(ui,"浓度来源",&mut p.tone_source,fx::ToneSource::ALL,fx::ToneSource::name)}
        if !relief{
            let list=if p.swatch.is_none(){&Pattern::ALL[..Pattern::ALL.len()-1]}else{Pattern::ALL};
            choice(ui,if tone{"网点形状"}else{"图案"},&mut p.pattern,list,Pattern::name);
        }
        self.assets(ui,d,p,false,action);
        if (p.pattern==Pattern::Custom||relief)&&let Some(tile)=&p.swatch{
            ui.weak(format!("色样 {} × {} px · {} 位",tile.width,tile.height,if tile.rgba16.is_some(){16}else{8}));
        }else if !relief{
            color(ui,"图案颜色",p,false,d);
            if !p.transparent{color(ui,"底色",p,true,d);}
            ui.checkbox(&mut p.transparent,"透明底色");
            if p.pattern!=Pattern::Check&&(!tone||p.tone_source!=fx::ToneSource::Alpha){percent(ui,"浓度",&mut p.density);}
        }else{ui.weak("请先载入图案，或从选区采样纹理。");}
        if tone{ui.add(egui::Slider::new(&mut p.levels,0..=32).text("网点色阶"));}
        ui.checkbox(&mut p.antialias,"消除锯齿");
        let separate=matches!(p.kind,Stroke|Bevel)||p.pattern_size.is_some();
        let mut width=if separate{p.pattern_size.unwrap_or_else(||p.swatch.as_ref().map_or(16.,|v|v.width as f64))}else{p.size};
        let before=width;
        number(ui,if tone{"网点间距"}else{"图案大小"},&mut width,1.,512.);
        if width!=before{if separate{p.pattern_size=Some(width);}else{p.size=width;}}
        if !relief{degrees(ui,"角度",&mut p.angle);}
        slide(ui,"缩放",&mut p.scale,1.,2000.,100.,"%");phase(ui,p,true);
    }
    fn gradient(&mut self,ui:&mut Ui,d:&Desk,p:&mut Step,glow:bool,action:&mut Option<Action>){
        self.assets(ui,d,p,true,action);
        if let Some(r)=&p.ramp{
            let name=r.get("name").and_then(|v|v.as_str()).unwrap_or("导入渐变");
            ui.weak(format!("当前渐变  {name}"));
            if ui.button("改用双色渐变").clicked(){p.ramp=None;p.stops=None;}
        }else if let Some(stops)=&mut p.stops{
            self.stop=self.stop.min(stops.len()-1);
            ui.horizontal_wrapped(|ui|{
                for (i,s)in stops.iter().enumerate(){ui.selectable_value(&mut self.stop,i,format!("{:.0}%",s.at*100.));}
                if ui.add_enabled(stops.len()<16,egui::Button::new("＋")).clicked(){
                    let n=stops.windows(2).enumerate().max_by(|(_,a),(_,b)|(a[1].at-a[0].at).total_cmp(&(b[1].at-b[0].at))).map_or(0,|(i,_)|i);
                    let mut next=stops[n].clone();next.at=(next.at+stops[n+1].at)*0.5;
                    stops.insert(n+1,next);self.stop=n+1;
                }
                if ui.add_enabled(stops.len()>2,egui::Button::new("删除色标")).clicked(){stops.remove(self.stop);self.stop=self.stop.min(stops.len()-1);}
            });
            let i=self.stop;let lo=if i==0{0.}else{stops[i-1].at};let hi=stops.get(i+1).map_or(1.,|s|s.at);
            let s=&mut stops[i];let mut rgb=fx::words(&s.color,s.rgb16).unwrap_or_default();
            exact(ui,"色标颜色",&mut rgb,d);if Some(rgb)!=fx::words(&s.color,s.rgb16){s.color=fx::hex(rgb);s.rgb16=Some(rgb);}
            if lo<=hi{slide(ui,"位置",&mut s.at,lo*100.,hi*100.,100.,"%");}
            percent(ui,"色标不透明度",&mut s.opacity);
            if ui.button("改用双色渐变").clicked(){p.stops=None;}
        }else{
            color(ui,"起始颜色",p,false,d);color(ui,"结束颜色",p,true,d);
            if ui.button("编辑多色标").clicked(){
                p.stops=Some(vec![fx::Stop{at:0.,color:p.color.clone(),opacity:1.,rgb16:p.rgb16},
                    fx::Stop{at:1.,color:p.color2.clone(),opacity:1.,rgb16:p.secondary16}]);self.stop=0;
            }
        }
        if !glow{
            choice(ui,"样式",&mut p.gradient,fx::Gradient::ALL,fx::Gradient::name);
            degrees(ui,"角度",&mut p.angle);slide(ui,"缩放",&mut p.scale,1.,2000.,100.,"%");phase(ui,p,false);
            ui.checkbox(&mut p.dither,"仿色");
        }else{percent(ui,"抖动",&mut p.jitter);}
        ui.checkbox(&mut p.invert,"反向");
    }
    pub fn effect(&mut self,ui:&mut Ui,d:&Desk,edit:&mut Edit,i:usize,lights:usize)->Option<Action>{
        let mut action=None;
        let s=&mut edit.draft.style;
        let p=&mut s.items[i];let k=p.kind;
        common(ui,p);
        let glow=matches!(k,InnerGlow|OuterGlow);let shadow=matches!(k,DropShadow|InnerShadow);
        if k==Stroke{choice(ui,"位置",&mut p.side,fx::Side::ALL,fx::Side::name);size(ui,p);}
        if glow||k==Stroke{
            let items=if glow{&Paint::ALL[..2]}else{Paint::ALL};
            choice(ui,"填充类型",&mut p.paint,items,Paint::name);
        }
        if k==Bevel{
            choice(ui,"样式",&mut p.bevel,fx::Bevel::ALL,fx::Bevel::name);
            choice(ui,"方法",&mut p.technique,fx::Technique::ALL,fx::Technique::name);
            slide(ui,"深度",&mut p.depth,1.,1000.,100.,"%");ui.checkbox(&mut p.invert,"方向向下");
            size(ui,p);number(ui,"软化",&mut p.soften,0.,64.);
        }
        if matches!(k,Bevel|DropShadow|InnerShadow|Satin){
            if k!=Satin{ui.checkbox(&mut p.global,"使用全局光");}
            let global=p.global&&k!=Satin;
            let dir=if global{&mut s.angle}else{&mut p.angle};angle(ui,dir);
            if k==Bevel{
                let height=if global{&mut s.altitude}else{&mut p.altitude};
                slide(ui,"高度",height,0.,90.,1.,"°");
            }
            if global&&lights>0{ui.checkbox(&mut edit.link,format!("联动另外 {lights} 个图层的全局光"));}
        }
        if shadow||k==Satin{
            color(ui,"颜色",p,false,d);number(ui,"距离",&mut p.distance,0.,2048.);
            if k==DropShadow{ui.checkbox(&mut p.knockout,"图层挖空投影");}
            if k==Satin{ui.checkbox(&mut p.invert,"反相");}
        }
        if glow{
            ui.checkbox(&mut p.precise,"精确");if k==InnerGlow{choice(ui,"源",&mut p.source,fx::Source::ALL,fx::Source::name);}
            slide(ui,"范围",&mut p.range,1.,100.,100.,"%");
        }
        if shadow||glow||k==Satin{
            if k!=Satin{percent(ui,if matches!(k,InnerShadow|InnerGlow){"阻塞"}else{"扩展"},&mut p.spread);}
            size(ui,p);percent(ui,"杂色",&mut p.noise);
            curves::contour(ui,p,false,&mut self.node);
        }
        match k{
            Bevel=>{
                heading(ui,"阴影和高光");color(ui,"阴影颜色",p,false,d);color(ui,"高光颜色",p,true,d);
                choice(ui,"高光模式",&mut p.light_blend,Blend::ALL,Blend::name);percent(ui,"高光不透明度",&mut p.highlight);
                curves::contour(ui,p,false,&mut self.node);ui.checkbox(&mut p.smooth_normals,"平滑法线");
                ui.checkbox(&mut p.shape_enabled,"启用形状等高线");
                if p.shape_enabled{curves::contour(ui,p,true,&mut self.shape);slide(ui,"范围",&mut p.range,1.,100.,100.,"%");}
                heading(ui,"纹理");percent(ui,"颗粒",&mut p.texture);ui.checkbox(&mut p.relief,"启用纹理");
                if p.relief{self.pattern(ui,d,p,&mut action);slide(ui,"纹理深度",&mut p.texture_depth,-1000.,1000.,100.,"%");ui.checkbox(&mut p.texture_invert,"反相纹理");}
            }
            Watercolor=>{
                color(ui,"边缘颜色",p,false,d);size(ui,p);number(ui,"软化",&mut p.soften,0.,64.);
                percent(ui,"浓度",&mut p.density);percent(ui,"杂色",&mut p.noise);
            }
            LayerColor|LineExtract|Expression=>{
                color(ui,"主色",p,false,d);
                if k!=LayerColor{ui.checkbox(&mut p.transparent,"透明底色");}
                if !p.transparent||k==LayerColor{color(ui,"副色",p,true,d);}
                if k==LineExtract{
                    choice(ui,"提取方式",&mut p.line_mode,fx::LineMode::ALL,fx::LineMode::name);
                    if p.line_mode!=fx::LineMode::Ink{number(ui,"检测半径",&mut p.size,1.,32.);slide(ui,"边缘阈值",&mut p.range,1.,100.,100.,"%")}
                    if p.line_mode!=fx::LineMode::Edge{percent(ui,"黑色填充阈值",&mut p.density);}
                    ui.checkbox(&mut p.antialias,"消除锯齿");if p.antialias{slide(ui,"强度",&mut p.depth,0.01,10.,1.,"×");}
                }else if k==Expression{
                    choice(ui,"表现色",&mut p.expression,fx::Expression::ALL,fx::Expression::name);
                    if p.expression==fx::Expression::Mono{percent(ui,"明度阈值",&mut p.density)}
                    if p.expression==fx::Expression::Poster{ui.add(egui::Slider::new(&mut p.levels,2..=256).text("色阶"));}
                    percent(ui,"透明度阈值",&mut p.spread);
                }
            }
            GradientOverlay=>self.gradient(ui,d,p,false,&mut action),
            Tone|PatternOverlay=>self.pattern(ui,d,p,&mut action),
            InnerGlow|OuterGlow|Stroke|ColorOverlay=>{
                match p.paint{
                    Paint::Solid=>color(ui,"颜色",p,false,d),
                    Paint::Gradient=>self.gradient(ui,d,p,glow,&mut action),
                    Paint::Pattern=>self.pattern(ui,d,p,&mut action),
                }
                if k==Stroke&&p.paint!=Paint::Pattern{ui.checkbox(&mut p.antialias,"消除锯齿");}
            }
            _=>{}
        }
        action
    }
}
