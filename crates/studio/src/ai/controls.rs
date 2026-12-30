//! Portable generation parameters. Each field is edited on a copy, so
//! restoration or an IME composition generates at most one checkpoint group.
use super::*;
use generation::{novel,Source as InputSource,Scope,Placement,Region};
use previews::Media;

pub(super) fn choices(ui:&mut Ui,label:&str,value:&mut String,items:&[(&str,&str)]){
    let shown=items.iter().find(|v|v.0==value.as_str()).map_or(value.as_str(),|v|v.1).to_owned();
    ui.horizontal(|ui|{
        if !label.is_empty(){ui.label(label);}
        egui::ComboBox::from_id_salt(("options",label)).width((ui.available_width()-4.).max(66.)).selected_text(shown).show_ui(ui,|ui|{
            for &(id,name)in items{ui.selectable_value(value,id.to_owned(),name);}
        });
    });
}
pub(super) fn option<T:PartialEq+Copy>(ui:&mut Ui,label:&str,value:&mut T,all:&[T],name:impl Fn(T)->&'static str){
    ui.horizontal(|ui|{
        ui.label(label);
        egui::ComboBox::from_id_salt(("choose",label)).selected_text(name(*value)).width((ui.available_width()-4.).max(60.)).show_ui(ui,|ui|{
            for &v in all{ui.selectable_value(value,v,name(v));}
        });
    });
}
pub(super) fn slider<T:egui::emath::Numeric>(ui:&mut Ui,name:&str,val:&mut T,span:std::ops::RangeInclusive<T>){
    ui.label(RichText::new(name).size(12.5).strong());
    ui.spacing_mut().slider_width=(ui.available_width()-68.).max(52.);
    let decimals = if T::INTEGRAL { 0 } else { 3 };
    ui.add(egui::Slider::new(val,span).max_decimals(decimals));
}
pub(super) fn line(ui:&mut Ui,hint:&str,v:&mut String,limit:usize){
    ui.add(egui::TextEdit::singleline(v).hint_text(hint).desired_width(f32::INFINITY).char_limit(limit));
}
pub(super) fn words(ui:&mut Ui,title:&str,value:&mut String,n:usize){
    ui.add(egui::TextEdit::multiline(value).hint_text(title).desired_rows(n).desired_width(f32::INFINITY).char_limit(8192));
}
fn characters(ui:&mut Ui,p:&mut Params){
    let mut remove=None;
    for (i,c)in p.characters.iter_mut().enumerate(){
        ui.push_id(i,|ui|{
            ui.horizontal(|ui|{ui.strong(format!("角色 {}",i+1));if ui.small_button("移除").clicked(){remove=Some(i);}});
            words(ui,"角色提示词",&mut c.prompt,2);
            words(ui,"角色负面提示词",&mut c.negative,1);
            if p.use_coords{
                ui.horizontal(|ui|{
                    ui.label("位置");
                    for (axis,v) in [("X ",&mut c.x),("Y ",&mut c.y)]{
                        ui.add(egui::DragValue::new(v).prefix(axis).range(0.0..=1.0).speed(0.01));
                    }
                });
            }
        });
    }
    if let Some(i)=remove{p.characters.remove(i);}
    ui.horizontal_wrapped(|ui|{
        if p.characters.len()<12&&ui.button("添加角色").clicked(){p.characters.push(Default::default());}
        ui.checkbox(&mut p.use_coords,"角色定位");
    });
}
impl Room{
    pub(super) fn controls(&mut self,d:&mut Desk,b:&mut Book,ui:&mut Ui){
        let full=self.full;
        let size=b.size(d,full);
        let mut p=b.local(full).clone();
        let step=self.subpage;
        if step==0{
            card(ui,"图像服务",|ui|{
                ui.horizontal_wrapped(|ui|{
                    if ui.selectable_label(p.rat.is_none(),"NovelAI").clicked()&&p.rat.is_some(){self.rat_previous=p.rat.take();}
                    if ui.selectable_label(p.rat.is_some(),"Rat Image AI").clicked()&&p.rat.is_none(){p.rat=Some(self.rat_previous.clone().unwrap_or_default());}
                    if ui.small_button("连接设置").clicked(){self.services.dialog=true;}
                });
                if full{
                    ui.horizontal(|ui|{
                        ui.selectable_value(&mut p.mode,Mode::Refine,"分区精修");
                        ui.selectable_value(&mut p.mode,Mode::Text,"框内文生图");
                    });
                }else{
                    ui.horizontal_wrapped(|ui|{for mode in generation::MODES{ui.selectable_value(&mut p.mode,mode,mode.name());}});
                }
                if let Some(config)=&mut p.rat{self.rat_controls(d,ui,config);}
                else{choices(ui,"模型",&mut p.model,&novel::MODELS);}
                ui.horizontal_wrapped(|ui|{
                    if !full&&ui.button("独立工作台").clicked(){self.board_mode(true);}
                    if ui.button("导入参数").clicked(){let res=self.files.open(d,b,full,files::In::Parameters);self.tell(res);}
                    if ui.button("导出参数").clicked(){let res=self.files.save(d,b,full,files::Out::Parameters);self.tell(res);}
                });
            });
        }
        if step==0||step==1{
            if full||p.mode!=Mode::Text||step==1{
                card(ui,if full{"生成来源"}else{"底图与选区"},|ui|{
                    if full{
                        use jobs::Base;
                        option(ui,"取样",&mut self.jobs.base,&[Base::Original,Base::Blended,Base::Previous],|n|match n{
                            Base::Original=>"工作台底图",Base::Blended=>"融合结果",Base::Previous=>"当前候选"
                        });
                        if p.mode==Mode::Text{small(ui,"框内文生图不会发送底图");}
                    }else{drawing_source(d,ui,&mut p,size);}
                    if p.mode==Mode::Text{
                        if !full{
                            choices(ui,"目标",&mut p.text_target,&[("canvas","画布"),("box","当前精修框")]);
                        }
                        if full||p.text_target=="box"{
                            ui.checkbox(&mut p.text_fit,"按精修框匹配尺寸");
                            ui.checkbox(&mut p.text_box_words,"使用框内提示词");
                            ui.checkbox(&mut p.text_references,"带上参考图");
                        }
                    }
                    if !full&&matches!(p.mode,Mode::Refine|Mode::Text){
                        if ui.button("绘制精修框").clicked(){self.page=Page::Boxes;self.regions.hidden=false;self.regions.edit=true;}
                    }
                });
            }
            self.references(d,b,ui,&mut p);
        }
        if step==0||step==2{
            card(ui,"提示词",|ui|{
                words(ui,"描述要生成的画面",&mut p.prompt,4);
                small(ui,"负面提示词");
                words(ui,"不希望出现的内容",&mut p.negative,2);
                ui.checkbox(&mut p.quality,"加入质量词");
                if p.rat.is_none()&&!novel::is_v3(&p.model){
                    egui::CollapsingHeader::new(format!("角色提示词  {}",p.characters.len())).default_open(!p.characters.is_empty())
                        .show(ui,|ui|characters(ui,&mut p));
                }
                if self.last_action.is_some()&&ui.small_button("沿用上次提示词").clicked()&&let Some(v)=&self.last_action{
                    p.prompt.clone_from(&v.prompt);p.negative.clone_from(&v.negative);p.characters.clone_from(&v.characters);
                }
            });
        }
        if step==0||step==3{
            card(ui,"生成参数",|ui|{
                if p.mode!=Mode::Text{
                    ui.horizontal_wrapped(|ui|{
                        for (name,strength,noise,blend)in [("轻度润色",0.26,0.02,"source-over"),("线稿上色",0.52,0.07,"multiply"),("尝试配色",0.57,0.04,"color"),("光影变化",0.48,0.07,"soft-light")]{
                            if ui.small_button(name).clicked(){p.strength=strength;p.noise=noise;p.result_blend=blend.into();}
                        }
                    });
                    slider(ui,"重绘强度",&mut p.strength,0.0..=1.);
                    if p.rat.is_none(){slider(ui,"噪声",&mut p.noise,0.0..=1.);}
                }
                if let Some(s)=&mut p.rat{catalog::advanced(ui,s);}
                else{
                    slider(ui,"步数",&mut p.steps,1..=50);
                    slider(ui,"引导强度",&mut p.scale,1.0..=20.);
                    choices(ui,"采样器",&mut p.sampler,&novel::SAMPLERS);
                }
                ui.horizontal_wrapped(|ui|{
                    ui.label("种子");
                    if let Some(seed)=self.jobs.last_seed&&ui.small_button("沿用上次").clicked(){p.seed=seed.to_string();}
                    if ui.small_button("随机").clicked(){p.seed.clear();}
                });
                line(ui,"留空使用随机种子",&mut p.seed,10);
                if p.rat.is_none(){
                    ui.collapsing("高级设置",|ui|{
                        slider(ui,"引导重缩放",&mut p.rescale,0.0..=1.);
                        if !novel::is_v5(&p.model){choices(ui,"噪声计划",&mut p.schedule,&novel::SCHEDULES);}
                        if p.mode!=Mode::Text{
                            line(ui,"噪声种子 · 默认与种子一致",&mut p.noise_seed,10);
                            ui.checkbox(&mut p.color_correct,"颜色校正");
                            ui.checkbox(&mut p.white_base,"用白色衬底");
                            ui.checkbox(&mut p.original,"保留原图");
                            ui.checkbox(&mut p.compact,"压缩输入");
                        }
                        if novel::is_v3(&p.model){
                            ui.checkbox(&mut p.smea,"SMEA");
                            ui.add_enabled_ui(p.smea,|ui|{ui.checkbox(&mut p.dynamic,"动态 SMEA");});
                        }else{
                            ui.checkbox(&mut p.variety,"增强变化");
                            if novel::is_v5(&p.model){ui.checkbox(&mut p.transparent,"透明背景");}
                        }
                        ui.checkbox(&mut p.decrisper,"抑制过曝");
                    });
                }
            });
        }
        if step==0||step==4{
            card(ui,"图像尺寸",|ui|{
                if p.mode==Mode::Refine||p.mode==Mode::Text&&(full||p.text_target=="box")&&p.text_fit{
                    if let Some(f)=b.frame(full)&&let Ok(area)=mousedraw_refine::fit::crop_bounds(f,size){
                        let [w,h]=generation::fit(generation::area_size(area),generation::FIT_LIMIT);
                        small(ui,format!("按区域适配  {w} × {h}"));
                    }else{small(ui,"选择精修框后自动匹配");}
                }else{
                    ui.horizontal(|ui|{
                        ui.add(egui::DragValue::new(&mut p.width).range(64..=16384).speed(64).prefix("宽 "));
                        if ui.small_button("交换").clicked(){std::mem::swap(&mut p.width,&mut p.height);}
                        ui.add(egui::DragValue::new(&mut p.height).range(64..=16384).speed(64).prefix("高 "));
                    });
                    ui.horizontal_wrapped(|ui|{
                        if ui.small_button("适配画布").clicked(){p.set_fit(size);}
                        for dims in [[832,1216],[1216,832],[1024,1024],[768,512],[512,768]]{
                            if ui.small_button(format!("{}×{}",dims[0],dims[1])).clicked(){p.set_size(dims);}
                        }
                    });
                    if p.mode!=Mode::Text{ui.checkbox(&mut p.auto_fit,"局部输入时自动匹配区域尺寸");}
                    if p.width%64!=0||p.height%64!=0{small(ui,"建议宽高取 64 的整数倍");}
                }
            });
        }
        if step==0||step==5{
            card(ui,"结果回贴",|ui|{
                ui.checkbox(&mut p.ordinary_layer,"生成普通图层");
                if !full||p.ordinary_layer{
                    option(ui,"适配",&mut p.placement,&[Placement::Fit,Placement::Cover,Placement::Stretch,Placement::Actual],Placement::name);
                    choices(ui,"混合",&mut p.result_blend,&generation::BLENDS.map(|m|(m.code(),m.name())));
                    slider(ui,"图层不透明度",&mut p.result_opacity,0.0..=1.);
                    slider(ui,"边缘羽化",&mut p.edge_fade,0..=512);
                    ui.checkbox(&mut p.preserve_alpha,"保留透明区域");
                }
                small(ui,"若生成期间有新笔迹，返回的图层会先隐藏。");
            });
        }
        if b.local(full)!=&p{
            if full&&b.project.board.is_some(){b.remember_batch(2,d.now);b.touch(d.now);}
            *b.mutable(full)=p;
        }
    }
    fn references(&mut self,d:&mut Desk,b:&Book,ui:&mut Ui,p:&mut Params){
        let count=self.refs.len();
        card(ui,&format!("参考图  {count}"),|ui|{
            ui.horizontal_wrapped(|ui|{
                if ui.button("添加图片").clicked(){
                    let s=self.files.open(d,b,self.full,files::In::Reference);self.tell(s);
                }
                if count>0&&ui.button("全部移除").clicked(){self.refs.clear();self.ref_index=0;}
            });
            let n=self.refs.len();
            if n==0{small(ui,"参考图仅在本次会话使用");return;}
            self.ref_index=self.ref_index.min(n-1);
            ui.horizontal_wrapped(|ui|{
                for (i,r)in self.refs.iter().enumerate(){
                    let (rect,res)=ui.allocate_exact_size(Vec2::splat(54.),egui::Sense::click());
                    self.images.draw(d,ui,rect,Media::Data(r.data.clone()));
                    if i==self.ref_index{ui.painter().rect_stroke(rect,4,Stroke::new(2.,PINK),egui::StrokeKind::Inside);}
                    if res.clicked(){self.ref_index=i;}
                    if res.double_clicked(){self.preview=Some((format!("参考图 {}",i+1),r.data.clone()));}
                }
            });
            let i=self.ref_index;
            let r=&mut self.refs[i];
            if p.rat.is_none(){
                ui.checkbox(&mut r.vibe,"氛围迁移");
                if !r.vibe{choices(ui,"内容",&mut r.kind,&novel::REF_TYPES);}
                slider(ui,"参考强度",&mut r.strength,0.0..=1.);
                slider(ui,"信息提取",&mut r.fidelity,0.0..=1.);
                if r.vibe{small(ui,"氛围编码可能单独扣费，请在提交前确认");}
            }
            if ui.small_button("移除这张").clicked(){self.refs.remove(i);}
        });
    }
}
fn drawing_source(d:&Desk,ui:&mut Ui,p:&mut Params,size:[u32;2]){
    if p.mode==Mode::Text{return;}
    option(ui,"取样",&mut p.source,&[InputSource::All,InputSource::Layer,InputSource::Picked],InputSource::name);
    if p.source==InputSource::Picked{
        small(ui,format!("已选 {} 个图层",p.source_ids.len()));
        ui.collapsing("选择图层",|ui|{
            for item in d.editor.doc().layers.iter().rev(){
                let key=generation::layer_key(item);let mut on=p.source_ids.contains(&key);
                if ui.checkbox(&mut on,&item.name).changed(){
                    if on{p.source_ids.push(key);}else{p.source_ids.retain(|k|k!=&key);}
                }
            }
        });
    }
    match p.mode{
        Mode::Inpaint=>{ui.checkbox(&mut p.focused,"只发送选区附近的裁片");}
        Mode::Image=>{
            option(ui,"范围",&mut p.scope,&[Scope::Canvas,Scope::Selection,Scope::Rect],Scope::name);
            if p.scope==Scope::Rect{
                let r=p.input_box.get_or_insert(Region::from(generation::whole(size)));
                ui.horizontal_wrapped(|ui|{
                    for (v,label,max)in [(&mut r.x,"X ",size[0]),(&mut r.y,"Y ",size[1]),(&mut r.w,"宽 ",size[0]),(&mut r.h,"高 ",size[1])]{
                        ui.add(egui::DragValue::new(v).prefix(label).range(0..=max as i32));
                    }
                });
            }
        }
        _=>{}
    }
    if p.needs_selection(){
        if let Some([x,y,w,h])=generation::selection_bounds(d.editor.doc()){small(ui,format!("选区 {w} × {h}  ·  {x}, {y}"));}
        else{ui.colored_label(ERROR,"当前画布没有选区");}
        slider(ui,"外围填充",&mut p.padding,0..=768);
    }
}
