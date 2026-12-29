use super::*;
fn slider(ui:&mut Ui,label:&str,n:&mut f64,lo:f64,hi:f64,tick:f64){
    ui.spacing_mut().slider_width=(ui.available_width()-88.).max(34.);
    ui.label(label);
    ui.add(egui::Slider::new(n,lo..=hi).step_by(tick).max_decimals(if tick<0.01{4}else if tick<1.{2}else{0}));
}
fn rgb(ui:&mut Ui,label:&str,c:&mut tone::Rgb){
    ui.horizontal_wrapped(|ui|{
        ui.label(label);let mut byte=c.map(|v|((v as u32+128)/257) as u8);
        if ui.color_edit_button_srgb(&mut byte).changed(){*c=byte.map(|v|v as u16*257)}
        for v in c.iter_mut(){ui.add(egui::DragValue::new(v).range(0..=65535).speed(16.));}
    });
}
fn channel_adjust(ui:&mut Ui,shift:&mut [f64;3]){
    for (i,name) in ["色相","饱和度","明度"].into_iter().enumerate(){
        let limit=if i==0{180.}else{100.};
        slider(ui,name,&mut shift[i],-limit,limit,1.);
    }
}
fn simple(ui:&mut Ui,model:&mut Adjustment,group:usize,depth:Depth){
    let Some(d)=tone::definition(model.command)else{return};
    for (i,param) in d.controls.iter().enumerate(){
        let k=group*d.controls.len()+i;
        if model.command==87&&i==1{
            let mut enabled=model.values[k]>0.;
            if ui.checkbox(&mut enabled,param.title).changed(){model.values[k]=if enabled{1.}else{0.}}
            continue
        }
        let mut lo=param.low;let mut hi=param.high;let mut step=param.tick;
        if model.command==78&&i!=1||model.command==91{
            if depth==Depth::Eight{step=1.}
            if model.command==78{
                if i==0{hi=(model.values[k+2]-step).max(0.)}
                else if i==2{lo=(model.values[k-2]+step).min(255.)}
            }
        }
        slider(ui,param.title,&mut model.values[k],lo,hi,step);
    }
}
impl Panel{
    pub(super) fn controls(&mut self,ui:&mut Ui,d:&mut Desk){
        let command=self.model.command;
        let def=tone::definition(command).unwrap();
        let depth=d.editor.doc().depth;
        if !def.groups.is_empty(){
            self.channel=self.channel.min(def.groups.len()-1);
            ui.horizontal_wrapped(|ui|{
                for (i,&label) in def.groups.iter().enumerate(){
                    if ui.selectable_value(&mut self.channel,i,label).changed(){self.point=0;self.draw=false}
                }
            });
        }else{self.channel=0}
        if matches!(command,78|79|91){
            self.chart(ui);
            if command==78&&ui.add_enabled(self.study.is_some(),egui::Button::new("自动色阶")).clicked(){self.auto()}
            if matches!(command,78|79){
                ui.horizontal_wrapped(|ui|{
                    for (view,label) in [(Clip::Off,"正常预览"),(Clip::Shadows,"黑场剪切"),(Clip::Highlights,"白场剪切")]{
                        ui.selectable_value(&mut self.clip_view,view,label);
                    }
                });
            }
            ui.checkbox(&mut self.full_histogram,"全分辨率直方图");
            if self.analysis.is_some(){ui.spinner();}
        }
        let a=&mut self.model;
        match command{
            80=>{
                ui.checkbox(&mut a.colorize,"着色");
                if a.colorize{
                    for (i,(label,lo,hi)) in [("色相",0.,360.),("饱和度",0.,100.),("明度",-100.,100.)].into_iter().enumerate(){
                        slider(ui,label,&mut a.toning[i],lo,hi,1.);
                    }
                }else{
                    ui.horizontal_wrapped(|ui|{
                        for (i,name) in ["全图","红","黄","绿","青","蓝","洋红"].into_iter().enumerate(){
                            ui.selectable_value(&mut self.band,i,name);
                        }
                    });
                    if self.band==0{simple(ui,a,0,depth)}else{
                        let b=&mut a.bands[self.band-1];
                        channel_adjust(ui,&mut b.shift);
                        ui.label("范围与过渡角度");
                        ui.horizontal_wrapped(|ui|{
                            for value in &mut b.angles{
                                ui.add(egui::DragValue::new(value).range(0.0..=359.99).speed(0.5).suffix("°"));
                            }
                        });
                        if ui.button("还原选定色域").clicked(){*b=tone::Band::new(self.band-1)}
                    }
                }
            }
            82=>{
                simple(ui,a,0,depth);ui.checkbox(&mut a.tint,"着色");
                if a.tint{rgb(ui,"着色",&mut a.fg)}
            }
            87=>{rgb(ui,"滤镜颜色",&mut a.fg);simple(ui,a,0,depth)}
            88=>{
                ui.checkbox(&mut a.monochrome,"单色");
                if a.monochrome{
                    for (i,name) in ["红色","绿色","蓝色","常数"].into_iter().enumerate(){
                        let range=if i<3{200.}else{100.};slider(ui,name,&mut a.gray[i],-range,range,1.);
                    }
                }else{simple(ui,a,self.channel,depth)}
            }
            89=>self.cube_buttons(ui,d),
            92=>self.gradient(ui),
            94=>{
                let selected=self.source.and_then(|id|d.editor.doc().layer(id)).map_or("选择来源图层",|l|l.name.as_str());
                egui::ComboBox::from_id_salt("match-layer").selected_text(selected).show_ui(ui,|ui|{
                    for l in d.editor.doc().layers.iter().rev().filter(|l|!l.group&&!l.pixels.is_empty()){
                        ui.selectable_value(&mut self.source,Some(l.id),&l.name);
                    }
                });
                if self.analysis.is_some(){ui.spinner();}
                ui.checkbox(&mut a.neutralize,"中和色偏");
                simple(ui,a,0,depth);
            }
            95=>{
                ui.weak("在左侧预览取样。可用排除样本保护相近颜色。");
                let mut remove=None;
                ui.horizontal_wrapped(|ui|{
                    for (i,s) in a.samples.iter().enumerate(){
                        let [r,g,b]=s.color.map(|v|((v as u32+128)/257) as u8);
                        let contrast=if (r as u32*299+g as u32*587+b as u32*114)>127500{C::BLACK}else{C::WHITE};
                        let text=if s.exclude{"−"}else{"+"};
                        if ui.add(egui::Button::new(RichText::new(text).color(contrast)).fill(C::from_rgb(r,g,b))).on_hover_text("移除此样本").clicked(){remove=Some(i)}
                    }
                    if ui.add_enabled(!a.samples.is_empty(),egui::Button::new("清空")).clicked(){remove=Some(usize::MAX)}
                });
                if let Some(i)=remove{if i==usize::MAX{a.samples.clear()}else{a.samples.remove(i);}}
                ui.checkbox(&mut a.replace,"按指定颜色替换");
                if a.replace{rgb(ui,"目标色",&mut a.fg);slider(ui,"颜色容差",&mut a.values[3],0.,200.,1.)}
                else{simple(ui,a,0,depth)}
            }
            _=>{
                if command==81{ui.checkbox(&mut a.preserve,"保留明度");}
                if command==93{ui.checkbox(&mut a.relative,"相对调整");}
                if command==83{ui.label("反转各颜色通道，保留透明度。");}
                simple(ui,a,self.channel,depth);
            }
        }
    }
    fn gradient(&mut self,ui:&mut Ui){
        let a=&mut self.model;
        self.current_stop=self.current_stop.min(a.stops.len()-1);
        let width=ui.available_width().max(1.);
        let (rect,response)=ui.allocate_exact_size(vec2(width,45.),Sense::click_and_drag());
        let ramp=cell(rect.left(),rect.top(),rect.width(),27.);
        proof::checker(ui,ramp);
        if let Ok(program)=tone::Program::compile(Arc::new(a.clone())){
            for x in 0..width.ceil() as u32{
                let v=tone::word(x as f64/width as f64*65535.);
                let [r,g,b,_]=mousedraw_canvas::rgba8(program.apply([v,v,v,65535],x,0));
                ui.painter().vline(ramp.left()+x as f32,ramp.y_range(),Stroke::new(1.4,C::from_rgb(r,g,b)));
            }
        }
        for (i,s) in a.stops.iter().enumerate(){
            let x=rect.left()+s.at as f32/65535.*width;
            let [r,g,b]=s.color.map(|v|(v>>8) as u8);
            ui.painter().circle(pos2(x,ramp.bottom()+7.),if self.current_stop==i{6.}else{4.},C::from_rgb(r,g,b),Stroke::new(1.,ui.visuals().text_color()));
        }
        if (response.clicked()||response.drag_started())&&let Some(p)=response.interact_pointer_pos(){
            let at=tone::word(((p.x-rect.left())/width) as f64*65535.);
            self.current_stop=a.stops.iter().enumerate().min_by_key(|(_,s)|s.at.abs_diff(at)).map_or(0,|(k,_)|k);
            if crate::widgets::double(&response)&&a.stops.len()<256{
                let idx=a.stops.partition_point(|s|s.at<=at);
                a.stops.insert(idx,Stop::new(at,a.fg));self.current_stop=idx;
            }
        }
        let i=self.current_stop;
        let lo=i.checked_sub(1).map_or(0,|k|a.stops[k].at);
        let hi=a.stops.get(i+1).map_or(65535,|s|s.at);
        let stop=&mut a.stops[i];
        if response.dragged()&&let Some(at)=response.interact_pointer_pos(){
            stop.at=tone::word(((at.x-rect.left())/width) as f64*65535.).clamp(lo,hi)
        }
        rgb(ui,"色标",&mut stop.color);
        for (title,v,lo,hi) in [("位置",&mut stop.at,lo,hi),("中点",&mut stop.mid,1,65534),("不透明度",&mut stop.opacity,0,65535)]{
            let mut scaled=*v as f64/655.35;
            ui.label(title);
            if ui.add(egui::Slider::new(&mut scaled,lo as f64/655.35..=hi as f64/655.35).suffix("%")).changed(){*v=tone::word(scaled*655.35).clamp(lo,hi)}
        }
        ui.horizontal_wrapped(|ui|{
            if ui.add_enabled(a.stops.len()<256,egui::Button::new("添加色标")).clicked(){
                let (j,pair)=a.stops.windows(2).enumerate().max_by_key(|(_,s)|s[1].at-s[0].at).unwrap();
                let mid=((pair[0].at as u32+pair[1].at as u32)/2) as u16;
                a.stops.insert(j+1,Stop::new(mid,a.fg));self.current_stop=j+1;
            }
            if ui.add_enabled(a.stops.len()>2,egui::Button::new("删除色标")).clicked(){a.stops.remove(i);self.current_stop=i.saturating_sub(1)}
            ui.checkbox(&mut a.reverse,"反向");ui.checkbox(&mut a.dither,"仿色");
        });
    }
}
