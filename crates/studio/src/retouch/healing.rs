//! Shared controls for healing brushes, patch placement and content-aware fill.
//! A stamp source holds one immutable plane; alignment remains tool-specific.
use super::*;
use mousedraw_filters::retouch::repair::{Repair,Method};
use queue::SourceSpec;

pub(super) struct Healing{
    pub settings:Repair,pub pattern:bool,pub aligned:bool,pub overlay:f32,
    pub shape:Map,pub tile:Map,pub tile_aligned:bool,pub visible:bool,
}
impl Default for Healing{
    fn default()->Self{
        Self{settings:Repair::default(),pattern:false,aligned:true,overlay:75.,shape:Map::default(),
            tile:Map::default(),tile_aligned:true,visible:true}
    }
}
impl Healing{
    pub fn source_map(&self,a:&Anchor,start:[f64;2])->Map{
        Map{source:a.point,target:if self.aligned{a.healing_destination.unwrap_or(start)}else{start},..self.shape}
    }
    pub fn pattern_source(&self,d:&Desk,start:[f64;2])->Result<(Reference,Map),String>{
        let p=d.current_pattern().ok_or("请先选择修复图案")?;
        let mut m=self.tile;
        if !self.tile_aligned{m.target=start;m.source=[p.width as f64*0.5,p.height as f64*0.5];}
        Ok((Reference::pattern(p.pixels,[p.width,p.height])?,m))
    }
}
pub(super) fn prepare(d:&mut Desk,recipe:&mut Recipe,start:[f64;2])->Result<SourceSpec,String>{
    let h=&d.retouch.healing;
    recipe.preview_opacity=if h.visible{(h.overlay*655.35).round()as u16}else{0};
    recipe.repair=h.settings;
    if recipe.kind==Kind::Spot{return Ok(SourceSpec::None)}
    recipe.repair.method=Method::Manual;
    if h.pattern{
        let (r,m)=h.pattern_source(d,start)?;
        recipe.repair.map=m;recipe.map=m;
        return Ok(SourceSpec::Fixed(r))
    }
    let s=&mut d.retouch.sources;
    let i=s.index;
    let a=s.slots[i].as_mut().ok_or("请先用 Alt 点按或取样按钮设定修复源")?;
    let map=h.source_map(a,start);
    recipe.repair.map=map;recipe.map=map;
    if h.aligned{a.healing_destination.get_or_insert(start);}
    Ok(if let Some(fixed)=&a.fixed{SourceSpec::Fixed(fixed.clone())}
        else{SourceSpec::Live{layer:a.layer,mask:a.mask,range:h.settings.range,ignore:h.settings.ignore_adjust}})
}

pub(super) fn pick<T:Copy+PartialEq>(ui:&mut Ui,id:&str,v:&mut T,list:&[(T,&str)])->bool{
    let mut changed=false;
    let text=list.iter().find(|(k,_)|k==v).map_or(id,|(_,s)|*s);
    egui::ComboBox::from_id_salt(id).selected_text(text).width((text.chars().count()as f32*15.+29.).max(78.)).show_ui(ui,|ui|{
        for &(value,name) in list{changed|=ui.selectable_value(v,value,name).changed();}
    }).response.on_hover_text(id);
    changed
}
pub(super) fn adaptation(ui:&mut Ui,o:&mut Repair,manual:bool){
    if !manual{
        ui.horizontal_wrapped(|ui|{
            ui.label("质量");pick(ui,"修复质量",&mut o.quality,&[(0,"快速"),(1,"均衡"),(2,"精细")]);
            ui.label("旋转");pick(ui,"旋转适应",&mut o.rotation,&[(0,"无"),(1,"低"),(2,"中"),(3,"高"),(4,"完全")]);
        });
        ui.horizontal_wrapped(|ui|{ui.checkbox(&mut o.scale,"缩放");ui.checkbox(&mut o.mirror,"镜像");});
        ui.add(egui::Slider::new(&mut o.structure,1..=7).text("结构"));
    }
    ui.add_enabled(!o.replace,egui::Slider::new(&mut o.color,0..=10).text("颜色"));
    ui.add(egui::Slider::new(&mut o.diffusion,1..=7).text("扩散"));
}
fn transform(ui:&mut Ui,m:&mut Map){
    ui.horizontal_wrapped(|ui|{
        ui.label("缩放");let mut zoom=m.scale[0]*100.;
        if ui.add(egui::DragValue::new(&mut zoom).range(1.0..=1600.).suffix("%")).changed(){m.scale=[zoom*0.01;2];}
        ui.label("旋转");ui.add(egui::DragValue::new(&mut m.angle).speed(0.25).range(-360.0..=360.).suffix("°"));
    });
    ui.horizontal_wrapped(|ui|{
        for (i,title) in ["X","Y"].into_iter().enumerate(){ui.label(title);ui.add(egui::DragValue::new(&mut m.offset[i]).range(-65536.0..=65536.).suffix(" px"));}
    });
    ui.horizontal_wrapped(|ui|{
        ui.checkbox(&mut m.flip[0],"水平翻转");ui.checkbox(&mut m.flip[1],"垂直翻转");
        if ui.button("复位").clicked(){*m=Map::default();}
    });
}
pub(super) fn settings(ui:&mut Ui,h:&mut Healing,manual:bool,pattern:bool){
    ui.menu_button("设置",|ui|{
        ui.set_width(270.);
        ui.horizontal_wrapped(|ui|{
            super::ui::range(ui,&mut h.settings.range);
            ui.checkbox(&mut h.settings.ignore_adjust,"忽略调整层");
        });
        adaptation(ui,&mut h.settings,manual);
        if manual{
            ui.separator();
            transform(ui,if pattern{&mut h.tile}else{&mut h.shape});
            ui.horizontal_wrapped(|ui|{
                if pattern{ui.checkbox(&mut h.tile_aligned,"图案对齐");}
                ui.checkbox(&mut h.settings.smooth,"平滑取样");
            });
        }
        ui.separator();
        ui.horizontal_wrapped(|ui|{ui.checkbox(&mut h.visible,"修复范围");super::ui::number(ui,"叠加",&mut h.overlay,0.,100.,"%");});
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut h.settings.replace,"替换");
            if !h.settings.replace{super::ui::blend(ui,&mut h.settings.blend,false);}
        });
    });
}
pub(super) fn switch(ui:&mut Ui,code:u16)->Option<u16>{
    let mut tool=code;
    pick(ui,"修复工具",&mut tool,&[(279,"污点修复画笔"),(280,"修复画笔"),(281,"修补工具")]).then_some(tool)
}
impl Desk{
    pub(super) fn healing_options(&mut self,ui:&mut Ui,code:u16){
        let mut next=None;let mut open=false;
        let touch=self.android||self.shell.active_layout!=crate::shell::Mode::Desktop;
        let side=if touch{37.}else{26.};
        ui.scope(|ui|{
            if touch{ui.spacing_mut().interact_size.y=side;}
            next=switch(ui,code);
            let rt=&mut self.retouch;let h=&mut rt.healing;
            let brush=&mut rt.tips[5];
            if code==279{
                pick(ui,"修复方式",&mut h.settings.method,&[(Method::Content,"内容识别"),(Method::Nearby,"近似匹配"),
                    (Method::Texture,"纹理合成"),(Method::Eye,"红眼校正")]);
                if h.settings.method==Method::Eye{
                    pick(ui,"反光类型",&mut h.settings.white_eye,&[(false,"红色反光"),(true,"浅色反光")]);
                    ui.label("瞳孔大小");ui.add(egui::DragValue::new(&mut h.settings.pupil).range(1..=100).suffix("%"));
                    ui.label("加深量");ui.add(egui::DragValue::new(&mut h.settings.darken).range(0..=100).suffix("%"));
                    super::ui::number(ui,"定位直径",&mut brush.diameter,6.,1200.," px");
                    super::ui::number(ui,"不透明度",&mut brush.opacity,1.,100.,"%");
                    ui.label("点按或拖框选择一个瞳孔");return
                }
            }else{
                pick(ui,"修复来源",&mut h.pattern,&[(false,"取样"),(true,"图案")]);
                if h.pattern{open=icon(ui,Icon::Image,"选择修复图案",false,side).clicked();}
                else{
                    let s=&mut rt.sources;
                    if icon(ui,Icon::Pipette,"在画布上选择修复源",s.pick,side).clicked(){s.pick=!s.pick;}
                    egui::ComboBox::from_id_salt("rt-heal-slot").width(77.).selected_text(format!("源点 {}",s.index+1)).show_ui(ui,|ui|{
                        for k in 0..5{
                            let text=s.slots[k].as_ref().map_or_else(||"空".to_owned(),|a|format!("{}{:.0}, {:.0}",if a.fixed.is_some(){"固定 "}else{""},a.point[0],a.point[1]));
                            ui.selectable_value(&mut s.index,k,format!("源点 {} · {text}",k+1));
                        }
                    });
                    if ui.checkbox(&mut h.aligned,"对齐").changed()&&!h.aligned&&let Some(a)=&mut s.slots[s.index]{a.healing_destination=None;}
                    if ui.button("仿制源").clicked(){next=Some(296);}
                }
            }
            let pattern=h.pattern;
            settings(ui,h,code==280,pattern);
            super::ui::brush(ui,brush,if code==280{Kind::Heal}else{Kind::Spot});
            super::ui::number(ui,"不透明度",&mut brush.opacity,1.,100.,"%");
            super::ui::range(ui,&mut h.settings.range);
        });
        if open{self.pick_pattern();}
        if let Some(code)=next{self.retouch_command(code);}
    }
}
