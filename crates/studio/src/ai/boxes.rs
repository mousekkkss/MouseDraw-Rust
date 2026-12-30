use super::*;
use super::controls::{choices,line,slider,words};
use super::files::{In,Out};
use crate::widgets::icon;

// Copy only editable fields for the property pane. Encoded images, masks,
// layer links and candidate metadata stay untouched while typing.
fn draft(f:&Frame)->Frame{
    Frame{id:f.id.clone(),name:f.name.clone(),area:f.area,color:f.color.clone(),fill:f.fill,border:f.border,stroke:f.stroke,
        prompt:f.prompt.clone(),negative:f.negative.clone(),seed:f.seed.clone(),seed_mode:f.seed_mode.clone(),
        locked:f.locked,ratio_lock:f.ratio_lock,enabled:f.enabled,own:f.own,overlap:f.overlap,feather:f.feather,
        strength:f.strength,noise:f.noise,extra:f.extra.clone(),candidates:vec![],selected:String::new(),
        result:false,mask:None,display_mask:None,lock_area:None,lock_image:None,link:None}
}
fn install(target:&mut Frame,mut v:Frame){
    v.candidates=std::mem::take(&mut target.candidates);
    v.selected=std::mem::take(&mut target.selected);
    v.result=target.result;
    v.mask=target.mask.take();v.display_mask=target.display_mask.take();
    v.lock_area=target.lock_area.take();v.lock_image=target.lock_image.take();
    v.link=target.link.take();
    *target=v;
}
fn flag(ui:&mut Ui,value:&mut Value,key:&str,name:&str,default:bool){
    let mut v=value[key].as_bool().unwrap_or(default);
    if ui.checkbox(&mut v,name).changed(){value[key]=v.into();}
}
fn location(ui:&mut Ui,f:&mut Frame,[w,h]:[u32;2]){
    ui.checkbox(&mut f.ratio_lock,"锁定宽高比");
    let before=f.area;
    let [x,y,width,height]=&mut f.area;
    ui.add_enabled_ui(!f.locked,|ui|{
        ui.horizontal_wrapped(|ui|{
            for (label,val,limit)in [("X ",&mut *x,(w as i32-*width).max(0)),("Y ",&mut *y,(h as i32-*height).max(0))]{
                ui.add(egui::DragValue::new(val).range(0..=limit).prefix(label));
            }
        });
        ui.horizontal_wrapped(|ui|{
            let xmax=(w as i32-*x).max(1);let ymax=(h as i32-*y).max(1);
            let ratio=before[2]as f64/before[3].max(1)as f64;
            if ui.add(egui::DragValue::new(width).range(1..=xmax).prefix("宽 ")).changed()&&f.ratio_lock{
                *width=(*width).min((ymax as f64*ratio).round()as i32).max(1);
                *height=((*width as f64/ratio).round()as i32).clamp(1,ymax);
            }
            if ui.add(egui::DragValue::new(height).range(1..=ymax).prefix("高 ")).changed()&&f.ratio_lock{
                *height=(*height).min((xmax as f64/ratio).round()as i32).max(1);
                *width=((*height as f64*ratio).round()as i32).clamp(1,xmax);
            }
        });
    });
    let n=u32::from_str_radix(f.color.trim_start_matches('#'),16).unwrap_or(0xb7172d);
    let mut rgb=[(n>>16)as u8,(n>>8)as u8,n as u8];
    ui.horizontal(|ui|{
        ui.label("框线颜色");
        if ui.color_edit_button_srgb(&mut rgb).changed(){f.color=format!("#{:02x}{:02x}{:02x}",rgb[0],rgb[1],rgb[2]);}
    });
    slider(ui,"填充不透明度",&mut f.fill,0.0..=1.);
    slider(ui,"描边不透明度",&mut f.border,0.0..=1.);
    slider(ui,"框线宽度",&mut f.stroke,0.5..=6.);
}
fn edit(ui:&mut Ui,p:&Params,f:&mut Frame,full:bool,size:[u32;2]){
    card(ui,"当前框",|ui|{
        line(ui,"精修区域名称",&mut f.name,96);
        ui.horizontal_wrapped(|ui|{
            ui.checkbox(&mut f.enabled,"启用");
            ui.checkbox(&mut f.locked,"锁定位置");
            ui.checkbox(&mut f.own,"独立强度");
        });
        small(ui,"独立 Prompt");
        words(ui,"只用于此框，追加到全局提示词之后",&mut f.prompt,3);
        small(ui,"框内负面 Prompt");
        words(ui,"排除的画面内容",&mut f.negative,2);
        ui.horizontal_wrapped(|ui|{
            flag(ui,&mut f.extra,"useGlobalPrompt","全局提示词",true);
            flag(ui,&mut f.extra,"useGlobalNegative","全局负面词",true);
        });
        if f.own{
            slider(ui,"重绘强度",&mut f.strength,0.0..=1.);
            slider(ui,"噪声",&mut f.noise,0.0..=1.);
        }else{small(ui,format!("沿用全局强度 {:.2} · 噪声 {:.2}",p.strength,p.noise));}
        ui.collapsing("生成选项",|ui|{
            choices(ui,"种子",&mut f.seed_mode,&[("global","沿用全局"),("fixed","固定"),("random","每次随机")]);
            if f.seed_mode=="fixed"{line(ui,"固定种子",&mut f.seed,10);}
            flag(ui,&mut f.extra,"incrementSeed","按队列递增种子",false);
            if let Some(s)=&p.rat{
                let mut independent=f.extra.get("rat").is_some_and(Value::is_object);
                if ui.checkbox(&mut independent,"为此框固定当前 Rat Image 配置").changed(){
                    if independent{f.extra["rat"]=json!(s);}
                    else if let Some(extra)=f.extra.as_object_mut(){extra.remove("rat");}
                }
                if independent&&ui.small_button("用最新配置替换").clicked(){f.extra["rat"]=json!(s);}
            }else{
                let mut model=f.extra["model"].as_str().unwrap_or_default().to_owned();
                let items=[("","沿用全局")].into_iter().chain(generation::novel::MODELS).collect::<Vec<_>>();
                let old=model.clone();
                choices(ui,"框内模型",&mut model,&items);
                if old!=model{f.extra["model"]=model.into();}
            }
        });
        ui.collapsing("位置、尺寸与框线",|ui|location(ui,f,size));
    });
    card(ui,"接缝与融合",|ui|{
        let prev=(f.overlap,f.feather);
        slider(ui,"重叠范围",&mut f.overlap,0..=1024);
        slider(ui,"边缘羽化",&mut f.feather,0..=1024);
        if full{
            if prev!=(f.overlap,f.feather){
                f.extra["liveFeather"]=true.into();
                if f.overlap!=prev.0{f.extra["overlapSet"]=true.into();}
                if f.feather!=prev.1{f.extra["featherSet"]=true.into();}
            }
            let mut opacity=f.extra["resultOpacity"].as_f64().unwrap_or(1.);
            let old=opacity;slider(ui,"候选不透明度",&mut opacity,0.0..=1.);
            if opacity!=old{f.extra["resultOpacity"]=json!(opacity);}
            let mut edge=f.extra["blendMode"].as_str().unwrap_or("inside").to_owned();
            let before=edge.clone();
            choices(ui,"融合方向",&mut edge,&[("inside","框内"),("outside","框外")]);
            if edge!=before{f.extra["blendMode"]=edge.into();}
            flag(ui,&mut f.extra,"blendNatural","自然过渡",true);
            flag(ui,&mut f.extra,"maskInpaintLink","用蒙版进行局部重绘",true);
        }
    });
}

impl Room{
    fn exchange_buttons(&mut self,d:&mut Desk,b:&mut Book,ui:&mut Ui){
        ui.horizontal_wrapped(|ui|{
            if ui.button("导入区域").clicked(){let r=self.files.open(d,b,self.full,In::Regions);self.tell(r);}
            if ui.button("导出区域").clicked(){let r=self.files.save(d,b,self.full,Out::Regions);self.tell(r);}
            if !self.full&&ui.button("独立工作台").clicked(){self.board_mode(true);}
        });
    }
    fn masks(&mut self,d:&mut Desk,b:&mut Book,ui:&mut Ui){
        let Some(f)=b.frame(true)else{return;};
        let flags=[&f.mask,&f.display_mask,&f.lock_area].map(|m|m.as_ref().map(|m|m.enabled));
        let mut remove=None;
        let mut toggle=None;
        let mut open=None;
        let mut protect=false;
        ui.collapsing("重绘蒙版与保护区域",|ui|{
            for (i,label)in ["生成蒙版","显示蒙版","保护区域"].into_iter().enumerate(){
                ui.horizontal_wrapped(|ui|{
                    ui.label(label);
                    if i==2{if ui.button("绘制").clicked(){protect=true;}}
                    else if ui.button("载入").clicked(){open=Some(if i==0{In::Mask}else{In::Display});}
                    if let Some(enabled)=flags[i]{
                        if ui.selectable_label(enabled,"启用").clicked(){toggle=Some(i);}
                        if ui.button("移除").clicked(){remove=Some(i);}
                    }
                });
            }
            small(ui,"蒙版有透明通道时使用透明度。完全不透明的图片按亮度取样。");
        });
        if let Some(i)=toggle.or(remove){
            b.remember();let f=b.frame_mut(true).unwrap();
            let mask=match i{0=>&mut f.mask,1=>&mut f.display_mask,_=>&mut f.lock_area};
            if remove.is_some(){*mask=None;if i==2{f.lock_image=None;}}
            else if let Some(mask)=mask{mask.enabled=!mask.enabled;}
            if i!=2||remove.is_some(){b.invalidate();}
            b.touch(d.now);
        }
        if let Some(item)=open{let r=self.files.open(d,b,true,item);self.tell(r);}
        if protect{self.begin_mix(d,b,true);}
    }
    pub(super) fn box_panel(&mut self,d:&mut Desk,b:&mut Book,ui:&mut Ui){
        let full=self.full;
        let size=b.size(d,full);
        if full&&b.project.board.is_none(){
            card(ui,"选择底图",|ui|{
                if ui.button("选取文件").clicked(){let r=self.files.open(d,b,true,In::Base);self.tell(r);}
                if ui.button("从绘画取底图").clicked(){let r=self.files.drawing(d,b,false);self.tell(r);}
                if ui.button("打开独立工作台").clicked(){let r=self.files.open(d,b,true,In::Board);self.tell(r);}
            });
            return;
        }
        let n=b.frames(full).len();
        let enabled=b.frames(full).iter().filter(|f|f.enabled).count();
        ui.horizontal(|ui|{
            ui.strong(format!("细化框  {n}"));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|small(ui,format!("{enabled} / {n} 启用")));
        });
        ui.horizontal_wrapped(|ui|{
            if ui.selectable_label(self.regions.create,"＋ 新增框").clicked(){
                self.regions.create=!self.regions.create;self.regions.edit=true;self.regions.hidden=false;
            }
            if !full{ui.toggle_value(&mut self.regions.edit,"调框");}
            if ui.button("全画布").clicked(){let res=b.add(full,regions::grid(size,1,1),d.now);self.tell(res);}
            if !full&&ui.button("从选区").clicked(){
                let res=generation::selection_bounds(d.editor.doc()).ok_or_else(||"请先建立选区".to_owned())
                    .and_then(|a|b.add(false,vec![Frame::new(a)],d.now));
                self.tell(res);
            }
        });
        if !self.regions.error.is_empty(){ui.colored_label(ERROR,&self.regions.error);}
        if self.regions.create{small(ui,"在画面上拖出一个新区域");}
        ui.collapsing("网格、模板与区域文件",|ui|{
            self.rows=self.rows.clamp(1,10);self.columns=self.columns.clamp(1,10);
            ui.horizontal_wrapped(|ui|{
                ui.add(egui::DragValue::new(&mut self.columns).range(1..=10).suffix(" 列"));
                ui.add(egui::DragValue::new(&mut self.rows).range(1..=10).suffix(" 行"));
                if ui.button("生成网格").clicked(){
                    let r=b.add(full,regions::grid(size,self.columns,self.rows),d.now);self.tell(r);
                }
            });
            self.exchange_buttons(d,b,ui);
        });
        let mut change=None;
        let at=b.selected[full as usize];
        if n>0{
            egui::ScrollArea::vertical().id_salt("refine-list").max_height(157.).show_rows(ui,28.,n,|ui,rows|{
                for i in rows{
                    let f=&b.frames(full)[i];
                    let title=format!(" {}    {}    {}",i+1,f.name,if !f.enabled{"停用"}else if f.current().is_some(){"完成"}else{""});
                    if nav(ui,i==at,&title,ui.available_width()){change=Some(i);}
                }
            });
        }
        if let Some(i)=change{b.select(full,i);self.drop_frame=None;}
        if !full&&ui.button("设置全局参数").clicked(){self.page=Page::Generate;b.params.mode=Mode::Refine;self.subpage=0;}
        if n==0{
            small(ui,"每个框可单独设置提示词、重绘强度和边缘羽化。");
            if !full&&ui.button("打开独立工作台").clicked(){self.board_mode(true);}
            return;
        }
        let Some(f)=b.frame(full)else{return;};
        let at=b.selected[full as usize];
        let mut copy=None;
        let mut remove=false;
        let mut order=None;
        let mut queue=false;
        let mut v=draft(f);
        let before=v.clone();
        ui.horizontal_wrapped(|ui|{
            if icon(ui,Icon::ChevronUp,"上移",false,26.).clicked()&&at>0{order=Some(at-1);}
            if icon(ui,Icon::ChevronDown,"下移",false,26.).clicked()&&at+1<n{order=Some(at+1);}
            if ui.button("复制框").clicked(){
                let mut item=draft(f);item.id=Frame::new(f.area).id;item.name.push_str(" 副本");copy=Some(item);
            }
            if ui.button("删除框").clicked(){self.drop_frame=Some(f.id.clone());}
            queue=ui.button("全部排队").clicked();
        });
        if queue{
            if !full{b.params.mode=Mode::Refine;}
            self.submit(d,b,true,true,None);return;
        }
        if self.drop_frame.as_deref()==Some(v.id.as_str()){
            ui.horizontal_wrapped(|ui|{
                ui.colored_label(ERROR,"连同框内候选一起删除？");
                if ui.button("取消").clicked(){self.drop_frame=None;}
                if ui.button("删除").clicked(){remove=true;}
            });
        }
        if remove{
            b.remember();b.frame_list(full).unwrap().remove(at);b.select(full,at);
            b.touch(d.now);b.invalidate();self.drop_frame=None;return;
        }
        if let Some(j)=order{
            b.remember();b.frame_list(full).unwrap().swap(at,j);b.select(full,j);b.touch(d.now);b.invalidate();return;
        }
        if let Some(item)=copy{let r=b.add(full,vec![item],d.now);self.tell(r);return;}
        if full{
            ui.horizontal_wrapped(|ui|{
                if ui.button("导入候选").clicked(){let r=self.files.open(d,b,true,In::Candidate);self.tell(r);}
                if ui.button("混合画笔").clicked(){self.begin_mix(d,b,false);}
                if ui.button("保护区域").clicked(){self.begin_mix(d,b,true);}
            });
            if !self.show_strip||d.context.screen_rect().width()<742.{
                self.candidates(d,b,ui,147.);
                if b.frame(true).is_none_or(|f|f.id!=before.id){return;}
            }
            self.masks(d,b,ui);
            if let Some(c)=b.frame(true).and_then(Frame::remembered).cloned(){
                let mut take=false;
                let mut drop_version=false;
                ui.horizontal_wrapped(|ui|{
                    take=ui.button("继承参数").clicked();
                    if ui.button("查看原图").clicked(){self.preview=Some(("候选".into(),c.data.clone()));}
                    drop_version=ui.button("移除候选").clicked();
                });
                if take{match Params::from_value(&c.params){Ok(p)=>self.inherit(b,p,d.now),Err(e)=>self.error=e}}
                if drop_version{
                    b.remember();
                    let f=b.frame_mut(true).unwrap();
                    f.candidates.retain(|v|v.id!=c.id);
                    f.selected=f.candidates.last().map(|v|v.id.clone()).unwrap_or_default();
                    f.result=!f.selected.is_empty();
                    if !f.result{f.extra["originalRemoved"]=false.into();}
                    b.touch(d.now);b.invalidate();return;
                }
            }
        }
        edit(ui,b.local(full),&mut v,full,size);
        if before!=v{
            let invalid=before.enabled!=v.enabled||before.area!=v.area;
            b.remember_batch(100+at as u64,d.now);
            if let Some(active)=b.frame_mut(full).filter(|item|item.id==before.id){
                install(active,v);
            }else{return;}
            b.touch(d.now);
            if invalid{b.invalidate();}
            else if full&&let Err(e)=self.scene.live(d,b){self.error=e;}
        }
    }
}
