use super::*;
use crate::widgets::stroke_diamond;
pub(in crate::filters) fn slider(ui:&mut Ui,label:&str,value:&mut f64,min:f64,max:f64,tick:f64)->bool{
    let c=Chrome::from_visuals(ui.visuals());
    let old=*value;
    let narrow=ui.available_width()<244.;
    if narrow{ui.label(label);}
    ui.horizontal(|ui|{
        if !narrow{ui.add_sized([78.,30.],egui::Label::new(label).truncate());}
        let size=vec2((ui.available_width()-82.).max(25.),31.);
        let (rect,reply)=ui.allocate_exact_size(size,Sense::click_and_drag());
        let x0=rect.left()+9.;let span=(rect.width()-18.).max(1.);
        if (reply.is_pointer_button_down_on()||reply.dragged()||reply.clicked())&&let Some(pos)=reply.interact_pointer_pos(){
            let t=((pos.x-x0)/span).clamp(0.,1.) as f64;
            *value=(min+((max-min)*t/tick).round()*tick).clamp(min,max);
        }
        let x=x0+span*((*value-min)/(max-min).max(1e-12)).clamp(0.,1.) as f32;
        let y=rect.center().y;
        ui.painter().hline(x0..=x0+span,y,Stroke::new(2.5,c.edge));
        ui.painter().hline(x0..=x,y,Stroke::new(2.5,c.accent));
        stroke_diamond(ui,pos2(x,y),if reply.hovered(){9.5}else{8.},c.accent,c.sheet);
        ui.add_sized([65.,30.],egui::DragValue::new(value).range(min..=max).speed(tick)
            .max_decimals(if tick<0.01{4}else if tick<1.{2}else{0})).on_hover_text(label);
    });
    old!=*value
}
fn percent(ui:&mut Ui,name:&str,value:&mut f64){
    let mut pct=*value*100.;
    ui.label(name);
    if ui.add(egui::DragValue::new(&mut pct).speed(0.1).range(-12800.0..=12800.).max_decimals(2).suffix(" %")).changed(){*value=pct*0.01}
}
fn scaled(ui:&mut Ui,name:&str,v:&mut f64,factor:f64,low:f64,max:f64,tick:f64){
    let mut n=*v*factor;
    if slider(ui,name,&mut n,low,max,tick){*v=n/factor}
}
fn enabled(ui:&mut Ui,on:bool,id:Icon,hint:&str)->bool{
    ui.add_enabled_ui(on,|ui|icon(ui,id,hint,false,29.).clicked()).inner
}
impl Panel{
    pub(super) fn add(&mut self,g:&mut Gallery,[x,y]:[f64;2]){
        self.node=0;
        let mode=g.mode;
        if mode==Mode::Path{
            if g.path.len()>=fx::MAX_PATHS{return}
            self.pin=g.path.len();
            g.path.push(MotionPath::between([(x-0.16).max(-128.),y],[(x+0.16).min(128.),y]))
        }else if let Some(pins)=g.pins_mut(mode)&&pins.len()<fx::MAX_PINS{
            self.pin=pins.len();
            pins.push(Pin::at(mode,[x,y]))
        }
    }
    pub(super) fn duplicate(&mut self,g:&mut Gallery,offset:f64){
        let mode=g.mode;
        let shift=|t:f64|(t+offset).clamp(-128.,128.);
        if mode==Mode::Path{
            if g.path.len()>=fx::MAX_PATHS{return}
            let Some(mut path)=g.path.get(self.pin).cloned()else{return};
            for p in &mut path.points{p.x=shift(p.x);p.y=shift(p.y)}
            self.pin=g.path.len();g.path.push(path)
        }else if let Some(pins)=g.pins_mut(mode)&&pins.len()<fx::MAX_PINS&&let Some(mut p)=pins.get(self.pin).copied(){
            p.x=shift(p.x);p.y=shift(p.y);p.pivot_x=shift(p.pivot_x);p.pivot_y=shift(p.pivot_y);
            self.pin=pins.len();pins.push(p)
        }
    }
    pub(super) fn remove(&mut self,g:&mut Gallery,node:bool){
        if g.mode==Mode::Path{
            if self.pin>=g.path.len(){return}
            let path=&mut g.path[self.pin];
            if node&&self.node>0&&self.node+1<path.points.len(){path.points.remove(self.node);self.node-=1;return}
            g.path.remove(self.pin);
        }else if let Some(pins)=g.pins_mut(g.mode)&&self.pin<pins.len(){pins.remove(self.pin);}
        self.node=0;self.pin=self.pin.saturating_sub(1);
    }
    pub(super) fn insert(&mut self,path:&mut MotionPath,i:usize,position:Option<[f64;2]>){
        if i+1>=path.points.len()||path.points.len()>=fx::MAX_NODES{return}
        let p=path.points[i];let q=path.points[i+1];
        let [x,y]=position.unwrap_or([(p.x+q.x)*0.5,(p.y+q.y)*0.5]);
        let v=MotionNode{x,y,length:(p.length+q.length)*0.5,bend:(p.bend+q.bend)*0.5,corner:false};
        self.node=i+1;path.points.insert(self.node,v)
    }
    fn select(&mut self,ui:&mut Ui,g:&mut Gallery){
        let mode=g.mode;
        let line=mode==Mode::Path;
        let n=if line{g.path.len()}else{g.pins(mode).len()};
        let can_add=n<if line{fx::MAX_PATHS}else{fx::MAX_PINS};
        self.pin=self.pin.min(n.saturating_sub(1));
        let name=if line{"路径"}else{"控制点"};
        ui.horizontal_wrapped(|ui|{
            let old=self.pin;
            let text=if n==0{format!("无{name}")}else{format!("{name} {}",self.pin+1)};
            egui::ComboBox::from_id_salt("blur-pin").width(128.).selected_text(text).show_ui(ui,|ui|{
                for i in 0..n{ui.selectable_value(&mut self.pin,i,format!("{name} {}",i+1));}
            });
            if old!=self.pin{self.node=0}
            if enabled(ui,can_add,Icon::Plus,"添加"){self.add(g,[0.5;2])}
            if enabled(ui,can_add&&n>0,Icon::Copy,"复制"){self.duplicate(g,0.04)}
            let flag=if line{g.path.get_mut(self.pin).map(|p|&mut p.enabled)}
                else{g.pins_mut(mode).and_then(|pins|pins.get_mut(self.pin)).map(|p|&mut p.enabled)};
            if let Some(on)=flag{
                if icon(ui,if *on{Icon::Eye}else{Icon::EyeOff},"启用或停用",false,29.).clicked(){*on=!*on}
            }
            if enabled(ui,n>0,Icon::Trash2,"移除"){self.remove(g,false)}
        });
        if mode==Mode::Path{self.path(ui,g);return}
        if let Some(pin)=g.pins_mut(mode).and_then(|v|v.get_mut(self.pin)){
            let start=[pin.x,pin.y];
            ui.horizontal_wrapped(|ui|{percent(ui,"X",&mut pin.x);percent(ui,"Y",&mut pin.y)});
            pin.pivot_x=(pin.pivot_x+pin.x-start[0]).clamp(-128.,128.);
            pin.pivot_y=(pin.pivot_y+pin.y-start[1]).clamp(-128.,128.);
            if mode==Mode::Spin{slider(ui,"模糊角度",&mut pin.spin,0.,360.,0.1);}
            else{slider(ui,"模糊半径",&mut pin.radius,0.,1000.,0.1);}
            if mode!=Mode::Field{slider(ui,"角度",&mut pin.angle,-360.,360.,0.1);}
            if matches!(mode,Mode::Iris|Mode::Spin){
                scaled(ui,"横向半径",&mut pin.rx,100.,0.002,12800.,0.01);
                scaled(ui,"纵向半径",&mut pin.ry,100.,0.002,12800.,0.01);
                scaled(ui,"过渡内缘",&mut pin.inner,100.,0.1,99.9,0.1);
                slider(ui,"方圆程度",&mut pin.corners,0.,100.,1.);
                if mode==Mode::Iris{
                    let mut enabled=pin.inner_corners.is_some();
                    if ui.checkbox(&mut enabled,"独立调整四角过渡").changed(){
                        pin.inner_corners=enabled.then_some([pin.inner;4])
                    }
                    if let Some(values)=&mut pin.inner_corners{
                        for (k,n) in values.iter_mut().enumerate(){scaled(ui,["左上","右上","右下","左下"][k],n,100.,0.1,99.9,0.1)}
                    }
                }else{
                    ui.horizontal_wrapped(|ui|{percent(ui,"支点 X",&mut pin.pivot_x);percent(ui,"Y",&mut pin.pivot_y)});
                    if ui.button("支点居中").clicked(){pin.pivot_x=pin.x;pin.pivot_y=pin.y}
                }
            }
            if matches!(mode,Mode::Iris|Mode::Tilt){slider(ui,"焦点",&mut pin.focus,0.,100.,1.);}
            if mode==Mode::Tilt{
                scaled(ui,"上边界",&mut pin.upper,100.,0.,12800.,0.1);
                scaled(ui,"下边界",&mut pin.lower,100.,0.,12800.,0.1);
                scaled(ui,"上方渐变",&mut pin.upper_fade,100.,0.002,12800.,0.1);
                scaled(ui,"下方渐变",&mut pin.lower_fade,100.,0.002,12800.,0.1);
                slider(ui,"扭曲",&mut g.distortion,-100.,100.,1.);
                ui.checkbox(&mut g.symmetric,"对称扭曲");
            }
            ui.weak("拖动控制点调整位置，拖动外环调整强度。按住 Ctrl 和 Alt 拖动可复制控制点。");
        }else{ui.weak("轻点画面添加控制点");}
    }
    fn path(&mut self,ui:&mut Ui,g:&mut Gallery){
        if let Some(path)=g.path.get_mut(self.pin){
            let n=path.points.len();
            self.node=self.node.min(n-1);
            ui.horizontal_wrapped(|ui|{
                egui::ComboBox::from_id_salt("blur-node").width(125.).selected_text(format!("节点 {}",self.node+1)).show_ui(ui,|ui|{
                    for i in 0..n{ui.selectable_value(&mut self.node,i,format!("节点 {}",i+1));}
                });
                if enabled(ui,n<fx::MAX_NODES,Icon::Plus,"插入节点"){self.insert(path,self.node.min(n-2),None)}
                if enabled(ui,self.node>0&&self.node+1<path.points.len(),Icon::Trash2,"删除节点"){path.points.remove(self.node);self.node-=1}
                if icon(ui,Icon::ArrowLeftRight,"反转路径",false,29.).clicked(){
                    path.points.reverse();self.node=path.points.len()-1-self.node;
                    for v in &mut path.points{v.bend= -v.bend}
                }
            });
            let node=&mut path.points[self.node];
            ui.horizontal_wrapped(|ui|{percent(ui,"X",&mut node.x);percent(ui,"Y",&mut node.y)});
            ui.checkbox(&mut node.corner,"拐角");
            slider(ui,"节点速度",&mut node.length,0.,2000.,0.1);
            slider(ui,"弯曲",&mut node.bend,-2000.,2000.,0.1);
        }
        ui.horizontal_wrapped(|ui|{
            ui.selectable_value(&mut g.rear,false,"基本模糊");
            ui.selectable_value(&mut g.rear,true,"后帘同步闪光");
        });
        slider(ui,"整体速度",&mut g.speed,0.,500.,1.);
        slider(ui,"锥度",&mut g.taper,0.,100.,1.);
        ui.add_enabled_ui(!g.rear,|ui|ui.checkbox(&mut g.centered,"居中模糊"));
    }
    fn lens(&mut self,ui:&mut Ui,d:&Desk,g:&mut Gallery,step:&mut Step,stack:&Stack)->bool{
        let mut changed=false;
        let doc=d.editor.doc();let layer=doc.active_layer();
        let lens=&mut g.lens;
        let unit=if doc.depth==mousedraw_canvas::Depth::Sixteen{257.}else{1.};
        let name=if lens.depth==LensSource::None{"无 · 均匀模糊"}else{lens.name.as_str()};
        let mut choice=None;
        egui::ComboBox::from_id_salt("lens-depth").width(ui.available_width()).selected_text(name).show_ui(ui,|ui|{
            let mut option=|name:&str,source:LensSource,mask:Option<Mask>,channel:&str|{
                if ui.selectable_label(lens.depth==source&&lens.channel==channel,name).clicked(){
                    choice=Some((name.to_owned(),source,mask,channel.to_owned()))
                }
            };
            option("无 · 均匀模糊",LensSource::None,None,"");
            if let Some((saved,mask))=&self.stored{
                option(&format!("已存深度 · {}",saved.name),saved.depth,Some(mask.clone()),&saved.channel)
            }
            let base=stack.source(layer);
            option("图层透明度",LensSource::Alpha,Some(Mask::Plane(base.clone(),0)),"");
            if let Some(mask)=&layer.mask{option("图层蒙版",LensSource::Mask,Some(Mask::Plane(mask.clone(),layer.mask_default)),"")}
            if let Some(s)=&doc.selection{option("当前选区",LensSource::Selection,Some(Mask::Coverage(s.clone())),"")}
            option("原图明度",LensSource::Luma,Some(Mask::Luma(base)),"");
            if let Ok(channels)=mousedraw_selection::channels(doc){
                for ch in channels{
                    if let Some(mask)=doc.planes.get(&ch.key()){
                        option(&format!("Alpha · {}",ch.name),LensSource::Channel,Some(Mask::Plane(mask.clone(),0)),&ch.id)
                    }
                }
            }
        });
        if let Some((name,source,mask,id))=choice{
            lens.name=name.trim_start_matches("已存深度 · ").chars().take(144).collect();
            lens.depth=source;lens.channel=id;step.depth=mask;changed=true;
            if self.view==View::Depth&&step.depth.is_none(){self.view=View::Result}
        }
        ui.add_enabled_ui(step.depth.is_some(),|ui|{
            ui.checkbox(&mut lens.invert,"反相");
            scaled(ui,"模糊焦距",&mut lens.focus,unit,0.,255.*unit,1.);
        });
        if step.depth.is_some(){ui.weak("点按图像指定焦平面。保存深度快照后，修改原通道不会改变此效果。");}
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            ui.strong("光圈");
            egui::ComboBox::from_id_salt("lens-blades").selected_text(format!("{} 片叶片",lens.blades)).show_ui(ui,|ui|{
                for count in 3..=12{ui.selectable_value(&mut lens.blades,count,format!("{count} 片叶片"));}
            })
        });
        slider(ui,"光圈半径",&mut lens.radius,0.,250.,0.1);
        slider(ui,"叶片弯度",&mut lens.curvature,0.,100.,1.);
        slider(ui,"叶片旋转",&mut lens.rotation,-360.,360.,1.);
        slider(ui,"亮度",&mut lens.brightness,0.,100.,1.);
        scaled(ui,"阈值",&mut lens.threshold,unit,0.,255.*unit,1.);
        changed
    }
    pub(super) fn controls(&mut self,ui:&mut Ui,d:&Desk,g:&mut Gallery,step:&mut Step,stack:&Stack)->bool{
        let mut changed=false;
        ui.horizontal_wrapped(|ui|{
            for (i,title) in ["工具","散景","运动","杂色"].iter().enumerate(){
                if g.mode==Mode::Lens&&matches!(i,1|2){continue}
                ui.selectable_value(&mut self.tab,i as u8,*title);
            }
        });
        ui.separator();
        ScrollArea::vertical().id_salt(("blur-tab",g.mode as u8,self.tab)).show(ui,|ui|{
            match self.tab{
                0 if g.mode==Mode::Lens=>changed|=self.lens(ui,d,g,step,stack),
                0=>self.select(ui,g),
                1=>{
                    ui.checkbox(&mut g.bokeh,"启用散景");
                    ui.add_enabled_ui(g.bokeh,|ui|{
                        slider(ui,"散景亮度",&mut g.light,0.,100.,1.);
                        slider(ui,"散景颜色",&mut g.color,0.,100.,1.);
                        let unit=if d.editor.doc().depth==mousedraw_canvas::Depth::Sixteen{257.}else{1.};
                        scaled(ui,"亮度下限",&mut g.low,unit,0.,255.*unit,1.);
                        if g.low>g.high{g.high=g.low}
                        scaled(ui,"亮度上限",&mut g.high,unit,0.,255.*unit,1.);
                        if g.high<g.low{g.low=g.high}
                    });
                }
                2=>{
                    let active=g.enabled.iter().any(|v|matches!(v,Mode::Spin|Mode::Path));
                    if !active{ui.weak("请先启用旋转模糊或路径模糊。");}
                    ui.add_enabled_ui(active,|ui|{
                        slider(ui,"频闪强度",&mut g.strobe,0.,100.,1.);
                        ui.horizontal(|ui|{ui.label("闪光次数");ui.add(egui::DragValue::new(&mut g.flashes).range(1..=32))});
                        slider(ui,"闪光持续角",&mut g.duration,0.,360.,1.);
                    });
                }
                _=>{
                    ui.checkbox(&mut g.noise,"添加杂色");
                    ui.add_enabled_ui(g.noise,|ui|{
                        ui.horizontal_wrapped(|ui|{
                            ui.selectable_value(&mut g.noise_type,NoiseType::Uniform,"均匀");
                            ui.selectable_value(&mut g.noise_type,NoiseType::Gaussian,"高斯");
                            ui.selectable_value(&mut g.noise_type,NoiseType::Grain,"颗粒");
                        });
                        let grain=g.noise_type==NoiseType::Grain;
                        let n=g.noise_mut();
                        slider(ui,"数量",&mut n.amount,0.,100.,0.1);
                        if grain{
                            slider(ui,"大小",&mut n.size,0.,100.,1.);
                            slider(ui,"粗糙度",&mut n.roughness,0.,100.,1.);
                        }
                        slider(ui,"颜色",&mut n.color,0.,100.,1.);
                        slider(ui,"保护高光",&mut n.highlights,0.,100.,1.);
                        ui.horizontal_wrapped(|ui|{ui.label("随机种子");ui.add(egui::DragValue::new(&mut g.seed).range(0..=1000000000u32));});
                    });
                }
            }
            ui.separator();
            if icon(ui,Icon::RotateCcw,"复位当前工具",false,30.).clicked(){
                let fresh=Gallery::new(g.mode,[g.width,g.height]);
                match self.tab{
                    0=>match g.mode{
                        Mode::Lens=>{g.lens=fresh.lens;step.depth=None;self.view=View::Result;changed=true}
                        Mode::Path=>{g.path=fresh.path;g.speed=fresh.speed;g.taper=0.;g.centered=true;g.rear=false}
                        mode=>{
                            *g.pins_mut(mode).unwrap()=fresh.pins(mode).to_vec();
                            if mode==Mode::Tilt{g.distortion=0.;g.symmetric=false}
                        }
                    }
                    1=>{g.bokeh=false;g.light=35.;g.color=35.;g.low=183.;g.high=255.}
                    2=>{g.strobe=0.;g.flashes=4;g.duration=0.}
                    _=>{g.noise=false;g.grain=fresh.grain;g.uniform=fresh.uniform;g.gaussian=fresh.gaussian;g.seed=fresh.seed}
                }
                self.reset_selection()
            }
            if self.tab==0{ui.collapsing("混合与不透明度",|ui|{changed|=browser::combo(ui,step);});}
        });
        changed
    }
}
