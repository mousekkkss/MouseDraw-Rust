use super::*;

pub(super) fn light(ui:&mut Ui,v:&mut Light){
    slider(ui,"曝光",&mut v.exposure,-5.,5.,0.01);
    for (label,value) in [("对比度",&mut v.contrast),("高光",&mut v.highlights),("阴影",&mut v.shadows),("白色",&mut v.whites),("黑色",&mut v.blacks)]{
        slider(ui,label,value,-100.,100.,1.);
    }
}
pub(super) fn detail(ui:&mut Ui,v:&mut Light){
    for (label,value) in [("纹理",&mut v.texture),("清晰度",&mut v.clarity),("去朦胧",&mut v.dehaze)]{
        slider(ui,label,value,-100.,100.,1.);
    }
}
pub(super) fn color(ui:&mut Ui,v:&mut Light){
    for (label,value) in [("色温",&mut v.temperature),("色调",&mut v.tint),("自然饱和度",&mut v.vibrance),("饱和度",&mut v.saturation)]{
        slider(ui,label,value,-100.,100.,1.);
    }
}

fn plot(ui:&Ui,r:Rect,h:&fx::Analysis,channel:usize){
    let painter=ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
    painter.rect_filled(r,4.,C::from_rgb(37,37,41));
    for i in 1..=3{
        let t=i as f32*0.25;
        painter.vline(r.left()+t*r.width(),r.y_range(),Stroke::new(1.,C::from_gray(57)));
        painter.hline(r.x_range(),r.top()+t*r.height(),Stroke::new(1.,C::from_gray(57)));
    }
    let visible=|k|if channel==0{k<3}else{k+1==channel};
    let peak=h.channels.iter().enumerate().filter(|(k,_)|visible(*k)).flat_map(|(_,bins)|bins.iter()).copied().max().unwrap_or(0);
    if peak==0{return}
    let columns=(r.width().ceil() as usize).clamp(16,1024);
    let height=r.height()/(peak as f32).sqrt();
    for (k,&color) in [C::from_rgb(225,55,70),C::from_rgb(35,197,77),C::from_rgb(63,129,241),C::from_gray(210)].iter().enumerate(){
        if !visible(k){continue}
        let tone=if channel==0{C::from_rgba_premultiplied(color.r(),color.g(),color.b(),0)}else{color};
        let bins=&h.channels[k];
        for i in 0..columns{
            let lo=i*bins.len()/columns;
            let hi=(i+1)*bins.len()/columns;
            let hits=bins[lo..hi].iter().copied().max().unwrap_or(0);
            if hits==0{continue}
            let x=r.left()+r.width()*(i as f32+0.5)/columns as f32;
            let y=r.bottom()-(hits as f32).sqrt()*height;
            painter.vline(x,y..=r.bottom(),Stroke::new((r.width()/columns as f32).max(1.),tone));
        }
    }
}

fn tone_graph(ui:&mut Ui,p:&mut Vec<[f64;2]>,focus:&mut Option<usize>,hist:Option<&fx::DevelopStudy>){
    ui.horizontal(|ui|{
        ui.strong("明度曲线");
        if ui.button("线性").clicked(){*p=Develop::default().curve;*focus=None}
        if ui.add_enabled(focus.is_some_and(|k|k>0&&k+1<p.len()),egui::Button::new("删除点")).clicked(){
            p.remove(focus.take().unwrap());
        }
    });
    let side=ui.available_width().min(334.).max(24.);
    let (r,reply)=ui.allocate_exact_size(vec2(side,side),Sense::click_and_drag());
    let point=|q:[f64;2]|pos2(r.left()+q[0] as f32*r.width(),r.bottom()-q[1] as f32*r.height());
    if let Some(h)=hist{plot(ui,r,&h.result,4)}else{ui.painter().rect_filled(r,4.,C::from_gray(38));}
    if let Some(at)=reply.interact_pointer_pos(){
        if reply.clicked()||reply.drag_started(){
            let pos=ui.input(|i|i.pointer.press_origin()).unwrap_or(at);
            *focus=p.iter().position(|q|point(*q).distance(pos)<11.);
            if focus.is_none()&&p.len()<64{
                let x=((pos.x-r.left())/r.width()).clamp(0.,1.) as f64;
                let y=((r.bottom()-pos.y)/r.height()).clamp(0.,1.) as f64;
                let k=p.partition_point(|pt|pt[0]<x);
                if k>0&&k<p.len()&&x-p[k-1][0]>0.0001&&p[k][0]-x>0.0001{
                    p.insert(k,[x,y]);*focus=Some(k)
                }
            }
        }
        if (reply.dragged()||reply.drag_stopped())&&let Some(i)=*focus&&i<p.len(){
            let x=((at.x-r.left())/r.width()) as f64;
            if i>0&&i+1<p.len(){p[i][0]=x.clamp(p[i-1][0]+1e-9,p[i+1][0]-1e-9)}
            p[i][1]=((r.bottom()-at.y)/r.height()).clamp(0.,1.) as f64;
        }
    }
    let values=Develop{curve:p.clone(),..Default::default()}.curve_samples(257);
    let line=values.iter().enumerate().map(|(i,&v)|point([i as f64/256.,v])).collect();
    ui.painter().add(egui::Shape::line(line,Stroke::new(1.8,C::WHITE)));
    let accent=Chrome::from_visuals(ui.visuals()).accent;
    for (i,&q) in p.iter().enumerate(){stroke_diamond(ui,point(q),if *focus==Some(i){8.}else{5.},accent,C::WHITE)}
    if let Some(i)=*focus&&i<p.len(){
        ui.horizontal_wrapped(|ui|{
            for (j,label) in [(0,"输入"),(1,"输出")]{
                let mut v=p[i][j]*65535.;
                ui.label(label);
                if ui.add_enabled(j!=0||i>0&&i+1<p.len(),egui::DragValue::new(&mut v).range(0.0..=65535.).max_decimals(0)).changed(){
                    if j==1{p[i][1]=v/65535.}
                    else{p[i][0]=(v/65535.).clamp(p[i-1][0]+1e-9,p[i+1][0]-1e-9)}
                }
            }
        });
    }
    ui.weak("点按添加控制点，拖动改变位置。");
}

impl Panel{
    fn histogram(&mut self,ui:&mut Ui,data:Option<&fx::DevelopStudy>){
        let compact=ui.available_height()<478.;
        let (r,_)=ui.allocate_exact_size(vec2(ui.available_width().max(25.),if compact{52.}else{89.}),Sense::hover());
        let Some(study)=data else{ui.painter().rect_filled(r,4.,C::from_gray(38));return};
        let h=if self.original{&study.source}else{&study.result};
        plot(ui,r,h,self.channel);
        let ratio=|n:u32|if h.count>0{n as f64*100./h.count as f64}else{0.};
        let channels=["RGB","红","绿","蓝","明度"];
        ui.horizontal_wrapped(|ui|{
            for (i,count) in [(0,h.shadows),(1,h.highlights)]{
                let shade=if i==0{C::from_rgb(71,141,228)}else{C::from_rgb(229,89,91)};
                let text=RichText::new(format!("■ {:.1}%",ratio(count))).color(shade);
                ui.toggle_value(&mut self.clip[i],text).on_hover_text(if i==0{"标记暗部剪切"}else{"标记亮部剪切"});
                if i==0{
                    let name=if self.original{"原稿"}else{"显影"};
                    egui::ComboBox::from_id_salt("raw-hist").width(101.).selected_text(format!("{name} · {}",channels[self.channel])).show_ui(ui,|ui|{
                        ui.selectable_value(&mut self.original,true,"原稿（线性）");
                        ui.selectable_value(&mut self.original,false,"显影");
                        ui.separator();
                        for (i,label) in channels.into_iter().enumerate(){ui.selectable_value(&mut self.channel,i,label);}
                    });
                }
            }
        });
    }

    fn basic(ui:&mut Ui,v:&mut Light,h:Option<&fx::DevelopStudy>){
        ui.horizontal_wrapped(|ui|{
            ui.strong("光线");
            if let Some(h)=h&&ui.button("自动").clicked(){
                let a=h.suggested;
                *v=Light{exposure:a.exposure,contrast:0.,highlights:a.highlights,shadows:a.shadows,
                    whites:a.whites,blacks:a.blacks,vibrance:a.vibrance,..*v};
            }
            if ui.button("复位").clicked(){*v=Light{temperature:v.temperature,tint:v.tint,saturation:v.saturation,vibrance:v.vibrance,..Default::default()}}
        });
        light(ui,v);ui.separator();detail(ui,v);
        ui.weak("曝光以 EV 计。自动调整依据原稿预览的明度分布。");
    }
    fn colors(&mut self,ui:&mut Ui,s:&mut Develop,h:Option<&fx::DevelopStudy>){
        let v=&mut s.light;
        ui.horizontal_wrapped(|ui|{
            ui.strong("白平衡");
            if icon(ui,Icon::Pipette,"点按原稿中的中性灰",self.tool==Tool::Balance,30.).clicked(){
                self.tool=Tool::Balance;self.view=View::Result;
            }
            if let Some(h)=h&&ui.button("自动").clicked(){v.temperature=h.suggested.temperature;v.tint=h.suggested.tint}
            if ui.button("原稿").clicked(){v.temperature=0.;v.tint=0.}
        });
        color(ui,v);
        ui.separator();
        ui.horizontal_wrapped(|ui|{
            ui.strong("颜色混合器");
            if ui.button("重置混色").clicked(){s.mixer=[[0.;3];8]}
        });
        ui.horizontal_wrapped(|ui|{
            let swatches=[(207,44,40),(241,117,39),(231,192,46),(43,159,70),(30,163,174),(42,103,208),(125,75,188),(205,65,146)];
            for (i,(r,g,b)) in swatches.into_iter().enumerate(){
                let (rect,response)=ui.allocate_exact_size(vec2(26.,28.),Sense::click());
                if response.clicked(){self.band=i}
                let ink=C::from_rgb(r,g,b);
                ui.painter().circle_filled(rect.center(),8.,ink);
                if self.band==i{ui.painter().circle_stroke(rect.center(),11.,Stroke::new(1.6,ink));}
                response.on_hover_text(["红","橙","黄","绿","青","蓝","紫","洋红"][i]);
            }
        });
        for (k,label) in ["色相","饱和度","明度"].into_iter().enumerate(){
            slider(ui,label,&mut s.mixer[self.band][k],-100.,100.,1.);
        }
    }
    fn details(ui:&mut Ui,s:&mut Develop){
        ui.strong("锐化");
        slider(ui,"数量",&mut s.sharpen,0.,150.,1.);
        slider(ui,"半径",&mut s.radius,0.5,3.,0.1);
        slider(ui,"阈值",&mut s.threshold,0.,100.,1.);
        ui.separator();ui.strong("降噪");
        slider(ui,"明度降噪",&mut s.noise,0.,100.,1.);
        slider(ui,"颜色降噪",&mut s.chroma,0.,100.,1.);
        ui.separator();ui.strong("效果");
        slider(ui,"暗角",&mut s.vignette,-100.,100.,1.);
        slider(ui,"中点",&mut s.midpoint,0.,100.,1.);
        slider(ui,"颗粒",&mut s.grain,0.,100.,1.);
    }
    pub(super) fn controls(&mut self,ui:&mut Ui,v:&mut Develop,h:Option<&fx::DevelopStudy>,transfer:&mut Option<file::RequestKind>){
        if ui.available_height()>354.{
            self.histogram(ui,h)
        }else{
            egui::CollapsingHeader::new("直方图与剪切提示").show(ui,|ui|self.histogram(ui,h));
        }
        ui.spacing_mut().interact_size.y=30.;
        ui.spacing_mut().item_spacing=vec2(5.,5.);
        let prior=self.tab;
        ScrollArea::horizontal().id_salt("develop-tabs").show(ui,|ui|{
            ui.horizontal(|ui|{
                if self.sensor.is_some(){
                    let button=ui.selectable_value(&mut self.tab,7,"原片");
                    if self.tab==7{ui.painter().hline(button.rect.x_range(),button.rect.bottom()+1.,Stroke::new(2.,Chrome::from_visuals(ui.visuals()).accent));}
                }
                for (i,name) in ["基本","颜色","曲线","细节","蒙版","预设","分色"].into_iter().enumerate(){
                    let o=ui.selectable_value(&mut self.tab,i,name);
                    if self.tab==i{ui.painter().hline(o.rect.x_range(),o.rect.bottom()+1.,Stroke::new(2.,Chrome::from_visuals(ui.visuals()).accent));}
                }
            });
        });
        if prior!=self.tab{
            self.drag=None;
            self.tool=if self.tab==4{Tool::Mask}else{Tool::Pan};
            if self.tool==Tool::Mask{self.view=View::Result}
        }
        ui.separator();
        if !self.transfer.note.is_empty(){ui.label(&self.transfer.note);}
        ScrollArea::vertical().id_salt(("develop-settings",self.tab)).auto_shrink([false,false]).show(ui,|ui|{
            match self.tab{
                0=>Self::basic(ui,&mut v.light,h),
                1=>self.colors(ui,v,h),
                2=>tone_graph(ui,&mut v.curve,&mut self.curve,h),
                3=>Self::details(ui,v),
                4=>self.local(ui,v),
                5=>self.presets(ui,v,transfer),
                7=>if let Some(sensor)=&mut self.sensor{sensor.draw(ui)},
                _=>self.print.ui(ui,transfer)
            }
        });
    }
}
