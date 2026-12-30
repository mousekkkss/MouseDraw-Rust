use super::*;
use crate::dock::chrome::glyph;
use egui::{Align,Align2,FontId,Layout,ScrollArea,Sense,Stroke,StrokeKind,UiBuilder};
use lucide_icons::Icon;

#[derive(Clone,Copy,PartialEq,Eq)]
pub(super) enum Decision{Accept,Close,Stay,Defaults,Original}

pub(super) fn heading(ui:&mut Ui,title:&str){
    let c=widgets::color(ui);
    ui.horizontal(|ui|{
        let (r,_)=ui.allocate_exact_size(vec2(13.,17.),Sense::hover());
        widgets::stroke_diamond(ui,r.center(),5.,c.accent,c.accent);
        ui.label(RichText::new(title).size(14.).strong());
        let x=ui.available_width();
        if x>8.{
            let (r,_)=ui.allocate_exact_size(vec2((x-3.).max(1.),12.),Sense::hover());
            ui.painter().hline(r.x_range(),r.center().y,Stroke::new(1.,c.edge));
        }
    });
}
pub(super) fn primary(ui:&mut Ui,title:&str,on:bool)->bool{
    ui.add_enabled(on,egui::Button::new(RichText::new(title).color(C::WHITE).strong())
        .min_size(vec2(98.,34.)).fill(C::from_rgb(170,26,43)).corner_radius(3.)).clicked()
}
fn scroll(ui:&mut Ui,id:&'static str,draw:impl FnOnce(&mut Ui)){
    ui.set_clip_rect(ui.max_rect().intersect(ui.clip_rect()));
    ScrollArea::vertical().id_salt(id).auto_shrink([false,false]).show(ui,|ui|{
        egui::Frame::new().inner_margin(13.).show(ui,|ui|{
            ui.spacing_mut().item_spacing=vec2(6.,8.);
            ui.spacing_mut().interact_size.y=26.;
            draw(ui);
        });
    });
}
fn sub(ui:&mut Ui,id:&'static str,rect:Rect)->Ui{
    let mut child=ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect).layout(Layout::top_down(Align::Min)));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child
}
fn choose_format(ui:&mut Ui,s:&mut Settings,flat:bool){
    ui.horizontal(|ui|{
        ui.label("格式");
        egui::ComboBox::from_id_salt("format").selected_text(s.format.label()).width((ui.available_width()-4.).max(96.)).show_ui(ui,|ui|{
            for f in Format::ALL{
                if flat&&(f.layered()||f==Format::Tiff){continue;}
                ui.selectable_value(&mut s.format,f,f.label());
            }
        });
    });
}
fn options(ui:&mut Ui,s:&mut Settings,depth:Depth){
    if s.format.layered(){ui.small("按原始尺寸和通道位深保留图层结构。请另存 MDS 正本。");return;}
    if s.format==Format::Jpeg{
        ui.horizontal(|ui|{ui.label("品质");ui.add(egui::Slider::new(&mut s.quality,1..=100).suffix("%"));});
        ui.small("透明区域输出为白色。");
    }else{
        ui.checkbox(&mut s.alpha,"允许透明区域");
        if s.alpha{let mut hide=!s.paper;if ui.checkbox(&mut hide,"隐藏纸张").changed(){s.paper=!hide;}}
        if s.format==Format::Png{
            ui.checkbox(&mut s.indexed,"较小文件（索引色 PNG）");
            if !s.indexed{
                ui.horizontal(|ui|{
                    ui.label("通道位深");
                    let mut deep=s.depth.unwrap_or(depth)==Depth::Sixteen;
                    ui.selectable_value(&mut deep,false,"8 位");
                    ui.selectable_value(&mut deep,true,"16 位");
                    if deep!=(s.depth.unwrap_or(depth)==Depth::Sixteen){s.depth=Some(if deep{Depth::Sixteen}else{Depth::Eight});}
                });
            }
        }
        if s.format==Format::Tiff{ui.small("RGB 16 位，独立透明通道。");}
        if s.format==Format::WebP{ui.small("WebP 无损压缩");}
        if s.format==Format::Gif{ui.small("静态 GIF，透明边缘按 50% 阈值处理。");}
        if s.format==Format::Gif||s.format==Format::Png&&s.indexed{ui.checkbox(&mut s.dither,"颜色抖动");}
    }
}
fn labels(ui:&mut Ui,s:&mut Settings){
    if s.format.layered(){return;}
    ui.separator();heading(ui,"颜色空间");
    ui.checkbox(&mut s.convert_srgb,"转换为 sRGB");
    if s.format==Format::Gif{return;}
    ui.checkbox(&mut s.embed,"嵌入颜色配置文件");
    ui.separator();heading(ui,"元数据");
    ui.add(egui::TextEdit::singleline(&mut s.rights).hint_text("版权信息").char_limit(320).desired_width(f32::INFINITY));
    ui.add(egui::TextEdit::singleline(&mut s.contact).hint_text("联系方式").char_limit(320).desired_width(f32::INFINITY));
}
pub(super) fn preferences(ctx:&Context,p:&mut Preferences)->Decision{
    let mut out=Decision::Stay;
    let result=egui::Modal::new("delivery-preferences".into()).show(ctx,|ui|{
        ui.set_width((ctx.screen_rect().width()-55.).clamp(180.,414.));
        heading(ui,"导出首选项");
        ScrollArea::vertical().max_height((ctx.screen_rect().height()-154.).max(90.)).show(ui,|ui|{
            ui.spacing_mut().item_spacing.y=9.;
            ui.label("快速导出与默认设置");
            choose_format(ui,&mut p.settings,true);
            options(ui,&mut p.settings,Depth::Sixteen);
            let embed=p.settings.embed;
            labels(ui,&mut p.settings);
            p.pin_embed|=embed!=p.settings.embed;
            ui.checkbox(&mut p.library,"保存到当前工程目录");
            ui.small("设置仅保存在本设备。快速导出使用原始画布尺寸。");
        });
        ui.separator();
        ui.horizontal(|ui|{
            if ui.button("恢复默认").clicked(){*p=Default::default();}
            ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                if primary(ui,"确定",true){out=Decision::Accept;}
                if ui.button("取消").clicked(){out=Decision::Close;}
            });
        });
    });
    if result.should_close(){Decision::Close}else{out}
}

pub(super) struct Form{
    pub owner:Owner,
    pub recipe:Batch,
    pub proof:proof::Proof,
    pub library:bool,
    web:bool,batch:bool,
    tab:usize,
    locked:bool,
    aspect:f64,
    index:usize,
    selected:Vec<u64>,
    add:[u32;2],
}
fn selectable(l:&Layer)->bool{!mousedraw_canvas::effect::adjustment(l)}
impl Form{
    pub fn new(d:&Desk,id:&str,prefs:&Preferences)->Self{
        let doc=d.editor.doc();
        let web=id=="exportWeb";
        let batch=id=="batchExport";
        let layers=matches!(id,"exportLayers"|"exportLayer");
        let settings=if web{Settings::web()}else{prefs.for_document(doc).settings};
        let mut selected=d.selected_layers();
        if id=="exportLayer"{selected=vec![doc.active];}
        selected.retain(|&id|doc.layer(id).is_some_and(selectable));
        if selected.is_empty()&&selectable(doc.active_layer()){selected.push(doc.active);}
        let prefix=if id=="exportLayer"{doc.active_layer().name.clone()}else{d.projects.current.title.clone()};
        let mode=if layers||batch&&selected.len()>1{Mode::Layers}else{Mode::Current};
        let mut proof=proof::Proof::default();
        proof.pair=web;
        let recipe=Batch{mode,layers:selected.clone(),formats:vec![settings.format],settings,
            prefix:output::safe_name(&prefix),suffixes:if batch{vec![]}else{vec![String::new()]},..Default::default()};
        Self{owner:Owner::new(d),recipe,proof,library:prefs.library,web,batch,locked:true,
            tab:2,aspect:f64::from(doc.width)/f64::from(doc.height),index:0,selected,add:doc.dimensions()}
    }
    pub fn format(&self)->Format{self.recipe.formats.first().copied().unwrap_or_default()}
    pub fn regions(d:&Desk,items:Vec<(String,[i32;4])>,prefs:&Preferences)->Result<Self>{
        let Some((name,_))=items.first()else{return Err("请选择至少一个切片或画板".into());};
        let mut form=Self::new(d,"export",prefs);
        if items.len()==1{form.recipe.prefix=output::safe_name(name);}
        form.recipe.regions=items;
        form.plan(d.editor.doc())?;
        let [_,_,width,height]=form.recipe.regions[0].1;
        form.aspect=f64::from(width)/f64::from(height);
        form.add=[width as u32,height as u32];
        form.library=false;
        Ok(form)
    }
    pub fn plan(&self,doc:&Document)->Result<Plan>{
        if self.recipe.settings.format.layered()&&self.recipe.mode!=Mode::Current{return Err("请切换为整幅工程导出".into());}
        Plan::new(doc,self.recipe.clone())
    }
    fn set_batch(&mut self,yes:bool){
        self.batch=yes;
        self.web=false;
        self.index=0;
        self.proof=Default::default();
        self.recipe.settings.image=None;
        self.recipe.settings.canvas=None;
        self.recipe.settings.trim=false;
        if yes{
            self.recipe.suffixes.clear();
            if self.recipe.settings.format.layered(){self.recipe.settings.format=Format::Png;}
            self.recipe.formats=vec![self.recipe.settings.format];
        }else{
            self.recipe.mode=Mode::Current;
            self.recipe.formats=vec![self.recipe.settings.format];
            self.recipe.sizes=vec![Size::Percent(100.)];
            self.recipe.suffixes=vec![String::new()];
        }
    }
    fn header(&mut self,ui:&mut Ui,decision:&mut Decision,narrow:bool){
        let c=widgets::color(ui);
        let r=ui.max_rect();
        let p=ui.painter();
        p.hline(r.left()..=r.left()+r.width()*0.24,r.top()+1.,Stroke::new(3.,C::from_rgb(172,41,61)));
        p.hline(r.x_range(),r.bottom()-1.,Stroke::new(1.,c.edge));
        let mid=r.center().y;
        widgets::stroke_diamond(ui,pos2(r.left()+23.,mid),8.,c.accent,c.accent);
        p.text(pos2(r.left()+41.,mid),Align2::LEFT_CENTER,if self.batch{"批量导出"}else{"导出作品"},FontId::proportional(17.),c.text);
        if !narrow{
            p.text(pos2(r.left()+130.,mid),Align2::LEFT_CENTER,if self.batch{"BATCH EXPORT"}else if self.web{"WEB"}else{"EXPORT AS"},FontId::proportional(11.),c.sub);
        }
        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
            ui.add_space(8.);
            if widgets::icon(ui,Icon::X,"关闭",false,31.).clicked(){*decision=Decision::Close;}
            if widgets::icon(ui,Icon::SlidersHorizontal,"导出首选项",false,31.).clicked(){*decision=Decision::Defaults;}
            if !narrow&&self.recipe.regions.is_empty(){
                let title=if self.batch{"导出为…"}else{"批量导出…"};
                if ui.button(title).clicked(){self.set_batch(!self.batch);}
            }
        });
    }
    fn modes(&mut self,ui:&mut Ui,doc:&Document){
        let old=self.recipe.mode;
        ui.horizontal_centered(|ui|{
            ui.add_space(10.);
            for (mode,label) in [(Mode::Current,"当前成图"),(Mode::Variations,"角色差分"),(Mode::Layers,"独立图层")]{
                ui.selectable_value(&mut self.recipe.mode,mode,label);
            }
            if !self.recipe.compositions.is_empty(){
                ui.selectable_value(&mut self.recipe.mode,Mode::Compositions,"图层复合");
            }
            if ui.available_width()>215.{
                ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
                    ui.add_space(16.);
                    ui.small(format!("{} × {} px    RGB / {} 位",doc.width,doc.height,if doc.depth==Depth::Eight{8}else{16}));
                });
            }
        });
        if old!=self.recipe.mode{self.index=0;}
    }
    fn footer(&mut self,ui:&mut Ui,total:Result<(usize,usize)>,out:&mut Decision){
        let c=widgets::color(ui);
        let r=ui.max_rect();
        ui.painter().hline(r.x_range(),r.top(),Stroke::new(1.,c.edge));
        let count=total.as_ref().map_or(0,|&(_,n)|n);
        ui.with_layout(Layout::right_to_left(Align::Center),|ui|{
            ui.add_space(8.);
            let caption=if count>1{format!("导出 {count} 张")}else{"导出".into()};
            if primary(ui,&caption,count!=0){*out=Decision::Accept;}
            if ui.add_sized([54.,32.],egui::Button::new("取消")).clicked(){*out=Decision::Close;}
            if ui.available_width()>365.{
                ui.checkbox(&mut self.library,"保存到工程目录");
            }
            ui.with_layout(Layout::left_to_right(Align::Center),|ui|{
                ui.add_space(10.);
                let name=match total{
                    Err(e)=>e,
                    Ok((views,n)) if n>1=>format!("{n} 张　{views} 个画面 · {}",if self.library{"工程目录"}else{"ZIP 压缩包"}),
                    Ok(_)=>format!("{}.{}",output::safe_name(&self.recipe.prefix),self.format().extension()),
                };
                ui.add(egui::Label::new(RichText::new(&name).color(if count==0{c.accent}else{c.sub})).truncate()).on_hover_text(name);
            });
        });
    }

    fn scales(&mut self,ui:&mut Ui){
        heading(ui,"缩放全部");
        let mut remove=None;
        let n=self.recipe.sizes.len();
        for i in 0..n{
            ui.push_id(i,|ui|{
                ui.horizontal(|ui|{
                    if let Size::Percent(value)=&mut self.recipe.sizes[i]{
                        ui.add(egui::DragValue::new(value).range(1.0..=1000.).suffix("%"));
                    }
                    ui.add(egui::TextEdit::singleline(&mut self.recipe.suffixes[i]).hint_text("后缀").desired_width(62.).char_limit(24));
                    if n>1&&widgets::icon(ui,Icon::X,"移除倍率",false,23.).clicked(){remove=Some(i);}
                });
            });
        }
        if let Some(i)=remove{self.recipe.sizes.remove(i);self.recipe.suffixes.remove(i);}
        if n<12&&ui.button("＋  添加倍率").clicked(){
            let next=[200.,50.,300.,25.,100.,75.,150.,10.,33.,125.,30.,400.,500.].into_iter()
                .find(|&v|!self.recipe.sizes.contains(&Size::Percent(v))).unwrap_or(100.);
            self.recipe.sizes.push(Size::Percent(next));
            self.recipe.suffixes.push(format!("@{}x",next/100.));
        }
    }
    fn layer_list(&mut self,ui:&mut Ui,doc:&Document){
        ui.horizontal_wrapped(|ui|{
            if ui.button("选中图层").clicked(){self.recipe.layers=self.selected.clone();self.index=0;}
            if ui.button("全部").clicked(){self.recipe.layers=doc.layers.iter().filter(|l|selectable(l)).rev().map(|l|l.id).collect();}
            if ui.button("清空").clicked(){self.recipe.layers.clear();}
        });
        if self.batch{ui.checkbox(&mut self.recipe.settings.trim,"裁掉四周透明区域");}
        let mut available=doc.layers.iter().filter(|l|selectable(l)).collect::<Vec<_>>();
        available.reverse();
        for l in available{
            ui.push_id(l.id,|ui|{
                let active=self.recipe.layers.iter().position(|&id|id==l.id);
                let mut selected=active.is_some();
                let hot=active==Some(self.index/(self.recipe.sizes.len()*self.recipe.formats.len()).max(1));
                ui.horizontal(|ui|{
                    if ui.checkbox(&mut selected,"").changed(){
                        if let Some(i)=active{self.recipe.layers.remove(i);}else{self.recipe.layers.push(l.id);}
                    }
                    let (r,_)=ui.allocate_exact_size(vec2(20.,26.),Sense::hover());
                    glyph(ui,r,if l.group{Icon::Folder}else{Icon::Layers},16.,widgets::color(ui).sub);
                    let click=ui.add(egui::Button::new(&l.name).selected(hot).frame(false).truncate());
                    if click.clicked(){
                        if !self.recipe.layers.contains(&l.id){self.recipe.layers.push(l.id);}
                        let v=self.recipe.layers.iter().position(|&id|id==l.id).unwrap_or(0);
                        self.index=v*self.recipe.sizes.len()*self.recipe.formats.len();
                    }
                });
            });
        }
    }
    fn sources(&mut self,ui:&mut Ui,doc:&Document){
        if self.recipe.settings.format.layered(){
            heading(ui,"完整工程");
            ui.label(format!("{} 个图层与文件夹",doc.layers.len()));
            ui.small("切换为 PNG 等平面格式可单选图层与设置多倍率。");
            return;
        }
        self.scales(ui);
        ui.separator();
        heading(ui,"输出列表");
        if !self.recipe.regions.is_empty(){
            let step=(self.recipe.sizes.len()*self.recipe.formats.len()).max(1);
            ui.small(format!("已选择 {} 个区域",self.recipe.regions.len()));
            ScrollArea::vertical().id_salt("region-names").max_height(360.).show_rows(ui,25.,self.recipe.regions.len(),|ui,rows|{
                for row in rows{
                    let (name,[x,y,w,h])=&self.recipe.regions[row];
                    let selected=row==self.index/step;
                    if ui.add(egui::Button::new(format!("{name} · {w} × {h}")).selected(selected).frame(false).truncate())
                        .on_hover_text(format!("左上角 {x}, {y}")).clicked(){self.index=row*step;}
                }
            });
            return;
        }
        ui.horizontal_wrapped(|ui|{
            if ui.selectable_value(&mut self.recipe.mode,Mode::Current,"整幅作品").clicked(){self.index=0;}
            if ui.selectable_value(&mut self.recipe.mode,Mode::Layers,"图层").clicked(){self.index=0;}
        });
        if self.recipe.mode==Mode::Layers{self.layer_list(ui,doc);}
        else{ui.label(&self.recipe.prefix);ui.small(format!("{} × {} px",doc.width,doc.height));}
        ui.separator();
        if ui.button("批量导出 · 角色差分").clicked(){self.set_batch(true);}
    }
    fn settings(&mut self,ui:&mut Ui,doc:&Document,narrow:bool){
        if narrow{
            if self.recipe.regions.is_empty()&&ui.button(if self.batch{"返回导出为"}else{"批量导出 · 角色差分"}).clicked(){self.set_batch(!self.batch);return;}
            ui.checkbox(&mut self.library,"保存到当前工程目录");
        }
        if self.batch{self.batch_settings(ui,doc);return;}
        heading(ui,"文件设置");
        ui.add(egui::TextEdit::singleline(&mut self.recipe.prefix).hint_text("文件名").char_limit(86).desired_width(f32::INFINITY));
        let s=&mut self.recipe.settings;
        choose_format(ui,s,self.web||self.recipe.mode==Mode::Layers||self.recipe.sizes.len()>1||!self.recipe.regions.is_empty());
        self.recipe.formats=vec![s.format];
        options(ui,s,doc.depth);
        if s.format.layered(){
            s.image=None;s.canvas=None;s.trim=false;
            return;
        }
        ui.separator();heading(ui,"图像大小");
        if self.recipe.regions.len()>1{
            ui.label("各区域保持原始尺寸。可在输出列表添加统一倍率。");
            labels(ui,s);
            return;
        }
        let natural=self.recipe.regions.first().map_or_else(||doc.dimensions(),|(_,a)|[a[2] as u32,a[3] as u32]);
        let before=s.image.unwrap_or(natural);
        let mut image=before;
        let mut canvas=s.canvas.unwrap_or(before);
        ui.horizontal(|ui|{
            ui.label("宽度");ui.add(egui::DragValue::new(&mut image[0]).range(1..=65536).suffix(" px"));
            ui.toggle_value(&mut self.locked,"锁比例");
        });
        ui.horizontal(|ui|{
            ui.label("高度");ui.add(egui::DragValue::new(&mut image[1]).range(1..=65536).suffix(" px"));
        });
        if self.locked{
            if image[0]!=before[0]{image[1]=(image[0] as f64/self.aspect).round().clamp(1.,65536.) as u32;}
            else if image[1]!=before[1]{image[0]=(image[1] as f64*self.aspect).round().clamp(1.,65536.) as u32;}
        }else{self.aspect=image[0] as f64/image[1].max(1) as f64;}
        ui.horizontal(|ui|{
            ui.label("缩放");
            egui::ComboBox::from_id_salt("resize-percent").selected_text(format!("{:.1}%",100.*image[0] as f32/natural[0] as f32)).show_ui(ui,|ui|{
                for p in [10,25,33,50,75,100,125,150,200,300,400,500]{
                    if ui.button(format!("{p}%")).clicked(){
                        image=natural.map(|n|((n*p+50)/100).clamp(1,65536));
                        self.aspect=natural[0] as f64/natural[1] as f64;
                    }
                }
            });
        });
        if canvas==before{canvas=image;}
        s.image=Some(image);
        ui.horizontal(|ui|{
            ui.label("重新取样");
            egui::ComboBox::from_id_salt("resample").selected_text(s.sampler.label())
                .width((ui.available_width()-6.).max(100.)).show_ui(ui,|ui|{
                    for method in Sampler::ALL{ui.selectable_value(&mut s.sampler,method,method.label());}
                });
        });
        ui.separator();heading(ui,"画布大小");
        ui.horizontal(|ui|{
            ui.label("宽度");ui.add(egui::DragValue::new(&mut canvas[0]).range(1..=65536).suffix(" px"));
            if ui.button("复位").clicked(){canvas=image;}
        });
        ui.horizontal(|ui|{
            ui.label("高度");ui.add(egui::DragValue::new(&mut canvas[1]).range(1..=65536).suffix(" px"));
        });
        s.canvas=Some(canvas);
        if canvas!=image{ui.small("图像居中，超出部分裁掉，其余按透明度设置留边。");}
        labels(ui,s);
    }

    fn variations(&mut self,ui:&mut Ui,doc:&Document){
        heading(ui,"按组组合");
        ui.small("每组选一项组合，组外可见内容保持不变。");
        let parents=doc.layers.iter().rev().filter(|l|l.group).map(|l|Some(l.id)).chain([None]);
        for parent in parents{
            let children=doc.layers.iter().filter(|l|l.parent==parent&&selectable(l)).rev().collect::<Vec<_>>();
            if children.is_empty(){continue;}
            let name=parent.and_then(|id|doc.layer(id)).map_or("顶层图层",|l|l.name.as_str());
            ui.push_id(parent,|ui|{
                let c=widgets::color(ui);
                let at=self.recipe.axes.iter().position(|a|a.parent==parent);
                let mut on=at.is_some();
                egui::Frame::new().inner_margin(9.).corner_radius(5.).stroke(Stroke::new(1.,c.edge))
                    .fill(if on{c.sheet}else{ui.visuals().panel_fill}).show(ui,|ui|{
                    ui.set_min_width((ui.available_width()-2.).max(20.));
                    ui.horizontal(|ui|{
                        if ui.checkbox(&mut on,name).changed(){
                            if let Some(i)=at{self.recipe.axes.remove(i);}
                            else{self.recipe.axes.push(Axis{parent,selected:children.iter().map(|l|l.id).collect(),
                                optional:false,preserve_others:parent.is_none()});}
                        }
                        ui.small(format!("{} 项",children.len()));
                    });
                    if on&&let Some(axis)=self.recipe.axes.iter_mut().find(|a|a.parent==parent){
                        ui.horizontal_wrapped(|ui|{
                            for l in children{
                                toggle(ui,&l.name,&mut axis.selected,l.id);
                            }
                        });
                        ui.checkbox(&mut axis.optional,format!("加入「无{name}」"));
                        if parent.is_none(){ui.checkbox(&mut axis.preserve_others,"保留未勾选的顶层图层");}
                    }
                });
            });
        }
    }
    fn batch_settings(&mut self,ui:&mut Ui,doc:&Document){
        match self.recipe.mode{
            Mode::Layers=>{heading(ui,"独立图层");self.layer_list(ui,doc);}
            Mode::Variations=>self.variations(ui,doc),
            Mode::Current=>{},
            Mode::Compositions=>{ui.label(format!("{} 个复合",self.recipe.compositions.len()));}
        }
        ui.separator();heading(ui,"文件格式");
        ui.horizontal_wrapped(|ui|{
            for f in [Format::Png,Format::Jpeg,Format::WebP,Format::Tiff]{
                toggle(ui,f.extension().to_ascii_uppercase().as_str(),&mut self.recipe.formats,f);
            }
        });
        self.recipe.settings.format=self.format();
        if self.recipe.formats.contains(&Format::Png)&&doc.depth==Depth::Sixteen{
            let mut deep=self.recipe.settings.depth!=Some(Depth::Eight);
            if ui.checkbox(&mut deep,"保留 16 位 PNG").changed(){self.recipe.settings.depth=Some(if deep{Depth::Sixteen}else{Depth::Eight});}
        }
        if self.recipe.formats.contains(&Format::Jpeg){
            ui.add(egui::Slider::new(&mut self.recipe.settings.quality,1..=100).text("JPEG 品质"));
        }
        if self.recipe.mode!=Mode::Layers{
            let mut hidden=!self.recipe.settings.paper;
            if ui.checkbox(&mut hidden,"隐藏纸张，保留透明区域").changed(){
                self.recipe.settings.paper=!hidden;self.recipe.settings.alpha=true;
            }
            ui.collapsing(format!("排除背景或其他图层 · {} 项",self.recipe.exclude.len()),|ui|{
                ui.horizontal_wrapped(|ui|{
                    for l in doc.layers.iter().rev(){toggle(ui,&l.name,&mut self.recipe.exclude,l.id);}
                });
            });
        }
        ui.separator();heading(ui,"输出尺寸");
        ui.horizontal_wrapped(|ui|{
            for n in [100,75,50,25,200]{toggle(ui,&format!("{n}%"),&mut self.recipe.sizes,Size::Percent(n as f64));}
        });
        ui.horizontal_wrapped(|ui|{
            ui.add(egui::DragValue::new(&mut self.add[0]).range(1..=65536).suffix(" px"));
            ui.label("×");
            ui.add(egui::DragValue::new(&mut self.add[1]).range(1..=65536).suffix(" px"));
            if ui.button("加入").clicked()&&!self.recipe.sizes.contains(&Size::Pixels(self.add)){self.recipe.sizes.push(Size::Pixels(self.add));}
        });
        ui.horizontal_wrapped(|ui|{
            for size in self.recipe.sizes.clone(){
                if let Size::Pixels([w,h])=size{toggle(ui,&format!("{w} × {h}  ×"),&mut self.recipe.sizes,size);}
            }
        });
        ui.horizontal_wrapped(|ui|{
            ui.selectable_value(&mut self.recipe.fit,Fit::Contain,"等比留边");
            ui.selectable_value(&mut self.recipe.fit,Fit::Cover,"居中裁切");
            ui.selectable_value(&mut self.recipe.fit,Fit::Stretch,"拉伸铺满");
        });
        ui.separator();heading(ui,"文件名称与位置");
        ui.add(egui::TextEdit::singleline(&mut self.recipe.prefix).hint_text("文件名前缀").char_limit(86));
        ui.checkbox(&mut self.library,"保存到当前工程目录");
        if !self.library{ui.small("多张图片将打包为 ZIP，并附上文件清单。");}
    }

    fn center(&mut self,ui:&mut Ui,d:&Desk,total:usize){
        let r=ui.max_rect();
        ui.painter().rect_filled(r,0.,widgets::color(ui).mist);
        let multi=total>1;
        let mut area=r;
        if multi{area.max.y-=43.;}
        let mut show=sub(ui,"proof",area);
        self.index=self.index.min(total.saturating_sub(1));
        if total>0{
            self.proof.show(&mut show,d,self.recipe.clone(),self.index,self.batch);
        }else{
            self.proof=Default::default();
            let text=self.plan(d.editor.doc()).err().unwrap_or_default();
            let galley=ui.painter().layout(text,FontId::proportional(14.),widgets::color(ui).sub,(r.width()-32.).max(30.));
            ui.painter().galley(r.center()-galley.size()*0.5,galley,widgets::color(ui).sub);
        }
        if multi{
            let mut controls=sub(ui,"output-choices",Rect::from_min_max(pos2(r.left()+6.,area.bottom()),r.max-vec2(6.,0.)));
            controls.horizontal_centered(|ui|{
                if widgets::icon(ui,Icon::ChevronLeft,"上一项",false,28.).clicked(){self.index=(self.index+total-1)%total;}
                if ui.available_width()>165.{
                    ui.spacing_mut().slider_width=(ui.available_width()-112.).max(45.);
                    ui.add(egui::Slider::new(&mut self.index,0..=total-1).show_value(false));
                }
                ui.small(format!("{} / {total}",self.index+1));
                if widgets::icon(ui,Icon::ChevronRight,"下一项",false,28.).clicked(){self.index=(self.index+1)%total;}
            });
        }
    }
    pub fn show(&mut self,d:&Desk,ctx:&Context)->Decision{
        let mut out=Decision::Stay;
        let dims=ctx.screen_rect().size();
        let wide=dims.x>=if self.batch{720.}else{876.};
        let w=(dims.x-if wide{32.}else{18.}).clamp(196.,if self.batch{1070.}else{1260.});
        let h=(dims.y-if wide{44.}else{24.}).clamp(240.,874.);
        let doc=d.editor.doc();
        let result=egui::Modal::new("export-window".into()).frame(egui::Frame::NONE).show(ctx,|ui|{
            let (frame,_)=ui.allocate_exact_size(vec2(w,h),Sense::hover());
            let chrome=widgets::color(ui);
            let p=ui.painter();
            p.rect_filled(frame,8.,ui.visuals().panel_fill);
            p.rect_stroke(frame,8.,Stroke::new(1.,chrome.edge),StrokeKind::Inside);
            let mut header=frame;
            header.max.y=header.min.y+if wide{55.}else{43.};
            self.header(&mut sub(ui,"main-title",header),&mut out,!wide);
            let mut footer=frame;
            footer.min.y=footer.max.y-if wide{58.}else{45.};
            let mut content=Rect::from_min_max(header.left_bottom(),footer.right_top());
            if self.batch{
                let mut bar=content;bar.max.y=bar.min.y+if wide{56.}else{36.};
                self.modes(&mut sub(ui,"batch-mode",bar),doc);
                content.min.y=bar.bottom();
                ui.painter().hline(bar.x_range(),bar.bottom(),Stroke::new(1.,chrome.edge));
            }
            if !wide{
                let mut bar=content;bar.max.y=bar.min.y+37.;
                sub(ui,"output-pages",bar).horizontal_centered(|ui|{
                    ui.add_space(8.);
                    if !self.batch{ui.selectable_value(&mut self.tab,0,"输出列表");}
                    ui.selectable_value(&mut self.tab,1,"预览");
                    ui.selectable_value(&mut self.tab,2,"设置");
                });
                content.min.y=bar.bottom();
                if self.batch&&self.tab==0{self.tab=2;}
            }
            let mut middle=content;
            if !self.batch&&(wide||self.tab==0){
                let mut left=content;
                if wide{
                    left.max.x=left.min.x+(w*0.21).clamp(206.,256.);
                    ui.painter().vline(left.right(),left.y_range(),Stroke::new(1.,chrome.edge));
                    middle.min.x=left.right()+1.;
                }
                scroll(&mut sub(ui,"source-list",left),"items",|ui|self.sources(ui,doc));
            }
            if wide||self.tab==2{
                let mut right=content;
                if wide{
                    let controls=if self.batch{(w*0.4).clamp(305.,433.)}else{(w*0.26).clamp(278.,316.)};
                    right.min.x=right.max.x-controls;
                    ui.painter().vline(right.left(),right.y_range(),Stroke::new(1.,chrome.edge));
                    middle.max.x=right.left()-1.;
                }
                scroll(&mut sub(ui,"output-settings",right),"settings",|ui|{
                    if !self.batch&&!self.web&&self.recipe.mode==Mode::Current
                        &&self.recipe.regions.is_empty()&&d.has_embedded_source(){
                        if ui.button("另存内嵌原件…").on_hover_text("取回导入时的文件，不合入当前画布修改").clicked(){
                            out=Decision::Original;
                        }
                        ui.separator();
                    }
                    self.settings(ui,doc,!wide);
                });
            }
            let status=self.plan(doc).map(|plan|(plan.count(),plan.total()));
            if wide||self.tab==1{
                self.center(&mut sub(ui,"preview-pane",middle),d,status.as_ref().map_or(0,|p|p.1));
            }else{self.proof=Default::default();}
            self.footer(&mut sub(ui,"bottom",footer),status,&mut out);
        });
        if result.should_close(){Decision::Close}else{out}
    }
}
fn toggle<T:PartialEq>(ui:&mut Ui,label:&str,items:&mut Vec<T>,item:T){
    let i=items.iter().position(|v|*v==item);
    if ui.selectable_label(i.is_some(),label).clicked(){
        if let Some(i)=i{items.remove(i);}else{items.push(item);}
    }
}
