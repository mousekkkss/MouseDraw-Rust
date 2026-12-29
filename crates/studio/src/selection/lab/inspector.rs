use super::*;
fn unit(ui:&mut Ui,label:&str,val:&mut f32)->bool{
    let mut n=*val*100.;
    let hit=ui.add(egui::Slider::new(&mut n,0.0..=100.0).suffix("%").text(label));
    if hit.changed(){*val=n/100.;true}else{false}
}
fn amount(ui:&mut Ui,label:&str,value:&mut f32,limit:f32)->bool{
    ui.add(egui::Slider::new(value,0.0..=limit).text(label)).changed()
}
fn tone_name(t:Tone)->&'static str{
    match t{Tone::Sampled=>"取样颜色",Tone::Red=>"红色",Tone::Yellow=>"黄色",Tone::Green=>"绿色",Tone::Cyan=>"青色",
        Tone::Blue=>"蓝色",Tone::Magenta=>"洋红",Tone::Skin=>"肤色",Tone::Highlights=>"高光",Tone::Midtones=>"中间调",
        Tone::Shadows=>"阴影",Tone::Luma=>"自定义明度",Tone::Opaque=>"不透明像素",Tone::Transparent=>"透明区域"}
}
fn range(ui:&mut Ui,o:&mut Analysis)->bool{
    let mut changed=false;
    egui::ComboBox::from_label("选择").selected_text(tone_name(o.tone)).show_ui(ui,|ui|{
        for tone in [Tone::Sampled,Tone::Red,Tone::Yellow,Tone::Green,Tone::Cyan,Tone::Blue,Tone::Magenta,Tone::Skin,Tone::Highlights,Tone::Midtones,Tone::Shadows,Tone::Luma,Tone::Opaque,Tone::Transparent]{
            changed|=ui.selectable_value(&mut o.tone,tone,tone_name(tone)).changed();
        }
    });
    if !matches!(o.tone,Tone::Opaque|Tone::Transparent){changed|=amount(ui,"颜色容差",&mut o.fuzz,200.);}
    if o.tone==Tone::Sampled{
        changed|=ui.checkbox(&mut o.local,"局部颜色簇").changed();
        if o.local{changed|=unit(ui,"取样范围",&mut o.reach);}
        let mut remove=None;
        ui.horizontal_wrapped(|ui|{
            for (i,sample) in o.samples.iter().enumerate(){
                let (r,click)=ui.allocate_exact_size(Vec2::splat(21.),Sense::click());
                let [red,g,b,_]=mousedraw_canvas::rgba8(sample.color);
                ui.painter().rect_filled(r,4.,C::from_rgb(red,g,b));
                if sample.negative{ui.painter().line_segment([r.left_bottom(),r.right_top()],Stroke::new(1.5,C::WHITE));}
                if click.on_hover_text("移除此取样点").clicked(){remove=Some(i);}
            }
        });
        if let Some(i)=remove{o.samples.remove(i);changed=true;}
        ui.small("在图像中点按取样，Shift 添加，Alt 减去");
    }
    if matches!(o.tone,Tone::Highlights|Tone::Luma|Tone::Midtones|Tone::Shadows){
        changed|=amount(ui,"黑场",&mut o.low,255.);changed|=amount(ui,"白场",&mut o.high,255.);
    }
    changed
}
impl Workspace{
    fn parameters(&mut self,ui:&mut Ui,d:&Desk)->bool{
        let mut changed=false;
        let o=&mut self.options;
        ui.horizontal_wrapped(|ui|{
            ui.label("参照");
            for (s,title) in [(Scope::Visible,"可见图层"),(Scope::Active,"当前层"),(Scope::Selected,"所选层"),(Scope::Group,"同组")]{
                if s==Scope::Active&&d.editor.doc().active_layer().group{continue;}
                if s==Scope::Group&&!d.editor.doc().active_layer().group&&d.editor.doc().active_layer().parent.is_none(){continue;}
                changed|=ui.selectable_value(&mut self.scope,s,title).changed();
            }
        });
        ui.separator();
        match o.kind{
            Kind::Range=>changed|=range(ui,o),
            Kind::Subject=>{
                changed|=unit(ui,"主体强度",&mut o.subject);
                changed|=unit(ui,"中心权重",&mut o.center);
                changed|=ui.checkbox(&mut o.prefer_alpha,"优先沿用透明背景").changed();
                changed|=ui.checkbox(&mut o.largest,"只保留最大区域").changed();
                ui.small("使用 ＋ 标记前景，－ 标记背景");
            }
            Kind::Sky=>{
                changed|=unit(ui,"天空强度",&mut o.sky);
                changed|=unit(ui,"地平线",&mut o.horizon);
                changed|=ui.checkbox(&mut o.twilight,"包含暮色和暖色天空").changed();
            }
            Kind::Focus=>{
                changed|=ui.checkbox(&mut o.auto_focus,"自动判断焦点").changed();
                if !o.auto_focus{changed|=unit(ui,"焦点范围",&mut o.focus);}
                changed|=ui.checkbox(&mut o.auto_noise,"自动估计噪声").changed();
                if !o.auto_noise{changed|=unit(ui,"噪声阈值",&mut o.noise);}
                changed|=ui.checkbox(&mut o.soft,"柔化选区").changed();
            }
            Kind::Objects=>{
                ui.horizontal_wrapped(|ui|{
                    for (mode,name) in [(Detect::Auto,"自动判断"),(Detect::Alpha,"透明背景"),(Detect::Border,"边界颜色"),(Detect::Subject,"前景分离"),(Detect::Selection,"当前选区")]{
                        if mode==Detect::Selection&&d.editor.doc().selection.is_none(){continue;}
                        changed|=ui.selectable_value(&mut o.detect,mode,name).changed();
                    }
                });
                if o.detect==Detect::Subject{changed|=unit(ui,"主体强度",&mut o.subject);}
                if matches!(o.detect,Detect::Auto|Detect::Border){changed|=amount(ui,"颜色容差",&mut o.threshold,255.);}
                ui.horizontal_wrapped(|ui|{
                    ui.label("最小面积");
                    changed|=ui.add(egui::DragValue::new(&mut o.minimum).range(1..=4294967296u64).speed(5.).suffix(" px²")).changed();
                });
                changed|=ui.add(egui::Slider::new(&mut o.cutoff,1..=65535).text("覆盖阈值")).changed();
                changed|=amount(ui,"闭合间隙",&mut o.gap,32.);
                changed|=ui.checkbox(&mut o.diagonal,"对角相连").changed();
                changed|=ui.checkbox(&mut o.holes,"填补孔洞").changed();
                changed|=ui.checkbox(&mut o.largest,"仅最大对象").changed();
            }
            Kind::Refine=>{
                if let Some(v)=&mut o.origin{
                    let before=*v;
                    channels::input_ui(ui,"起点",v,d.editor.doc(),&d.selections.channels.rows,false);
                    changed|=*v!=before;
                }
                ui.small("用画笔添加、擦除或局部修整边缘。");
            }
        }
        ui.separator();
        changed|=ui.checkbox(&mut o.invert,if o.kind==Kind::Refine{"反相最终结果"}else{"反相"}).changed();
        if d.editor.doc().selection.is_some(){
            ui.horizontal_wrapped(|ui|{
                ui.label("运算");let before=o.combine;
                super::super::ui::modes(ui,&mut o.combine,28.);
                changed|=before!=o.combine;
            });
            if o.combine!=Mode::Intersect{changed|=ui.checkbox(&mut o.clip,"限制在当前选区").changed();}
        }
        changed
    }
    fn edge(&mut self,ui:&mut Ui)->bool{
        let o=&mut self.options;
        let mut changed=amount(ui,"半径",&mut o.radius,128.);
        changed|=ui.checkbox(&mut o.smart,"智能半径").changed();
        changed|=ui.checkbox(&mut o.detail,"保留细节").changed();
        changed|=amount(ui,"平滑",&mut o.smooth,100.);
        changed|=amount(ui,"羽化",&mut o.feather,512.);
        changed|=unit(ui,"对比度",&mut o.contrast);
        changed|=ui.add(egui::Slider::new(&mut o.shift,-100.0..=100.0).text("移动边缘").suffix(" px")).changed();
        if self.output.image(){changed|=unit(ui,"净化颜色",&mut o.cleanup);}
        changed
    }
    fn brush_setup(&mut self,ui:&mut Ui)->bool{
        widgets::brush_slider(ui,"直径",&mut self.diameter,1.,1200.,"px",true);
        widgets::fraction(ui,"硬度",&mut self.hardness);widgets::fraction(ui,"不透明度",&mut self.flow);
        let mut changed=false;
        ui.horizontal_wrapped(|ui|{
            for (mode,name) in [(Pen::Add,"添加"),(Pen::Remove,"减去"),(Pen::Edge,"修边"),(Pen::Lasso,"套索添加"),(Pen::Cut,"套索减去")]{
                ui.selectable_value(&mut self.ui_tool,Cursor::Draw(mode),name);
            }
        });
        if !self.options.strokes.is_empty()&&ui.button("清除手绘标记").clicked(){
            self.options.strokes.clear();self.future.clear();changed=true;
        }
        changed
    }
    pub(super) fn inspector(&mut self,ui:&mut Ui,d:&Desk){
        let mut changed=false;
        ui.spacing_mut().slider_width=(ui.available_width()-127.).clamp(53.,172.);
        ui.horizontal_wrapped(|ui|{
            for (i,name) in ["区域","边缘","画笔"].iter().enumerate(){ui.selectable_value(&mut self.settings_tab,i,*name);}
        });
        ui.separator();
        egui::ScrollArea::vertical().id_salt(("lab-options",self.settings_tab)).show(ui,|ui|{
            changed=match self.settings_tab{
                1=>self.edge(ui),2=>self.brush_setup(ui),_=>self.parameters(ui,d)
            };
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                ui.label("视图");
                for view in [ViewMode::Overlay,ViewMode::Bw,ViewMode::Dark,ViewMode::Light,ViewMode::Transparent,ViewMode::Edges,ViewMode::Original]{
                    changed|=ui.selectable_value(&mut self.visible,view,view.title()).changed();
                }
            });
            if self.compact&&self.visible==ViewMode::Overlay{changed|=unit(ui,"叠加强度",&mut self.opacity);}
        });
        if changed{self.queue(d.now);}
    }
}
